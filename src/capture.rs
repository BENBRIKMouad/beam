//! Real pictures, from a monitor or a window, through Windows.Graphics.Capture.
use crate::gpu::Gpu;
use crate::host::{Clock, Picture, Source};
use crate::telemetry::ticks_per_ms;
use anyhow::{Context, Result, bail};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D11::{ID3D11ShaderResourceView, ID3D11Texture2D};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, factory};

/// Something that can be shared. Handles are plain numbers so it can cross threads.
#[derive(Clone, Debug)]
pub struct Target {
    pub name: String,
    handle: isize,
    is_window: bool,
}

pub fn monitors() -> Vec<Target> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            _ = GetMonitorInfoW(monitor, &mut info);
            let (r, primary) = (info.rcMonitor, info.dwFlags & MONITORINFOF_PRIMARY != 0);
            let name = format!("{}x{}{}", r.right - r.left, r.bottom - r.top, if primary { ", primary" } else { "" });
            (*(list.0 as *mut Vec<(bool, Target)>))
                .push((primary, Target { name, handle: monitor.0 as isize, is_window: false }));
        }
        true.into()
    }
    let mut list: Vec<(bool, Target)> = Vec::new();
    unsafe { _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut list as *mut _ as isize)) };
    // The primary monitor is always number 1.
    list.sort_by_key(|(primary, _)| !primary);
    list.into_iter().map(|(_, target)| target).collect()
}

/// Windows a person would recognise, front to back.
pub fn windows() -> Vec<Target> {
    unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe {
            let mut cloaked = 0u32;
            _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
            let tool = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            let mut title = [0u16; 256];
            let length = GetWindowTextW(hwnd, &mut title) as usize;
            if IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() && cloaked == 0 && !tool && length > 0 {
                let name = String::from_utf16_lossy(&title[..length]);
                (*(list.0 as *mut Vec<Target>)).push(Target { name, handle: hwnd.0 as isize, is_window: true });
            }
        }
        true.into()
    }
    let mut list: Vec<Target> = Vec::new();
    unsafe { _ = EnumWindows(Some(add), LPARAM(&mut list as *mut _ as isize)) };
    list
}

/// The frontmost window whose title contains `text`, ignoring case.
pub fn find_window(text: &str) -> Result<Target> {
    let wanted = text.to_lowercase();
    windows()
        .into_iter()
        .find(|w| w.name.to_lowercase().contains(&wanted))
        .with_context(|| format!("no open window has \"{text}\" in its title; try `beam --list`"))
}

/// Starts COM for every thread and never stops it. If it stopped with the thread that captures,
/// Windows would unload the capture library while still running code from it.
pub fn com() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| _ = unsafe { CoIncrementMTAUsage() });
}

impl Target {
    fn item(&self) -> Result<GraphicsCaptureItem> {
        com();
        unsafe {
            let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            if self.is_window {
                interop.CreateForWindow(HWND(self.handle as _)).context("this window cannot be captured")
            } else {
                interop.CreateForMonitor(HMONITOR(self.handle as _)).context("this monitor cannot be captured")
            }
        }
    }

    pub fn size(&self) -> Result<(u32, u32)> {
        let size = self.item()?.Size()?;
        Ok((size.Width as u32, size.Height as u32))
    }

    /// The program that a window belongs to.
    pub fn program(&self) -> Option<u32> {
        let mut pid = 0;
        self.is_window.then(|| unsafe { GetWindowThreadProcessId(HWND(self.handle as _), Some(&mut pid)) });
        (pid != 0).then_some(pid)
    }

    fn exists(&self) -> bool {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            match self.is_window {
                true => IsWindow(Some(HWND(self.handle as _))).as_bool(),
                false => GetMonitorInfoW(HMONITOR(self.handle as _), &mut info).as_bool(),
            }
        }
    }
}

/// Enough that Windows always has a free one while we hold the newest and look for the next.
const BUFFERS: i32 = 4;
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

pub struct Capture {
    target: Target,
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    arrived: Arc<Event>,
    clock: Clock,
    /// How long to wait for a new picture before repeating the last one.
    patience: Duration,
    pool_size: SizeInt32,
    /// Windows writes into this texture again once the frame is dropped.
    held: Option<(Direct3D11CaptureFrame, Picture)>,
}

impl Capture {
    pub fn new(gpu: &Gpu, target: &Target, fps: u32) -> Result<Self> {
        let item = target.item()?;
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&gpu.device.cast::<IDXGIDevice>()?)?.cast()? };
        let pool_size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, FORMAT, BUFFERS, pool_size)?;
        let session = pool.CreateCaptureSession(&item)?;
        session.SetIsCursorCaptureEnabled(true)?;
        // Both are missing on older Windows, which then shows a border or picks its own rate.
        _ = session.SetIsBorderRequired(false);
        _ = session.SetMinUpdateInterval(Duration::from_millis(1).try_into()?);
        let arrived = Arc::new(Event(unsafe { CreateEventW(None, false, false, None)? }));
        let event = arrived.clone();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| unsafe { SetEvent(event.0) }))?;
        session.StartCapture()?;
        // Nearly a whole frame. With the GPU full, half of one gave 116 new pictures per second
        // instead of 119.
        let patience = Duration::from_secs(1) * 9 / fps / 10;
        Ok(Self { target: target.clone(), device, pool, session, clock: Clock::new()?, arrived, patience, pool_size, held: None })
    }

    /// The newest picture since last time, waiting briefly if there is none. A game that runs near
    /// our own rate often misses a tick by a moment, and a repeat there would show as a stutter.
    fn newest(&self) -> Option<Direct3D11CaptureFrame> {
        let deadline = Instant::now() + self.patience;
        loop {
            let mut newest = None;
            while let Ok(frame) = self.pool.TryGetNextFrame() {
                newest = Some(frame);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if newest.is_some() || left.is_zero() {
                return newest;
            }
            self.clock.sleep_until(left, &[self.arrived.0]);
        }
    }
}

/// Set by Windows from its own thread when a picture arrives.
struct Event(HANDLE);
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}

impl Source for Capture {
    fn next(&mut self, gpu: &Gpu, _: u32) -> Result<Option<Picture>> {
        if !self.target.exists() {
            bail!("the shared window or monitor is gone");
        }
        if let Some(frame) = self.newest() {
            let size = frame.ContentSize()?;
            let texture: ID3D11Texture2D = unsafe { frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
            let mut view: Option<ID3D11ShaderResourceView> = None;
            unsafe { gpu.device.CreateShaderResourceView(&texture, None, Some(&mut view))? };
            let used = |content: i32, pool: i32| content.min(pool).max(1) as f32 / pool as f32;
            let picture = Picture {
                view: view.context("capture view")?,
                size: (size.Width.max(1) as u32, size.Height.max(1) as u32),
                used: [used(size.Width, self.pool_size.Width), used(size.Height, self.pool_size.Height)],
                // Windows reports when it composed the frame in units of 100 ns.
                at: (frame.SystemRelativeTime()?.duration as f64 / 10_000.0 * ticks_per_ms()) as i64,
                fresh: true,
            };
            self.held = Some((frame, picture));
            if size != self.pool_size && size.Width > 0 && size.Height > 0 {
                self.pool.Recreate(&self.device, FORMAT, BUFFERS, size)?;
                self.pool_size = size;
            }
            return Ok(self.held.as_ref().map(|(_, p)| p.clone()));
        }
        // Nothing moved: repeat the last picture.
        Ok(self.held.as_ref().map(|(_, p)| Picture { fresh: false, ..p.clone() }))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.held = None;
        _ = self.session.Close();
        _ = self.pool.Close();
    }
}
