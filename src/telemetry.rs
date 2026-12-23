//! Per-frame timing and correctness, including work that finishes later on the GPU.
use crate::gpu::{Gpu, texture_desc};
use anyhow::Result;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::Interface;

/// Points in a frame's life, in order.
#[derive(Clone, Copy)]
pub enum Stage {
    /// The picture came into being: drawn, or composed by Windows. Only for new pictures.
    Made,
    /// We picked it up for encoding.
    Taken,
    Encoded,
    Received,
    /// The GPU has finished decoding.
    Decoded,
    /// The GPU has finished drawing to the window's back buffer.
    Drawn,
    /// The monitor refresh that first showed it.
    Shown,
}
pub const STAGES: usize = 7;

pub fn now() -> i64 {
    let mut t = 0;
    unsafe { _ = QueryPerformanceCounter(&mut t) };
    t
}

pub fn ticks_per_ms() -> f64 {
    let mut f = 0;
    unsafe { _ = QueryPerformanceFrequency(&mut f) };
    f as f64 / 1000.0
}

/// The same clock in microseconds. It counts from when the PC started.
pub fn micros(ticks: i64) -> i64 {
    (ticks as f64 * 1000.0 / ticks_per_ms()) as i64
}

/// Side and count of the frame-number cells drawn by `ps_synth`.
const CELL: usize = 16;
const CELLS: usize = 64;
const MARKER_W: u32 = (CELL * CELLS) as u32;
const RING: usize = 16;

struct Pending {
    fence_value: u64,
    number: u32,
    stage: Stage,
    /// And the size of its cells.
    marker: Option<(ID3D11Texture2D, f32)>,
}

struct Submit {
    next: u64,
    ring: Vec<ID3D11Texture2D>,
    tx: Option<Sender<Pending>>,
}

pub struct Telemetry {
    pub frames: Mutex<Vec<[i64; STAGES]>>,
    /// Frame number, and the numbers read from the top and bottom rows of the decoded picture.
    pub seen: Mutex<Vec<(u32, [Option<u32>; 2])>>,
    /// Pictures that came too fast to check them.
    pub missed: AtomicU32,
    /// Width of the pictures as they were made, if they may arrive smaller, and with smaller markers.
    pub full: OnceLock<u32>,
    fence: ID3D11Fence,
    submit: Mutex<Submit>,
    waiter: Mutex<Option<JoinHandle<()>>>,
}

impl Telemetry {
    /// `gpu` is the viewer's device.
    pub fn new(gpu: &Gpu, frames: usize) -> Result<Arc<Self>> {
        let mut fence: Option<ID3D11Fence> = None;
        unsafe { gpu.device.cast::<ID3D11Device5>()?.CreateFence(0, D3D11_FENCE_FLAG_NONE, &mut fence)? };
        let desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..texture_desc(MARKER_W, 2 * CELL as u32, DXGI_FORMAT_NV12, D3D11_BIND_FLAG(0))
        };
        let ring = (0..RING).map(|_| gpu.texture(&desc)).collect::<Result<_>>()?;
        let (tx, rx) = channel();
        let this = Arc::new(Self {
            frames: Mutex::new(vec![[0; STAGES]; frames]),
            seen: Mutex::new(Vec::new()),
            missed: AtomicU32::new(0),
            full: OnceLock::new(),
            fence: fence.unwrap(),
            submit: Mutex::new(Submit { next: 1, ring, tx: Some(tx) }),
            waiter: Mutex::new(None),
        });
        let (gpu, inner) = (gpu.clone(), this.clone());
        *this.waiter.lock().unwrap() = Some(std::thread::spawn(move || inner.wait_loop(&gpu, rx)));
        Ok(this)
    }

    pub fn mark(&self, number: u32, stage: Stage, time: i64) {
        if let Some(row) = self.frames.lock().unwrap().get_mut(number as usize) {
            let slot = &mut row[stage as usize];
            if *slot == 0 {
                *slot = time;
            }
        }
    }

    /// Marks the moment the GPU finishes everything submitted so far. With `picture`, a decoded
    /// texture array, slice and visible size, also checks the frame number burned into it.
    pub fn mark_when_done(&self, gpu: &Gpu, number: u32, stage: Stage, picture: Option<(&ID3D11Texture2D, u32, (u32, u32))>) {
        let mut s = self.submit.lock().unwrap();
        let fence_value = s.next;
        s.next += 1;
        let marker = picture.map(|(texture, slice, (width, height))| {
            let cell = CELL as f32 * self.full.get().map_or(1.0, |full| width as f32 / *full as f32);
            // This kind of texture only copies in steps of two.
            let (right, tall) = ((CELLS as f32 * cell) as u32 / 2 * 2, (cell.ceil() as u32).next_multiple_of(2));
            let copy = s.ring[fence_value as usize % RING].clone();
            for (row, top) in [0, height - tall].into_iter().enumerate() {
                let area = D3D11_BOX { left: 0, top, front: 0, right, bottom: top + tall, back: 1 };
                unsafe { gpu.ctx.CopySubresourceRegion(&copy, 0, 0, (row * CELL) as u32, 0, texture, slice, Some(&area)) };
            }
            (copy, cell)
        });
        unsafe {
            _ = gpu.ctx.Signal(&self.fence, fence_value);
            gpu.ctx.Flush();
        }
        if let Some(tx) = &s.tx {
            _ = tx.send(Pending { fence_value, number, stage, marker });
        }
    }

    /// Waits for outstanding GPU work to be recorded.
    pub fn finish(&self) {
        self.submit.lock().unwrap().tx = None;
        if let Some(waiter) = self.waiter.lock().unwrap().take() {
            _ = waiter.join();
        }
    }

    fn wait_loop(&self, gpu: &Gpu, rx: Receiver<Pending>) {
        let event: HANDLE = unsafe { CreateEventW(None, false, false, None) }.expect("event");
        for p in rx {
            unsafe {
                if self.fence.GetCompletedValue() < p.fence_value {
                    self.fence.SetEventOnCompletion(p.fence_value, event).expect("fence");
                    WaitForSingleObject(event, INFINITE);
                }
            }
            self.mark(p.number, p.stage, now());
            if let Some((copy, cell)) = p.marker {
                // In a burst, a later picture takes this one's place. Nothing may copy there while it is read.
                let submit = self.submit.lock().unwrap();
                if submit.next > p.fence_value + RING as u64 {
                    self.missed.fetch_add(1, Relaxed);
                } else {
                    let number = read_marker(gpu, &copy, cell).unwrap_or_default();
                    self.seen.lock().unwrap().push((p.number, number));
                }
            }
        }
        unsafe { _ = CloseHandle(event) };
    }
}

/// The numbers in the top and bottom rows, where intact.
fn read_marker(gpu: &Gpu, copy: &ID3D11Texture2D, size: f32) -> Result<[Option<u32>; 2]> {
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe { gpu.ctx.Map(copy, 0, D3D11_MAP_READ, 0, Some(&mut map))? };
    let numbers = [0, 1].map(|row| {
        let y = row * CELL + (size / 2.0) as usize;
        let bits = (0..CELLS).fold(0u64, |bits, cell| {
            let x = ((cell as f32 + 0.5) * size) as usize;
            let luma = unsafe { *(map.pData as *const u8).add(y * map.RowPitch as usize + x) };
            bits | ((luma > 125) as u64) << cell
        });
        let (number, complement) = (bits as u32, (bits >> 32) as u32);
        (number == !complement).then_some(number)
    });
    unsafe { gpu.ctx.Unmap(copy, 0) };
    Ok(numbers)
}
