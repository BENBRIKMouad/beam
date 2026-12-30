//! The sharing side: a steady clock pulls pictures from the source and encodes them.
use crate::care::{Aim, Care};
use crate::codec::{Coding, Encoder, Engine, Format, HIGHEST, Packet, Style};
use crate::event::{Event, Look, Rest, Tell, silent};
use crate::gpu::{Gpu, Pass, ToNv12, go_first, texture_desc};
use crate::ladder::{self, Ladder};
use crate::pause::Pausing;
use crate::peek::{Peeker, SMALL, Small};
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
    /// What encodes it.
    pub engine: Engine,
    pub bitrate: AtomicU64,
    /// Someone is watching. Nothing is encoded otherwise.
    pub watched: AtomicBool,
    /// But everyone has minimised it, and only needs the sound.
    pub unseen: AtomicBool,
    /// Someone cannot continue without a keyframe.
    pub key: AtomicBool,
    /// Then viewers get a black picture and no sound.
    pub pausing: Arc<Pausing>,
    /// This is not shared any more.
    pub stopped: AtomicBool,
    /// Everyone watching can decode AV1.
    pub av1: AtomicBool,
    /// Everyone watching can put pictures with full colours together. See `Packet::full`.
    pub full: AtomicBool,
    /// What counts when there is no room for everything.
    pub aim: Mutex<Aim>,
    /// Who hears how the stream changes.
    pub tell: Tell,
    /// Send fewer pictures, because this PC is too slow for all of them.
    pub calm: AtomicBool,
    /// How many pictures were made, and how many are missing because this PC was too slow. Those that are missing because
    /// nothing moved do not count.
    pub made: AtomicU32,
    pub missed: AtomicU32,
    /// Someone here wants to see what viewers get: how wide and how high at most, in 16 bits each. 0 is not at all.
    pub peek: AtomicU32,
    pub seen: Mutex<Option<Small>>,
    /// Until the next capture starts, even a copy that finishes now is old.
    pub clear_peek: AtomicBool,
    /// What the stream looks like now. The bitrate in it is the highest one worth sending.
    pub format: Mutex<Format>,
}

impl Orders {
    pub fn new(format: Format, watched: bool, pausing: Arc<Pausing>) -> Self {
        Self {
            engine: Engine::chosen(),
            bitrate: format.bitrate.into(),
            watched: watched.into(),
            unseen: false.into(),
            key: false.into(),
            pausing,
            stopped: false.into(),
            av1: false.into(),
            full: false.into(),
            aim: Mutex::new(Care::Motion.into()),
            tell: silent(),
            calm: false.into(),
            made: 0.into(),
            missed: 0.into(),
            peek: 0.into(),
            seen: None.into(),
            clear_peek: false.into(),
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

    pub fn clear_previews(&self) {
        let mut seen = self.seen.lock().unwrap();
        self.peek.store(0, Relaxed);
        self.clear_peek.store(true, Relaxed);
        *seen = None;
    }

    fn preview(&self, copy: Small) {
        // Check under the same lock as clear_previews, in case the pause began during the readback.
        let mut seen = self.seen.lock().unwrap();
        if !self.clear_peek.load(Relaxed) {
            *seen = Some(copy);
        }
    }
}

/// Makes the small copies on the way. Whatever goes wrong with them must not disturb the share.
#[derive(Default)]
struct Aside {
    peeker: Option<Peeker>,
    last: Option<Instant>,
}

impl Aside {
    fn before_capture(&mut self, orders: &Orders) {
        if orders.clear_peek.load(Relaxed) {
            // Drop the copy on the GPU even if the app has already asked for pictures again.
            *self = Self::default();
            orders.clear_peek.store(false, Relaxed);
        }
    }

    fn pass(&mut self, gpu: &Gpu, orders: &Orders, picture: &Picture) {
        let peek = orders.peek.load(Relaxed);
        if peek == 0 {
            // Then the next one is new.
            self.last = None;
            return;
        }
        if self.peeker.is_none() {
            self.peeker = Peeker::new(gpu).ok();
        }
        let Some(peeker) = &mut self.peeker else { return };
        if let Ok(Some(small)) = peeker.fetch(gpu, false) {
            orders.preview(small);
        }
        // A large one is for somebody who looks at it right now. A small one is for later.
        let room = (peek >> 16, peek & 0xffff);
        let rest = Duration::from_millis(if room > SMALL { 95 } else { 500 });
        if self.last.is_none_or(|t| t.elapsed() > rest) {
            self.last = Some(Instant::now());
            _ = peeker.take(gpu, picture, room);
        }
    }
}

/// Says how the stream looks now, if that is news.
#[derive(Default)]
struct Diary(Option<(Look, Instant)>);

impl Diary {
    fn note(&mut self, tell: &Tell, look: Look) {
        let news = self.0.as_ref().is_none_or(|(old, at)| {
            // The rate alone changes all the time.
            let rate = look.format.bitrate as f64 / old.format.bitrate.max(1) as f64;
            let far = !(0.75..1.34).contains(&rate) && at.elapsed() > Duration::from_secs(1);
            far || Look { coarse: old.coarse, format: Format { bitrate: old.format.bitrate, ..look.format }, ..look } != *old
        });
        if news {
            self.0 = Some((look, Instant::now()));
            tell(Event::Looks(look));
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
    let mut aim = *orders.aim.lock().unwrap();
    let begin = |full, aim| {
        let mut ladder = Ladder::new(full, Instant::now());
        ladder.mind(aim);
        ladder
    };
    let mut ladder = begin(full, aim);
    let mut format = full;
    let (mut stepped, mut idle, mut unseen, mut resting) = (false, true, false, false);
    let mut av1 = orders.av1.load(Relaxed);
    // This encoder could not do pictures with full colours of this size.
    let mut refused = None;
    let mut open = |format: Format, av1, style: Style| {
        let format = Format { bitrate: orders.bitrate.load(Relaxed), ..format };
        if style.full && refused != Some((format.width, format.height)) {
            match Encoder::best(orders.engine, gpu, format, av1, style) {
                Err(_) => refused = Some((format.width, format.height)),
                made => return made,
            }
        }
        Encoder::best(orders.engine, gpu, format, av1, Style { full: false, ..style })
    };
    let colourful =
        |aim: Aim, format: Format| aim.care == Care::Sharp && orders.full.load(Relaxed) && format.height * 2 <= HIGHEST;
    let mut style = Style { care: aim.care, frugal: false, each: ladder.each(), full: colourful(aim, format) };
    let mut encoder = open(format, av1, style)?;
    let mut diary = Diary::default();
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
    // How far behind we would be if we never waited for the source, in pictures.
    let mut late = 0.0f64;
    while number < frames && !orders.stopped.load(Relaxed) {
        aside.before_capture(orders);
        let watched = orders.watched.load(Acquire);
        if !watched || orders.unseen.load(Relaxed) {
            // Whoever only looks away for a while still has the same link.
            (idle, unseen) = (idle || !watched, true);
            // Still look now and then, to notice if the source is gone.
            if let Some(picture) = source.next(gpu, number)? {
                aside.pass(gpu, orders, &shown(picture, orders.pausing.is_paused()));
            }
            let until = Instant::now() + Duration::from_millis(50);
            // Nobody should have to wait who opens the window again.
            while Instant::now() < until && (!watched || orders.unseen.load(Relaxed)) {
                std::thread::sleep(Duration::from_millis(if watched { 5 } else { 50 }));
            }
            number = (start.elapsed().as_secs_f64() * full.fps as f64) as u32;
            continue;
        }
        if std::mem::take(&mut idle) {
            // Whoever comes now has another link than those before.
            stepped |= ladder.reduced();
            ladder = begin(full, aim);
            ladder.calm(orders.calm.load(Relaxed));
            ladder.begin(orders.bitrate.load(Relaxed));
            stepped |= ladder.reduced() || ladder.format() != format;
            excess = 0.0;
        } else if unseen {
            ladder.go_on(Instant::now());
        }
        unseen = false;
        stepped |= ladder.calm(orders.calm.load(Relaxed));
        let wish = *orders.aim.lock().unwrap();
        if wish != aim {
            aim = wish;
            stepped |= ladder.mind(aim);
        }
        let due = Duration::from_secs(1) * number / full.fps;
        clock.sleep(due.saturating_sub(start.elapsed()));

        // On a hard picture the encoder can miss a low bitrate. Then leave some out until the ladder reacts.
        let bitrate = orders.bitrate.load(Relaxed);
        let each = ladder.each();
        let paid = if each.is_some() { bitrate } else { bitrate * 5 / 4 } as f64 / 8.0;
        excess = (excess - paid * counted.elapsed().as_secs_f64()).max(0.0);
        counted = Instant::now();
        // Where every picture gets what it needs, the next one waits until the last one is nearly through. So it is always
        // the newest that goes out, and nothing queues.
        let most = if each.is_some() { 0.05 } else { 2.0 * Format { bitrate, ..format }.most_at_once(aim.care) };
        let over = excess > most * bitrate as f64 / 8.0;

        let begun = Instant::now();
        let picture = if over { None } else { source.next(gpu, number)? };
        let waited = begun.elapsed();
        if over {
            ladder.skipped();
        } else if let Some(picture) = picture {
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
            let asked = Style { care: aim.care, frugal: ladder.reduced(), each: ladder.each(), full: colourful(aim, format) };
            let changed = resized || stepped || wanted != av1 || (asked.care, asked.full) != (style.care, style.full);
            // Every new rate costs a keyframe. Where pictures wait for their bits anyway, only a large step is worth it.
            let share = bitrate as f64 / encoder.bitrate() as f64;
            let another = if each.is_some() { !(0.5..=2.0).contains(&share) } else { bitrate != encoder.bitrate() };
            if changed || (another && !encoder.set_bitrate(bitrate)) {
                (av1, style) = (wanted, asked);
                // For another bitrate alone, do not try again what this GPU could not do before.
                let coding = if changed { av1 } else { encoder.coding == Coding::Av1 };
                encoder = match open(format, coding, style) {
                    Ok(new) => new,
                    // Perhaps there was no room for two at a time.
                    Err(_) => {
                        drop(encoder);
                        open(format, coding, style)?
                    }
                };
                last_key = None;
            }
            let frame = encoder.frame()?;
            convert.run(gpu, &picture, &frame.texture(), (format.width, format.height), encoder.style.full)?;
            let key = last_key.is_none_or(|t| t.elapsed() > KEY_SPACING && orders.key.load(Relaxed));
            if key {
                // Cleared before encoding, so a request made meanwhile gets the next one.
                orders.key.store(false, Relaxed);
            }
            let mut packet = encoder.encode(frame, number, key, micros(taken))?;
            (packet.paused, packet.away) = (resting, rest == Rest::Away);
            excess += packet.data.len() as f64;
            let coarse = encoder.coarse.unwrap_or_else(|| ladder::guess(format, bitrate, packet.data.len()));
            let look = Look {
                format: Format { bitrate, ..format },
                each,
                coding: encoder.coding,
                full: encoder.style.full,
                aim,
                coarse,
            };
            diary.note(&orders.tell, look);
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
        // While nothing moves, the source takes nearly all the time there is, and that says nothing about this PC.
        let tick = ladder.every() as f64 / full.fps as f64;
        late = (late + (begun.elapsed() - waited).as_secs_f64() / tick - 1.0).max(0.0);
        orders.missed.fetch_add(late as u32, Relaxed);
        late = late.fract();
        number = next;
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Waits as `Capture` does while nothing moves.
    struct Still(Synthetic, Clock);

    impl Source for Still {
        fn next(&mut self, gpu: &Gpu, number: u32) -> Result<Option<Picture>> {
            self.1.sleep(TICK * 9 / 10);
            Ok(self.0.next(gpu, number)?.map(|picture| Picture { fresh: false, ..picture }))
        }
    }

    const TICK: Duration = Duration::from_millis(50);

    #[test]
    fn clearing_previews_rejects_a_copy_that_finishes_late() {
        let format = Format { width: 640, height: 360, fps: 20, bitrate: 2_000_000 };
        let orders = Orders::new(format, true, Arc::default());
        let copy = || Small { size: (1, 1), rgba: vec![255; 4] };
        orders.preview(copy());
        assert!(orders.seen.lock().unwrap().is_some());
        orders.clear_previews();
        assert!(orders.seen.lock().unwrap().is_none());
        // The host had already fetched this one, but hadn't yet taken the lock to publish it.
        orders.preview(copy());
        assert!(orders.seen.lock().unwrap().is_none());
    }

    #[test]
    fn resuming_before_the_next_capture_replaces_the_pending_gpu_copy() {
        let gpu = Gpu::new().unwrap();
        let format = Format { width: 640, height: 360, fps: 20, bitrate: 2_000_000 };
        let orders = Orders::new(format, true, Arc::default());
        let picture = Synthetic::new(&gpu, 640, 360).unwrap().next(&gpu, 0).unwrap().unwrap();
        let mut aside = Aside::default();
        orders.peek.store(640 << 16 | 360, Relaxed);
        aside.pass(&gpu, &orders, &picture);
        assert!(aside.peeker.is_some());
        orders.clear_previews();
        orders.peek.store(320 << 16 | 180, Relaxed);
        aside.before_capture(&orders);
        aside.pass(&gpu, &orders, &picture);
        assert!(orders.seen.lock().unwrap().is_none());
        let fresh = aside.peeker.as_mut().unwrap().fetch(&gpu, true).unwrap().unwrap();
        orders.preview(fresh);
        assert_eq!(orders.seen.lock().unwrap().take().unwrap().size, (320, 180));
    }

    /// Whether this PC counts as too slow if each picture takes this long.
    fn is_slow(gpu: &Gpu, source: &mut impl Source, work: Duration) -> bool {
        let format = Format { width: 640, height: 360, fps: 20, bitrate: 2_000_000 };
        let (orders, clock) = (Orders::new(format, true, Arc::default()), Clock::new().unwrap());
        let send = |_| {
            clock.sleep(work);
            true
        };
        run(gpu, source, |_| format, 30, &orders, |_, _, _| (), send).unwrap();
        orders.was_slow()
    }

    #[test]
    fn only_work_makes_this_pc_too_slow_and_not_waiting() {
        let gpu = Gpu::new().unwrap();
        let source = || Synthetic::new(&gpu, 640, 360).unwrap();
        let still = || Still(source(), Clock::new().unwrap());
        assert!(!is_slow(&gpu, &mut still(), TICK * 6 / 10));
        assert!(!is_slow(&gpu, &mut source(), TICK * 6 / 10));
        assert!(is_slow(&gpu, &mut still(), TICK * 8 / 5));
        assert!(is_slow(&gpu, &mut source(), TICK * 8 / 5));
    }
}
