//! Per-frame timing and correctness, including work that finishes later on the GPU.
use crate::gpu::{Gpu, texture_desc};
use anyhow::Result;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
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
    /// The source starts on the frame.
    Start,
    Encoded,
    Received,
    /// The GPU has finished decoding.
    Decoded,
    /// The GPU has finished drawing to the window's back buffer.
    Drawn,
    /// The monitor refresh that first showed it.
    Shown,
}
pub const STAGES: usize = 6;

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

/// Side and count of the frame-number cells drawn by `ps_synth`.
const CELL: usize = 16;
const CELLS: usize = 64;
const MARKER_W: u32 = (CELL * CELLS) as u32;
const RING: usize = 16;

struct Pending {
    fence_value: u64,
    number: u32,
    stage: Stage,
    marker: Option<ID3D11Texture2D>,
}

struct Submit {
    next: u64,
    ring: Vec<ID3D11Texture2D>,
    tx: Option<Sender<Pending>>,
}

pub struct Telemetry {
    pub frames: Mutex<Vec<[i64; STAGES]>>,
    /// Decoded pictures whose burned-in number was not the expected one.
    pub wrong: AtomicU32,
    pub checked: AtomicU32,
    fence: ID3D11Fence,
    submit: Mutex<Submit>,
    waiter: Mutex<Option<JoinHandle<()>>>,
}

impl Telemetry {
    /// `gpu` is the viewer's device.
    pub fn new(gpu: &Gpu, frames: usize) -> Result<Arc<Self>> {
        let mut fence: Option<ID3D11Fence> = None;
        unsafe {
            gpu.device
                .cast::<ID3D11Device5>()?
                .CreateFence(0, D3D11_FENCE_FLAG_NONE, &mut fence)?
        };
        let desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..texture_desc(
                MARKER_W,
                2 * CELL as u32,
                DXGI_FORMAT_NV12,
                D3D11_BIND_FLAG(0),
            )
        };
        let ring = (0..RING)
            .map(|_| gpu.texture(&desc))
            .collect::<Result<_>>()?;
        let (tx, rx) = channel();
        let this = Arc::new(Self {
            frames: Mutex::new(vec![[0; STAGES]; frames]),
            wrong: AtomicU32::new(0),
            checked: AtomicU32::new(0),
            fence: fence.unwrap(),
            submit: Mutex::new(Submit {
                next: 1,
                ring,
                tx: Some(tx),
            }),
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
    /// texture array, slice and visible height, also checks the frame number burned into it.
    pub fn mark_when_done(
        &self,
        gpu: &Gpu,
        number: u32,
        stage: Stage,
        picture: Option<(&ID3D11Texture2D, u32, u32)>,
    ) {
        let mut s = self.submit.lock().unwrap();
        let fence_value = s.next;
        s.next += 1;
        let marker = picture.map(|(texture, slice, height)| {
            let copy = s.ring[fence_value as usize % RING].clone();
            for (row, top) in [0, height - CELL as u32].into_iter().enumerate() {
                let area = D3D11_BOX {
                    left: 0,
                    top,
                    front: 0,
                    right: MARKER_W,
                    bottom: top + CELL as u32,
                    back: 1,
                };
                unsafe {
                    gpu.ctx.CopySubresourceRegion(
                        &copy,
                        0,
                        0,
                        (row * CELL) as u32,
                        0,
                        texture,
                        slice,
                        Some(&area),
                    )
                };
            }
            copy
        });
        unsafe {
            _ = gpu.ctx.Signal(&self.fence, fence_value);
            gpu.ctx.Flush();
        }
        if let Some(tx) = &s.tx {
            _ = tx.send(Pending {
                fence_value,
                number,
                stage,
                marker,
            });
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
                    self.fence
                        .SetEventOnCompletion(p.fence_value, event)
                        .expect("fence");
                    WaitForSingleObject(event, INFINITE);
                }
            }
            self.mark(p.number, p.stage, now());
            if let Some(copy) = p.marker {
                self.checked.fetch_add(1, Relaxed);
                if read_marker(gpu, &copy).ok() != Some([p.number; 2]) {
                    self.wrong.fetch_add(1, Relaxed);
                }
            }
        }
        unsafe { _ = CloseHandle(event) };
    }
}

/// The numbers in the top and bottom rows. A damaged row reads as `u32::MAX`.
fn read_marker(gpu: &Gpu, copy: &ID3D11Texture2D) -> Result<[u32; 2]> {
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe { gpu.ctx.Map(copy, 0, D3D11_MAP_READ, 0, Some(&mut map))? };
    let result = [0, 1].map(|row| {
        let y = row * CELL + CELL / 2;
        let bits = (0..CELLS).fold(0u64, |bits, cell| {
            let x = cell * CELL + CELL / 2;
            let luma = unsafe { *(map.pData as *const u8).add(y * map.RowPitch as usize + x) };
            bits | ((luma > 125) as u64) << cell
        });
        let (number, complement) = (bits as u32, (bits >> 32) as u32);
        if number == !complement {
            number
        } else {
            u32::MAX
        }
    });
    unsafe { gpu.ctx.Unmap(copy, 0) };
    Ok(result)
}
