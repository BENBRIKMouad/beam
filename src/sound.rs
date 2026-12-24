//! Sound from the host to the viewer: cut into short pieces, sent with their time, and played in
//! step with the picture.
use crate::audio::{App, Heard, RATE, Sample, Speaker, Tap, root_of};
use crate::cage::CagedSound;
use crate::codec::{SoundDecoder, SoundEncoder};
use crate::event::{Event, Tell};
use crate::telemetry::{micros, now};
use crate::watch::Playout;
use anyhow::Result;
use bytes::Bytes;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};

/// Samples in one piece: 10 ms.
pub const PIECE: usize = 480;
const PIECE_TIME: i64 = 10_000;

fn length(samples: usize) -> i64 {
    samples as i64 * 1_000_000 / RATE as i64
}

/// Which programs a share lets viewers hear.
#[derive(Clone, Copy, PartialEq)]
pub enum Audience {
    /// Everything but the program that friends talk in, so that they do not hear themselves. Windows cannot leave out
    /// more than one.
    Monitor(App),
    /// One program.
    Program(u32),
}

/// How much of a link sound may use.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Quality {
    bitrate: u32,
    /// Send each piece again with the next one, so that a lost packet is not heard.
    twice: bool,
}

impl Quality {
    const BEST: Self = Self { bitrate: 128_000, twice: true };

    /// For a stream of this many bits per second.
    pub fn suits(stream: u64) -> Self {
        match stream {
            3_000_000.. => Self::BEST,
            1_000_000.. => Self { bitrate: 64_000, twice: true },
            _ => Self { bitrate: 40_000, twice: false },
        }
    }

    /// Bits per second on the network. Each of the 100 packets a second has about 70 bytes around it.
    pub fn cost(self) -> u64 {
        self.bitrate as u64 * (1 + self.twice as u64) + 56_000
    }
}

/// Records and encodes until `what` is None. `wanted` tells how, or that nobody listens.
pub fn share(what: impl Fn() -> Option<Audience>, wanted: impl Fn() -> Option<Quality>, send: impl Fn(Bytes), tell: Tell) {
    while let Some(audience) = what() {
        if wanted().is_none() {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        let choice = heard(audience);
        let mut checked = Instant::now();
        let going_on = || {
            // Nothing of the old one may be heard once something else is shared.
            if what() != Some(audience) {
                return false;
            }
            // That program may have started or restarted.
            if checked.elapsed() > Duration::from_secs(2) {
                checked = Instant::now();
                return heard(audience) == choice;
            }
            true
        };
        if let Err(e) = record(choice, &wanted, going_on, &send) {
            tell(Event::SoundStopped(e));
            std::thread::sleep(Duration::from_secs(3));
        }
    }
}

fn heard(what: Audience) -> Heard {
    match what {
        Audience::Program(pid) => Heard::Only(pid),
        // Without it there is nothing to leave out but ourselves, and we are silent.
        Audience::Monitor(app) => Heard::AllExcept(root_of(app).unwrap_or(std::process::id())),
    }
}

fn record(
    heard: Heard,
    wanted: impl Fn() -> Option<Quality>,
    mut going_on: impl FnMut() -> bool,
    send: impl Fn(Bytes),
) -> Result<()> {
    let tap = Tap::open(heard)?;
    let Some(mut quality) = wanted() else { return Ok(()) };
    let mut encoder = SoundEncoder::new(quality.bitrate)?;
    let mut poor = Instant::now();
    let mut cutter = Cutter::default();
    let (mut number, mut before) = (0u32, Bytes::new());
    while going_on() {
        let Some(suits) = wanted() else { break };
        // Less at once, but more only when it lasts, because every change can be heard.
        if suits.cost() <= quality.cost() {
            poor = Instant::now();
        }
        if suits.cost() < quality.cost() || poor.elapsed() > Duration::from_secs(5) {
            (quality, poor) = (suits, Instant::now());
            encoder = SoundEncoder::new(quality.bitrate)?;
            before = Bytes::new();
        }
        let mut result = Ok(());
        tap.read(|time, samples| {
            cutter.add(time, samples, |made, piece| match encoder.encode(piece) {
                Ok(now) => {
                    number += 1;
                    send(write(number, made, &now, &before));
                    if quality.twice {
                        before = now;
                    }
                }
                Err(e) => result = Err(e),
            })
        })?;
        result?;
    }
    Ok(())
}

/// Cuts what Windows hands over into pieces of equal length.
#[derive(Default)]
struct Cutter {
    held: Vec<Sample>,
    /// When the first held sample was heard.
    start: i64,
}

impl Cutter {
    fn add(&mut self, time: i64, samples: &[Sample], mut take: impl FnMut(i64, &[Sample])) {
        let off = time - (self.start + length(self.held.len()));
        if off.abs() > if self.held.is_empty() { 20_000 } else { 50_000 } {
            self.held.clear();
            self.start = time;
        } else {
            // The sound card's clock and ours drift apart slowly, and single times are not exact.
            self.start += off / 32;
        }
        self.held.extend_from_slice(samples);
        while self.held.len() >= PIECE {
            take(self.start, &self.held[..PIECE]);
            self.held.drain(..PIECE);
            self.start += PIECE_TIME;
        }
    }
}

/// Number, time, and this piece and the one before it, so that a single loss does no harm.
fn write(number: u32, made: i64, piece: &[u8], before: &[u8]) -> Bytes {
    let mut out = Vec::with_capacity(14 + piece.len() + before.len());
    out.extend(number.to_be_bytes());
    out.extend(made.to_be_bytes());
    out.extend((piece.len() as u16).to_be_bytes());
    out.extend(piece);
    out.extend(before);
    out.into()
}

struct Received<'a> {
    number: u32,
    made: i64,
    piece: &'a [u8],
    before: &'a [u8],
}

fn read(data: &[u8]) -> Option<Received<'_>> {
    let (number, rest) = data.split_first_chunk()?;
    let (made, rest) = rest.split_first_chunk()?;
    let (size, rest) = rest.split_first_chunk()?;
    let (piece, before) = rest.split_at_checked(u16::from_be_bytes(*size) as usize)?;
    Some(Received { number: u32::from_be_bytes(*number), made: i64::from_be_bytes(*made), piece, before })
}

/// Decodes in this process or in one that is locked down.
enum Decoding {
    Here(SoundDecoder),
    Caged(CagedSound),
}

impl Decoding {
    fn new(caged: bool) -> Result<Self> {
        Ok(if caged { Self::Caged(CagedSound::new()?) } else { Self::Here(SoundDecoder::new()?) })
    }

    fn decode(&mut self, data: &[u8]) -> Result<Vec<Sample>> {
        match self {
            Self::Here(decoder) => decoder.decode(data),
            Self::Caged(decoder) => decoder.decode(data),
        }
    }
}

/// Ears hear 0 to 100 as even steps like this.
fn soften(samples: &mut [Sample], volume: u32) {
    if volume < 100 {
        let loud = (volume as f32 / 100.0).powi(2);
        samples.iter_mut().flatten().for_each(|s| *s *= loud);
    }
}

/// Plays what arrives until the sender is gone.
pub fn play(packets: Receiver<Bytes>, playout: Arc<Mutex<Playout>>, muted: Arc<AtomicBool>, volume: Arc<AtomicU32>, caged: bool) {
    let mut speaker = Speaker::open().ok();
    let mut mixer = Mixer::default();
    _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    let Ok(mut decoder) = Decoding::new(caged) else { return };
    let mut last = 0;
    let mut checked = Instant::now();
    loop {
        match &speaker {
            Some(speaker) => speaker.wait(),
            None => std::thread::sleep(Duration::from_millis(20)),
        }
        // Only now, so that what arrived while waiting still makes it.
        loop {
            let data = match packets.try_recv() {
                Ok(packet) => packet,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => return,
            };
            let Some(packet) = read(&data) else { continue };
            // Far behind means that the host started counting anew.
            if packet.number <= last && last - packet.number < 50 {
                continue;
            }
            if packet.number == last.wrapping_add(2)
                && !packet.before.is_empty()
                && let Ok(samples) = decoder.decode(packet.before)
            {
                mixer.add(packet.made - PIECE_TIME, samples);
            }
            if let Ok(samples) = decoder.decode(packet.piece) {
                mixer.add(packet.made, samples);
            }
            last = packet.number;
        }

        if checked.elapsed() > Duration::from_secs(1) {
            checked = Instant::now();
            // Follow the user to another device.
            if speaker.as_ref().is_some_and(|s| !s.current()) {
                speaker = None;
            }
            speaker = speaker.or_else(|| Speaker::open().ok());
        }
        let Some(out) = &mut speaker else {
            mixer.clear();
            playout.lock().unwrap().hold = 0;
            continue;
        };
        let played = out.play(
            || micros(now()),
            |time, samples| {
                let (base, delay) = {
                    let playout = playout.lock().unwrap();
                    (playout.base(), playout.delay())
                };
                mixer.fill(samples, time, base, delay);
                let muted = muted.load(Relaxed);
                playout.lock().unwrap().hold = if muted { 0 } else { mixer.hold() };
                let volume = volume.load(Relaxed);
                if muted {
                    samples.fill([0.0; 2]);
                } else {
                    soften(samples, volume);
                }
            },
        );
        if played.is_err() {
            speaker = None;
        }
    }
}

/// Lines sound up with the picture. Clocks of two PCs and a sound card never quite agree, so it
/// plays a touch faster or slower to stay in step, and jumps only when far off.
#[derive(Default)]
pub struct Mixer {
    pieces: VecDeque<(i64, Vec<Sample>)>,
    /// Position in the first piece.
    at: f64,
    /// Smoothed distance from where we should be, in microseconds.
    off: f64,
    /// Making up for it by playing at another speed.
    bending: bool,
    playing: bool,
    /// Shortest trip of a picture, as last known, and how long after being made sound is due.
    base: i64,
    due: i64,
    /// How long pictures are held, as last known.
    delay: i64,
    /// How much later than the picture sound has to be, so as not to run dry.
    extra: i64,
    /// Least that was left over after filling, and for how many samples we have been watching that.
    spare: i64,
    watched: usize,
    /// Samples played so far.
    total: usize,
    dry: bool,
    last: Sample,
    volume: f32,
}

impl Mixer {
    /// How much later the picture is on screen than when it was due, less how much later the
    /// speakers sound than Windows says. The sum was measured with `beam bench --link`.
    const PICTURE: i64 = -11_000;
    /// Up to here, sound may trail the picture. Beyond it, the picture waits, but only so long.
    const TRAIL: i64 = 40_000;
    const HOLD: i64 = 20_000;
    /// Beyond this, jump.
    const FAR: f64 = 40_000.0;
    /// Fastest change of speed. Hardly audible.
    const BEND: f64 = 0.01;
    /// What to keep in hand.
    const RESERVE: i64 = 2_000;

    pub fn add(&mut self, made: i64, samples: Vec<Sample>) {
        self.pieces.push_back((made, samples));
        // Never hold more than two seconds, whatever happens.
        if self.pieces.len() > 200 {
            self.pieces.pop_front();
            self.at = 0.0;
        }
    }

    pub fn clear(&mut self) {
        self.pieces.clear();
        self.playing = false;
    }

    /// How long the picture should wait for the sound.
    fn hold(&self) -> i64 {
        (self.extra - Self::TRAIL).clamp(0, Self::HOLD)
    }

    /// Makes samples of which the first will be heard at `heard`. `base` and `delay` say when the
    /// picture made at some moment is due.
    pub fn fill(&mut self, out: &mut [Sample], heard: i64, base: Option<i64>, delay: i64) {
        self.base = base.unwrap_or(self.base);
        // Holding pictures longer gives sound more time as well, so it needs less extra.
        if self.playing {
            self.extra = (self.extra + self.delay - delay).clamp(0, 300_000);
        }
        self.delay = delay;
        self.due = self.base + delay + Self::PICTURE + self.extra;
        let mut speed = self.steer(heard as f64);
        for n in 0..out.len() {
            let was_playing = self.playing;
            let next = self.next(speed);
            if let Some(value) = next {
                self.last = value;
            }
            let step = if next.is_some() { 0.01 } else { -0.01 };
            self.volume = (self.volume + step).clamp(0.0, 1.0);
            out[n] = self.last.map(|v| v * self.volume);
            if was_playing && !self.playing && self.pieces.is_empty() {
                // Ran dry. Stay further behind from now on.
                let missing = length(out.len() - n - 1);
                if missing > 0 {
                    // At first it only means that we do not know the link yet.
                    self.dry |= self.total > 3 * RATE as usize;
                    self.watched = 0;
                    self.extra = (self.extra + missing + Self::RESERVE).min(300_000);
                }
                speed = None;
            } else if !self.playing && !self.pieces.is_empty() {
                speed = self.steer(heard as f64 + (n + 1) as f64 * 1e6 / RATE as f64);
            }
        }
        if self.playing {
            let left = self.pieces.iter().map(|(_, s)| s.len()).sum::<usize>() - self.at as usize;
            self.spare = if self.watched == 0 { length(left) } else { self.spare.min(length(left)) };
            self.watched += out.len();
            self.total += out.len();
            // Trim what went unused. A little of it only after long, once pieces have come too late.
            if self.watched > RATE as usize * if self.dry && self.spare < 15_000 { 8 } else { 1 } {
                self.watched = 0;
                self.extra = (self.extra - (self.spare - Self::RESERVE).max(0)).max(0);
            }
        }
    }

    /// Compares the next sample with what should be heard at `heard`. Returns how fast to play, or
    /// nothing while it is too early.
    fn steer(&mut self, heard: f64) -> Option<f64> {
        let made = self.pieces.front()?.0;
        // Positive when late.
        let mut off = heard - (made + self.due) as f64 - self.at * 1e6 / RATE as f64;
        if self.playing && off.abs() < Self::FAR {
            self.off += (off - self.off) * 0.05;
            if self.off.abs() > 4_000.0 {
                self.bending = true;
            } else if self.bending && self.off.abs() < 500.0 {
                self.bending = false;
                // Back to playing recorded samples as they are.
                self.at = self.at.floor();
            }
            let bend = (self.off / 200_000.0).clamp(-Self::BEND, Self::BEND);
            return Some(if self.bending { 1.0 + bend } else { 1.0 });
        }
        // Start on time, give or take a millisecond, with the newest piece if even that is late.
        self.playing = false;
        while off >= PIECE_TIME as f64 && self.pieces.len() > 1 {
            self.pieces.pop_front();
            self.at = 0.0;
            off = heard - (self.pieces[0].0 + self.due) as f64;
        }
        if off < -1_000.0 {
            return None;
        }
        if off >= PIECE_TIME as f64 {
            self.extra = (self.extra + off as i64 + Self::RESERVE).min(300_000);
            self.due += off as i64;
        } else {
            self.at = (self.at + off.max(0.0) * RATE as f64 / 1e6).floor().min((PIECE - 1) as f64);
        }
        (self.off, self.bending, self.watched, self.playing) = (0.0, false, 0, true);
        Some(1.0)
    }

    /// The next sample, between two recorded ones.
    fn next(&mut self, speed: Option<f64>) -> Option<Sample> {
        let speed = speed?;
        let (made, samples) = self.pieces.front()?;
        let (whole, part) = (self.at as usize, self.at.fract() as f32);
        let one = samples[whole];
        let two = match samples.get(whole + 1) {
            Some(two) => *two,
            None => self.pieces.get(1).map_or(one, |(_, next)| next[0]),
        };
        let value = [0, 1].map(|c| one[c] + (two[c] - one[c]) * part);
        self.at += speed;
        if self.at >= samples.len() as f64 {
            let end = made + length(samples.len());
            self.at -= samples.len() as f64;
            self.pieces.pop_front();
            // After a gap, or with nothing left, start over in time.
            if self.pieces.front().is_none_or(|(made, _)| (made - end).abs() > 5_000) {
                self.playing = false;
                self.at = 0.0;
            }
        }
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_only_ever_softens() {
        for (volume, wanted) in [(0, 0.0), (50, 0.2), (100, 0.8), (1000, 0.8)] {
            let mut samples = [[0.8, -0.8]; 3];
            soften(&mut samples, volume);
            assert!(samples.iter().all(|[l, r]| (l - wanted).abs() < 1e-6 && *r == -l), "{volume}: {samples:?}");
        }
    }

    #[test]
    fn packets_survive_and_nonsense_is_refused() {
        let packet = write(7, -5, b"now", b"earlier");
        let got = read(&packet).unwrap();
        assert_eq!((got.number, got.made, got.piece, got.before), (7, -5, &b"now"[..], &b"earlier"[..]));
        assert!(read(&packet[..13]).is_none());
        assert!(read(&packet[..15]).is_none(), "shorter than it claims");
    }

    /// The decoder is written in C, and fed by whoever shares.
    #[test]
    fn damaged_sound_does_no_harm() {
        crate::codec::quiet();
        let (mut encoder, mut decoder) = (SoundEncoder::new(128_000).unwrap(), SoundDecoder::new().unwrap());
        for round in 0..20_000 {
            let tone: Vec<Sample> = (0..PIECE).map(|n| [((n * (round % 50 + 1)) as f32 / 40.0).sin() * 0.5; 2]).collect();
            let good = encoder.encode(&tone).unwrap();
            let mut data = write(round as u32, 0, &good, &good).to_vec();
            for _ in 0..rand::random_range(1..8) {
                let at = rand::random_range(0..data.len());
                data[at] = rand::random();
            }
            data.truncate(rand::random_range(0..=data.len()));
            if let Some(got) = read(&data) {
                _ = decoder.decode(got.piece);
                _ = decoder.decode(got.before);
            }
        }
        // And it still works afterwards.
        let quiet = encoder.encode(&[[0.0; 2]; PIECE]).unwrap();
        assert_eq!(decoder.decode(&quiet).unwrap().len(), PIECE);
    }

    #[test]
    fn pieces_keep_their_time() {
        let mut cutter = Cutter::default();
        let mut got = Vec::new();
        // 441 samples at a time, by a sound card that runs 200 ppm slow.
        for n in 0..2000 {
            let time = 1_000_000 + (n as f64 * 441.0 * 1e6 / 48_000.0 * 1.0002) as i64;
            cutter.add(time, &[[0.0; 2]; 441], |made, _| got.push(made));
        }
        let expected = 1_000_000.0 + (got.len() - 1) as f64 * 10_000.0 * 1.0002;
        assert!((*got.last().unwrap() as f64 - expected).abs() < 1000.0);
        assert!(got.windows(2).all(|w| (w[1] - w[0] - 10_000).abs() < 100));
        cutter.add(90_000_000, &[[0.0; 2]; 480], |made, _| got.push(made));
        assert_eq!(got.last(), Some(&90_000_000), "after silence, time starts again");
    }

    /// Plays ten minutes through clocks that disagree by `drift`, with lost pieces and jitter.
    /// Returns the largest distance from the right moment, in microseconds. When that moment itself
    /// moves, sound gets three seconds to follow.
    fn worst_error(drift: f64) -> f64 {
        let mut mixer = Mixer::default();
        let base = 5_000_000_000; // the clocks of the two PCs start at different times
        let (mut sent, mut worst) = (0i64, 0f64);
        let (mut due, mut moved) = (0, 0);
        for step in 0..60_000i64 {
            let now = step * 10_000 + base;
            // Each sample holds the time it was made, so that the output tells what is playing.
            while sent as f64 * 10_000.0 * (1.0 + drift) + 12_000.0 <= (step * 10_000) as f64 {
                let made = sent as f64 * 10_000.0 * (1.0 + drift);
                if sent % 500 != 250 {
                    let samples = (0..PIECE).map(|n| [(made / 1e6 % 64.0) as f32 + n as f32 / 48_000.0; 2]).collect();
                    mixer.add(made as i64, samples);
                }
                sent += 1;
            }
            let mut out = [[0.0; 2]; PIECE];
            let heard = now + 20_000;
            mixer.fill(&mut out, heard, Some(base), 1000);
            if (mixer.due - due).abs() > 1000 {
                (due, moved) = (mixer.due, step);
            }
            if step > moved + 300 && mixer.volume == 1.0 && mixer.playing {
                let playing = out[PIECE - 1][0] as f64;
                let delay = ((heard - base + 10_000) as f64 / 1e6 % 64.0 - playing).rem_euclid(64.0) * 1e6;
                worst = worst.max((delay - (mixer.due - base) as f64).abs());
            }
        }
        worst
    }

    #[test]
    fn the_picture_waits_for_sound_only_if_there_is_any() {
        for sound in [false, true] {
            let mut mixer = Mixer::default();
            for step in 0..500i64 {
                if sound {
                    mixer.add(step * 10_000, vec![[0.1; 2]; PIECE]);
                }
                // Pictures were held for long at first, and then no longer.
                let delay = if step < 200 { 100_000 } else { 0 };
                mixer.fill(&mut [[0.0; 2]; PIECE], step * 10_000 + 50_000, Some(0), delay);
            }
            assert_eq!(mixer.hold() > 0, sound);
        }
    }

    #[test]
    fn sound_stays_in_step_for_ten_minutes() {
        for drift in [0.0, 200e-6, -200e-6] {
            let worst = worst_error(drift);
            assert!(worst < 6_000.0, "{worst} us off with {drift} drift");
        }
    }

    /// Not a test: plays a very quiet tone, as the child process of the one below.
    #[test]
    #[ignore = "plays a tone for another test"]
    fn tone() {
        let Ok(pitch) = std::env::var("BEAM_TONE") else { return };
        let turn = pitch.parse::<f32>().unwrap() * std::f32::consts::TAU / RATE as f32;
        let mut speaker = Speaker::open().unwrap();
        let (begun, mut n) = (Instant::now(), 0u32);
        while begun.elapsed() < Duration::from_secs(8) {
            let fill = |_, out: &mut [Sample]| {
                for sample in out {
                    *sample = [(n as f32 * turn % std::f32::consts::TAU).sin() * 0.004; 2];
                    n += 1;
                }
            };
            speaker.wait();
            speaker.play(|| 0, fill).unwrap();
        }
    }

    /// Starts `tone` below another process, as Discord plays sound from a child of its main one.
    fn play_tone(pitch: u32) -> std::process::Child {
        let test = std::env::current_exe().unwrap();
        std::process::Command::new("cmd")
            .args(["/c", test.to_str().unwrap(), "--exact", "sound::tests::tone", "--ignored"])
            .env("BEAM_TONE", pitch.to_string())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    /// Records, encodes and decodes for a second. Returns how loud each pitch is.
    fn loudness(heard: Heard, pitches: [u32; 2]) -> [f64; 2] {
        let begun = Instant::now();
        let sent = Mutex::new(Vec::new());
        record(
            heard,
            || Some(Quality::BEST),
            || begun.elapsed() < Duration::from_millis(1300),
            |piece| sent.lock().unwrap().push(piece),
        )
        .unwrap();
        let mut decoder = SoundDecoder::new().unwrap();
        let all: Vec<Sample> =
            sent.into_inner().unwrap().iter().flat_map(|p| decoder.decode(read(p).unwrap().piece).unwrap()).collect();
        assert!(all.len() > RATE as usize, "only {} samples", all.len());
        let last = &all[all.len() - RATE as usize..];
        pitches.map(|pitch| {
            let turn = pitch as f64 * std::f64::consts::TAU / RATE as f64;
            let (mut a, mut b) = (0.0, 0.0);
            for (n, sample) in last.iter().enumerate() {
                a += sample[0] as f64 * (n as f64 * turn).cos();
                b += sample[0] as f64 * (n as f64 * turn).sin();
            }
            a.hypot(b) * 2.0 / last.len() as f64
        })
    }

    #[test]
    fn an_excluded_program_stays_out_of_the_stream() {
        let pitches = [1013, 1721];
        let mut players = pitches.map(play_tone);
        // The other tests keep the PC so busy at first that a recording has gaps.
        std::thread::sleep(Duration::from_millis(4000));
        let quiet = players[0].id();
        let without = loudness(Heard::AllExcept(quiet), pitches);
        let only = loudness(Heard::Only(quiet), pitches);
        for player in &mut players {
            player.wait().unwrap();
        }
        println!("without the first: {without:?}, only the first: {only:?}");
        assert!(without[1] > 0.002 && without[0] < without[1] / 100.0, "{without:?}");
        assert!(only[0] > 0.002 && only[1] < only[0] / 100.0, "{only:?}");
    }
}
