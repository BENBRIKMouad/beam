//! Pausing a share with a key that works in a game too, or because nobody is at this PC, and a sign on the screen while
//! it is paused.
use crate::audio::{RATE, Sample};
use crate::clip;
use crate::event::{Back, Event, Rest};
use crate::share::Room;
use std::cell::RefCell;
use std::fmt::{Display, Formatter};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::*;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, w};

/// Keys that work in every program while a share runs. At least two of the first three belong to it, because a single
/// one is needed elsewhere too often.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// What Windows calls it: a letter, a digit, or one from F1 to F24.
    pub code: u16,
}

impl Key {
    pub const USUAL: Self = Self { ctrl: true, alt: true, shift: false, code: VK_P.0 };
    /// The usual one for swapping.
    pub const SWAP: Self = Self { code: VK_S.0, ..Self::USUAL };

    pub fn is_fine(self) -> bool {
        let keys = [self.ctrl, self.alt, self.shift].into_iter().filter(|k| *k).count();
        keys >= 2 && matches!(self.code, 0x30..=0x39 | 0x41..=0x5a | 0x70..=0x87)
    }

    /// Whether no program has it, not even this one.
    pub fn is_free(self) -> bool {
        const TRY: i32 = 2;
        self.register(TRY) && unsafe { UnregisterHotKey(None, TRY) }.is_ok()
    }

    /// For this thread.
    fn register(self, id: i32) -> bool {
        let keys = [(self.ctrl, MOD_CONTROL), (self.alt, MOD_ALT), (self.shift, MOD_SHIFT)];
        let keys = keys.into_iter().filter(|(on, _)| *on).fold(MOD_NOREPEAT, |all, (_, key)| all | key);
        unsafe { RegisterHotKey(None, id, keys, self.code as u32) }.is_ok()
    }
}

impl Display for Key {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            f.write_str(if on { name } else { "" })?;
        }
        match self.code {
            code @ 0x70..=0x87 => write!(f, "F{}", code - 0x6f),
            code => write!(f, "{}", code as u8 as char),
        }
    }
}

impl FromStr for Key {
    type Err = ();

    /// Reads what `Display` writes.
    fn from_str(text: &str) -> Result<Self, ()> {
        let mut parts: Vec<&str> = text.split('+').collect();
        let code = match parts.pop().ok_or(())? {
            one if one.len() == 1 => one.as_bytes()[0] as u16,
            other => {
                0x6f + other.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()).filter(|n| (1..=24).contains(n)).ok_or(())?
            }
        };
        let has = |name| parts.contains(&name);
        let key = Self { ctrl: has("Ctrl"), alt: has("Alt"), shift: has("Shift"), code };
        if key.is_fine() && key.to_string() == text { Ok(key) } else { Err(()) }
    }
}

/// The pause changed, so the sign has to as well.
const CHANGED: u32 = WM_APP;
/// Another key was chosen.
const OTHER_KEY: u32 = WM_APP + 1;
// What the two keys are called here.
const PAUSES: i32 = 1;
const SWAPS: i32 = 3;
/// The one that pauses now.
static NOW: Mutex<Key> = Mutex::new(Key::USUAL);
/// The one that swaps two things. None while there is only one, so that other programs can have it.
static SWAP: Mutex<Option<Key>> = Mutex::new(None);
/// The key is ours. Another program may have it already.
static HAS_KEY: AtomicBool = AtomicBool::new(false);
static HAS_SWAP: AtomicBool = AtomicBool::new(false);
/// Windows tells with this whether it has turned the monitors off. Its name there is GUID_CONSOLE_DISPLAY_STATE.
const DISPLAY: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);
/// What the sign says if it is not.
static OTHERWISE: Mutex<&str> = Mutex::new("");

/// Whoever comes back after this time says themselves that the share goes on. Viewers wait as long for a PC that sleeps.
pub const LONG: Duration = Duration::from_secs(3600);

// Why a share is paused. Several can be true at once.
const BY_HAND: u8 = 1;
const AWAY: u8 = 2;
/// They are back, but it took so long that it does not go on by itself.
const LATE: u8 = 4;

pub struct Pause {
    room: Arc<Room>,
    thread: u32,
    #[cfg_attr(not(test), expect(dead_code))]
    sign: Arc<AtomicIsize>,
    running: Mutex<Option<JoinHandle<()>>>,
}

impl Pause {
    /// `otherwise` says how to go on when the key is not ours.
    pub fn new(room: Arc<Room>, otherwise: &'static str, key: Key) -> Self {
        *NOW.lock().unwrap() = key;
        *SWAP.lock().unwrap() = None;
        *OTHERWISE.lock().unwrap() = otherwise;
        let (tell, ready) = channel();
        let handle = Arc::new(AtomicIsize::new(0));
        let running = std::thread::spawn({
            let (room, handle) = (room.clone(), handle.clone());
            move || unsafe {
                let (mut key, mut swap) = (key, None::<Key>);
                HAS_KEY.store(key.register(PAUSES), Relaxed);
                let sign = sign();
                HERE.set(Some(Here { room: room.clone(), left: None }));
                let sleep = sign.and_then(|s| {
                    handle.store(s.0 as isize, Relaxed);
                    _ = WTSRegisterSessionNotification(s, NOTIFY_FOR_THIS_SESSION);
                    RegisterSuspendResumeNotification(HANDLE(s.0), DEVICE_NOTIFY_WINDOW_HANDLE).ok()
                });
                let display =
                    sign.and_then(|s| RegisterPowerSettingNotification(HANDLE(s.0), &DISPLAY, DEVICE_NOTIFY_WINDOW_HANDLE).ok());
                // Makes the queue that messages from other threads go to.
                let mut msg = MSG::default();
                _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                _ = tell.send(GetCurrentThreadId());
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    let mut paused = None;
                    let alt_gr = || GetAsyncKeyState(VK_RMENU.0 as i32) < 0;
                    match msg.message {
                        WM_HOTKEY if msg.wParam.0 == SWAPS as usize => {
                            // The same as below. It must not show something by accident.
                            if !(swap.is_some_and(|k| k.ctrl && k.alt) && alt_gr()) {
                                swap_things(&room);
                            }
                            continue;
                        }
                        // AltGr counts as Ctrl and Alt, and types a letter with P on some keyboards. That may
                        // start a pause, but must not end one.
                        WM_HOTKEY if key.ctrl && key.alt && room.pausing.is_paused() && alt_gr() => {
                            room.tell(Event::StillPaused);
                        }
                        WM_HOTKEY => paused = Some(room.pausing.pause()),
                        CHANGED => {}
                        OTHER_KEY => {
                            key = *NOW.lock().unwrap();
                            _ = UnregisterHotKey(None, PAUSES);
                            HAS_KEY.store(key.register(PAUSES), Relaxed);
                            _ = UnregisterHotKey(None, SWAPS);
                            swap = *SWAP.lock().unwrap();
                            HAS_SWAP.store(swap.is_some_and(|s| s.register(SWAPS)), Relaxed);
                            // It says which one goes on.
                            sign.inspect(|s| _ = InvalidateRect(Some(*s), None, true));
                        }
                        _ => {
                            DispatchMessageW(&msg);
                            continue;
                        }
                    }
                    sign.inspect(|s| show(*s, &room));
                    if let Some(paused) = paused {
                        announce(&room, paused);
                    }
                }
                sleep.inspect(|s| _ = UnregisterSuspendResumeNotification(*s));
                display.inspect(|d| _ = UnregisterPowerSettingNotification(*d));
                sign.inspect(|s| _ = WTSUnRegisterSessionNotification(*s));
                HERE.set(None);
            }
        });
        Self { room, thread: ready.recv().unwrap_or_default(), sign: handle, running: Some(running).into() }
    }

    /// Whether the key works.
    pub fn has_key() -> bool {
        HAS_KEY.load(Relaxed)
    }

    /// Whether the one that swaps two things works, which it can only do while there are two.
    pub fn has_swap_key() -> bool {
        HAS_SWAP.load(Relaxed)
    }

    /// Another key does it from now on.
    pub fn set_key(&self, key: Key) {
        if std::mem::replace(&mut *NOW.lock().unwrap(), key) == key {
            return;
        }
        unsafe { _ = PostThreadMessageW(self.thread, OTHER_KEY, WPARAM(0), LPARAM(0)) };
    }

    /// This key swaps two things from now on, or none does.
    pub fn set_swap_key(&self, key: Option<Key>) {
        if std::mem::replace(&mut *SWAP.lock().unwrap(), key) == key {
            return;
        }
        unsafe { _ = PostThreadMessageW(self.thread, OTHER_KEY, WPARAM(0), LPARAM(0)) };
    }

    /// The same as the key.
    pub fn press(&self) {
        // First what matters, and then the sign.
        let paused = self.room.pausing.pause();
        unsafe { _ = PostThreadMessageW(self.thread, CHANGED, WPARAM(0), LPARAM(0)) };
        announce(&self.room, paused);
    }

    /// Whether it pauses when nobody is here. A pause that has begun like this ends as it would have.
    pub fn mind_away(&self, wanted: bool) {
        self.room.pausing.minds_away.store(wanted, Relaxed);
    }

    /// What Windows would say, for tests.
    #[cfg(test)]
    pub fn windows_says(&self, message: u32, what: u32) {
        self.windows_tells(message, what, 0);
    }

    /// The same when it turns the monitors on or off.
    #[cfg(test)]
    pub fn display_is(&self, on: bool) {
        let news = POWERBROADCAST_SETTING { PowerSetting: DISPLAY, DataLength: 4, Data: [on as u8] };
        self.windows_tells(WM_POWERBROADCAST, PBT_POWERSETTINGCHANGE, &raw const news as isize);
    }

    #[cfg(test)]
    fn windows_tells(&self, message: u32, what: u32, more: isize) {
        let sign = HWND(self.sign.load(Relaxed) as _);
        unsafe { SendMessageW(sign, message, Some(WPARAM(what as usize)), Some(LPARAM(more))) };
    }

    /// Gives the key back and takes the sign away, before the next share wants them.
    pub fn end(&self) {
        if let Some(running) = self.running.lock().unwrap().take() {
            unsafe { _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
            _ = running.join();
        }
    }
}

/// Shows the other one of two things, and says so.
pub fn swap_things(room: &Room) {
    if let Some(to) = room.swap() {
        room.tell(Event::Swapped { to });
    }
}

fn announce(room: &Room, paused: bool) {
    room.tell(Event::Paused(paused));
    // A PC without speakers has nothing to play it on.
    std::thread::spawn(move || {
        _ = clip::play_on(&chime(paused), &AtomicU32::new(100), &AtomicBool::new(false), &AtomicU32::new(0))
    });
}

/// Two soft notes: down for a pause, up for going on. Each one swells and fades, so that nothing clicks.
fn chime(paused: bool) -> Vec<Sample> {
    /// A small part of what the speakers can do, because it comes on top of a game or a call.
    const LOUD: f32 = 0.08;
    const NOTE: f32 = 0.22;
    /// The second note begins while the first one still fades.
    const APART: f32 = 0.09;
    const SWELL: f32 = 0.012;
    let pitches = if paused { [587.33, 440.0] } else { [440.0, 587.33] };
    let note = |pitch: f32, time: f32| {
        if !(0.0..NOTE).contains(&time) {
            return 0.0;
        }
        let swell = (time / SWELL).min(1.0);
        let fade = (1.0 - time / NOTE).powi(2);
        (std::f32::consts::TAU * pitch * time).sin() * swell * fade * LOUD
    };
    let count = ((NOTE + APART) * RATE as f32) as usize;
    let at = |n: usize| n as f32 / RATE as f32;
    (0..count).map(|n| [note(pitches[0], at(n)) + note(pitches[1], at(n) - APART); 2]).collect()
}

/// What the window of the sign needs to know when Windows tells it something.
struct Here {
    room: Arc<Room>,
    /// When everybody left, in milliseconds. This clock goes on while the PC sleeps.
    left: Option<u64>,
}

thread_local!(static HERE: RefCell<Option<Here>> = const { RefCell::new(None) });

fn show(sign: HWND, room: &Room) {
    unsafe { _ = ShowWindow(sign, if room.pausing.is_paused() { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
}

/// Somebody locks this PC, leaves it to another user, or lets it sleep.
fn leave() {
    HERE.with_borrow_mut(|here| {
        let Some(here) = here else { return };
        let before = here.room.pausing.is_paused();
        if here.room.pausing.leave() {
            here.left = Some(unsafe { GetTickCount64() });
            if !before {
                here.room.tell(Event::Paused(true));
            }
            here.room.tell(Event::Away);
        }
    });
}

/// Somebody may be back. Returns whether that is so.
fn come_back() -> bool {
    if !somebody_is_here() {
        return false;
    }
    HERE.with_borrow_mut(|here| {
        let Some(here) = here else { return };
        let away = |left| Duration::from_millis(unsafe { GetTickCount64() }.saturating_sub(left));
        let after = here.left.take().map_or(Duration::ZERO, away);
        if let Some(back) = here.room.pausing.come_back(after) {
            if back == Back::GoesOn {
                announce(&here.room, false);
            }
            here.room.tell(Event::Returned(after, back));
        }
    });
    true
}

/// Windows has turned the monitors on or off. Some are not there at all while they are off.
fn display_changed(news: LPARAM) {
    let news = unsafe { &*(news.0 as *const POWERBROADCAST_SETTING) };
    if news.PowerSetting == DISPLAY {
        HERE.with_borrow(|here| _ = here.as_ref().inspect(|h| h.room.pausing.dark.store(news.Data[0] == 0, Relaxed)));
    }
}

/// Whether the one whose Windows this is can use it now.
fn somebody_is_here() -> bool {
    let (mut data, mut size) = (windows::core::PWSTR::null(), 0);
    unsafe {
        let asked = WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut data, &mut size);
        if asked.is_err() || (size as usize) < size_of::<WTSINFOEXW>() {
            return true;
        }
        let info = data.0.cast::<WTSINFOEXW>().read_unaligned().Data.WTSInfoExLevel1;
        WTSFreeMemory(data.0.cast());
        // It says nothing about locking for a moment after a start.
        info.SessionState == WTSActive && info.SessionFlags != 0
    }
}

/// A small window on top of everything, which takes neither clicks nor the keyboard.
unsafe fn sign() -> Option<HWND> {
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            // Coming back shows the desktop bit by bit, so viewers get it a moment later.
            const BACK: usize = 1;
            const MOMENT: u32 = 1000;
            match (msg, w.0 as u32) {
                (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT) => leave(),
                (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT)
                | (WM_POWERBROADCAST, PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC) => {
                    _ = SetTimer(Some(hwnd), BACK, MOMENT, None)
                }
                (WM_POWERBROADCAST, PBT_APMSUSPEND) => {
                    leave();
                    // Windows waits for this. Viewers must hear of it before the network is gone.
                    std::thread::sleep(Duration::from_millis(300));
                }
                (WM_POWERBROADCAST, PBT_POWERSETTINGCHANGE) => display_changed(l),
                (WM_TIMER, _) => _ = (KillTimer(Some(hwnd), BACK), come_back()),
                (WM_PAINT, _) => return paint(hwnd),
                _ => return DefWindowProcW(hwnd, msg, w, l),
            }
            HERE.with_borrow(|here| _ = here.as_ref().inspect(|here| show(hwnd, &here.room)));
            LRESULT(1)
        }
    }
    unsafe fn paint(hwnd: HWND) -> LRESULT {
        unsafe {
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
            let how = if HAS_KEY.load(Relaxed) {
                format!("{} goes on", *NOW.lock().unwrap())
            } else {
                OTHERWISE.lock().unwrap().to_string()
            };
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

/// Whether a share is paused, and why. It counts for everything that is shared.
#[derive(Default)]
pub struct Pausing {
    paused: AtomicU8,
    /// Pauses when nobody is at this PC.
    pub minds_away: AtomicBool,
    /// This PC is locked or asleep, or somebody else uses it, whether that pauses anything or not.
    locked: AtomicBool,
    /// Windows has turned the monitors off, which it also does without locking.
    dark: AtomicBool,
}

impl Pausing {
    fn change(&self, change: impl Fn(u8) -> u8) -> (u8, u8) {
        let before = self.paused.try_update(SeqCst, SeqCst, |now| Some(change(now))).expect("always something");
        (before, change(before))
    }

    /// Starts a pause, or ends one, whatever it is for. Returns whether it is one now.
    pub fn pause(&self) -> bool {
        self.change(|now| if now == 0 { BY_HAND } else { 0 }).1 != 0
    }

    /// Nobody is here from now on. False if that changes nothing.
    fn leave(&self) -> bool {
        self.locked.store(true, Relaxed);
        let wanted = self.minds_away.load(Relaxed);
        let (before, after) = self.change(|now| if wanted { now | AWAY } else { now });
        before & AWAY == 0 && after & AWAY != 0
    }

    /// Somebody is here again after that time. None if nothing was paused for it any more.
    fn come_back(&self, after: Duration) -> Option<Back> {
        self.locked.store(false, Relaxed);
        let long = after >= LONG;
        let (before, now) = self.change(|now| match now {
            now if now & AWAY == 0 => now,
            now if now & BY_HAND != 0 => BY_HAND,
            now if long || now & LATE != 0 => LATE,
            _ => 0,
        });
        (before & AWAY != 0).then_some(match now {
            0 => Back::GoesOn,
            LATE => Back::Waits,
            _ => Back::Stays,
        })
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(SeqCst) != 0
    }

    /// A monitor may be gone for as long as this lasts, and come back.
    pub fn monitors_sleep(&self) -> bool {
        self.locked.load(Relaxed) || self.dark.load(Relaxed)
    }

    /// What viewers are told about it.
    pub fn rest(&self) -> Rest {
        match self.paused.load(SeqCst) {
            0 => Rest::None,
            BY_HAND => Rest::ByHand,
            _ => Rest::Away,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_and_read() {
        assert_eq!(Key::USUAL.to_string(), "Ctrl+Alt+P");
        for text in ["Ctrl+Alt+P", "Ctrl+Shift+F9", "Alt+Shift+0", "Ctrl+Alt+Shift+F24"] {
            assert_eq!(text.parse::<Key>().unwrap().to_string(), text);
        }
        for text in [
            "",
            "P",
            "Ctrl+P",
            "Ctrl+Alt+",
            "Ctrl+Alt+p",
            "Ctrl+Alt+F25",
            "Alt+Ctrl+P",
            "Ctrl+Alt++",
            "Ctrl+Alt+Win+P",
            "Ctrl+Ctrl+P",
        ] {
            assert!(text.parse::<Key>().is_err(), "{text}");
        }
    }

    #[test]
    fn a_pause_sounds_soft_and_without_clicks() {
        for paused in [true, false] {
            let sound: Vec<f32> = chime(paused).iter().map(|s| s[0]).collect();
            let loudest = sound.iter().fold(0.0f32, |most, v| most.max(v.abs()));
            assert!((0.03..0.15).contains(&loudest), "{loudest}");
            // A click is a jump from one sample to the next, also at both ends.
            let jump = sound.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(jump < 0.012, "{jump}");
            assert!(sound[0].abs() < 0.001 && sound.last().unwrap().abs() < 0.001);
            assert!(sound.len() < RATE as usize / 2);
        }
        assert_ne!(chime(true), chime(false));
    }

    fn pausing(minds_away: bool) -> Pausing {
        Pausing { minds_away: minds_away.into(), ..Default::default() }
    }

    const SHORT: Duration = Duration::from_secs(240);

    #[test]
    fn it_pauses_while_nobody_is_here_and_goes_on_by_itself() {
        let pausing = pausing(true);
        assert!(pausing.leave());
        assert_eq!((pausing.rest(), pausing.monitors_sleep()), (Rest::Away, true));
        // First the lock, and then the sleep.
        assert!(!pausing.leave());
        assert_eq!(pausing.come_back(SHORT), Some(Back::GoesOn));
        assert_eq!((pausing.rest(), pausing.monitors_sleep()), (Rest::None, false));
        assert_eq!(pausing.come_back(SHORT), None);
    }

    #[test]
    fn nothing_is_paused_while_that_is_off() {
        let pausing = pausing(false);
        assert!(!pausing.leave());
        // But the monitors may sleep all the same.
        assert!(pausing.monitors_sleep());
        assert_eq!((pausing.rest(), pausing.come_back(LONG)), (Rest::None, None));
        assert!(!pausing.monitors_sleep());
        assert!(pausing.pause());
        assert!(!pausing.leave());
        assert_eq!((pausing.come_back(SHORT), pausing.rest()), (None, Rest::ByHand));
    }

    #[test]
    fn after_an_hour_it_waits_for_a_click() {
        let pausing = pausing(true);
        pausing.leave();
        assert_eq!(pausing.come_back(LONG), Some(Back::Waits));
        // Friends still read that nobody is here, and nothing is awaited from the monitor.
        assert_eq!((pausing.rest(), pausing.monitors_sleep()), (Rest::Away, false));
        // Locked once more before the click, for a short time only.
        assert!(pausing.leave());
        assert_eq!(pausing.come_back(SHORT), Some(Back::Waits));
        assert!(!pausing.pause());
        assert_eq!(pausing.rest(), Rest::None);
    }

    #[test]
    fn a_pause_of_ones_own_stays() {
        let pausing = pausing(true);
        pausing.pause();
        assert!(pausing.leave());
        assert_eq!(pausing.rest(), Rest::Away);
        assert_eq!((pausing.come_back(LONG), pausing.rest()), (Some(Back::Stays), Rest::ByHand));
        // The key ends a pause whatever it is for.
        pausing.leave();
        assert!(!pausing.pause());
        assert_eq!((pausing.rest(), pausing.come_back(SHORT)), (Rest::None, None));
    }
}
