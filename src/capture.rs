//! Real pictures, from a monitor or a window, through Windows.Graphics.Capture.
use crate::audio::Event;
use crate::event::Failure;
use crate::gpu::Gpu;
use crate::hdr::White;
use crate::host::{Clock, Picture, Source};
use crate::telemetry::ticks_per_ms;
use anyhow::{Context, Result, bail};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11ShaderResourceView, ID3D11Texture2D};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::Threading::SetEvent;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PCWSTR, factory};

/// Something that can be shared. Handles are plain numbers so it can cross threads.
#[derive(Clone, Debug)]
pub struct Target {
    pub name: String,
    /// What Windows calls the place of a monitor on the desktop, also after it was gone for a while. Another monitor can
    /// get it meanwhile.
    device: [u16; 32],
    /// Which monitor that is. Empty if Windows does not say.
    screen: Vec<u16>,
    handle: isize,
    is_window: bool,
}

/// The path of the monitor that shows this part of the desktop. It is another one for each monitor and each port.
fn screen_of(device: &[u16; 32]) -> Vec<u16> {
    let device = PCWSTR(device.as_ptr());
    let screen = |n| {
        let mut screen = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        let found = unsafe { EnumDisplayDevicesW(device, n, &mut screen, EDD_GET_DEVICE_INTERFACE_NAME) };
        found.as_bool().then_some(screen)
    };
    let shows = |s: &DISPLAY_DEVICEW| s.StateFlags.0 & DISPLAY_DEVICE_ACTIVE.0 != 0;
    let path = (0..).map_while(screen).find(shows).map(|s| s.DeviceID).unwrap_or([0; 128]);
    path.into_iter().take_while(|c| *c != 0).collect()
}

pub fn monitors() -> Vec<Target> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let mut more = MONITORINFOEXW::default();
        more.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        unsafe {
            _ = GetMonitorInfoW(monitor, (&raw mut more).cast());
            let info = more.monitorInfo;
            let (r, primary) = (info.rcMonitor, info.dwFlags & MONITORINFOF_PRIMARY != 0);
            let name = format!("{}x{}{}", r.right - r.left, r.bottom - r.top, if primary { ", primary" } else { "" });
            let (device, screen) = (more.szDevice, screen_of(&more.szDevice));
            (*(list.0 as *mut Vec<(bool, Target)>))
                .push((primary, Target { name, device, screen, handle: monitor.0 as isize, is_window: false }));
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
                (*(list.0 as *mut Vec<Target>)).push(Target::window(name, hwnd.0 as isize));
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
    windows().into_iter().find(|w| w.name.to_lowercase().contains(&wanted)).with_context(|| Failure::NoSuchWindow(text.into()))
}

/// Starts COM for every thread and never stops it. If it stopped with the thread that captures,
/// Windows would unload the capture library while still running code from it.
pub fn com() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| _ = unsafe { CoIncrementMTAUsage() });
}

impl Target {
    /// The window with this handle, whether it is there or not.
    pub fn window(name: String, handle: isize) -> Self {
        Self { name, device: [0; 32], screen: Vec::new(), handle, is_window: true }
    }

    /// The same for as long as it exists.
    pub fn id(&self) -> isize {
        self.handle
    }

    pub fn is_window(&self) -> bool {
        self.is_window
    }

    /// The same monitor, which has another handle after it was gone. Never another one, on which there may be anything, so
    /// none if Windows does not say which one it is.
    pub fn again(&self) -> Option<Self> {
        if self.is_window || self.screen.is_empty() {
            return None;
        }
        monitors().into_iter().find(|m| m.device == self.device && m.screen == self.screen)
    }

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

    /// The monitor it is on, for the most part.
    fn monitor(&self) -> HMONITOR {
        match self.is_window {
            true => unsafe { MonitorFromWindow(HWND(self.handle as _), MONITOR_DEFAULTTONEAREST) },
            false => HMONITOR(self.handle as _),
        }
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

fn format(hdr: bool) -> DirectXPixelFormat {
    // Anything less would cut off bright parts, and guess what plain white is.
    if hdr { DirectXPixelFormat::R16G16B16A16Float } else { DirectXPixelFormat::B8G8R8A8UIntNormalized }
}

pub struct Capture {
    target: Target,
    device: IDirect3DDevice,
    feed: Feed,
    /// Set by Windows from its own thread when a picture arrives.
    arrived: Arc<Event>,
    clock: Clock,
    /// How long to wait for a new picture before repeating the last one.
    patience: Duration,
    white: White,
    /// When a picture last did not fit its texture, because the size or HDR changed.
    misfit: Option<Instant>,
    /// Windows writes into this texture again once the frame is dropped.
    held: Option<(Direct3D11CaptureFrame, Picture)>,
}

/// Pictures of one target, as Windows delivers them.
struct Feed {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    /// For a single picture.
    brief: bool,
}

impl Feed {
    fn open(target: &Target, device: &IDirect3DDevice, hdr: bool, arrived: &Arc<Event>) -> Result<Self> {
        let item = target.item()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(device, format(hdr), BUFFERS, item.Size()?)?;
        let session = pool.CreateCaptureSession(&item)?;
        session.SetIsCursorCaptureEnabled(true)?;
        // Both are missing on older Windows, which then shows a border or picks its own rate.
        _ = session.SetIsBorderRequired(false);
        _ = session.SetMinUpdateInterval(Duration::from_millis(1).try_into()?);
        let event = arrived.clone();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| unsafe { SetEvent(event.0) }))?;
        session.StartCapture()?;
        Ok(Self { pool, session, brief: false })
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        let (session, pool) = (self.session.clone(), self.pool.clone());
        let close = move || {
            _ = session.Close();
            _ = pool.Close();
        };
        // On rare occasions, Windows never comes back from this when the window is gone. That must not keep a share
        // from ending.
        if self.brief { close() } else { _ = std::thread::spawn(close) }
    }
}

impl Capture {
    pub fn new(gpu: &Gpu, target: &Target, fps: u32) -> Result<Self> {
        let white = White::watch({
            let target = target.clone();
            move || target.monitor()
        });
        Self::with(gpu, target, fps, white)
    }

    /// For a single picture. Without a thread of its own, because next to a window of the app, some graphics
    /// drivers never quite forget a thread.
    pub fn once(gpu: &Gpu, target: &Target) -> Result<Self> {
        let mut capture = Self::with(gpu, target, 20, White::once(target.monitor()))?;
        capture.feed.brief = true;
        Ok(capture)
    }

    fn with(gpu: &Gpu, target: &Target, fps: u32, white: White) -> Result<Self> {
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&gpu.device.cast::<IDXGIDevice>()?)?.cast()? };
        let arrived = Arc::new(Event::new()?);
        let feed = Feed::open(target, &device, white.level() > 0.0, &arrived)?;
        // Nearly a whole frame. With the GPU full, half of one gave 116 new pictures per second
        // instead of 119.
        let patience = Duration::from_secs(1) * 9 / fps / 10;
        let (target, clock) = (target.clone(), Clock::new()?);
        Ok(Self { target, device, feed, arrived, clock, patience, white, misfit: None, held: None })
    }

    /// The newest picture since last time, waiting briefly if there is none. A game that runs near
    /// our own rate often misses a tick by a moment, and a repeat there would show as a stutter.
    fn newest(&self) -> Option<Direct3D11CaptureFrame> {
        let deadline = Instant::now() + self.patience;
        loop {
            let mut newest = None;
            while let Ok(frame) = self.feed.pool.TryGetNextFrame() {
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

impl Source for Capture {
    fn next(&mut self, gpu: &Gpu, _: u32) -> Result<Option<Picture>> {
        if !self.target.exists() {
            bail!(Failure::SourceGone);
        }
        let white = self.white.level();
        let hdr = white > 0.0;
        // Once the size has changed, nothing more may come until something moves. But a new feed always
        // starts with a picture.
        if self.misfit.is_some_and(|t| t.elapsed() > Duration::from_millis(150)) {
            match Feed::open(&self.target, &self.device, hdr, &self.arrived) {
                Ok(feed) => (self.feed, self.misfit) = (feed, None),
                // It may be hidden or changing at this very moment. Keep the old one and try again.
                Err(_) => self.misfit = Some(Instant::now()),
            }
        }
        if let Some(frame) = self.newest() {
            let size = frame.ContentSize()?;
            let texture: ID3D11Texture2D = unsafe { frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
            let mut view: Option<ID3D11ShaderResourceView> = None;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe {
                texture.GetDesc(&mut desc);
                gpu.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            }
            let linear = desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT;
            let used = |content: i32, whole: u32| (content.max(1) as u32).min(whole) as f32 / whole as f32;
            let picture = Picture {
                view: view.context("capture view")?,
                size: (size.Width.max(1) as u32, size.Height.max(1) as u32),
                used: [used(size.Width, desc.Width), used(size.Height, desc.Height)],
                // Windows reports when it composed the frame in units of 100 ns.
                at: (frame.SystemRelativeTime()?.duration as f64 / 10_000.0 * ticks_per_ms()) as i64,
                fresh: true,
                white: if !linear {
                    0.0
                } else if white > 0.0 {
                    white
                } else {
                    1.0
                },
            };
            self.held = Some((frame, picture));
            let fits = (size.Width as u32, size.Height as u32, hdr) == (desc.Width, desc.Height, linear);
            if fits || size.Width <= 0 || size.Height <= 0 {
                self.misfit = None;
            } else {
                self.misfit = Some(Instant::now());
                self.feed.pool.Recreate(&self.device, format(hdr), BUFFERS, size)?;
            }
            return Ok(self.held.as_ref().map(|(_, p)| p.clone()));
        }
        // Nothing moved: repeat the last picture.
        Ok(self.held.as_ref().map(|(_, p)| Picture { fresh: false, ..p.clone() }))
    }
}

#[cfg(test)]
impl Capture {
    /// As if the monitor or window was not there any more.
    pub fn lose(&mut self) {
        self.target.handle = 0;
    }
}

#[cfg(test)]
impl Target {
    /// Another monitor that has taken the place of this one.
    pub fn replaced(&self) -> Self {
        Self { screen: "another monitor".encode_utf16().collect(), ..self.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_monitor_comes_back() {
        let all = monitors();
        for monitor in &all {
            println!("{}: {}", monitor.name, String::from_utf16_lossy(&monitor.screen));
            assert_eq!(monitor.again().map(|m| m.id()), Some(monitor.id()));
            assert!(monitor.replaced().again().is_none());
            assert!(Target { screen: Vec::new(), ..monitor.clone() }.again().is_none());
            assert!(Target { device: [0; 32], ..monitor.clone() }.again().is_none());
            assert!(Target::window(monitor.name.clone(), monitor.handle).again().is_none());
            assert_eq!(all.iter().filter(|m| m.screen == monitor.screen).count(), 1);
        }
        let begun = Instant::now();
        (0..100).for_each(|_| _ = monitors());
        println!("looking for monitors takes {:?}", begun.elapsed() / 100);
    }
}
