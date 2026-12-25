//! Short sounds for the soundboard. Each is kept and sent as Opus, so that nobody else ever has to read a sound file.
use crate::audio::{RATE, Sample, Speaker};
use crate::cage::CagedSound;
use crate::codec::{SoundDecoder, SoundEncoder};
use crate::sound::{PIECE, soften};
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use sha2::{Digest, Sha256};
use std::ffi::c_void;
use std::fmt::{Display, Formatter};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use windows::core::HRESULT;

/// The longest one that anybody hears.
pub const LONGEST: Duration = Duration::from_secs(10);
/// The longest file to cut one from.
pub const LONGEST_FILE: Duration = Duration::from_secs(60);
/// The shortest one, which is still more than a click.
pub const SHORTEST: Duration = Duration::from_millis(100);
/// How many letters its name may have.
pub const LONGEST_NAME: usize = 24;
/// How many bytes one may have.
pub const HEAVIEST: usize = 200 << 10;

const MOST: usize = LONGEST.as_millis() as usize / 10;
const BITRATE: u32 = 80_000;
/// The largest piece that Opus makes.
const LARGEST: usize = 1275;
/// The first byte of each. Another one would mean another way to keep them.
const KIND: u8 = 1;

/// What people can put on a button. It is all that others can send, because a sign says more than it should.
pub const SIGNS: [&str; 32] = [
    "🔔", "📢", "👏", "🥁", "🎺", "🎉", "😂", "😱", "😴", "🤯", "👀", "🔥", "❄️", "⚡", "💥", "🏆", "🥇", "🎯", "🐐", "🐔", "🦆",
    "🐸", "🐱", "👻", "🚀", "🚨", "⏰", "🍕", "☕", "🎻", "🪗", "💸",
];

/// What a sound is called, and its sign.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Label {
    pub name: String,
    pub sign: String,
}

impl Label {
    /// Keeps only what may stand on a button, whoever it is from.
    pub fn new(name: &str, sign: &str) -> Self {
        let fine =
            |c: &char| !c.is_control() && !matches!(*c as u32, 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x206f | 0xfeff);
        let name = name.chars().filter(fine).take(LONGEST_NAME).collect::<String>().trim().to_string();
        let sign = SIGNS.into_iter().find(|s| *s == sign).unwrap_or(SIGNS[5]).to_string();
        Self { name, sign }
    }
}

/// Why no sound can be made from a file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unfit {
    NoSound,
    TooLong(Duration),
}

impl std::error::Error for Unfit {}

impl Display for Unfit {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        match self {
            Self::NoSound => f.write_str("there is no sound in this file"),
            Self::TooLong(_) => write!(f, "this file is longer than {} seconds", LONGEST_FILE.as_secs()),
        }
    }
}

/// One sound, in pieces of 10 ms, as loud as all others.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pieces: Arc<[Bytes]>,
}

impl Clip {
    /// Cuts off what is too long.
    pub fn new(samples: &[Sample]) -> Result<Self> {
        let mut samples = samples[..samples.len().min(MOST * PIECE)].to_vec();
        ensure!(even(&mut samples), Unfit::NoSound);
        samples.resize(samples.len().next_multiple_of(PIECE), [0.0; 2]);
        let mut encoder = SoundEncoder::new(BITRATE)?;
        let pieces = samples.chunks(PIECE).map(|piece| encoder.encode(piece)).collect::<Result<_>>()?;
        Ok(Self { pieces })
    }

    /// Makes a new one from what somebody else has sent, in a process that is locked down. So it is as loud as ours, and
    /// nothing of theirs is passed on.
    pub fn from_stranger(bytes: &[u8]) -> Result<Self> {
        let theirs = Self::from_bytes(bytes)?;
        let mut decoder = CagedSound::new()?;
        let samples = theirs.pieces.iter().map(|p| decoder.decode(p)).collect::<Result<Vec<_>>>()?;
        Self::new(&samples.concat())
    }

    pub fn pieces(&self) -> &[Bytes] {
        &self.pieces
    }

    pub fn length(&self) -> Duration {
        Duration::from_millis(10) * self.pieces.len() as u32
    }

    /// Only for those that this PC has made.
    pub fn samples(&self) -> Result<Vec<Sample>> {
        let mut decoder = SoundDecoder::new()?;
        Ok(self.pieces.iter().map(|p| decoder.decode(p)).collect::<Result<Vec<_>>>()?.concat())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![KIND];
        for piece in self.pieces.iter() {
            out.extend((piece.len() as u16).to_be_bytes());
            out.extend(piece);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let (&kind, mut rest) = bytes.split_first().context("an empty sound")?;
        ensure!(kind == KIND && bytes.len() <= HEAVIEST, "not a sound of ours");
        let mut pieces = Vec::new();
        while !rest.is_empty() {
            let (size, more) = rest.split_first_chunk().context("half a sound")?;
            let size = u16::from_be_bytes(*size) as usize;
            ensure!((1..=LARGEST).contains(&size) && pieces.len() < MOST, "a sound that is too long");
            let (piece, more) = more.split_at_checked(size).context("half a sound")?;
            pieces.push(Bytes::copy_from_slice(piece));
            rest = more;
        }
        ensure!(!pieces.is_empty(), "an empty sound");
        Ok(Self { pieces: pieces.into() })
    }
}

/// Stands for exactly these bytes, so that a yes counts for them and nothing else.
pub fn print(bytes: &[u8]) -> String {
    crate::friends::to_hex(&Sha256::new_with_prefix(b"beam sound").chain_update(bytes).finalize()[..16])
}

/// Brings all sounds to about the same volume, without a click at either end. False if there is nothing to hear.
fn even(samples: &mut [Sample]) -> bool {
    /// How loud the loudest part is, on average.
    const LOUD: f32 = 0.13;
    const PEAK: f32 = 0.9;
    /// More would only bring out the noise.
    const MOST: f32 = 10.0;
    const FADE: usize = 240;
    samples.iter_mut().flatten().for_each(|v| *v = if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 });
    let peak = samples.iter().flatten().fold(0.0f32, |most, v| most.max(v.abs()));
    if peak < 0.003 {
        return false;
    }
    let power = |part: &[Sample]| part.iter().flatten().map(|v| v * v).sum::<f32>() / (2 * part.len()) as f32;
    // A short one is measured as if silence followed.
    let part = RATE as usize / 5;
    let loudest = samples.chunks(part).map(|c| power(c) * c.len() as f32 / part as f32).fold(0.0, f32::max).sqrt();
    let gain = (LOUD / loudest).min(PEAK / peak).min(MOST);
    let count = samples.len();
    for (n, sample) in samples.iter_mut().enumerate() {
        let edge = (n.min(count - 1 - n) as f32 / FADE as f32).min(1.0);
        sample.iter_mut().for_each(|v| *v *= gain * edge);
    }
    true
}

/// Plays samples on this PC only.
pub struct Playing {
    stop: Arc<AtomicBool>,
    /// How many samples were handed to the speakers. `OVER` when it has ended.
    at: Arc<AtomicU32>,
}

const OVER: u32 = u32::MAX;

/// `volume` goes from 0 to 100, and may change meanwhile.
pub fn play(samples: Vec<Sample>, volume: Arc<AtomicU32>) -> Playing {
    let (stop, at) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
    std::thread::spawn({
        let (stop, at) = (stop.clone(), at.clone());
        move || {
            _ = play_on(&samples, &volume, &stop, &at);
            at.store(OVER, Relaxed);
        }
    });
    Playing { stop, at }
}

fn play_on(samples: &[Sample], volume: &AtomicU32, stop: &AtomicBool, at: &AtomicU32) -> Result<()> {
    let mut speaker = Speaker::open()?;
    // Some more, so that the end gets out of the speakers.
    let (mut now, end) = (0, samples.len() + RATE as usize / 20);
    let mut fade = 1.0f32;
    while now < end && fade > 0.0 {
        speaker.wait();
        let stop = stop.load(Relaxed);
        speaker.play(
            || 0,
            |_, out| {
                for (n, sample) in out.iter_mut().enumerate() {
                    if stop {
                        fade = (fade - 0.005).max(0.0);
                    }
                    *sample = samples.get(now + n).copied().unwrap_or_default().map(|v| v * fade);
                }
                now += out.len();
                soften(out, volume.load(Relaxed));
            },
        )?;
        at.store(now as u32, Relaxed);
    }
    Ok(())
}

impl Playing {
    pub fn is_over(&self) -> bool {
        self.at.load(Relaxed) == OVER
    }

    /// How much of it was heard, about.
    pub fn at(&self) -> Duration {
        Duration::from_micros(self.at.load(Relaxed) as u64 * 1_000_000 / RATE as u64)
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

/// The sound of a file, before somebody cuts a part from it.
pub struct Tape {
    samples: Vec<Sample>,
}

impl Tape {
    /// Reads whatever Windows can play. Only for files that the user has chosen.
    pub fn open(file: &Path) -> Result<Self> {
        let samples = windows_reads(file)?;
        ensure!(samples.iter().flatten().any(|v| v.abs() > 0.003), Unfit::NoSound);
        Ok(Self { samples })
    }

    pub fn of(samples: Vec<Sample>) -> Self {
        Self { samples }
    }

    pub fn length(&self) -> Duration {
        Duration::from_micros(self.samples.len() as u64 * 1_000_000 / RATE as u64)
    }

    /// How loud each of so many equal parts is, with 1 for the loudest.
    pub fn peaks(&self, parts: usize) -> Vec<f32> {
        let size = (self.samples.len() / parts).max(1);
        let peak = |part: &[Sample]| part.iter().flatten().fold(0.0f32, |most, v| most.max(v.abs()));
        let peaks: Vec<f32> = self.samples.chunks(size).take(parts).map(peak).collect();
        let most = peaks.iter().fold(0.001f32, |most, p| most.max(*p));
        peaks.iter().map(|p| p / most).collect()
    }

    pub fn cut(&self, from: Duration, to: Duration) -> Result<Clip> {
        let at = |time: Duration| ((time.as_micros() as u64 * RATE as u64 / 1_000_000) as usize).min(self.samples.len());
        Clip::new(&self.samples[at(from).min(at(to))..at(to)])
    }
}

/// Media Foundation is a part of Windows that some editions do not have. Then beam still has to start.
struct Media {
    reader: MakeReader,
    kind: MakeKind,
}

type MakeReader = unsafe extern "system" fn(*const u16, *mut c_void, *mut *mut c_void) -> HRESULT;
type MakeKind = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
/// What Windows calls something it has found by its name.
type Found = unsafe extern "system" fn() -> isize;

impl Media {
    fn get() -> Option<&'static Self> {
        use windows::Win32::System::LibraryLoader::*;
        use windows::core::{s, w};
        static MEDIA: OnceLock<Option<Media>> = OnceLock::new();
        let load = || unsafe {
            crate::capture::com();
            let load = |name| LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok();
            let (plat, read) = (load(w!("mfplat.dll"))?, load(w!("mfreadwrite.dll"))?);
            let start = GetProcAddress(plat, s!("MFStartup"))?;
            let start: unsafe extern "system" fn(u32, u32) -> HRESULT = std::mem::transmute(start);
            // The version that it is for, and that no network is needed.
            start(0x0002_0070, 1).ok().ok()?;
            let reader = GetProcAddress(read, s!("MFCreateSourceReaderFromURL"))?;
            let kind = GetProcAddress(plat, s!("MFCreateMediaType"))?;
            Some(Media {
                reader: std::mem::transmute::<Found, MakeReader>(reader),
                kind: std::mem::transmute::<Found, MakeKind>(kind),
            })
        };
        MEDIA.get_or_init(load).as_ref()
    }
}

fn windows_reads(file: &Path) -> Result<Vec<Sample>> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::core::Interface;
    ensure!(file.is_file(), Unfit::NoSound);
    let media = Media::get().context("this Windows cannot read sound files, because it has no Media Foundation")?;
    let path: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    let no_sound = |_| Unfit::NoSound;
    unsafe {
        let (mut reader, mut wanted) = (std::ptr::null_mut(), std::ptr::null_mut());
        (media.reader)(path.as_ptr(), std::ptr::null_mut(), &mut reader).ok().map_err(no_sound)?;
        let reader = IMFSourceReader::from_raw(reader);
        (media.kind)(&mut wanted).ok()?;
        let wanted = IMFMediaType::from_raw(wanted);
        let first = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false).map_err(no_sound)?;
        reader.SetStreamSelection(first, true).map_err(no_sound)?;
        if let Ok(length) = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
            && let Ok(length) = u64::try_from(&length)
        {
            let length = Duration::from_micros(length / 10);
            ensure!(length <= LONGEST_FILE + Duration::from_millis(500), Unfit::TooLong(length));
        }
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
        reader.SetCurrentMediaType(first, None, &wanted).map_err(no_sound)?;
        let is = reader.GetCurrentMediaType(first)?;
        let (rate, channels) =
            (is.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?, is.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? as usize);
        ensure!((4000..=400_000).contains(&rate) && (1..=16).contains(&channels), Unfit::NoSound);
        let most = (LONGEST_FILE.as_secs() + 1) as usize * rate as usize;
        let mut samples: Vec<Sample> = Vec::new();
        loop {
            let (mut flags, mut sample) = (0, None);
            reader.ReadSample(first, 0, None, Some(&mut flags), None, Some(&mut sample)).map_err(no_sound)?;
            if let Some(sample) = sample {
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut data, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut data, None, Some(&mut length))?;
                let bytes = std::slice::from_raw_parts(data, length as usize);
                let values: Vec<f32> = bytes.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
                buffer.Unlock()?;
                // The first two are left and right, wherever there are more.
                samples.extend(values.chunks_exact(channels).map(|c| [c[0], c[1.min(channels - 1)]]));
            }
            if samples.len() > most {
                bail!(Unfit::TooLong(LONGEST_FILE));
            }
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 {
                break;
            }
        }
        samples.iter_mut().flatten().for_each(|v| *v = if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 });
        Ok(resample(&samples, rate))
    }
}

/// From another rate to ours. Each sample is a mix of its neighbours, so that nothing is added that was not there.
fn resample(samples: &[Sample], rate: u32) -> Vec<Sample> {
    if rate == RATE {
        return samples.to_vec();
    }
    const REACH: f64 = 16.0;
    let step = rate as f64 / RATE as f64;
    // Going down, what is too high for the new rate has to go.
    let wide = step.max(1.0);
    let count = (samples.len() as f64 / step) as usize;
    let weight = |x: f64| {
        let turn = x * std::f64::consts::PI;
        if x == 0.0 { 1.0 } else { turn.sin() / turn * (0.5 + 0.5 * (turn / REACH).cos()) }
    };
    let make = |n: usize| {
        let at = n as f64 * step;
        let (from, to) = ((at - REACH * wide).ceil().max(0.0) as usize, (at + REACH * wide) as usize);
        let (mut sum, mut all) = ([0.0f64; 2], 0.0);
        for (k, sample) in samples.iter().enumerate().take(to + 1).skip(from) {
            let w = weight((k as f64 - at) / wide);
            all += w;
            (sum[0], sum[1]) = (sum[0] + w * sample[0] as f64, sum[1] + w * sample[1] as f64);
        }
        sum.map(|v| if all == 0.0 { 0.0 } else { (v / all) as f32 })
    };
    (0..count).map(make).collect()
}

/// The four that beam brings along, by what they are. They come out of the few lines below, so nobody else has a right to
/// them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Starter {
    Airhorn,
    Applause,
    DrumRoll,
    SadTrombone,
}

impl Starter {
    pub const ALL: [Self; 4] = [Self::Airhorn, Self::Applause, Self::DrumRoll, Self::SadTrombone];

    pub fn sign(self) -> &'static str {
        ["📢", "👏", "🥁", "🎺"][self as usize]
    }

    /// Takes a moment the first time.
    pub fn clip(self) -> Result<Clip> {
        static MADE: [OnceLock<Clip>; 4] = [const { OnceLock::new() }; 4];
        let made = &MADE[self as usize];
        if made.get().is_none() {
            let samples: Vec<Sample> = tones::make(self).into_iter().map(|v| [v; 2]).collect();
            _ = made.set(Clip::new(&resample(&samples, tones::RATE as u32))?);
        }
        made.get().cloned().context("no sound")
    }
}

mod tones {
    use super::Starter;
    use std::f32::consts::TAU;

    pub const RATE: f32 = 24_000.0;

    /// Always the same noise, so that the sounds are always the same.
    struct Noise(u64);

    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 = self.0 * 16807 % 0x7fff_ffff;
            (self.0 as f64 / 1_073_741_823.5 - 1.0) as f32
        }
    }

    /// One turn for each whole number.
    fn saw(turns: f32) -> f32 {
        2.0 * (turns - (turns + 0.5).floor())
    }

    /// Comes and goes within `length` seconds.
    fn swell(time: f32, length: f32, come: f32, go: f32) -> f32 {
        if (0.0..=length).contains(&time) { (time / come).min((length - time) / go).min(1.0) } else { 0.0 }
    }

    /// Takes away what is higher than this.
    fn dull(sound: &mut [f32], pitch: f32) {
        let part = 1.0 - (-TAU * pitch / RATE).exp();
        let mut now = 0.0;
        for value in sound {
            now += part * (*value - now);
            *value = now;
        }
    }

    pub fn make(what: Starter) -> Vec<f32> {
        match what {
            Starter::Airhorn => airhorn(),
            Starter::Applause => applause(),
            Starter::DrumRoll => drum_roll(),
            Starter::SadTrombone => sad_trombone(),
        }
    }

    fn silence(seconds: f32) -> Vec<f32> {
        vec![0.0; (seconds * RATE) as usize]
    }

    /// Two short blasts and a long one, of four horns.
    fn airhorn() -> Vec<f32> {
        let mut out = silence(1.6);
        for (n, value) in out.iter_mut().enumerate() {
            let t = n as f32 / RATE;
            let loud = swell(t, 0.2, 0.012, 0.05) + swell(t - 0.27, 0.13, 0.012, 0.05) + swell(t - 0.45, 1.1, 0.012, 0.18);
            let bend = 1.0 + 0.012 * (-(t % 0.45) * 30.0).exp();
            let horns = [(466.0, 1.0), (470.0, 1.0), (587.0, 0.8), (702.0, 0.5)];
            *value = loud * horns.iter().map(|(pitch, part)| part * saw(t * pitch * bend)).sum::<f32>();
        }
        dull(&mut out, 2100.0);
        dull(&mut out, 3200.0);
        out
    }

    /// 420 claps, most of them in the middle.
    fn applause() -> Vec<f32> {
        let (mut out, mut noise) = (silence(2.7), Noise(7));
        let length = out.len() as f32 / RATE;
        for _ in 0..420 {
            let t = noise.next().abs() * length;
            let loud = (t / 0.35).min(1.0) * ((length - t) / 1.1).min(1.0) * (0.35 + 0.65 * noise.next().abs());
            let ring = RATE * (0.006 + 0.006 * noise.next().abs());
            for (n, value) in out.iter_mut().skip((t * RATE) as usize).take((ring * 5.0) as usize).enumerate() {
                *value += loud * noise.next() * (-(n as f32) / ring).exp();
            }
        }
        let mut low = out.clone();
        dull(&mut low, 700.0);
        out.iter_mut().zip(low).for_each(|(value, low)| *value -= low);
        dull(&mut out, 2600.0);
        out
    }

    /// Faster than anybody can count, then one hit and a cymbal.
    fn drum_roll() -> Vec<f32> {
        let (mut out, mut noise) = (silence(2.7), Noise(7));
        let mut hit = |at: f32, loud: f32, ring: f32| {
            for (n, value) in out.iter_mut().skip((at * RATE) as usize).take((RATE * ring * 6.0) as usize).enumerate() {
                let u = n as f32 / RATE;
                *value += loud * (0.7 * noise.next() * (-u / ring).exp() + 0.6 * (TAU * 185.0 * u).sin() * (-u / 0.05).exp());
            }
        };
        for n in 0..43 {
            let at = n as f32 * 0.046;
            hit(at, (0.18 + 0.5 * (at / 1.95).powf(1.6)) * if n % 2 == 1 { 1.0 } else { 0.85 }, 0.028);
        }
        hit(2.0, 1.1, 0.05);
        let from = (2.0 * RATE) as usize;
        let (count, mut before) = (out.len() - from, 0.0);
        for (n, value) in out[from..].iter_mut().enumerate() {
            let now = noise.next();
            *value += 0.4 * (now - before) * (-(n as f32) / RATE / 0.22).exp() * ((count - n) as f32 / 2000.0).min(1.0);
            before = now;
        }
        dull(&mut out, 5200.0);
        out
    }

    /// Three notes down, and a long one that sinks.
    fn sad_trombone() -> Vec<f32> {
        const NOTES: [(f32, f32, f32); 4] = [(0.0, 0.36, 294.0), (0.42, 0.36, 277.0), (0.84, 0.36, 262.0), (1.26, 1.6, 247.0)];
        let mut out = silence(2.9);
        let (mut now, mut turns) = (0.0f32, 0.0f32);
        for (n, value) in out.iter_mut().enumerate() {
            let t = n as f32 / RATE;
            let (at, length, pitch) = NOTES.into_iter().rfind(|(at, ..)| t >= *at).unwrap_or(NOTES[0]);
            let (u, long) = (t - at, length > 1.0);
            let loud = swell(u, length, 0.04, if long { 0.5 } else { 0.09 });
            let sink = 1.0 - 0.05 * (u - 0.5).max(0.0) + 0.018 * (TAU * 5.5 * u).sin() * (u * 2.0).min(1.0);
            turns = (turns + pitch * if long { sink } else { 1.0 } / RATE).fract();
            // The hand in front of it, which makes the "wah".
            let wah = if long { 0.65 + 0.35 * (TAU * 2.75 * u + 1.0).sin() } else { ((u / 0.3).min(1.0) * TAU / 2.0).sin() };
            now += (1.0 - (-TAU * (350.0 + 1500.0 * loud * wah) / RATE).exp()) * (saw(turns) - now);
            *value = now * loud;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f32, loud: f32) -> Vec<Sample> {
        (0..(seconds * RATE as f32) as usize).map(|n| [(n as f32 * 0.06).sin() * loud; 2]).collect()
    }

    fn loudest(samples: &[Sample]) -> f32 {
        samples.chunks(9600).map(|c| (c.iter().map(|s| s[0] * s[0]).sum::<f32>() / c.len() as f32).sqrt()).fold(0.0, f32::max)
    }

    #[test]
    fn every_sound_is_about_as_loud_as_the_others() {
        for loud in [0.02, 0.3, 1.0] {
            let samples = Clip::new(&tone(1.0, loud)).unwrap().samples().unwrap();
            assert!((loudest(&samples) - 0.13).abs() < 0.015, "{loud}: {}", loudest(&samples));
        }
        // A bang stays below what hurts.
        let mut bang = tone(1.0, 0.002);
        bang[20_000] = [1.0, -1.0];
        assert!(Clip::new(&bang).unwrap().samples().unwrap().iter().flatten().all(|v| v.abs() <= 1.0));
        for nothing in [vec![], vec![[0.0; 2]; 9000], vec![[f32::NAN; 2]; 9000]] {
            assert_eq!(Clip::new(&nothing).unwrap_err().downcast_ref(), Some(&Unfit::NoSound));
        }
    }

    #[test]
    fn a_sound_is_never_longer_than_ten_seconds() {
        assert_eq!(Clip::new(&tone(14.0, 0.5)).unwrap().length(), LONGEST);
        assert_eq!(Clip::new(&tone(0.505, 0.5)).unwrap().length(), Duration::from_millis(510));
    }

    #[test]
    fn a_sound_comes_out_as_it_went_in_and_nonsense_is_refused() {
        let clip = Clip::new(&tone(10.0, 0.5)).unwrap();
        let bytes = clip.to_bytes();
        assert!(bytes.len() <= HEAVIEST, "{}", bytes.len());
        assert_eq!(Clip::from_bytes(&bytes).unwrap(), clip);
        assert_eq!((print(&bytes) == print(&clip.to_bytes()), print(&bytes) == print(&bytes[1..])), (true, false));
        let longer = [&bytes[..], &bytes[1..4]].concat();
        for bad in [&[][..], &[KIND], &[2, 0, 1, 9], &[KIND, 0, 0], &[KIND, 0xff, 0xff], &bytes[..bytes.len() - 1], &longer] {
            assert!(Clip::from_bytes(bad).is_err());
        }
    }

    /// Whoever is paired with us could still send something else than beam does.
    #[test]
    fn a_sound_from_a_stranger_is_made_anew() {
        let loud: Vec<Sample> = tone(0.5, 1.0);
        let mut encoder = SoundEncoder::new(BITRATE).unwrap();
        let pieces = loud.as_chunks::<PIECE>().0.iter().map(|p| encoder.encode(p).unwrap()).collect();
        let theirs = Clip { pieces };
        assert!(loudest(&theirs.samples().unwrap()) > 0.6);
        let ours = Clip::from_stranger(&theirs.to_bytes()).unwrap();
        assert!((loudest(&ours.samples().unwrap()) - 0.13).abs() < 0.015);
        assert_eq!(ours.length(), theirs.length());
        let mut noise = vec![KIND, 0, 200];
        noise.extend((0..200).map(|_| rand::random::<u8>()));
        // Whatever comes of it, this program goes on.
        _ = Clip::from_stranger(&noise);
        assert!(Clip::from_stranger(b"RIFF").is_err());
    }

    #[test]
    fn beam_brings_four_sounds() {
        for starter in Starter::ALL {
            let clip = starter.clip().unwrap();
            let samples = clip.samples().unwrap();
            assert!((Duration::from_secs(1)..Duration::from_secs(4)).contains(&clip.length()), "{starter:?}");
            assert!((0.06..0.15).contains(&loudest(&samples)), "{starter:?}: {}", loudest(&samples));
            assert_eq!(Label::new("x", starter.sign()).sign, starter.sign());
        }
    }

    /// A sound file as every program writes it.
    fn wav(samples: &[Sample], rate: u32, channels: u16) -> Vec<u8> {
        let data: Vec<u8> = samples
            .iter()
            .flat_map(|s| s[..channels as usize].iter().flat_map(|v| ((v * 32767.0) as i16).to_le_bytes()).collect::<Vec<_>>())
            .collect();
        let mut out = b"RIFF".to_vec();
        out.extend((36 + data.len() as u32).to_le_bytes());
        out.extend(b"WAVEfmt \x10\0\0\0\x01\0");
        out.extend(channels.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend((rate * 2 * channels as u32).to_le_bytes());
        out.extend((2 * channels).to_le_bytes());
        out.extend(b"\x10\0data");
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    #[test]
    fn windows_reads_sound_files_and_only_short_ones() {
        let folder = std::env::temp_dir().join(format!("beam clip {}", rand::random::<u32>()));
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("a sound.wav");
        for (rate, channels) in [(48_000, 2), (44_100, 1), (22_050, 2)] {
            // A second of 440 Hz.
            let samples: Vec<Sample> =
                (0..rate).map(|n| [(n as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5; 2]).collect();
            std::fs::write(&file, wav(&samples, rate, channels)).unwrap();
            let tape = Tape::open(&file).unwrap();
            assert!((tape.length().as_secs_f32() - 1.0).abs() < 0.01, "{rate}: {:?}", tape.length());
            let crossings = tape.samples.windows(2).filter(|w| w[0][0] < 0.0 && w[1][0] >= 0.0).count();
            assert!((438..=441).contains(&crossings), "{rate}: {crossings}");
            let half = tape.cut(Duration::from_millis(250), Duration::from_millis(750)).unwrap();
            assert_eq!(half.length(), Duration::from_millis(500));
        }
        let why = |bytes: &[u8]| {
            std::fs::write(&file, bytes).unwrap();
            Tape::open(&file).err().unwrap().downcast_ref::<Unfit>().copied()
        };
        assert_eq!(why(b"this is no sound at all"), Some(Unfit::NoSound));
        assert_eq!(why(&wav(&vec![[0.0; 2]; 9000], 48_000, 2)), Some(Unfit::NoSound));
        assert_eq!(why(&wav(&vec![[0.1; 2]; 8000 * 75], 8000, 1)), Some(Unfit::TooLong(Duration::from_secs(75))));
        assert_eq!(Tape::open(&folder).err().unwrap().downcast_ref(), Some(&Unfit::NoSound));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_shape_of_a_file_shows_where_it_is_loud() {
        let samples = [tone(0.5, 0.01), tone(0.5, 0.8)].concat();
        let peaks = Tape::of(samples).peaks(10);
        assert_eq!(peaks.len(), 10);
        assert!(peaks[..5].iter().all(|p| *p < 0.05) && peaks[5..].iter().all(|p| *p > 0.9), "{peaks:?}");
    }
}
