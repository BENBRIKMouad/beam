//! The sharing side: a steady clock pulls pictures from the source and encodes them.
use crate::codec::{Coding, Encoder, Format, Packet, can_be_vivid, coded};
use crate::event::Rest;
use crate::gpu::{Gpu, Pass, ToNv12, go_first, texture_desc};
use crate::ladder::{self, Ladder};
use crate::pause::Pausing;
use crate::peek::{Peeker, Small};
use crate::sound;
use crate::telemetry::{Stage, micros, now};
use anyhow::Result;
use std::sync::atomic::{
    AtomicBool, AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed},
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::Threading::*;
use windows::core::s;

/// A picture on the GPU, ready to encode.
#[derive(Clone)]
pub struct Picture {
    pub view: ID3D11ShaderResourceView,
    pub size: (u32, u32),
    /// The part of the texture that holds the picture, as fractions of its width and height.
    pub used: [f32; 2],
    /// When it was made, in performance-counter ticks.
    pub at: i64,
    /// False when it is the same picture as last time.
    pub fresh: bool,
    /// With HDR on, how bright plain white is. Zero without.
    pub white: f32,
}

pub trait Source {
    /// The newest picture. None until there is a first one.
    fn next(&mut self, gpu: &Gpu, number: u32) -> Result<Option<Picture>>;
}

/// Generated high-motion pictures with the frame number burned in.
pub struct Synthetic {
    pass: Pass,
    target: ID3D11RenderTargetView,
    view: ID3D11ShaderResourceView,
    size: (u32, u32),
}

impl Synthetic {
    pub fn new(gpu: &Gpu, w: u32, h: u32) -> Result<Self> {
        let bind = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        let texture = gpu.texture(&texture_desc(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, bind))?;
        let mut view = None;
        unsafe { gpu.device.CreateShaderResourceView(&texture, None, Some(&mut view))? };
        Ok(Self {
            pass: Pass::new(gpu, s!("ps_synth"))?,
            target: gpu.target(&texture, DXGI_FORMAT_B8G8R8A8_UNORM)?,
            view: view.unwrap(),
            size: (w, h),
        })
    }
}

impl Source for Synthetic {
    fn next(&mut self, gpu: &Gpu, number: u32) -> Result<Option<Picture>> {
        let (at, (w, h)) = (now(), self.size);
        self.pass.draw(gpu, &[None], [w, h, number, 0], &self.target, [0.0, 0.0, w as f32, h as f32]);
        Ok(Some(Picture { view: self.view.clone(), size: (w, h), used: [1.0; 2], at, fresh: true, white: 0.0 }))
    }
}

/// All a viewer sees during a pause.
fn black(gpu: &Gpu) -> Result<ID3D11ShaderResourceView> {
    let bind = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
    let texture = gpu.texture(&texture_desc(16, 16, DXGI_FORMAT_B8G8R8A8_UNORM, bind))?;
    let mut view = None;
    unsafe {
        gpu.ctx.ClearRenderTargetView(&gpu.target(&texture, DXGI_FORMAT_B8G8R8A8_UNORM)?, &[0.0, 0.0, 0.0, 1.0]);
        gpu.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
    }
    Ok(view.unwrap())
}

/// What the viewers need from the encoder.
pub struct Orders {
    pub bitrate: AtomicU64,
    /// Someone is watching. Nothing is encoded otherwise.
    pub watched: AtomicBool,
    /// Someone cannot continue without a keyframe.
    pub key: AtomicBool,
    /// Then viewers get a black picture and no sound.
    pub pausing: Arc<Pausing>,
    /// This is not shared any more.
    pub stopped: AtomicBool,
    /// Everyone watching can decode AV1.
    pub av1: AtomicBool,
    /// Full colour is wanted, and everyone watching can show it.
    pub vivid: AtomicBool,
    pub can_be_vivid: AtomicBool,
    /// Send fewer pictures, because this PC is too slow for all of them.
    pub calm: AtomicBool,
    /// How many pictures were made, and how many are missing because this PC was too slow.
    pub made: AtomicU32,
    pub missed: AtomicU32,
    /// Someone here wants to see what viewers get. Small, and twice a second.
    pub peek: AtomicBool,
    pub seen: Mutex<Option<Small>>,
    /// What the stream looks like now. The bitrate in it is the highest one worth sending.
    pub format: Mutex<Format>,
}

impl Orders {
    pub fn new(format: Format, watched: bool, pausing: Arc<Pausing>) -> Self {
        Self {
            bitrate: format.bitrate.into(),
            watched: watched.into(),
            key: false.into(),
            pausing,
            stopped: false.into(),
            av1: false.into(),
            vivid: false.into(),
            can_be_vivid: false.into(),
            calm: false.into(),
            made: 0.into(),
            missed: 0.into(),
            peek: false.into(),
            seen: None.into(),
            format: format.into(),
        }
    }

    /// Whether too many pictures were missing since the last time that somebody asked.
    pub fn was_slow(&self) -> bool {
        let (made, missed) = (self.made.swap(0, Relaxed), self.missed.swap(0, Relaxed));
        made + missed > 10 && missed * 4 > made + missed
    }

    /// How to send sound. None while nobody listens.
    pub fn sound(&self) -> Option<sound::Quality> {
        (self.watched.load(Relaxed) && !self.pausing.is_paused()).then(|| sound::Quality::suits(self.bitrate.load(Relaxed)))
    }
}

/// Makes the small copies on the way. Whatever goes wrong with them must not disturb the share.
#[derive(Default)]
struct Aside {
    peeker: Option<Peeker>,
    last: Option<Instant>,
}

impl Aside {
    fn pass(&mut self, gpu: &Gpu, orders: &Orders, picture: &Picture) {
        if !orders.peek.load(Relaxed) {
            // Then the next one is new.
            self.last = None;
            return;
        }
        if self.peeker.is_none() {
            self.peeker = Peeker::new(gpu).ok();
        }
        let Some(peeker) = &mut self.peeker else { return };
        if let Ok(Some(small)) = peeker.fetch(gpu, false) {
            *orders.seen.lock().unwrap() = Some(small);
        }
        if self.last.is_none_or(|t| t.elapsed() > Duration::from_millis(500)) {
            self.last = Some(Instant::now());
            _ = peeker.take(gpu, picture);
        }
    }
}

/// Encodes `source` at a steady rate for `frames` ticks. `mark` is told when each frame reaches a
/// stage. `send` returns false to stop early. `suit` gives the format for pictures of some size, always with the
/// same frame rate.
pub fn run(
    gpu: &Gpu,
    source: &mut impl Source,
    suit: impl Fn((u32, u32)) -> Format,
    frames: u32,
    orders: &Orders,
    mark: impl Fn(u32, Stage, i64),
    mut send: impl FnMut(Packet) -> bool,
) -> Result<()> {
    /// Viewers often ask together, and each keyframe costs quality.
    const KEY_SPACING: Duration = Duration::from_millis(250);
    unsafe { _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    go_first();
    /// A window being dragged changes size all the time. Wait until it is done.
    const SETTLE: Duration = Duration::from_millis(300);
    let mut full = *orders.format.lock().unwrap();
    let mut ladder = Ladder::new(full, Instant::now());
    let mut format = full;
    let (mut stepped, mut idle, mut resting) = (false, true, false);
    let mut av1 = orders.av1.load(Relaxed);
    let open = |format: Format, vivid, av1, frugal| {
        let (width, height) = coded((format.width, format.height), vivid);
        Encoder::best(gpu, Format { width, height, bitrate: orders.bitrate.load(Relaxed), ..format }, av1, frugal)
    };
    let mut encoder = open(format, false, av1, false)?;
    // Whether it is in full colour, and how well this PC keeps up with that.
    let (mut vivid, mut toll) = (false, Toll::default());
    let mut size = ((full.width, full.height), Instant::now());
    let convert = ToNv12::new(gpu)?;
    let black = black(gpu)?;
    // All that viewers get during a pause. The source goes on, to notice when it is gone.
    let shown = |picture: Picture, paused| {
        if paused { Picture { view: black.clone(), used: [1.0; 2], white: 0.0, ..picture } } else { picture }
    };
    let mut aside = Aside::default();
    let clock = Clock::new()?;
    let start = Instant::now();
    let (mut number, mut last_key) = (0, None::<Instant>);
    // Bytes encoded beyond what the bitrate allows, with a quarter to spare, up to when.
    let (mut excess, mut counted) = (0.0f64, Instant::now());
    while number < frames && !orders.stopped.load(Relaxed) {
        if !orders.watched.load(Acquire) {
            idle = true;
            // Still look now and then, to notice if the source is gone.
            if let Some(picture) = source.next(gpu, number)? {
                aside.pass(gpu, orders, &shown(picture, orders.pausing.is_paused()));
            }
            std::thread::sleep(Duration::from_millis(50));
            number = (start.elapsed().as_secs_f64() * full.fps as f64) as u32;
            continue;
        }
        if std::mem::take(&mut idle) {
            // Whoever comes now has another link than those before.
            stepped |= ladder.reduced();
            ladder = Ladder::new(full, Instant::now());
            ladder.calm(orders.calm.load(Relaxed));
            ladder.begin(orders.bitrate.load(Relaxed));
            stepped |= ladder.reduced() || ladder.format() != format;
            excess = 0.0;
        }
        stepped |= ladder.calm(orders.calm.load(Relaxed));
        let due = Duration::from_secs(1) * number / full.fps;
        clock.sleep(due.saturating_sub(start.elapsed()));

        // On a hard picture the encoder can miss a low bitrate. Then leave some out until the ladder reacts.
        let bitrate = orders.bitrate.load(Relaxed);
        excess = (excess - (bitrate * 5 / 4) as f64 / 8.0 * counted.elapsed().as_secs_f64()).max(0.0);
        counted = Instant::now();
        let over = excess > 3.0 * bitrate as f64 / 8.0 / format.fps as f64;

        if over {
            ladder.skipped();
        } else if let Some(picture) = source.next(gpu, number)? {
            let rest = orders.pausing.rest();
            if resting != (rest != Rest::None) {
                resting = !resting;
                // Whoever missed a frame would keep the last picture otherwise.
                orders.key.store(true, Relaxed);
            }
            let picture = shown(picture, resting);
            if picture.fresh {
                mark(number, Stage::Made, picture.at);
            }
            let taken = now();
            mark(number, Stage::Taken, taken);
            if picture.size != size.0 {
                size = (picture.size, Instant::now());
            }
            let new = suit(picture.size);
            let resized = new != full && size.1.elapsed() > SETTLE;
            if resized {
                full = new;
                *orders.format.lock().unwrap() = full;
                ladder.resize(full);
            }
            if resized || stepped {
                format = ladder.format();
            }
            let wanted = orders.av1.load(Relaxed);
            let colours = orders.vivid.load(Relaxed) && orders.can_be_vivid.load(Relaxed);
            let colours = ladder.vivid(colours && toll.bearable && can_be_vivid((format.width, format.height)));
            let changed = resized || stepped || wanted != av1 || colours != vivid;
            if changed || (bitrate != encoder.bitrate() && !encoder.set_bitrate(bitrate)) {
                av1 = wanted;
                // For another bitrate alone, do not try again what this GPU could not do before.
                let coding = if changed { av1 } else { encoder.coding == Coding::Av1 };
                // Three pictures in one make a keyframe that is too large as well. With AV1, NVIDIA's encoder makes it
                // several times larger still, and viewers only said that they can decode HEVC of that size.
                let frugal = ladder.reduced() || colours;
                encoder = match open(format, colours, coding && !colours, frugal) {
                    Ok(new) => new,
                    // Perhaps there was no room for two at a time.
                    Err(_) => {
                        drop(encoder);
                        match open(format, colours, coding && !colours, frugal) {
                            // Or it cannot do pictures that high.
                            Err(_) if colours => {
                                toll.bearable = ladder.vivid(false);
                                open(format, false, coding, ladder.reduced())?
                            }
                            other => other?,
                        }
                    }
                };
                vivid = colours && toll.bearable;
                last_key = None;
            }
            let key = last_key.is_none_or(|t| t.elapsed() > KEY_SPACING && orders.key.load(Relaxed));
            if key {
                // Cleared before encoding, so a request made meanwhile gets the next one.
                orders.key.store(false, Relaxed);
            }
            let to = (format.width, format.height);
            let begun = Instant::now();
            let encoded = encoder.frame().and_then(|frame| {
                let draw = if vivid { ToNv12::run_vivid } else { ToNv12::run };
                draw(&convert, gpu, &picture, &frame.texture(), to)?;
                encoder.encode(frame, number, key, micros(taken))
            });
            let mut packet = match encoded {
                // Some drivers only notice now that it is too much. The same picture goes out in the usual colours.
                Err(_) if vivid => {
                    toll.bearable = false;
                    continue;
                }
                other => other?,
            };
            (packet.paused, packet.away) = (resting, rest == Rest::Away);
            (packet.size, packet.vivid) = (to, vivid);
            toll.note(vivid, begun.elapsed(), Duration::from_secs(1) * ladder.every() / full.fps);
            excess += packet.data.len() as f64;
            let whole = Format { height: coded(to, vivid).1, ..format };
            let coarse = encoder.coarse.unwrap_or_else(|| ladder::guess(whole, bitrate, packet.data.len()));
            stepped = ladder.encoded(Instant::now(), coarse, packet.key, bitrate);
            if packet.key {
                last_key = Some(Instant::now());
            }
            mark(number, Stage::Encoded, now());
            if !send(packet) {
                break;
            }
            aside.pass(gpu, orders, &picture);
        }
        // After a stall, continue from the present: the pictures in between are lost.
        let current = (start.elapsed().as_secs_f64() * full.fps as f64) as u32;
        let next = current.max(number + 1).next_multiple_of(ladder.every());
        orders.made.fetch_add(1, Relaxed);
        let missed = ((next - number) / ladder.every()).saturating_sub(1);
        orders.missed.fetch_add(missed, Relaxed);
        number = next;
    }
    Ok(())
}

/// Whether this PC is fast enough for full colour, which is three times the work. If not, it is over for this share.
struct Toll {
    bearable: bool,
    /// How long the pictures took, and how long they may take.
    took: Duration,
    may: Duration,
    since: Instant,
    /// How many seconds in a row were too slow.
    bad: u32,
}

impl Default for Toll {
    fn default() -> Self {
        Self { bearable: true, took: Duration::ZERO, may: Duration::ZERO, since: Instant::now(), bad: 0 }
    }
}

impl Toll {
    /// `took` is only the work. A still picture also waits for something to move, so a few are missing in any colours.
    fn note(&mut self, vivid: bool, took: Duration, may: Duration) {
        if !vivid {
            *self = Self { bearable: self.bearable, ..Self::default() };
            return;
        }
        (self.took, self.may) = (self.took + took, self.may + may);
        if self.since.elapsed() < Duration::from_secs(1) {
            return;
        }
        // Whatever changes makes it stumble once.
        self.bad = if self.took > self.may * 11 / 10 { self.bad + 1 } else { 0 };
        self.bearable &= self.bad < 3;
        (self.took, self.may, self.since) = (Duration::ZERO, Duration::ZERO, Instant::now());
    }
}

/// Sleeps to well under a millisecond, which `thread::sleep` does not promise.
pub struct Clock(HANDLE);

impl Clock {
    pub fn new() -> Result<Self> {
        Ok(Self(unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)? }))
    }

    pub fn sleep(&self, time: Duration) {
        self.sleep_until(time, &[]);
    }

    /// Wakes early when any of `events` is set.
    pub fn sleep_until(&self, time: Duration, events: &[HANDLE]) {
        let due = -((time.as_nanos() / 100) as i64);
        unsafe {
            if due < 0 && SetWaitableTimer(self.0, &due, 0, None, None, false).is_ok() {
                WaitForMultipleObjects(&[&[self.0], events].concat(), false, INFINITE);
            }
        }
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}
