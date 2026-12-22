//! The watching side: decode packets and show the newest picture in a window.
use crate::codec::{Decoder, Frame, Packet};
use crate::gpu::{Gpu, Pass};
use crate::telemetry::{Stage, Telemetry, now};
use anyhow::{Context, Result, anyhow};
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_F11};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, s, w};

/// Holds the newest decoded picture; the window takes it when the monitor is ready for one.
struct Mailbox {
    newest: Mutex<Option<Frame>>,
    closed: AtomicBool,
    changed: HANDLE,
}
unsafe impl Send for Mailbox {}
unsafe impl Sync for Mailbox {}

impl Drop for Mailbox {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.changed) };
    }
}

/// Shows the stream until it ends or the user closes the window.
pub fn run(
    gpu: &Gpu,
    packets: Receiver<Packet>,
    size: (u32, u32),
    telemetry: Option<Arc<Telemetry>>,
) -> Result<()> {
    let mut window = Window::open(gpu, size)?;
    let mailbox = Arc::new(Mailbox {
        newest: Mutex::new(None),
        closed: AtomicBool::new(false),
        changed: unsafe { CreateEventW(None, false, false, None)? },
    });

    let decoding = std::thread::spawn({
        let (gpu, mailbox, telemetry) = (gpu.clone(), mailbox.clone(), telemetry.clone());
        move || {
            let result = decode_all(&gpu, packets, &mailbox, telemetry.as_deref());
            mailbox.closed.store(true, SeqCst);
            unsafe { _ = SetEvent(mailbox.changed) };
            result
        }
    });

    while window.pump() {
        // A closed mailbox still holds the last picture, so read the flag first.
        let closed = mailbox.closed.load(SeqCst);
        if mailbox.newest.lock().unwrap().is_none() {
            if closed {
                break;
            }
            unsafe {
                MsgWaitForMultipleObjectsEx(
                    Some(&[mailbox.changed]),
                    100,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            continue;
        }
        // Wait for the monitor first, then take the picture, so it is the newest one possible.
        if !window.ready() {
            continue;
        }
        let frame = mailbox.newest.lock().unwrap().take();
        if let Some(frame) = frame {
            window.show(gpu, frame, telemetry.as_deref())?;
        }
    }
    drop(window);
    if mailbox.closed.load(SeqCst) {
        decoding.join().map_err(|_| anyhow!("decoder crashed"))??;
    }
    Ok(())
}

fn decode_all(
    gpu: &Gpu,
    packets: Receiver<Packet>,
    mailbox: &Mailbox,
    telemetry: Option<&Telemetry>,
) -> Result<()> {
    let mut decoder = Decoder::new(gpu)?;
    for packet in packets {
        if let Some(t) = telemetry {
            t.mark(packet.number, Stage::Received, now());
        }
        let Some(frame) = decoder.decode(&packet)? else {
            continue;
        };
        if let Some(t) = telemetry {
            t.mark_when_done(
                gpu,
                frame.number(),
                Stage::Decoded,
                Some((&frame.texture(), frame.slice(), frame.size().1)),
            );
        }
        *mailbox.newest.lock().unwrap() = Some(frame);
        unsafe { SetEvent(mailbox.changed)? };
    }
    Ok(())
}

const BUFFERS: u32 = 3;
const SWAP_FLAGS: DXGI_SWAP_CHAIN_FLAG = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;

thread_local! {
    // Set by the window procedure, read by `pump`.
    static OPEN: Cell<bool> = const { Cell::new(false) };
    static RESIZED: Cell<bool> = const { Cell::new(false) };
}

struct Window {
    hwnd: HWND,
    swap: IDXGISwapChain3,
    ready: HANDLE,
    target: Option<ID3D11RenderTargetView>,
    size: (u32, u32),
    pass: Pass,
    views: HashMap<(usize, u32), [Option<ID3D11ShaderResourceView>; 2]>,
    /// On screen or queued for it, so the decoder must not reuse it yet.
    showing: Option<Frame>,
    /// Present count and frame number, for matching against display statistics.
    presented: VecDeque<(u32, u32)>,
}

impl Window {
    fn open(gpu: &Gpu, (video_w, video_h): (u32, u32)) -> Result<Self> {
        unsafe {
            _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: w!("beam"),
                ..Default::default()
            };
            RegisterClassW(&class);

            // Three quarters of the usable desktop, in the video's shape.
            let mut desk = RECT::default();
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut desk as *mut _ as *mut _),
                Default::default(),
            )?;
            let (desk_w, desk_h) = (
                (desk.right - desk.left) as f64,
                (desk.bottom - desk.top) as f64,
            );
            let scale = (desk_w * 0.75 / video_w as f64).min(desk_h * 0.75 / video_h as f64);
            let (w, h) = (
                (video_w as f64 * scale) as i32,
                (video_h as f64 * scale) as i32,
            );
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, false)?;
            let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
            let hwnd = CreateWindowExW(
                Default::default(),
                w!("beam"),
                w!("beam"),
                WS_OVERLAPPEDWINDOW,
                desk.left + (desk_w as i32 - w) / 2,
                desk.top + (desk_h as i32 - h) / 2,
                w,
                h,
                None,
                None,
                Some(instance),
                None,
            )?;

            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: BUFFERS,
                Scaling: DXGI_SCALING_NONE,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                Flags: SWAP_FLAGS.0 as u32,
                ..Default::default()
            };
            let factory: IDXGIFactory2 = gpu
                .device
                .cast::<IDXGIDevice>()?
                .GetAdapter()?
                .GetParent()?;
            let swap: IDXGISwapChain3 = factory
                .CreateSwapChainForHwnd(&gpu.device, hwnd, &desc, None, None)?
                .cast()?;
            factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
            swap.SetMaximumFrameLatency(1)?;
            let ready = swap.GetFrameLatencyWaitableObject();
            OPEN.set(true);
            RESIZED.set(true);
            _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Self {
                hwnd,
                swap,
                ready,
                target: None,
                size: (0, 0),
                pass: Pass::new(gpu, s!("ps_show"))?,
                views: HashMap::new(),
                showing: None,
                presented: VecDeque::new(),
            })
        }
    }

    /// Handles window messages. False once the window is closed.
    fn pump(&mut self) -> bool {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        OPEN.get()
    }

    /// True once the monitor can take another picture.
    fn ready(&self) -> bool {
        unsafe { WaitForSingleObject(self.ready, 50) == WAIT_OBJECT_0 }
    }

    fn show(&mut self, gpu: &Gpu, frame: Frame, telemetry: Option<&Telemetry>) -> Result<()> {
        if RESIZED.take() {
            self.resize(gpu)?;
        }
        if let Some(t) = telemetry {
            self.note_shown(t);
        }
        let texture = frame.texture();
        let views = match self.views.entry((texture.as_raw() as usize, frame.slice())) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert([
                Some(gpu.slice_view(&texture, frame.slice(), DXGI_FORMAT_R8_UNORM)?),
                Some(gpu.slice_view(&texture, frame.slice(), DXGI_FORMAT_R8G8_UNORM)?),
            ]),
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        let (w, h) = frame.size();
        let (tex_w, tex_h) = (desc.Width as f32, desc.Height as f32);
        let constants =
            [w as f32 / tex_w, h as f32 / tex_h, 1.0 / tex_w, 1.0 / tex_h].map(f32::to_bits);
        let target = self.target.as_ref().context("window has no surface")?;
        unsafe { gpu.ctx.ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0]) };
        self.pass
            .draw(gpu, views, constants, target, fit((w, h), self.size));
        unsafe {
            self.swap.Present(1, DXGI_PRESENT(0)).ok()?;
            if let Some(t) = telemetry {
                t.mark_when_done(gpu, frame.number(), Stage::Drawn, None);
                if let Ok(count) = self.swap.GetLastPresentCount() {
                    self.presented.push_back((count, frame.number()));
                }
            }
        }
        self.showing = Some(frame);
        Ok(())
    }

    /// Records when the monitor last picked up one of our pictures.
    fn note_shown(&mut self, telemetry: &Telemetry) {
        let mut stats = DXGI_FRAME_STATISTICS::default();
        if unsafe { self.swap.GetFrameStatistics(&mut stats) }.is_err() {
            return;
        }
        while let Some(&(count, number)) = self.presented.front() {
            if count > stats.PresentCount {
                break;
            }
            if count == stats.PresentCount {
                telemetry.mark(number, Stage::Shown, stats.SyncQPCTime);
            }
            self.presented.pop_front();
        }
    }

    fn resize(&mut self, gpu: &Gpu) -> Result<()> {
        let mut rect = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut rect)?;
            self.target = None;
            self.size = (rect.right.max(8) as u32, rect.bottom.max(8) as u32);
            self.swap.ResizeBuffers(
                BUFFERS,
                self.size.0,
                self.size.1,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                SWAP_FLAGS,
            )?;
            self.target = Some(gpu.target(&self.swap.GetBuffer(0)?, DXGI_FORMAT_B8G8R8A8_UNORM)?);
        }
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            _ = CloseHandle(self.ready);
            _ = DestroyWindow(self.hwnd);
        }
    }
}

/// The largest centred area of `outer` with the shape of `inner`, as x, y, width, height.
fn fit(inner: (u32, u32), outer: (u32, u32)) -> [f32; 4] {
    let scale = (outer.0 as f32 / inner.0 as f32).min(outer.1 as f32 / inner.1 as f32);
    // Rounding hides a stray black line when the window is within a pixel of the video's shape.
    let (w, h) = (
        (inner.0 as f32 * scale).round(),
        (inner.1 as f32 * scale).round(),
    );
    [
        ((outer.0 as f32 - w) / 2.0).floor(),
        ((outer.1 as f32 - h) / 2.0).floor(),
        w,
        h,
    ]
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DESTROY => OPEN.set(false),
        WM_SIZE => RESIZED.set(true),
        WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => OPEN.set(false),
        WM_KEYDOWN if wparam.0 == VK_F11.0 as usize => toggle_fullscreen(hwnd),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

fn toggle_fullscreen(hwnd: HWND) {
    thread_local!(static BEFORE: Cell<Option<WINDOWPLACEMENT>> = const { Cell::new(None) });
    unsafe {
        if let Some(before) = BEFORE.take() {
            SetWindowLongPtrW(
                hwnd,
                GWL_STYLE,
                (WS_OVERLAPPEDWINDOW | WS_VISIBLE).0 as isize,
            );
            _ = SetWindowPlacement(hwnd, &before);
            return;
        }
        let mut before = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut before).is_ok()
            && GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
            .as_bool()
        {
            BEFORE.set(Some(before));
            let r = monitor.rcMonitor;
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE).0 as isize);
            _ = SetWindowPos(
                hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_FRAMECHANGED,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn picture_keeps_its_shape() {
        assert_eq!(fit((5120, 2160), (3440, 1440)), [13.0, 0.0, 3413.0, 1440.0]);
        assert_eq!(fit((1920, 1080), (1920, 1200)), [0.0, 60.0, 1920.0, 1080.0]);
    }
}
