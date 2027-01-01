//! Sound from the host to the viewer: cut into short pieces, sent with their time, and played in
//! step with the picture.
use crate::audio::{App, Heard, RATE, Sample, Speaker, Tap, is_playing, root_of};
use crate::cage::CagedSound;
use crate::codec::{SoundDecoder, SoundEncoder};
use crate::event::{Event, Tell};
use crate::telemetry::{micros, now};
use crate::watch::Playout;
use anyhow::Result;
use bytes::Bytes;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;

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

/// Records and encodes until `what` is None. `wanted` tells how, or that nobody listens. Each `place` counts its pieces
/// from another number, so that a viewer who goes from one to the other does not take the new ones for late.
pub fn share(
    place: usize,
    what: impl Fn() -> Option<Audience>,
    wanted: impl Fn() -> Option<Quality>,
    send: impl Fn(Bytes),
    tell: Tell,
) {
    let first = (place as u32) << 31;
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
        if let Err(e) = record(choice, first, &wanted, going_on, &send) {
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

/// The programs that have started this one, one through the other. It ends at one that does not run any more, as Windows
/// does when it records a program with all that it has started.
fn ancestors() -> Vec<u32> {
    let mut parents = HashMap::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Vec::new() };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut entry);
        while more.is_ok() {
            parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            more = Process32NextW(list, &mut entry);
        }
        _ = CloseHandle(list);
    }
    // Windows gives the number of a program that has ended to another one, which then is younger than its child.
    let parent = |child: &u32| parents.get(child).copied().filter(|p| started(*p).is_some_and(|t| Some(t) < started(*child)));
    std::iter::successors(parent(&std::process::id()), parent).collect()
}

/// When this process started, in units of 100 ns. None if it is gone, or Windows does not say.
fn started(pid: u32) -> Option<u64> {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let asked = GetProcessTimes(process, &mut start, &mut end, &mut kernel, &mut user);
        _ = CloseHandle(process);
        asked.ok()?;
    }
    Some((start.dwHighDateTime as u64) << 32 | start.dwLowDateTime as u64)
}

fn record(
    heard: Heard,
    first: u32,
    wanted: impl Fn() -> Option<Quality>,
    mut going_on: impl FnMut() -> bool,
    send: impl Fn(Bytes),
) -> Result<()> {
    // Windows leaves out only one program. Friends get the sounds that we play in another way, or are not meant to. Ours comes
    // first, so that the other one does not have to wait for it.
    let ours = std::process::id();
    let has_ours = match heard {
        Heard::AllExcept(pid) => pid != ours,
        // Like File Explorer, when beam was opened there. What is not in the recording must not be taken out of it.
        Heard::Only(pid) => ancestors().contains(&pid),
    };
    let own = has_ours.then(|| Tap::open(Heard::Only(ours)).ok()).flatten();
    let mut without = own.map(|own| Without { own, minus: Minus::default() });
    let tap = Tap::open(heard)?;
    let Some(mut quality) = wanted() else { return Ok(()) };
    let mut encoder = SoundEncoder::new(quality.bitrate)?;
    let mut poor = Instant::now();
    let mut cutter = Cutter::default();
    let (mut number, mut before) = (first, Bytes::new());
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
        let take = |time: i64, samples: &[Sample]| {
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
        };
        match &mut without {
            Some(without) => without.read(&tap, take)?,
            None => tap.read(take)?,
        }
        result?;
    }
    Ok(())
}

/// Samples, and when the first of them was heard.
type Recorded = (i64, Vec<Sample>);

/// Takes what this program plays out of a recording. Windows makes both recordings from the same samples, so nothing of it
/// is left.
struct Without {
    own: Tap,
    minus: Minus,
}

impl Without {
    fn read(&mut self, tap: &Tap, take: impl FnMut(i64, &[Sample])) -> Result<()> {
        let Self { own, minus } = self;
        tap.read(|time, samples| minus.all.push_back((time, samples.to_vec())))?;
        own.read_now(|time, samples| minus.ours.push_back((time, samples.to_vec())))?;
        minus.go_on(is_playing(), take);
        Ok(())
    }
}

/// One recording less another one. The times that Windows gives them can differ by a piece or two, so it looks for the
/// shift that leaves the least.
#[derive(Default)]
struct Minus {
    all: VecDeque<Recorded>,
    ours: VecDeque<Recorded>,
    /// How many of `all` were given away, and how many were compared.
    given: usize,
    compared: usize,
    /// What each shift has left lately, and the best one. None until there was something to hear.
    left: [f64; Self::SHIFTS],
    shift: Option<usize>,
}

impl Minus {
    const SHIFTS: usize = 5;
    /// What is this much newer has to be there soon after, or is not coming.
    const PATIENCE: i64 = 5 * PIECE_TIME;

    /// `playing` says that there may be something of ours in it, for which it is worth waiting a moment.
    fn go_on(&mut self, playing: bool, mut take: impl FnMut(i64, &[Sample])) {
        let newest = self.all.back().map_or(0, |(time, _)| *time);
        while let Some((time, _)) = self.all.get(self.compared) {
            let whole =
                self.ours.back().is_some_and(|(t, _)| *t >= time + (Self::SHIFTS as i64 / 2) * PIECE_TIME - PIECE_TIME / 2);
            if !whole && playing && newest - time < Self::PATIENCE {
                break;
            }
            self.compare(self.compared);
            self.compared += 1;
        }
        while let Some((time, samples)) = self.all.get(self.given) {
            let ours = self.shift.and_then(|shift| self.beside(*time, shift));
            let wait = if self.shift.is_none() { self.given >= self.compared } else { ours.is_none() };
            if wait && playing && newest - time < Self::PATIENCE {
                break;
            }
            match ours {
                Some(ours) => take(*time, &less(samples, ours).collect::<Vec<_>>()),
                None => take(*time, samples),
            }
            self.given += 1;
        }
        let done = self.given.min(self.compared);
        self.all.drain(..done);
        (self.given, self.compared) = (self.given - done, self.compared - done);
        let oldest = self.all.front().map_or(newest, |(time, _)| *time) - Self::PATIENCE;
        while self.ours.front().is_some_and(|(time, _)| *time < oldest) {
            self.ours.pop_front();
        }
    }

    /// Ours that belongs to this time after a shift.
    fn beside(&self, time: i64, shift: usize) -> Option<&[Sample]> {
        let time = time + (shift as i64 - Self::SHIFTS as i64 / 2) * PIECE_TIME;
        let found = self.ours.iter().find(|(t, _)| (*t - time).abs() <= PIECE_TIME / 2)?;
        Some(&found.1)
    }

    fn compare(&mut self, at: usize) {
        /// How much of the past counts.
        const KEEP: f64 = 0.95;
        let (time, samples) = &self.all[at];
        let beside: Vec<_> = (0..Self::SHIFTS).filter_map(|shift| self.beside(*time, shift)).collect();
        if beside.len() < Self::SHIFTS || beside.iter().all(|ours| ours.iter().flatten().all(|v| *v == 0.0)) {
            return;
        }
        let power = |ours: &&[Sample]| less(samples, ours).flatten().map(|v| (v as f64).powi(2)).sum::<f64>();
        let left: Vec<f64> = beside.iter().map(power).collect();
        let heard: Vec<bool> = beside.iter().map(|ours| ours.iter().flatten().any(|v| *v != 0.0)).collect();
        self.left.iter_mut().zip(left).for_each(|(all, now)| *all = *all * KEEP + now);
        let best = (0..Self::SHIFTS).min_by(|a, b| self.left[*a].total_cmp(&self.left[*b]));
        // Silence says nothing about where the sound is.
        self.shift = best.filter(|best| heard[*best]).or(self.shift);
    }
}

/// What is left of some samples without others.
fn less(all: &[Sample], ours: &[Sample]) -> impl Iterator<Item = Sample> {
    let ours = ours.iter().chain(std::iter::repeat(&[0.0; 2]));
    all.iter().zip(ours).map(|(a, o)| [a[0] - o[0], a[1] - o[1]])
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

/// Decodes in this process or in one that is locked down. What is shared and the soundboard play at the same time.
enum Decoding {
    Here([SoundDecoder; 2]),
    Caged(CagedSound),
}

impl Decoding {
    fn new(caged: bool) -> Result<Self> {
        Ok(if caged { Self::Caged(CagedSound::new()?) } else { Self::Here([SoundDecoder::new()?, SoundDecoder::new()?]) })
    }

    fn decode(&mut self, which: usize, data: &[u8]) -> Result<Vec<Sample>> {
        match self {
            Self::Here(decoders) => decoders[which].decode(data),
            Self::Caged(decoder) => decoder.decode_with(which, data),
        }
    }
}

/// Marks the number of a piece from the soundboard. The highest bit tells the two places of a share apart.
const OF_CLIP: u32 = 1 << 30;
/// How many pieces a clip can have at most, so that each starts with another number.
const CLIP_PIECES: u32 = 1 << 10;

/// The pieces of a clip, ready to be sent: this piece and the one before it, or only this one.
pub fn write_clip(turn: u32, at: usize, made: i64, pieces: &[Bytes]) -> [Bytes; 2] {
    let number = clip_number(turn) + at as u32;
    let before = at.checked_sub(1).map_or(&[][..], |b| &pieces[b]);
    [write(number, made, &pieces[at], before), write(number, made, &pieces[at], &[])]
}

fn clip_number(turn: u32) -> u32 {
    OF_CLIP | (turn.wrapping_mul(CLIP_PIECES) & (OF_CLIP - 1))
}

/// How somebody who watches hears the soundboard.
pub struct Ear {
    pub muted: AtomicBool,
    /// From 0 to 100.
    pub volume: AtomicU32,
    /// The clip that was cut off last. What still comes of it is not played.
    cut: AtomicU32,
}

impl Default for Ear {
    fn default() -> Self {
        Self { muted: false.into(), volume: 100.into(), cut: 0.into() }
    }
}

impl Ear {
    pub fn cut(&self, turn: u32) {
        self.cut.store(clip_number(turn) + CLIP_PIECES - 1, Relaxed);
    }
}

/// One of the two things that play at the same time.
#[derive(Default)]
struct Voice {
    mixer: Mixer,
    last: u32,
}

impl Voice {
    fn hear(&mut self, packet: Received, mut decode: impl FnMut(&[u8]) -> Result<Vec<Sample>>) {
        // Far behind means that the host started counting anew.
        if packet.number <= self.last && self.last - packet.number < 50 {
            return;
        }
        if packet.number == self.last.wrapping_add(2)
            && !packet.before.is_empty()
            && let Ok(samples) = decode(packet.before)
        {
            self.mixer.add(packet.made - PIECE_TIME, samples);
        }
        if let Ok(samples) = decode(packet.piece) {
            self.mixer.add(packet.made, samples);
        }
        self.last = packet.number;
    }
}

/// Ears hear 0 to 100 as even steps like this.
pub fn soften(samples: &mut [Sample], volume: u32) {
    if volume < 100 {
        let loud = (volume as f32 / 100.0).powi(2);
        samples.iter_mut().flatten().for_each(|s| *s *= loud);
    }
}

/// Plays what arrives until the sender is gone.
pub fn play(
    packets: Receiver<Bytes>,
    playout: Arc<Mutex<Playout>>,
    muted: Arc<AtomicBool>,
    volume: Arc<AtomicU32>,
    clips: Arc<Ear>,
    caged: bool,
) {
    let mut speaker = Speaker::open().ok();
    let (mut main, mut board, mut mix) = (Voice::default(), Voice::default(), Vec::new());
    let mut cut = 0;
    _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    let Ok(mut decoder) = Decoding::new(caged) else { return };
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
            if packet.number & OF_CLIP == 0 {
                playout.lock().unwrap().heard(packet.made, micros(now()));
                main.hear(packet, |data| decoder.decode(0, data));
            } else if clips.cut.load(Relaxed).wrapping_sub(packet.number) >= CLIP_PIECES {
                board.hear(packet, |data| decoder.decode(1, data));
            }
        }
        if std::mem::replace(&mut cut, clips.cut.load(Relaxed)) != cut {
            board.mixer.clear();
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
            main.mixer.clear();
            board.mixer.clear();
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
                main.mixer.fill(samples, time, base, delay);
                mix.clear();
                mix.resize(samples.len(), [0.0; 2]);
                board.mixer.fill(&mut mix, time, base, delay);
                let muted = muted.load(Relaxed);
                playout.lock().unwrap().hold = if muted { 0 } else { main.mixer.hold() };
                let volume = volume.load(Relaxed);
                if muted {
                    samples.fill([0.0; 2]);
                } else {
                    soften(samples, volume);
                    if !clips.muted.load(Relaxed) {
                        soften(&mut mix, clips.volume.load(Relaxed));
                        let both = samples.iter_mut().zip(&mix);
                        both.for_each(|(s, m)| *s = [s[0] + m[0], s[1] + m[1]].map(|v| v.clamp(-1.0, 1.0)));
                    }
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
        if self.pieces.is_empty() && !self.playing && self.volume == 0.0 {
            out.fill(self.last.map(|v| v * self.volume));
            return;
        }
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
pub mod tests {
    use super::*;
    use std::sync::MutexGuard;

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
    fn what_we_play_is_taken_out_whatever_the_shift() {
        let noise = |seed: u32| (seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223) >> 12) as f32 / (1 << 20) as f32 - 0.5;
        // Ours starts after a while, and something else plays all the time.
        let ours = |n: i64| if n < 40 * PIECE as i64 { 0.0 } else { noise(n as u32) };
        let others = |n: i64| noise(n as u32 ^ 0x5555_5555) * 0.7;
        let piece = |at: i64, sound: &dyn Fn(i64) -> f32| {
            (0..PIECE as i64).map(|n| [sound(at * PIECE as i64 + n); 2]).collect::<Vec<Sample>>()
        };
        for shift in -2..=2 {
            let (mut minus, mut got, mut most) = (Minus::default(), Vec::new(), 0);
            for at in 0..200i64 {
                minus.all.push_back((at * PIECE_TIME, piece(at, &|n| ours(n) + others(n))));
                minus.ours.push_back((at * PIECE_TIME + 900, piece(at - shift, &ours)));
                minus.go_on(true, |time, samples| got.push((time, samples.to_vec())));
                most = most.max(if at > 60 { at + 1 - got.len() as i64 } else { 0 });
            }
            // Only what has to be waited for is.
            assert_eq!(most, shift.max(0), "{shift}");
            for (at, (time, samples)) in got.iter().enumerate() {
                assert_eq!(*time, at as i64 * PIECE_TIME);
                let wanted = piece(at as i64, &others);
                let off = samples.iter().zip(wanted).map(|(a, b)| (a[0] - b[0]).abs()).fold(0.0, f32::max);
                assert!(off < 1e-6, "{shift}, piece {at}: {off}");
            }
        }
        // Without anything of ours, nothing waits and nothing changes.
        let (mut minus, mut got) = (Minus::default(), 0);
        for at in 0..50 {
            minus.all.push_back((at * PIECE_TIME, vec![[0.5; 2]; PIECE]));
            minus.go_on(false, |_, samples| got += (samples == [[0.5; 2]; PIECE]) as i64);
            assert_eq!((got, minus.all.len()), (at + 1, 0));
        }
        // It gives up on ours if it does not come.
        minus.all.extend((50..60).map(|at| (at * PIECE_TIME, vec![[0.5; 2]; PIECE])));
        minus.go_on(true, |_, _| got += 1);
        assert_eq!(got, 55);
    }

    #[test]
    fn the_soundboard_has_numbers_of_its_own() {
        let pieces: Vec<Bytes> = [&b"a"[..], b"b", b"c"].map(Bytes::from_static).into();
        let [both, alone] = write_clip(1, 2, 5, &pieces);
        let (both, alone) = (read(&both).unwrap(), read(&alone).unwrap());
        assert_eq!((both.piece, both.before, alone.before, both.made), (&b"c"[..], &b"b"[..], &b""[..], 5));
        assert_eq!(both.number & OF_CLIP, OF_CLIP);
        assert!(read(&write_clip(2, 0, 0, &pieces)[0]).unwrap().number > both.number + 900);
        // Whatever is still under way of the one that was cut off, and nothing of others.
        let ear = Ear::default();
        let is_cut = |turn, at| {
            let number = clip_number(turn) + at;
            ear.cut.load(Relaxed).wrapping_sub(number) < CLIP_PIECES
        };
        assert!(!is_cut(1, 0));
        ear.cut(2);
        assert_eq!([is_cut(1, 999), is_cut(2, 0), is_cut(2, 999), is_cut(3, 0)], [false, true, true, false]);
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

    #[test]
    fn an_empty_mixer_finishes_fading_and_keeps_time() {
        let mut mixer = Mixer::default();
        mixer.add(0, vec![[1.0, -1.0]; PIECE]);
        // Run dry with a millisecond left to fill. The fade continues in the next write.
        let mut out = [[0.0; 2]; PIECE + 48];
        mixer.fill(&mut out, Mixer::PICTURE, Some(0), 0);
        assert_eq!(out[PIECE - 1], [1.0, -1.0]);
        assert!(!mixer.playing && mixer.pieces.is_empty());
        assert_eq!(mixer.extra, 1_000 + Mixer::RESERVE);
        mixer.fill(&mut out, 0, None, 0);
        assert!((out[0][0] - 0.51).abs() < 1e-5 && out[0][1] == -out[0][0]);
        assert_eq!(mixer.volume, 0.0);

        out.fill([1.0; 2]);
        mixer.fill(&mut out, 11_000, Some(5_000), 14_000);
        let silence = [0.0, -0.0].map(f32::to_bits);
        assert!(out.iter().all(|s| s.map(f32::to_bits) == silence));
        assert_eq!((mixer.base, mixer.delay, mixer.due), (5_000, 14_000, 11_000));
        assert_eq!((mixer.extra, mixer.watched, mixer.total), (1_000 + Mixer::RESERVE, 0, 0));
    }

    #[test]
    fn a_piece_after_a_gap_can_start_partway_through_a_write() {
        let mut mixer = Mixer::default();
        let mut out = [[0.0; 2]; PIECE];
        mixer.add(0, vec![[1.0; 2]; PIECE]);
        mixer.fill(&mut out, Mixer::PICTURE, Some(0), 0);
        mixer.fill(&mut out, Mixer::PICTURE + PIECE_TIME, None, 0);
        mixer.fill(&mut out, Mixer::PICTURE + 2 * PIECE_TIME, None, 0);
        mixer.add(35_000, vec![[-1.0, 1.0]; PIECE]);
        // The piece is due in 5 ms. Playback may start 1 ms early.
        mixer.fill(&mut out, Mixer::PICTURE + 30_000, None, 0);
        assert_eq!(out[..192], [[0.0; 2]; 192]);
        assert_eq!(out[192], [-0.01, 0.01]);
        assert_eq!(out[PIECE - 1], [-1.0, 1.0]);
        assert!(mixer.playing);
        assert_eq!(mixer.at, (PIECE - 192) as f64);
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
        // Until the test that has started this one has heard enough, or is gone.
        let listening = std::thread::spawn(|| std::io::Read::read(&mut std::io::stdin(), &mut [0]));
        let mut n = 0u32;
        while !listening.is_finished() {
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
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    /// What one test plays disturbs what another one records, so they take turns.
    pub fn my_turn() -> MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        TURN.lock().unwrap_or_else(|failed| failed.into_inner())
    }

    /// Records, encodes and decodes for a second. Returns how loud each pitch is.
    fn loudness(heard: Heard, pitches: [u32; 2]) -> [f64; 2] {
        let begun = Instant::now();
        let sent = Mutex::new(Vec::new());
        record(
            heard,
            0,
            || Some(Quality::BEST),
            || begun.elapsed() < Duration::from_millis(1300),
            |piece| sent.lock().unwrap().push(piece),
        )
        .unwrap();
        let mut decoder = SoundDecoder::new().unwrap();
        let all: Vec<Sample> =
            sent.into_inner().unwrap().iter().flat_map(|p| decoder.decode(read(p).unwrap().piece).unwrap()).collect();
        if all.len() <= RATE as usize {
            // The PC was too busy to record, which is no result.
            return [f64::NAN; 2];
        }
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

    /// The other tests play sounds as well, and keep the PC so busy that some of ours slips through. That spoils one
    /// recording, but a fault spoils each of them.
    fn at_best(heard: Heard, pitches: [u32; 2], good: impl Fn([f64; 2]) -> bool) -> [f64; 2] {
        let mut all = (0..3).map(|_| loudness(heard, pitches));
        let first = all.next().unwrap();
        if good(first) { first } else { all.find(|l| good(*l)).unwrap_or(first) }
    }

    /// A friend would hear a sound of the soundboard twice, or one that is only for us.
    #[test]
    fn our_own_sounds_stay_out_of_a_shared_monitor() {
        let _turn = my_turn();
        let pitches = [1307, 2203];
        let mut other = play_tone(pitches[1]);
        std::thread::sleep(Duration::from_millis(3000));
        let samples =
            (0..RATE * 10).map(|n| [(n as f32 * pitches[0] as f32 * std::f32::consts::TAU / RATE as f32).sin() * 0.5; 2]);
        // As quiet as the other tone.
        let ours = crate::clip::play(samples.collect(), Arc::new(9.into()));
        std::thread::sleep(Duration::from_millis(300));
        // As loud as below if nobody takes it out.
        let without_a_third = at_best(Heard::AllExcept(other.id()), pitches, |l| l[0] < 0.004 / 1000.0);
        assert!(!ours.is_over());
        // It is there if nobody takes it out.
        let alone = at_best(Heard::Only(std::process::id()), pitches, |l| l[0] > 0.002);
        drop(ours);
        // Closes its input, which ends it.
        other.wait().unwrap();
        assert!(alone[0] > 0.002 && without_a_third[0] < alone[0] / 1000.0, "{without_a_third:?}, {alone:?}");
    }

    /// A friend would hear themselves if we share a window of File Explorer, because that has usually started us.
    #[test]
    fn our_own_sounds_stay_out_of_what_has_started_us() {
        let _turn = my_turn();
        // Whatever runs the tests is still there, because it waits for them.
        let parent = ancestors()[0];
        let pitches = [1409; 2];
        // As in the tests around this one, which keep the PC busy at first.
        std::thread::sleep(Duration::from_millis(3000));
        let samples =
            (0..RATE * 10).map(|n| [(n as f32 * pitches[0] as f32 * std::f32::consts::TAU / RATE as f32).sin() * 0.5; 2]);
        let ours = crate::clip::play(samples.collect(), Arc::new(9.into()));
        std::thread::sleep(Duration::from_millis(300));
        let shared = at_best(Heard::Only(parent), pitches, |l| l[0] < 0.004 / 1000.0);
        let alone = at_best(Heard::Only(std::process::id()), pitches, |l| l[0] > 0.002);
        assert!(!ours.is_over());
        assert!(alone[0] > 0.002 && shared[0] < alone[0] / 1000.0, "{shared:?}, {alone:?}");
    }

    #[test]
    fn only_those_who_have_started_us_are_ancestors() {
        let mut child =
            std::process::Command::new("cmd").args(["/c", "pause"]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        let all = ancestors();
        assert!(!all.is_empty() && !all.contains(&child.id()) && !all.contains(&std::process::id()), "{all:?}");
        assert!(started(std::process::id()) < started(child.id()));
        _ = child.kill();
        _ = child.wait();
    }

    #[test]
    fn an_excluded_program_stays_out_of_the_stream() {
        let _turn = my_turn();
        let pitches = [1013, 1721];
        let mut players = pitches.map(play_tone);
        // The other tests keep the PC so busy at first that a recording has gaps.
        std::thread::sleep(Duration::from_millis(4000));
        let quiet = players[0].id();
        let without = at_best(Heard::AllExcept(quiet), pitches, |l| l[1] > 0.002 && l[0] < l[1] / 100.0);
        let only = at_best(Heard::Only(quiet), pitches, |l| l[0] > 0.002 && l[1] < l[0] / 100.0);
        for player in &mut players {
            player.wait().unwrap();
        }
        assert!(without[1] > 0.002 && without[0] < without[1] / 100.0, "{without:?}");
        assert!(only[0] > 0.002 && only[1] < only[0] / 100.0, "{only:?}");
    }
}
