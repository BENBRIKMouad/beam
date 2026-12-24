//! Pausing a share with a key that works in a game too, and a sign on the screen while it is paused.
use crate::event::Event;
use crate::host::Orders;
use crate::share::Room;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Diagnostics::Debug::Beep;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

pub const KEY: &str = "Ctrl+Alt+P";
/// The pause changed, so the sign has to as well.
const CHANGED: u32 = WM_APP;
/// The key is ours. Another program may have it already.
static HAS_KEY: AtomicBool = AtomicBool::new(false);
/// What the sign says if it is not.
static OTHERWISE: Mutex<&str> = Mutex::new("");

pub struct Pause {
    room: Arc<Room>,
    thread: u32,
    running: Mutex<Option<JoinHandle<()>>>,
}

impl Pause {
    /// `otherwise` says how to go on when the key is not ours.
    pub fn new(room: Arc<Room>, otherwise: &'static str) -> Self {
        *OTHERWISE.lock().unwrap() = otherwise;
        let (tell, ready) = channel();
        let running = std::thread::spawn({
            let room = room.clone();
            move || unsafe {
                let keys = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
                HAS_KEY.store(RegisterHotKey(None, 1, keys, VK_P.0 as u32).is_ok(), Relaxed);
                let sign = sign();
                // Makes the queue that messages from other threads go to.
                let mut msg = MSG::default();
                _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                _ = tell.send(GetCurrentThreadId());
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    let mut paused = None;
                    match msg.message {
                        // AltGr counts as Ctrl and Alt, and types a letter with P on some keyboards. That may
                        // start a pause, but must not end one.
                        WM_HOTKEY if room.orders.is_paused() && GetAsyncKeyState(VK_RMENU.0 as i32) < 0 => {
                            room.tell(Event::StillPaused);
                        }
                        WM_HOTKEY => paused = Some(room.orders.pause()),
                        CHANGED => {}
                        _ => {
                            DispatchMessageW(&msg);
                            continue;
                        }
                    }
                    if let Some(sign) = sign {
                        _ = ShowWindow(sign, if room.orders.is_paused() { SW_SHOWNOACTIVATE } else { SW_HIDE });
                    }
                    if let Some(paused) = paused {
                        announce(&room, paused);
                    }
                }
            }
        });
        Self { room, thread: ready.recv().unwrap_or_default(), running: Some(running).into() }
    }

    /// Whether the key works.
    pub fn has_key() -> bool {
        HAS_KEY.load(Relaxed)
    }

    /// The same as the key.
    pub fn press(&self) {
        // First what matters, and then the sign.
        let paused = self.room.orders.pause();
        unsafe { _ = PostThreadMessageW(self.thread, CHANGED, WPARAM(0), LPARAM(0)) };
        announce(&self.room, paused);
    }

    /// Gives the key back and takes the sign away, before the next share wants them.
    pub fn end(&self) {
        if let Some(running) = self.running.lock().unwrap().take() {
            unsafe { _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
            _ = running.join();
        }
    }
}

fn announce(room: &Room, paused: bool) {
    room.tell(Event::Paused(paused));
    // Down for a pause, up for going on.
    std::thread::spawn(move || unsafe {
        for pitch in if paused { [880, 440] } else { [440, 880] } {
            _ = Beep(pitch, 120);
        }
    });
}

/// A small window on top of everything, which takes neither clicks nor the keyboard.
unsafe fn sign() -> Option<HWND> {
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            if msg != WM_PAINT {
                return DefWindowProcW(hwnd, msg, w, l);
            }
            let (mut paint, mut area) = (PAINTSTRUCT::default(), RECT::default());
            let dc = BeginPaint(hwnd, &mut paint);
            _ = GetClientRect(hwnd, &mut area);
            let red = CreateSolidBrush(COLORREF(0x2020b0));
            FillRect(dc, &area, red);
            _ = DeleteObject(red.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0xffffff));
            let font = CreateFontW(
                area.bottom / 2,
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            );
            let before = SelectObject(dc, font.into());
            let how = if HAS_KEY.load(Relaxed) { format!("{KEY} goes on") } else { OTHERWISE.lock().unwrap().to_string() };
            let mut words: Vec<u16> = format!("Sharing is paused.  {how}").encode_utf16().collect();
            DrawTextW(dc, &mut words, &mut area, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dc, before);
            _ = DeleteObject(font.into());
            _ = EndPaint(hwnd, &paint);
            LRESULT(0)
        }
    }
    unsafe {
        let instance = GetModuleHandleW(None).ok()?.into();
        let class = w!("beam paused");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance, lpszClassName: class, ..Default::default() });
        let scale = GetDpiForSystem() as i32;
        let (width, height) = (380 * scale / 96, 40 * scale / 96);
        let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED;
        let left = (GetSystemMetrics(SM_CXSCREEN) - width) / 2;
        let sign =
            CreateWindowExW(style, class, w!("beam paused"), WS_POPUP, left, 0, width, height, None, None, Some(instance), None)
                .ok()?;
        SetLayeredWindowAttributes(sign, COLORREF(0), 235, LWA_ALPHA).ok()?;
        // It must not flash up in the first picture after the pause.
        _ = SetWindowDisplayAffinity(sign, WDA_EXCLUDEFROMCAPTURE);
        Some(sign)
    }
}

impl Orders {
    /// Starts or ends a pause. Returns whether it is one now.
    pub fn pause(&self) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        let paused = !self.paused.fetch_xor(true, SeqCst);
        // Whoever missed a frame would keep the last picture otherwise.
        self.key.store(true, SeqCst);
        paused
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(std::sync::atomic::Ordering::SeqCst)
    }
}
