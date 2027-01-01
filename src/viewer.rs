//! The watching side: decode packets and show the newest picture in a window.
use crate::cage::CagedDecoder;
use crate::codec::{Decoded, Decoder, Engine, Packet};
use crate::draw::Text;
use crate::event::{Act, Event, Figures, Offer, Rest, Tell};
use crate::gifs::{self, Gif};
use crate::gpu::{Canvas, Gpu, Pass, fit};
use crate::host::Clock;
use crate::telemetry::{Stage, Telemetry, micros, now};
use crate::watch::Shared;
use anyhow::{Context, Result, anyhow, bail};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_C, VK_ESCAPE, VK_F11, VK_M, VK_P, VK_S, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Interface, PCSTR, PCWSTR, s, w};

pub type Picture = Box<dyn Decoded>;

/// Decodes in this process or in one that is locked down.
pub enum Decoding {
    Here(Decoder),
    Caged(CagedDecoder),
}

impl Decoding {
    pub fn new(engine: Engine, gpu: &Gpu, caged: bool) -> Result<Self> {
        Ok(if caged { Self::Caged(CagedDecoder::new(engine, gpu)?) } else { Self::Here(Decoder::new(engine, gpu)) })
    }

    pub fn decode(&mut self, packet: &Packet) -> Result<Option<Picture>> {
        let picture = match self {
            Self::Here(decoder) => decoder.decode(packet)?,
            Self::Caged(decoder) => decoder.decode(packet)?,
        };
        Ok(picture.map(|p| if packet.full { Box::new(Full(p)) } else { p }))
    }
}

/// A picture with full colours. See `Packet::full`.
struct Full(Picture);

impl Decoded for Full {
    fn texture(&self) -> ID3D11Texture2D {
        self.0.texture()
    }
    fn slice(&self) -> u32 {
        self.0.slice()
    }
    fn number(&self) -> u32 {
        self.0.number()
    }
    fn size(&self) -> (u32, u32) {
        let (width, height) = self.0.size();
        (width, height / 2)
    }
    fn full(&self) -> bool {
        true
    }
    fn pool(&self) -> usize {
        self.0.pool()
    }
}

/// Draws decoded pictures in any size.
pub struct Show {
    usual: Kind,
    full: Kind,
    rows: Canvas,
}

/// The passes for one kind of picture: in its own size, and first the rows and then the columns for any other.
struct Kind {
    same: Pass,
    rows: Pass,
    columns: Pass,
    between: DXGI_FORMAT,
}

impl Show {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let kind = |[same, rows, columns]: [PCSTR; 3], between| -> Result<Kind> {
            Ok(Kind { same: Pass::new(gpu, same)?, rows: Pass::new(gpu, rows)?, columns: Pass::new(gpu, columns)?, between })
        };
        Ok(Self {
            usual: kind([s!("ps_show"), s!("ps_show_rows"), s!("ps_show_columns")], DXGI_FORMAT_R16_UNORM)?,
            full: kind([s!("ps_full"), s!("ps_full_rows"), s!("ps_full_columns")], DXGI_FORMAT_R16G16B16A16_UNORM)?,
            rows: Default::default(),
        })
    }

    /// Fits it into a target of this size. `views` are those of its two planes.
    pub fn draw(
        &self,
        gpu: &Gpu,
        frame: &dyn Decoded,
        views: &[Option<ID3D11ShaderResourceView>; 2],
        target: &ID3D11RenderTargetView,
        size: (u32, u32),
    ) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { frame.texture().GetDesc(&mut desc) };
        let (w, h) = (frame.size().0 as f32, frame.size().1 as f32);
        let (tex_w, tex_h) = (desc.Width as f32, desc.Height as f32);
        let area = fit(frame.size(), size);
        let constants = [w / tex_w, h / tex_h, 1.0 / tex_w, 1.0 / tex_h, w, h, w / area[2], h / area[3]].map(f32::to_bits);
        let kind = if frame.full() { &self.full } else { &self.usual };
        if (area[2], area[3]) == (w, h) {
            kind.same.draw(gpu, views, constants, target, area);
            return Ok(());
        }
        let (rows, view) = self.rows.of(gpu, (area[2] as u32, frame.size().1), kind.between)?;
        kind.rows.draw(gpu, views, constants, &rows, [0.0, 0.0, area[2], h]);
        kind.columns.draw(gpu, &[views[0].clone(), views[1].clone(), Some(view)], constants, target, area);
        Ok(())
    }
}

/// Holds the newest decoded picture; the window takes it when the monitor is ready for one.
struct Mailbox {
    newest: Mutex<Option<Picture>>,
    /// No more pictures will come.
    closed: AtomicBool,
    /// The window is gone.
    unwanted: AtomicBool,
    changed: HANDLE,
}
unsafe impl Send for Mailbox {}
unsafe impl Sync for Mailbox {}

impl Drop for Mailbox {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.changed) };
    }
}

/// Whoever has the code could pass for the host, and show a number that the real host is asked about at that moment.
const DOUBT: &str = "Has your friend not let you in yet? Then this is not their screen, so close it.";

/// Localized readings for the stats panel. An empty `before` hides the second line.
#[derive(PartialEq)]
pub struct Stats {
    pub size: String,
    pub fps: String,
    pub before: String,
    pub relayed: Option<bool>,
    pub route: String,
    pub delay: String,
    /// Estimated delay in milliseconds while the route is known, for color coding.
    pub delay_ms: Option<i32>,
    pub rate: String,
}

#[derive(Clone, Default, PartialEq)]
pub struct Words {
    pub text: String,
    pub stats: Option<Arc<Stats>>,
}

/// Words shown over the picture.
#[derive(Default)]
pub struct Board {
    /// Shown whenever there is something to say.
    notice: Mutex<Notice>,
    /// Shown after pressing S. None until there are any.
    pub figures: Mutex<Option<Figures>>,
    /// Pictures shown in the last second.
    pub fps: AtomicU32,
    /// Shown instead of all that, in a window that is `Led`.
    pub written: Mutex<Words>,
    /// Until when to warn of somebody who only claims to be the host. Not in a window that is `Led`.
    pub doubt: Mutex<Option<Instant>>,
    /// What there is to see, and until when to say so. The latter not in a window that is `Led`.
    offer: Mutex<(Offer, Option<Instant>)>,
    /// Why there is no picture now.
    rest: Mutex<Rest>,
    /// What the host shows meanwhile. None for the GIF that everybody has.
    gif: Mutex<Option<Arc<[u8]>>>,
    /// What to say to it, in a window that is `Led`.
    pub signs: Mutex<Signs>,
    /// Closes the window.
    pub close: AtomicBool,
}

/// What stands on the GIF during a pause.
#[derive(Clone, Debug, PartialEq)]
pub struct Signs {
    /// While nobody is at the PC of the host, and what follows below it.
    pub away: String,
    pub wait: String,
    /// When the host paused by hand.
    pub paused: String,
}

impl Default for Signs {
    fn default() -> Self {
        Self {
            away: "Your friend is away for a moment".into(),
            wait: "Leave this open, the picture comes back here.".into(),
            paused: "Paused by your friend".into(),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Notice {
    #[default]
    None,
    Lost,
}

impl Notice {
    fn words(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Lost => "Connection lost. Reconnecting...",
        }
    }
}

impl Board {
    pub fn say(&self, notice: Notice) {
        *self.notice.lock().unwrap() = notice;
    }

    pub fn rest(&self) -> Rest {
        *self.rest.lock().unwrap()
    }

    /// Whether that is something new.
    pub fn set_rest(&self, rest: Rest) -> bool {
        std::mem::replace(&mut *self.rest.lock().unwrap(), rest) != rest
    }

    /// Whether that is something new.
    pub fn set_offer(&self, offer: Offer) -> bool {
        const LONG: Duration = Duration::from_secs(6);
        let mut now = self.offer.lock().unwrap();
        if now.0 == offer {
            return false;
        }
        let same = now.0.names == offer.names && now.0.seen() == offer.seen() && now.0.choose == offer.choose;
        *now = (offer, if same { now.1 } else { Some(Instant::now() + LONG) });
        true
    }

    /// What the C key asks for.
    fn other(&self) -> Option<Option<usize>> {
        self.offer.lock().unwrap().0.other()
    }

    pub fn set_gif(&self, gif: Option<Arc<[u8]>>) {
        *self.gif.lock().unwrap() = gif;
    }

    #[cfg(test)]
    pub fn gif(&self) -> Option<Arc<[u8]>> {
        self.gif.lock().unwrap().clone()
    }

    fn sign(&self) -> (String, String) {
        let signs = self.signs.lock().unwrap();
        match self.rest() {
            Rest::None => Default::default(),
            Rest::ByHand => (signs.paused.clone(), String::new()),
            Rest::Away => (signs.away.clone(), signs.wait.clone()),
        }
    }
}

/// What to say about what there is to see.
fn words_of(offer: &Offer) -> String {
    let name = |place: usize| offer.names[place].as_deref();
    let other = name(1 - offer.shown).filter(|_| offer.is_open());
    match (name(offer.seen()), other) {
        (Some(seen), _) if offer.pick.is_some() => format!("You see {seen}. C goes back to what your friend shows."),
        (Some(seen), Some(other)) => format!("Your friend shows {seen} now. C shows {other} instead."),
        (Some(seen), None) => format!("Your friend shows {seen} now."),
        (None, _) => String::new(),
    }
}

/// What plays during a pause.
#[derive(Default)]
struct Interlude {
    gif: Option<Gif>,
    /// What the host has sent, if that is it.
    theirs: Option<Arc<[u8]>>,
    signs: (String, String),
    words: Words,
    /// Not everything that is new has been drawn.
    new: bool,
}

impl Interlude {
    /// Looks whether it is time for something else, or whether the host has sent something else.
    fn go_on(&mut self, board: &Board, words: &Words) {
        let theirs = board.gif.lock().unwrap().clone();
        let same = match (&theirs, &self.theirs) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same || self.gif.is_none() {
            let still = !moves();
            let own = || Gif::new(gifs::own(), still).ok();
            self.gif = theirs.clone().and_then(|t| Gif::new(t, still).ok()).or_else(own);
            (self.theirs, self.new) = (theirs, true);
        }
        self.new |= self.gif.as_mut().is_some_and(|g| g.step(Instant::now()));
        let signs = board.sign();
        if signs != self.signs || *words != self.words {
            (self.signs, self.words, self.new) = (signs, words.clone(), true);
        }
    }

    /// How long nothing happens.
    fn pause(&self) -> u32 {
        let due = self.gif.as_ref().and_then(Gif::due).map(|due| due.saturating_duration_since(Instant::now()));
        due.map_or(100, |d| (d.as_millis() as u32).clamp(1, 100))
    }
}

/// Whether Windows may move things.
pub(crate) fn moves() -> bool {
    let mut on = BOOL(1);
    unsafe { _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), Default::default()) };
    on.as_bool()
}

/// Where packets come from. Without `shared` it is this same process, and nothing can be late.
pub struct Feed {
    pub packets: Receiver<Packet>,
    pub shared: Option<Shared>,
    /// Decode in a locked-down process.
    pub caged: bool,
    /// Without it, the window looks after itself.
    pub led: Option<Led>,
}

/// A window with its controls elsewhere. It tells what is done with it as `Event::Window`, shows only the words that
/// it is given, and cannot be captured.
pub struct Led {
    pub title: String,
}

/// How long the window has to be minimised before the host stops sending pictures. The first new one afterwards takes a
/// moment, so not every quick look at something else should cost that.
const HIDDEN: Duration = Duration::from_secs(2);

/// Shows the stream until it ends or the user closes the window.
pub fn run(gpu: &Gpu, feed: Feed, size: (u32, u32), telemetry: Option<Arc<Telemetry>>) -> Result<()> {
    let tell = feed.shared.as_ref().map(|s| s.tell.clone()).filter(|_| feed.led.is_some());
    LED.set(tell.clone());
    let mut window = Window::open(gpu, size, feed.led.as_ref())?;
    // Whoever only watches touches nothing, and the screen would go dark. Lasts as long as this thread.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
    let tell = |act| {
        if let Some(tell) = &tell {
            tell(Event::Window(act));
        }
    };
    tell(Act::Opened(window.hwnd.0 as isize));
    let led = feed.led.is_some();
    let shared = feed.shared.clone();
    let board = feed.shared.as_ref().map(|s| s.board.clone()).unwrap_or_default();
    let muted = feed.shared.as_ref().map(|s| s.muted.clone()).unwrap_or_default();
    let mailbox = Arc::new(Mailbox {
        newest: Mutex::new(None),
        closed: AtomicBool::new(false),
        unwanted: AtomicBool::new(false),
        changed: unsafe { CreateEventW(None, false, false, None)? },
    });

    let decoding = std::thread::spawn({
        let (gpu, mailbox, telemetry) = (gpu.clone(), mailbox.clone(), telemetry.clone());
        move || {
            let result = decode_all(&gpu, feed, telemetry.as_deref(), |frame| {
                *mailbox.newest.lock().unwrap() = Some(frame);
                unsafe { _ = SetEvent(mailbox.changed) };
                !mailbox.unwanted.load(SeqCst)
            });
            mailbox.closed.store(true, SeqCst);
            unsafe { _ = SetEvent(mailbox.changed) };
            result
        }
    });

    let mut words = Words::default();
    let mut minimised = None::<Instant>;
    let mut interlude = None::<Interlude>;
    let (mut shown, mut since, mut fps) = (0, Instant::now(), 0.0);
    while window.pump() && !board.close.load(SeqCst) {
        minimised = unsafe { IsIconic(window.hwnd) }.as_bool().then(|| minimised.unwrap_or_else(Instant::now));
        if let Some(shared) = &shared {
            shared.hide(minimised.is_some_and(|since| since.elapsed() > HIDDEN));
        }
        if since.elapsed() > Duration::from_secs(1) {
            fps = shown as f64 / since.elapsed().as_secs_f64();
            (shown, since) = (0, Instant::now());
            board.fps.store(fps.round() as u32, SeqCst);
        }
        let mut wanted = board.notice.lock().unwrap().words().to_string();
        if MUTE.take() {
            tell(Act::Muted(!muted.fetch_xor(true, SeqCst)));
        }
        if CHOOSE.take()
            && let (Some(pick), Some(shared)) = (board.other(), &shared)
        {
            shared.choose(pick);
        }
        if let (offer, Some(until)) = &*board.offer.lock().unwrap()
            && Instant::now() < *until
        {
            wanted = format!("{wanted}\n{}", words_of(offer)).trim().into();
        }
        if muted.load(SeqCst) {
            wanted = format!("{wanted}\nMuted").trim().into();
        }
        if STATS.get() {
            let figures = board.figures.lock().unwrap().as_ref().map(Figures::to_string).unwrap_or_default();
            wanted = format!("{wanted}\n{fps:.0} fps, {figures}").trim().into();
        }
        if board.doubt.lock().unwrap().is_some_and(|until| Instant::now() < until) {
            wanted = format!("{DOUBT}\n{wanted}").trim().into();
        }
        let wanted = if led { board.written.lock().unwrap().clone() } else { Words { text: wanted, stats: None } };
        // A closed mailbox still holds the last picture, so read the flag first.
        let closed = mailbox.closed.load(SeqCst);
        if board.rest() != Rest::None && !closed {
            // All that comes is black, but the first picture after it needs those before.
            window.keep(mailbox.newest.lock().unwrap().take());
            let now = interlude.get_or_insert_default();
            now.go_on(&board, &wanted);
            if (now.new || RESIZED.get()) && window.ready() {
                window.rest(gpu, now)?;
                now.new = false;
            }
            unsafe { MsgWaitForMultipleObjectsEx(Some(&[mailbox.changed]), now.pause(), QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
            continue;
        }
        if interlude.take().is_some() {
            // Whatever was drawn last is not there any more.
            RESIZED.set(true);
        }
        if mailbox.newest.lock().unwrap().is_none() {
            if closed {
                break;
            }
            // The words and the window size can change while the picture does not. Each "ready"
            // allows one drawing, so do not use one up without a picture to draw.
            if window.showing.is_some() && (wanted != words || RESIZED.get()) && window.ready() {
                window.again(gpu, &wanted)?;
                words = wanted;
            }
            unsafe { MsgWaitForMultipleObjectsEx(Some(&[mailbox.changed]), 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
            continue;
        }
        // Wait for the monitor first, then take the picture, so it is the newest one possible.
        if !window.ready() {
            continue;
        }
        let frame = mailbox.newest.lock().unwrap().take();
        if let Some(frame) = frame {
            window.show(gpu, frame, &wanted, telemetry.as_deref())?;
            words = wanted;
            shown += 1;
        }
    }
    drop(window);
    mailbox.unwanted.store(true, SeqCst);
    if mailbox.closed.load(SeqCst) {
        decoding.join().map_err(|_| anyhow!("decoder crashed"))??;
    }
    Ok(())
}

/// Decodes until the packets end or `show` returns false.
pub fn decode_all(gpu: &Gpu, feed: Feed, telemetry: Option<&Telemetry>, mut show: impl FnMut(Picture) -> bool) -> Result<()> {
    unsafe { _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    let engine = Engine::chosen();
    let mut decoder = Decoding::new(engine, gpu, feed.caged)?;
    let clock = Clock::new()?;
    let (mut lost, mut failures) = (false, Vec::<Instant>::new());
    for packet in feed.packets {
        if let Some(t) = telemetry {
            t.mark(packet.number, Stage::Received, now());
        }
        if let Some(shared) = &feed.shared {
            shared.waiting.fetch_sub(packet.data.len(), SeqCst);
            if lost && !packet.key {
                continue;
            }
            let time = micros(now());
            let playout = shared.playout.lock().unwrap();
            let (due, delay) = (playout.due(packet.made), playout.delay() + playout.hold);
            drop(playout);
            if time - packet.arrived > delay + if packet.key { 2_000_000 } else { 500_000 } {
                // This PC cannot keep up. Start over from a new picture rather than fall behind.
                lost = true;
                shared.want_key.notify_one();
                continue;
            }
            clock.sleep(Duration::from_micros((due - time).clamp(0, 1_000_000) as u64));
        }

        failures.retain(|t| t.elapsed() < Duration::from_secs(60));
        let frame = match (decoder.decode(&packet), &feed.shared) {
            (Ok(frame), _) => frame,
            (Err(e), Some(shared)) if failures.len() < 10 => {
                (shared.tell)(Event::Undecodable(e));
                lost = true;
                failures.push(Instant::now());
                decoder = Decoding::new(engine, gpu, feed.caged)?;
                shared.want_key.notify_one();
                continue;
            }
            (Err(e), _) => bail!(e),
        };
        lost = false;
        let Some(frame) = frame else { continue };
        if let Some(t) = telemetry {
            t.mark_when_done(gpu, frame.number(), Stage::Decoded, Some((&frame.texture(), frame.slice(), frame.size())));
        }
        if !show(frame) {
            break;
        }
    }
    Ok(())
}

const BUFFERS: u32 = 3;
const SWAP_FLAGS: DXGI_SWAP_CHAIN_FLAG = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;

thread_local! {
    // Set by the window procedure, read by `pump`.
    static OPEN: Cell<bool> = const { Cell::new(false) };
    static RESIZED: Cell<bool> = const { Cell::new(false) };
    // M was pressed.
    static MUTE: Cell<bool> = const { Cell::new(false) };
    static STATS: Cell<bool> = const { Cell::new(false) };
    // C was pressed.
    static CHOOSE: Cell<bool> = const { Cell::new(false) };
    // Hears what is done with the window, if it is `Led`.
    static LED: RefCell<Option<Tell>> = const { RefCell::new(None) };
    /// How the window was before it filled the screen.
    static FULL: Cell<Option<WINDOWPLACEMENT>> = const { Cell::new(None) };
    /// The same before it became a mini player.
    static MINI: RefCell<Option<Mini>> = const { RefCell::new(None) };
    /// The size of the newest picture.
    static VIDEO: Cell<(u32, u32)> = const { Cell::new((16, 9)) };
    static MOUSE: Cell<(isize, Option<Instant>)> = const { Cell::new((0, None)) };
}

/// Posted to the window of a video that is `Led`, makes it a mini player or a window again.
pub const TOGGLE_MINI: u32 = WM_APP + 1;

struct Mini {
    place: WINDOWPLACEMENT,
    on_top: bool,
}

struct Window {
    hwnd: HWND,
    swap: IDXGISwapChain3,
    ready: HANDLE,
    target: Option<ID3D11RenderTargetView>,
    size: (u32, u32),
    pass: Show,
    text: Text,
    views: HashMap<(usize, u32), [Option<ID3D11ShaderResourceView>; 2]>,
    /// Where the textures of these views come from.
    pool: usize,
    /// On screen or queued for it, so the decoder must not reuse it yet.
    showing: Option<Picture>,
    /// Present count and frame number, for matching against display statistics.
    presented: VecDeque<(u32, u32)>,
}

impl Window {
    fn open(gpu: &Gpu, (video_w, video_h): (u32, u32), led: Option<&Led>) -> Result<Self> {
        let title = HSTRING::from(led.map_or("beam", |l| &l.title));
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                // The first one of the program.
                hIcon: LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default(),
                lpszClassName: w!("beam"),
                ..Default::default()
            };
            RegisterClassW(&class);

            // Three quarters of the usable desktop, in the video's shape.
            let mut desk = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut desk as *mut _ as *mut _), Default::default())?;
            let (desk_w, desk_h) = ((desk.right - desk.left) as f64, (desk.bottom - desk.top) as f64);
            let scale = (desk_w * 0.75 / video_w as f64).min(desk_h * 0.75 / video_h as f64);
            let (w, h) = ((video_w as f64 * scale) as i32, (video_h as f64 * scale) as i32);
            let mut rect = RECT { left: 0, top: 0, right: w, bottom: h };
            AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, false)?;
            let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
            let hwnd = CreateWindowExW(
                Default::default(),
                w!("beam"),
                &title,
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

            if led.is_some() {
                // Otherwise a friend who shares their monitor with us would see themselves.
                _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
                let dark = BOOL(1);
                _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const dark).cast(), 4);
            }

            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: BUFFERS,
                Scaling: DXGI_SCALING_NONE,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                Flags: SWAP_FLAGS.0 as u32,
                ..Default::default()
            };
            let factory: IDXGIFactory2 = gpu.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let swap: IDXGISwapChain3 = factory.CreateSwapChainForHwnd(&gpu.device, hwnd, &desc, None, None)?.cast()?;
            factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
            swap.SetMaximumFrameLatency(1)?;
            let ready = swap.GetFrameLatencyWaitableObject();
            OPEN.set(true);
            FULL.set(None);
            MINI.set(None);
            VIDEO.set((video_w, video_h));
            RESIZED.set(true);
            _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Self {
                hwnd,
                swap,
                ready,
                target: None,
                size: (0, 0),
                pass: Show::new(gpu)?,
                text: Text::new(gpu)?,
                views: HashMap::new(),
                pool: 0,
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

    fn show(&mut self, gpu: &Gpu, frame: Picture, words: &Words, telemetry: Option<&Telemetry>) -> Result<()> {
        if let Some(t) = telemetry {
            self.note_shown(t);
        }
        self.draw(gpu, &*frame, words)?;
        if let Some(t) = telemetry {
            t.mark_when_done(gpu, frame.number(), Stage::Drawn, None);
            if let Ok(count) = unsafe { self.swap.GetLastPresentCount() } {
                self.presented.push_back((count, frame.number()));
            }
        }
        VIDEO.set(frame.size());
        self.showing = Some(frame);
        Ok(())
    }

    /// Remembers a picture without drawing it.
    fn keep(&mut self, frame: Option<Picture>) {
        if let Some(frame) = frame {
            self.showing = Some(frame);
        }
    }

    /// Draws what there is during a pause.
    fn rest(&mut self, gpu: &Gpu, now: &Interlude) -> Result<()> {
        if RESIZED.take() {
            self.resize(gpu)?;
        }
        let target = self.target.as_ref().context("window has no surface")?;
        unsafe { gpu.ctx.ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0]) };
        self.text.rest(now.gif.as_ref().map(|g| (&g.rgba[..], g.size)), &now.signs)?;
        self.text.draw(&now.words)?;
        unsafe { self.swap.Present(1, DXGI_PRESENT(0)).ok()? };
        Ok(())
    }

    /// Redraws the current picture.
    fn again(&mut self, gpu: &Gpu, words: &Words) -> Result<()> {
        if let Some(frame) = self.showing.take() {
            self.draw(gpu, &*frame, words)?;
            self.showing = Some(frame);
        }
        Ok(())
    }

    fn draw(&mut self, gpu: &Gpu, frame: &dyn Decoded, words: &Words) -> Result<()> {
        if RESIZED.take() {
            self.resize(gpu)?;
        }
        let texture = frame.texture();
        // Views keep their texture alive, so let go of those from an earlier decoder.
        if self.pool != frame.pool() {
            self.views.clear();
            self.pool = frame.pool();
        }
        let views = match self.views.entry((texture.as_raw() as usize, frame.slice())) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert([
                Some(gpu.slice_view(&texture, frame.slice(), DXGI_FORMAT_R8_UNORM)?),
                Some(gpu.slice_view(&texture, frame.slice(), DXGI_FORMAT_R8G8_UNORM)?),
            ]),
        };
        let target = self.target.as_ref().context("window has no surface")?;
        unsafe { gpu.ctx.ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0]) };
        self.pass.draw(gpu, frame, views, target, self.size)?;
        self.text.draw(words)?;
        unsafe { self.swap.Present(1, DXGI_PRESENT(0)).ok()? };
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
            self.text.release();
            self.size = (rect.right.max(8) as u32, rect.bottom.max(8) as u32);
            self.swap.ResizeBuffers(BUFFERS, self.size.0, self.size.1, DXGI_FORMAT_B8G8R8A8_UNORM, SWAP_FLAGS)?;
            self.target = Some(gpu.target(&self.swap.GetBuffer(0)?, DXGI_FORMAT_B8G8R8A8_UNORM)?);
            self.text.on(&self.swap, GetDpiForWindow(self.hwnd) as f32)?;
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

/// Tells an act to whoever leads this window. False if nobody does.
fn led(act: Act) -> bool {
    let tell = LED.with_borrow(Clone::clone);
    tell.as_ref().inspect(|tell| tell(Event::Window(act))).is_some()
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize && led(Act::Escape) => {}
        WM_KEYDOWN if wparam.0 == VK_TAB.0 as usize && led(Act::Tab) => {}
        WM_KEYDOWN if wparam.0 == VK_S.0 as usize && led(Act::Figures) => {}
        WM_KEYDOWN if wparam.0 == VK_C.0 as usize && led(Act::Choose) => {}
        WM_KEYDOWN if wparam.0 == VK_P.0 as usize && LED.with_borrow(Option::is_some) => toggle_mini(hwnd),
        TOGGLE_MINI => toggle_mini(hwnd),
        // A mini player has no frame to see, but edges to pull, and can be moved by all of the picture.
        WM_NCCALCSIZE if MINI.with_borrow(Option::is_some) && wparam.0 != 0 => {}
        WM_NCHITTEST if MINI.with_borrow(Option::is_some) => return LRESULT(edge(hwnd, lparam) as isize),
        WM_SIZING if MINI.with_borrow(Option::is_some) => {
            unsafe { keep_shape(wparam.0 as u32, &mut *(lparam.0 as *mut RECT)) };
            return LRESULT(1);
        }
        WM_NCLBUTTONDBLCLK if MINI.with_borrow(Option::is_some) => toggle_mini(hwnd),
        WM_NCMOUSEMOVE => {
            stirred(lparam);
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        WM_LBUTTONDBLCLK if LED.with_borrow(Option::is_some) => toggle_fullscreen(hwnd),
        WM_MOUSEMOVE => stirred(lparam),
        WM_WINDOWPOSCHANGED | WM_ACTIVATE => {
            led(Act::Placed);
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        WM_DESTROY => OPEN.set(false),
        WM_SIZE => RESIZED.set(true),
        WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => OPEN.set(false),
        WM_KEYDOWN if wparam.0 == VK_M.0 as usize => MUTE.set(!MUTE.get()),
        WM_KEYDOWN if wparam.0 == VK_C.0 as usize => CHOOSE.set(true),
        WM_KEYDOWN if wparam.0 == VK_S.0 as usize => STATS.set(!STATS.get()),
        WM_KEYDOWN if wparam.0 == VK_F11.0 as usize => toggle_fullscreen(hwnd),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

/// The mouse was moved to this place.
fn stirred(place: LPARAM) {
    // Windows also says so when only the window has changed.
    let (before, last) = MOUSE.get();
    if before != place.0 && last.is_none_or(|t| t.elapsed() > Duration::from_millis(100)) {
        MOUSE.set((place.0, Some(Instant::now())));
        led(Act::Stirred);
    }
}

/// Small, without a frame and on top of everything, or as it was before.
fn toggle_mini(hwnd: HWND) {
    unsafe {
        if let Some(before) = MINI.take() {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_OVERLAPPEDWINDOW | WS_VISIBLE).0 as isize);
            let level = if before.on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
            _ = SetWindowPos(hwnd, Some(level), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            _ = SetWindowPlacement(hwnd, &before.place);
            return;
        }
        if FULL.with(|f| f.get().is_some()) {
            toggle_fullscreen(hwnd);
        }
        let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut now = RECT::default();
        if GetWindowPlacement(hwnd, &mut place).is_err()
            || GetClientRect(hwnd, &mut now).is_err()
            || !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut monitor).as_bool()
        {
            return;
        }
        let shape = VIDEO.get();
        let on_top = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        MINI.set(Some(Mini { place, on_top }));
        let dots = |length: i32| length * GetDpiForWindow(hwnd) as i32 / 96;
        let (width, height) = within(shape, (dots(480), dots(480)));
        let (area, gap) = (monitor.rcWork, dots(16));
        // The thick frame is never drawn. It lets the edges be pulled.
        SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_THICKFRAME | WS_VISIBLE).0 as isize);
        let (x, y) = (area.right - width - gap, area.bottom - height - gap);
        _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, width, height, SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
}

/// The largest size of this shape that fits.
fn within((width, height): (u32, u32), (most_w, most_h): (i32, i32)) -> (i32, i32) {
    let scale = (most_w as f64 / width.max(1) as f64).min(most_h as f64 / height.max(1) as f64);
    ((width as f64 * scale) as i32, (height as f64 * scale) as i32)
}

/// Which part of a mini player this place on the screen is.
fn edge(hwnd: HWND, place: LPARAM) -> u32 {
    let (mut area, near) = (RECT::default(), 8 * unsafe { GetDpiForWindow(hwnd) } as i32 / 96);
    unsafe { _ = GetWindowRect(hwnd, &mut area) };
    let (x, y) = ((place.0 & 0xffff) as i16 as i32, (place.0 >> 16 & 0xffff) as i16 as i32);
    let (left, right) = (x < area.left + near, x >= area.right - near);
    match (y < area.top + near, y >= area.bottom - near) {
        (true, _) if left => HTTOPLEFT,
        (true, _) if right => HTTOPRIGHT,
        (_, true) if left => HTBOTTOMLEFT,
        (_, true) if right => HTBOTTOMRIGHT,
        (true, _) => HTTOP,
        (_, true) => HTBOTTOM,
        _ if left => HTLEFT,
        _ if right => HTRIGHT,
        _ => HTCAPTION,
    }
}

/// While somebody pulls at this edge, the other side follows, so that there are no black bars.
fn keep_shape(edge: u32, area: &mut RECT) {
    let shape = VIDEO.get();
    let (width, height) = ((area.right - area.left).max(200), (area.bottom - area.top).max(80));
    let by_height = matches!(edge, WMSZ_TOP | WMSZ_BOTTOM);
    let (width, height) = within(shape, if by_height { (i32::MAX, height) } else { (width, i32::MAX) });
    if matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) {
        area.left = area.right - width;
    } else {
        area.right = area.left + width;
    }
    if matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
        area.top = area.bottom - height;
    } else {
        area.bottom = area.top + height;
    }
}

fn toggle_fullscreen(hwnd: HWND) {
    if MINI.with_borrow(Option::is_some) {
        toggle_mini(hwnd);
    }
    unsafe {
        if let Some(before) = FULL.take() {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_OVERLAPPEDWINDOW | WS_VISIBLE).0 as isize);
            _ = SetWindowPlacement(hwnd, &before);
            return;
        }
        let mut before = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetWindowPlacement(hwnd, &mut before).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut monitor).as_bool()
        {
            FULL.set(Some(before));
            let r = monitor.rcMonitor;
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE).0 as isize);
            _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_FRAMECHANGED);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{self, Capture};
    use crate::event::silent;
    use crate::host::Source;
    use crate::peek::Peeker;

    /// The window plays the GIF without a single picture from the host, and also while nothing comes at all.
    #[test]
    fn a_pause_shows_the_gif_and_what_it_is_for() {
        let gpu = Gpu::new().unwrap();
        let shared = Shared::new(false, silent());
        shared.board.set_rest(Rest::Away);
        let (packets, feed) = std::sync::mpsc::channel();
        let board = shared.board.clone();
        let window = std::thread::spawn(move || {
            let gpu = Gpu::new().unwrap();
            run(&gpu, Feed { packets: feed, shared: Some(shared), caged: false, led: None }, (1280, 720), None)
        });
        let target = loop {
            let mine = |t: &capture::Target| t.name == "beam" && t.program() == Some(std::process::id());
            match capture::windows().into_iter().find(mine) {
                Some(target) => break target,
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let look = || {
            std::thread::sleep(Duration::from_millis(700));
            let mut capture = Capture::once(&gpu, &target).unwrap();
            let mut peeker = Peeker::new(&gpu).unwrap();
            let begun = Instant::now();
            let picture = loop {
                assert!(begun.elapsed() < Duration::from_secs(5), "no picture of the window");
                if let Some(picture) = capture.next(&gpu, 0).unwrap() {
                    break picture;
                }
            };
            peeker.take(&gpu, &picture, crate::peek::SMALL).unwrap();
            peeker.fetch(&gpu, true).unwrap().unwrap()
        };
        // Night, and not black.
        let night = |small: &crate::peek::Small| {
            let near = |p: &[u8; 4], c: [u8; 3]| (0..3).all(|i| p[i].abs_diff(c[i]) < 6);
            let pixels = small.rgba.as_chunks::<4>().0;
            pixels.iter().filter(|p| near(p, [0x14, 0x1b, 0x30]) || near(p, [0x23, 0x2a, 0x45])).count() * 2 > pixels.len()
        };
        let first = look();
        if let Some(place) = std::env::var_os("BEAM_LOOK") {
            std::fs::write(place, &first.rgba).unwrap();
            println!("{:?}", first.size);
        }
        assert!(night(&first));
        assert_eq!(look().rgba != first.rgba, moves());
        // Something that is no GIF does no harm.
        board.set_gif(Some(b"nonsense".to_vec().into()));
        assert!(night(&look()));
        board.close.store(true, SeqCst);
        window.join().unwrap().unwrap();
        drop(packets);
    }
}
