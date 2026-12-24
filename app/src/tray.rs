//! The small icon beside the clock, its menu, and what pops up there. It has a thread and a hidden window of its own.
use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

/// What somebody did with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    Open,
    Share,
    Pause,
    Stop,
    Quit,
    /// What had popped up was clicked.
    Note,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Dot {
    #[default]
    None,
    Live,
    Paused,
}

#[derive(Clone, Default, PartialEq)]
pub struct Shown {
    /// What the mouse finds out.
    pub tip: String,
    pub menu: Vec<(Pick, String)>,
    pub dot: Dot,
}

#[derive(Default)]
struct Wanted {
    shown: Shown,
    note: Option<(String, String)>,
}

pub struct Tray {
    window: isize,
    wanted: Arc<Mutex<Wanted>>,
}

const ICON: u32 = WM_APP + 1;
const LOOK: u32 = WM_APP + 2;
const LEAVE: u32 = WM_APP + 3;

struct Inside {
    wanted: Arc<Mutex<Wanted>>,
    tell: Box<dyn Fn(Pick)>,
    /// What Windows sends when the taskbar was started anew, without our icon.
    anew: u32,
    icon: HICON,
    dot: Dot,
}

thread_local!(static INSIDE: RefCell<Option<Inside>> = const { RefCell::new(None) });

impl Tray {
    /// None if Windows has no place for it.
    pub fn new(shown: Shown, tell: impl Fn(Pick) + Send + 'static) -> Option<Self> {
        let wanted = Arc::new(Mutex::new(Wanted { shown, note: None }));
        let (say, ready) = channel();
        let theirs = wanted.clone();
        std::thread::spawn(move || unsafe {
            let instance = GetModuleHandleW(null_mut());
            let class =
                WNDCLASSW { lpfnWndProc: Some(hear), hInstance: instance, lpszClassName: w!("beam tray"), ..Default::default() };
            RegisterClassW(&class);
            let (name, no) = (w!("beam tray"), null_mut());
            let window = CreateWindowExW(0, name, name, WS_POPUP, 0, 0, 0, 0, no, no, instance, null_mut());
            let inside = Inside {
                wanted: theirs,
                tell: Box::new(tell),
                anew: RegisterWindowMessageW(w!("TaskbarCreated")),
                icon: null_mut(),
                dot: Dot::None,
            };
            INSIDE.set(Some(inside));
            let there = !window.is_null() && put(window, NIM_ADD);
            _ = say.send(there.then_some(window as isize));
            let mut message = MSG::default();
            while there && GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        });
        Some(Self { window: ready.recv().ok()??, wanted })
    }

    pub fn show(&self, shown: Shown) {
        let mut wanted = self.wanted.lock().unwrap();
        if wanted.shown != shown {
            wanted.shown = shown;
            unsafe { PostMessageW(self.window as HWND, LOOK, 0, 0) };
        }
    }

    /// Pops something up. Windows keeps it back while somebody plays or shows their screen, if it is set that way.
    pub fn note(&self, title: String, text: String) {
        self.wanted.lock().unwrap().note = Some((title, text));
        unsafe { PostMessageW(self.window as HWND, LOOK, 0, 0) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // Waits until it is gone, because otherwise a dead icon stays behind.
        unsafe { SendMessageW(self.window as HWND, LEAVE, 0, 0) };
    }
}

fn copy_to<const N: usize>(to: &mut [u16; N], text: &str) {
    for (to, from) in to[..N - 1].iter_mut().zip(text.encode_utf16()) {
        *to = from;
    }
}

/// Adds, changes or removes the icon.
unsafe fn put(window: HWND, how: u32) -> bool {
    INSIDE.with_borrow_mut(|inside| unsafe {
        let Some(inside) = inside else { return false };
        let (shown, note) = {
            let mut wanted = inside.wanted.lock().unwrap();
            (wanted.shown.clone(), wanted.note.take())
        };
        let old = inside.icon;
        if old.is_null() || inside.dot != shown.dot {
            (inside.icon, inside.dot) = (marked(shown.dot), shown.dot);
        }
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: ICON,
            hIcon: inside.icon,
            ..Default::default()
        };
        copy_to(&mut data.szTip, &shown.tip);
        if let Some((title, text)) = note {
            data.uFlags |= NIF_INFO;
            data.dwInfoFlags = NIIF_USER | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
            copy_to(&mut data.szInfoTitle, &title);
            copy_to(&mut data.szInfo, &text);
        }
        let done = Shell_NotifyIconW(how, &data) != 0;
        if !old.is_null() && old != inside.icon {
            DestroyIcon(old);
        }
        done
    })
}

/// Our icon, with a dot in its corner while something is shared.
unsafe fn marked(dot: Dot) -> HICON {
    unsafe {
        let side = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem());
        let plain = LoadImageW(GetModuleHandleW(null_mut()), 1 as _, IMAGE_ICON, side, side, 0) as HICON;
        let (red, green, blue) = match dot {
            Dot::None => return plain,
            Dot::Live => (0xff, 0x3b, 0x5f),
            Dot::Paused => (0xf5, 0xa5, 0x24),
        };
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side,
            biHeight: -side,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let wanted = BITMAPINFO { bmiHeader: header, ..Default::default() };
        let (dc, mut pixels) = (CreateCompatibleDC(null_mut()), null_mut());
        let picture = CreateDIBSection(dc, &wanted, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        if picture.is_null() {
            DeleteDC(dc);
            return plain;
        }
        let before = SelectObject(dc, picture);
        DrawIconEx(dc, 0, 0, plain, side, side, 0, null_mut(), DI_NORMAL);
        GdiFlush();
        let bgra = std::slice::from_raw_parts_mut(pixels as *mut [u8; 4], (side * side) as usize);
        let (radius, middle) = (side as f32 * 0.27, side as f32 * 0.73);
        for (place, pixel) in bgra.iter_mut().enumerate() {
            let (x, y) = ((place as i32 % side) as f32 + 0.5 - middle, (place as i32 / side) as f32 + 0.5 - middle);
            let far = (x * x + y * y).sqrt();
            if far < radius {
                *pixel = [blue, green, red, 255];
            } else if far < radius + side as f32 * 0.08 {
                // So that it stands out from the icon, on a light and on a dark taskbar.
                *pixel = [0; 4];
            }
        }
        SelectObject(dc, before);
        let mask = CreateBitmap(side, side, 1, 1, null_mut());
        let made = CreateIconIndirect(&ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: picture });
        for thing in [mask, picture] {
            DeleteObject(thing);
        }
        DeleteDC(dc);
        if made.is_null() {
            return plain;
        }
        DestroyIcon(plain);
        made
    }
}

fn tell(pick: Pick) {
    INSIDE.with_borrow(|inside| {
        if let Some(inside) = inside {
            (inside.tell)(pick)
        }
    });
}

unsafe fn open_menu(window: HWND) {
    let items = INSIDE.with_borrow(|i| i.as_ref().map(|i| i.wanted.lock().unwrap().shown.menu.clone())).unwrap_or_default();
    unsafe {
        let menu = CreatePopupMenu();
        for (n, (pick, name)) in items.iter().enumerate() {
            if *pick == Pick::Quit {
                AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());
            }
            let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
            AppendMenuW(menu, MF_STRING, n + 1, name.as_ptr());
        }
        SetMenuDefaultItem(menu, 0, 1);
        let mut mouse = POINT::default();
        GetCursorPos(&mut mouse);
        // Otherwise it would stay open when somebody clicks elsewhere.
        SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let chosen = TrackPopupMenu(menu, flags, mouse.x, mouse.y, 0, window, null_mut());
        DestroyMenu(menu);
        if let Some((pick, _)) = usize::try_from(chosen - 1).ok().and_then(|n| items.get(n)) {
            tell(*pick);
        }
    }
}

unsafe extern "system" fn hear(window: HWND, message: u32, what: WPARAM, how: LPARAM) -> LRESULT {
    unsafe {
        match message {
            ICON => match how as u32 {
                WM_LBUTTONUP => tell(Pick::Open),
                WM_RBUTTONUP | WM_CONTEXTMENU => open_menu(window),
                NIN_BALLOONUSERCLICK => tell(Pick::Note),
                _ => {}
            },
            LOOK => _ = put(window, NIM_MODIFY),
            LEAVE => {
                put(window, NIM_DELETE);
                PostQuitMessage(0);
            }
            other if INSIDE.with_borrow(|i| i.as_ref().is_some_and(|i| i.anew != 0 && i.anew == other)) => {
                _ = put(window, NIM_ADD)
            }
            _ => return DefWindowProcW(window, message, what, how),
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_words_are_cut_and_end() {
        let mut to = [7u16; 4];
        copy_to(&mut to, "abcdef");
        assert_eq!(to[..3], [97, 98, 99]);
        let mut to = [0u16; 8];
        copy_to(&mut to, "ab");
        assert_eq!(to, [97, 98, 0, 0, 0, 0, 0, 0]);
    }
}
