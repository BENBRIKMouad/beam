//! What the app needs from Windows itself.
use crate::Site;
use beam::pause;
use slint::winit_030::{
    WinitWindowAccessor, winit::raw_window_handle::HasWindowHandle, winit::raw_window_handle::RawWindowHandle,
};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, mpsc::channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, FILETIME, GetLastError, HWND, LPARAM, POINT, RECT, SYSTEMTIME,
};
use windows_sys::Win32::Globalization::{GetTimeFormatEx, GetUserDefaultUILanguage, TIME_NOSECONDS};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::FileSystem::{
    FileTimeToLocalFileTime, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::Time::FileTimeToSystemTime;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BOOL, w};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The handle of one of our windows, if Windows has it already.
pub fn handle(window: &slint::Window) -> Option<isize> {
    let raw = |w: &slint::winit_030::winit::window::Window| match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    };
    window.with_winit_window(raw).flatten()
}

/// The same once Windows has it, which is before anybody can see the window.
pub async fn made(window: &slint::Window) -> Option<isize> {
    window.winit_window().await.ok()?;
    handle(window)
}

/// Keeps a window out of everything that captures the screen, or at least black there, which is all that older
/// versions of Windows can do. Or lets it be seen again. False if that does not work.
pub fn hide_from_capture(window: isize, hide: bool) -> bool {
    let ways: &[_] = if hide { &[WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR] } else { &[WDA_NONE] };
    ways.iter().any(|how| unsafe { SetWindowDisplayAffinity(window as HWND, *how) } != 0)
}

/// Waits until the screen has been drawn once more, with whatever was changed just now.
pub fn drawn_anew() {
    unsafe { DwmFlush() };
}

/// Clicks on it do not take the keyboard away from the program in front.
pub fn never_activate(window: isize) {
    unsafe {
        let style = GetWindowLongPtrW(window as HWND, GWL_EXSTYLE);
        SetWindowLongPtrW(window as HWND, GWL_EXSTYLE, style | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize);
    }
}

/// Whether a game is in exclusive full screen, where nothing else can be shown. With `any`, whether anything fills the
/// screen at all.
pub fn screen_is_taken(any: bool) -> bool {
    let mut state = 0;
    let known = unsafe { SHQueryUserNotificationState(&mut state) } == 0;
    let full = [QUNS_BUSY, QUNS_PRESENTATION_MODE].contains(&state);
    known && (state == QUNS_RUNNING_D3D_FULL_SCREEN || any && full)
}

/// Not in the taskbar or among the windows that Alt+Tab shows.
pub fn keep_aside(window: isize) {
    unsafe {
        let style = GetWindowLongPtrW(window as HWND, GWL_EXSTYLE);
        SetWindowLongPtrW(window as HWND, GWL_EXSTYLE, style | WS_EX_TOOLWINDOW as isize);
    }
}

/// Where the upper left corner of a window of this size has to be, so that it sits in the lower or the upper right
/// corner of the monitor that is in use.
pub fn corner(width: f32, height: f32, upper: bool) -> (i32, i32) {
    unsafe {
        let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut same) = (96, 96);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        let far = |length: f32| ((length + 16.0) * dpi as f32 / 96.0) as i32;
        (info.rcWork.right - far(width), if upper { info.rcWork.top + far(0.0) } else { info.rcWork.bottom - far(height) })
    }
}

pub fn move_to(window: isize, (x, y): (i32, i32)) {
    unsafe {
        SetWindowPos(window as HWND, null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS)
    };
}

/// Where the mouse is, seen from the upper left corner of a window.
pub fn mouse_in(window: isize) -> (i32, i32) {
    let (mut mouse, mut area) = (POINT::default(), RECT::default());
    unsafe { (GetCursorPos(&mut mouse), GetWindowRect(window as HWND, &mut area)) };
    (mouse.x - area.left, mouse.y - area.top)
}

/// Moves a window so that the mouse has this place in it.
pub fn pull(window: isize, (x, y): (i32, i32)) {
    let mut mouse = POINT::default();
    if unsafe { GetCursorPos(&mut mouse) } != 0 {
        move_to(window, (mouse.x - x, mouse.y - y));
    }
}

/// How high the inside of a window is, as Slint measures.
pub fn height_of(window: isize) -> f32 {
    unsafe {
        let mut area = RECT::default();
        GetClientRect(window as HWND, &mut area);
        area.bottom as f32 * 96.0 / GetDpiForWindow(window as HWND).max(96) as f32
    }
}

/// Puts a window over the lower edge of another one, and directly in front of it. It never waits for the thread of
/// the other one.
pub fn cover_foot(window: isize, below: isize, height: f32) {
    unsafe {
        let (window, below) = (window as HWND, below as HWND);
        let (mut area, mut origin) = (RECT::default(), POINT::default());
        GetClientRect(below, &mut area);
        ClientToScreen(below, &mut origin);
        let height = (height * GetDpiForWindow(below) as f32 / 96.0) as i32;
        let before = GetWindow(below, GW_HWNDPREV);
        let (after, keep) = if before == window {
            (null_mut(), SWP_NOZORDER)
        } else if before.is_null() {
            (if is_on_top(below as isize) { HWND_TOPMOST } else { HWND_TOP }, 0)
        } else {
            (before, 0)
        };
        let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | keep;
        SetWindowPos(window, after, origin.x, origin.y + area.bottom - height, area.right, height, flags);
    }
}

pub fn set_visible(window: isize, visible: bool) {
    unsafe { ShowWindow(window as HWND, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
}

pub fn is_minimized(window: isize) -> bool {
    unsafe { IsIconic(window as HWND) != 0 }
}

pub fn is_on_top(window: isize) -> bool {
    unsafe { GetWindowLongPtrW(window as HWND, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
}

/// Without waiting, because the video has better things to do.
pub fn set_on_top(window: isize, on: bool) {
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    unsafe { SetWindowPos(window as HWND, after, 0, 0, 0, 0, flags) };
}

/// The video window has no frame then.
pub fn is_full_screen(video: isize) -> bool {
    unsafe { GetWindowLongPtrW(video as HWND, GWL_STYLE) as u32 & (WS_CAPTION | WS_THICKFRAME) == 0 }
}

/// It has edges to pull then, and nothing else.
pub fn is_mini(video: isize) -> bool {
    unsafe { GetWindowLongPtrW(video as HWND, GWL_STYLE) as u32 & (WS_CAPTION | WS_THICKFRAME) == WS_THICKFRAME }
}

pub fn toggle_mini(video: isize) {
    unsafe { PostMessageW(video as HWND, beam::engine::TOGGLE_MINI, 0, 0) };
}

/// Presses F11 in the video window, which knows what to do.
pub fn toggle_full_screen(video: isize) {
    unsafe { PostMessageW(video as HWND, WM_KEYDOWN, VK_F11 as usize, 0) };
}

pub fn is_front(window: isize) -> bool {
    unsafe { GetForegroundWindow() as isize == window }
}

/// Whether one of our windows is in front.
pub fn in_front() -> bool {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
    process == std::process::id()
}

/// Works only while one of our windows is in front.
pub fn to_front(window: isize) {
    unsafe { SetForegroundWindow(window as HWND) };
}

/// The same for a window that may be minimized.
pub fn bring_back(window: isize) {
    if is_minimized(window) {
        unsafe { ShowWindow(window as HWND, SW_RESTORE) };
    }
    to_front(window);
}

/// Whether the mouse is over the lowest part of a window, of this height.
pub fn mouse_over_foot(window: isize, height: f32) -> bool {
    unsafe {
        let (mut mouse, mut area) = (POINT::default(), RECT::default());
        let found = GetCursorPos(&mut mouse) != 0 && GetWindowRect(window as HWND, &mut area) != 0;
        let top = area.bottom - (height * GetDpiForWindow(window as HWND) as f32 / 96.0) as i32;
        found && (area.left..area.right).contains(&mouse.x) && (top..area.bottom).contains(&mouse.y)
    }
}

/// Text on the clipboard, if it is short enough to be about a code.
pub fn clipboard() -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return None;
        }
        let memory = GetClipboardData(CF_UNICODETEXT);
        let text = (!memory.is_null() && GlobalSize(memory) <= 4000).then(|| {
            let start = GlobalLock(memory) as *const u16;
            let all = if start.is_null() { &[] } else { std::slice::from_raw_parts(start, GlobalSize(memory) / 2) };
            let text = String::from_utf16_lossy(all.split(|c| *c == 0).next().unwrap_or_default());
            GlobalUnlock(memory);
            text
        });
        CloseClipboard();
        text
    }
}

/// The time of day, as this user writes it.
pub fn time_of_day() -> String {
    time_in(Duration::ZERO)
}

/// The same for a while from now.
pub fn time_in(after: Duration) -> String {
    let mut text = [0u16; 40];
    let length = unsafe {
        let (mut now, mut local, mut then) = (FILETIME::default(), FILETIME::default(), SYSTEMTIME::default());
        GetSystemTimeAsFileTime(&mut now);
        let ticks = ((now.dwHighDateTime as u64) << 32 | now.dwLowDateTime as u64) + after.as_nanos() as u64 / 100;
        now = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        FileTimeToLocalFileTime(&now, &mut local);
        FileTimeToSystemTime(&local, &mut then);
        GetTimeFormatEx(null(), TIME_NOSECONDS, &then, null(), text.as_mut_ptr(), text.len() as i32)
    };
    String::from_utf16_lossy(&text[..(length.max(1) - 1) as usize])
}

pub fn ring() {
    unsafe { MessageBeep(MB_ICONEXCLAMATION) };
}

/// The pages that the app opens, and only when somebody clicks for it.
pub fn open(site: Site) {
    let address = match site {
        Site::Tailscale => w!("https://tailscale.com"),
        // Beside each PC there is a way to share it with somebody.
        Site::Invite => w!("https://login.tailscale.com/admin/machines"),
        Site::Beam => w!("https://github.com/BENBRIKMouad/beam"),
        Site::Releases => w!("https://github.com/BENBRIKMouad/beam/releases"),
    };
    unsafe { ShellExecuteW(null_mut(), w!("open"), address, null(), null(), SW_SHOWNORMAL) };
}

/// Lets somebody choose a file, without waiting for it. `kind` is what such files are called, and `ending` is like "*.gif".
/// With `hide` nothing that captures the screen sees the window for it, which shows the names of files.
pub fn choose_file(owner: isize, kind: &str, ending: &str, hide: bool, chosen: impl FnOnce(PathBuf) + Send + 'static) {
    let filter: Vec<u16> = [kind, ending, ""].iter().flat_map(|part| wide(part)).collect();
    std::thread::spawn(move || unsafe {
        let mut path = [0u16; 2048];
        let mut ask = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: owner as HWND,
            lpstrFilter: filter.as_ptr(),
            lpstrFile: path.as_mut_ptr(),
            nMaxFile: path.len() as u32,
            Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT,
            ..Default::default()
        };
        let (thread, over) = (GetCurrentThreadId(), Arc::new(AtomicBool::new(false)));
        let watch = over.clone();
        // It is made by Windows, but on our thread, so it can be kept out of a share like our own windows.
        let watcher = hide.then(|| {
            std::thread::spawn(move || {
                while !watch.load(Relaxed) {
                    EnumThreadWindows(thread, Some(keep_out), 0);
                    std::thread::sleep(Duration::from_millis(5));
                }
            })
        });
        let done = GetOpenFileNameW(&mut ask) != 0;
        over.store(true, Relaxed);
        _ = watcher.map(JoinHandle::join);
        if done {
            let length = path.iter().position(|c| *c == 0).unwrap_or(0);
            chosen(PathBuf::from(String::from_utf16_lossy(&path[..length])));
        }
    });
}

unsafe extern "system" fn keep_out(window: HWND, _: LPARAM) -> BOOL {
    hide_from_capture(window as isize, true);
    1
}

/// Starts a program that was installed on this PC.
pub fn start(program: &std::path::Path) {
    let program = wide(&program.display().to_string());
    unsafe { ShellExecuteW(null_mut(), w!("open"), program.as_ptr(), null(), null(), SW_SHOWNORMAL) };
}

/// Where Windows looks for what to start when somebody signs in.
const STARTS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

/// Starts beam with Windows, beside the clock, or not any more.
pub fn start_with_windows(on: bool) -> bool {
    let here = std::env::current_exe().ok().filter(|_| on);
    write_start(STARTS, here.map(|exe| format!("\"{}\" --tray", exe.display())))
}

fn write_start(place: &str, command: Option<String>) -> bool {
    let place = wide(place);
    unsafe {
        match command.map(|c| wide(&c)) {
            Some(c) => {
                let size = (c.len() * 2) as u32;
                RegSetKeyValueW(HKEY_CURRENT_USER, place.as_ptr(), w!("beam"), REG_SZ, c.as_ptr().cast(), size) == 0
            }
            None => matches!(RegDeleteKeyValueW(HKEY_CURRENT_USER, place.as_ptr(), w!("beam")), 0 | ERROR_FILE_NOT_FOUND),
        }
    }
}

/// A number that this user has set in Windows. 1 if they never did.
pub fn set_in_windows(place: &str, name: &str) -> u32 {
    let (mut number, mut size) = (1u32, 4u32);
    let into = (&raw mut number).cast();
    let (place, name) = (wide(place), wide(name));
    unsafe { RegGetValueW(HKEY_CURRENT_USER, place.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, null_mut(), into, &mut size) };
    number
}

/// Whether anything pops up here at all. People can switch that off for all programs.
pub fn notifies() -> bool {
    set_in_windows("Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications", "ToastEnabled") != 0
}

/// Which language Windows itself speaks with this user, as two letters. None if beam does not.
pub fn language() -> Option<&'static str> {
    match unsafe { GetUserDefaultUILanguage() } & 0x3ff {
        0x07 => Some("de"),
        0x0a => Some("es"),
        0x0c => Some("fr"),
        _ => None,
    }
}

/// Says something without waiting for an answer, where nothing pops up.
pub fn tell(text: String) {
    std::thread::spawn(move || unsafe {
        MessageBoxW(null_mut(), wide(&text).as_ptr(), w!("beam"), MB_ICONINFORMATION | MB_SETFOREGROUND)
    });
}

/// For when there is no window to say it in.
pub fn complain(text: &str) {
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), w!("beam"), MB_ICONERROR | MB_SETFOREGROUND) };
}

/// False if the app runs already. That one hears of it, and comes to the front.
pub fn is_first(called: impl Fn() + Send + 'static) -> bool {
    unsafe {
        // Its name exists for as long as a program has it open.
        let call = CreateEventW(null(), 0, 0, w!("Local\\beam app"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            AllowSetForegroundWindow(ASFW_ANY);
            SetEvent(call);
            return false;
        }
        let call = call as isize;
        std::thread::spawn(move || {
            while WaitForSingleObject(call as _, INFINITE) == 0 {
                called();
            }
        });
        true
    }
}

/// Keys that work in every program, for as long as this exists. `pressed` gets the place of the one that was pressed.
pub struct Shortcuts {
    thread: u32,
    ended: Option<JoinHandle<()>>,
    /// Those that another program has already.
    pub taken: Vec<pause::Key>,
}

impl Shortcuts {
    pub fn new(keys: Vec<Option<pause::Key>>, pressed: impl Fn(usize) + Send + 'static) -> Self {
        let (tell, ready) = channel();
        let ended = std::thread::spawn(move || unsafe {
            let mut taken = Vec::new();
            for (id, key) in keys.iter().enumerate().filter_map(|(n, k)| Some((n as i32, (*k)?))) {
                let with = [(key.ctrl, MOD_CONTROL), (key.alt, MOD_ALT), (key.shift, MOD_SHIFT)];
                let with = with.into_iter().filter(|(on, _)| *on).fold(MOD_NOREPEAT, |all, (_, key)| all | key);
                if RegisterHotKey(null_mut(), id, with, key.code as u32) == 0 {
                    taken.push(key);
                }
            }
            let mut message = MSG::default();
            // Makes the queue, so that the end can be told to it.
            PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE);
            _ = tell.send((GetCurrentThreadId(), taken));
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                if message.message == WM_HOTKEY {
                    pressed(message.wParam);
                }
            }
        });
        let (thread, taken) = ready.recv().unwrap_or_default();
        Self { thread, ended: Some(ended), taken }
    }
}

impl Drop for Shortcuts {
    fn drop(&mut self) {
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
        // From then on the keys are free again.
        self.ended.take().map(JoinHandle::join);
    }
}

/// Lets a question be answered by holding Ctrl+Alt+Y or Ctrl+Alt+N for a second, also in a game. The keys belong to
/// us only for as long as this exists.
pub struct Keys {
    thread: u32,
    over: Arc<AtomicBool>,
    /// False if another program has one of them.
    pub work: bool,
}

impl Keys {
    pub fn new(held: impl Fn(bool) + Send + 'static) -> Self {
        let (tell, ready) = channel();
        let over = Arc::new(AtomicBool::new(false));
        let ended = over.clone();
        std::thread::spawn(move || unsafe {
            let keys = [(0, VK_N), (1, VK_Y)];
            let ours =
                |(id, key): (i32, u16)| RegisterHotKey(null_mut(), id, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, key as u32) != 0;
            let work = keys.into_iter().all(ours);
            _ = tell.send((GetCurrentThreadId(), work));
            let mut message = MSG::default();
            while work && GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                let Some((yes, key)) = keys.into_iter().find(|k| message.message == WM_HOTKEY && message.wParam == k.0 as usize)
                else {
                    continue;
                };
                if for_a_second(key, &ended) {
                    held(yes == 1);
                }
            }
        });
        let (thread, work) = ready.recv().unwrap_or_default();
        Self { thread, over, work }
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        self.over.store(true, Relaxed);
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
    }
}

fn for_a_second(key: u16, over: &AtomicBool) -> bool {
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(1) {
        let down = |key: u16| unsafe { GetAsyncKeyState(key as i32) } < 0;
        // The right Alt key counts as Ctrl and Alt on many keyboards, and people type letters with it.
        if over.load(Relaxed) || !down(VK_CONTROL) || !down(VK_LMENU) || down(VK_RMENU) || !down(key) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// The letter, digit or F key that is or was down since the last time, with what is held along with it.
pub fn pressed() -> Option<pause::Key> {
    let down = |key: u16| unsafe { GetAsyncKeyState(key as i32) };
    // All of them, so that none is left for the next time.
    let codes: Vec<u16> = (0x30..=0x39).chain(0x41..=0x5a).chain(0x70..=0x87).filter(|code| down(*code) != 0).collect();
    let held = |key| down(key) < 0;
    let key = |code| pause::Key { ctrl: held(VK_CONTROL), alt: held(VK_MENU), shift: held(VK_SHIFT), code };
    codes.first().copied().map(key)
}

/// How many pictures a second this monitor shows. None if Windows does not say.
pub fn rate_of(monitor: isize) -> Option<u32> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    let known = unsafe {
        GetMonitorInfoW(monitor as _, (&raw mut info).cast()) != 0
            && EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0
    };
    // 0 and 1 stand for "whatever is usual".
    Some(mode.dmDisplayFrequency).filter(|rate| known && *rate > 1)
}

/// What people know a program by.
#[derive(Clone, Default)]
pub struct Program {
    pub name: String,
    /// The length of a side, and four bytes for each pixel.
    pub icon: Option<(u32, Vec<u8>)>,
}

pub fn program(process: u32) -> Program {
    let Some(path) = path_of(process) else { return Program::default() };
    let file = std::path::Path::new(&path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Apps from the store all run in this one, whose name and icon say nothing.
    if file.eq_ignore_ascii_case("ApplicationFrameHost") {
        return Program::default();
    }
    let path = wide(&path);
    Program { name: described(&path).unwrap_or(file), icon: icon(&path) }
}

fn path_of(process: u32) -> Option<String> {
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        if process.is_null() {
            return None;
        }
        let found = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) != 0;
        CloseHandle(process);
        found.then(|| String::from_utf16_lossy(&path[..length as usize]))
    }
}

/// What the program calls itself, in the first language it knows.
fn described(path: &[u16]) -> Option<String> {
    unsafe {
        let mut info = vec![0u8; GetFileVersionInfoSizeW(path.as_ptr(), null_mut()) as usize];
        if info.is_empty() || GetFileVersionInfoW(path.as_ptr(), 0, info.len() as u32, info.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let ask = |what: &str| {
            let (mut found, mut length) = (null_mut(), 0u32);
            let there = VerQueryValueW(info.as_ptr().cast(), wide(what).as_ptr(), &mut found, &mut length) != 0;
            (there && length > 0).then(|| std::slice::from_raw_parts(found as *const u16, length as usize))
        };
        let language = ask("\\VarFileInfo\\Translation").filter(|l| l.len() >= 2)?;
        let name = ask(&format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", language[0], language[1]))?;
        let name = String::from_utf16_lossy(name.split(|c| *c == 0).next()?);
        Some(name.trim().to_string()).filter(|n| !n.is_empty())
    }
}

fn icon(path: &[u16]) -> Option<(u32, Vec<u8>)> {
    const SIDE: i32 = 32;
    unsafe {
        let mut info = SHFILEINFOW::default();
        SHGetFileInfoW(path.as_ptr(), 0, &mut info, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
        if info.hIcon.is_null() {
            return None;
        }
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIDE,
            // From the top down.
            biHeight: -SIDE,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let (dc, mut pixels) = (CreateCompatibleDC(null_mut()), null_mut());
        let wanted = BITMAPINFO { bmiHeader: header, ..Default::default() };
        let bitmap = CreateDIBSection(dc, &wanted, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        let before = SelectObject(dc, bitmap);
        let drawn = !bitmap.is_null() && DrawIconEx(dc, 0, 0, info.hIcon, SIDE, SIDE, 0, null_mut(), DI_NORMAL) != 0;
        GdiFlush();
        let rgba = drawn.then(|| {
            let bgra = std::slice::from_raw_parts(pixels as *const [u8; 4], (SIDE * SIDE) as usize);
            // Very old icons know nothing of transparency.
            let opaque = bgra.iter().all(|p| p[3] == 0);
            bgra.iter().flat_map(|p| [p[2], p[1], p[0], if opaque { 255 } else { p[3] }]).collect()
        });
        SelectObject(dc, before);
        DeleteObject(bitmap);
        DeleteDC(dc);
        DestroyIcon(info.hIcon);
        Some((SIDE as u32, rgba?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_have_names_and_icons() {
        let path = wide(&format!("{}\\explorer.exe", std::env::var("SystemRoot").unwrap()));
        assert!(described(&path).is_some_and(|n| n.contains("Explorer") || n.len() > 3));
        let (side, rgba) = icon(&path).unwrap();
        assert_eq!(rgba.len() as u32, side * side * 4);
        assert!(rgba.chunks(4).any(|p| p[3] == 255) && rgba.chunks(4).any(|p| p[3] == 0));
        assert!(path_of(std::process::id()).is_some_and(|p| p.contains("beam")));
    }

    #[test]
    fn beam_can_start_with_windows() {
        use windows_sys::Win32::System::Registry::*;
        // Not where Windows looks.
        let place = "Software\\beam test";
        assert!(write_start(place, Some("\"C:\\beam\" --tray".into())));
        let (mut text, mut size) = ([0u16; 60], 120);
        let into = text.as_mut_ptr().cast();
        let read = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, wide(place).as_ptr(), w!("beam"), RRF_RT_REG_SZ, null_mut(), into, &mut size)
        };
        assert_eq!(read, 0);
        assert!(String::from_utf16_lossy(&text).starts_with("\"C:\\beam\" --tray\0"));
        assert!(write_start(place, None) && write_start(place, None));
        assert_eq!(unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide(place).as_ptr()) }, 0);
    }
}
