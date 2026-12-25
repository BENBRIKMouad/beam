//! Which frame rate and picture size suit the link right now.
//!
//! A bitrate alone says little: a still desktop looks perfect at 1 Mbps, and a game looks terrible. So
//! this goes by how coarse the encoder had to make the picture. When that gets ugly, it first sends
//! fewer pictures and then smaller ones, and goes back once there is room.
use crate::codec::Format;
use std::time::{Duration, Instant};

/// Size as a share of the full one, and the most pictures per second.
const STEPS: [(f64, u32); 6] = [(1.0, u32::MAX), (1.0, 60), (2.0 / 3.0, 60), (1.0 / 2.0, 60), (1.0 / 2.0, 30), (1.0 / 3.0, 30)];
/// The most pictures per second while this PC has too much to do.
const CALM: u32 = 30;
/// Smaller than this, text cannot be read.
const SMALLEST: f64 = 640.0 * 360.0;
/// How coarse a picture may get, by HEVC's scale of 0 to 51. Halving the bits adds about 6.
const UGLY: f64 = 47.0;
const FINE: f64 = 41.0;
/// Fine enough to try full colour again.
const RICH: f64 = 34.0;
/// How long to look before judging.
const LOOK: Duration = Duration::from_millis(250);
/// A keyframe is large and coarse, and the pictures after it too. They say nothing about the rest.
const SETTLE: Duration = Duration::from_millis(150);
/// With this many bits per pixel, a smaller picture gains nothing any more.
const AMPLE: f64 = 0.08;
/// The bitrate climbs at first, so only react to the worst.
const START: Duration = Duration::from_secs(4);
/// How long a better picture has to look possible before trying it. Longer each time it was not.
const PATIENCE: Duration = Duration::from_secs(2);
const MOST_PATIENCE: Duration = Duration::from_secs(30);

pub struct Ladder {
    full: Format,
    began: Instant,
    step: usize,
    changed: Instant,
    /// When the last keyframe was sent.
    key: Instant,
    since: Instant,
    judged: Instant,
    /// The same, but keyframes do not put it off.
    verdict: Instant,
    /// Pictures encoded, how coarse they were in total, and pictures left out because there was no room.
    encoded: u32,
    coarse: f64,
    skipped: u32,
    /// Pictures may still be left out because of a keyframe.
    paying: bool,
    /// Since when a better step looks possible.
    room: Option<Instant>,
    patience: Duration,
    /// The last change was for the better.
    rose: bool,
    /// This PC has too much to do, whatever the link takes.
    calm: bool,
    /// In full colour, which is the first to go. Then since when there is none, and for how long at least.
    vivid: bool,
    pale: Option<Instant>,
    pause: Duration,
}

impl Ladder {
    pub fn new(full: Format, now: Instant) -> Self {
        Self {
            full,
            began: now,
            step: 0,
            changed: now,
            key: now,
            since: now,
            judged: now,
            verdict: now,
            encoded: 0,
            coarse: 0.0,
            skipped: 0,
            paying: true,
            room: None,
            patience: PATIENCE,
            rose: false,
            calm: false,
            vivid: false,
            pale: None,
            pause: PATIENCE,
        }
    }

    /// Whether this PC has too much to do for all the pictures. True if that changes something.
    pub fn calm(&mut self, calm: bool) -> bool {
        let before = self.every();
        self.calm = calm;
        self.every() != before
    }

    /// Whether the picture has room for full colour, if that is `wanted`.
    pub fn vivid(&mut self, wanted: bool) -> bool {
        self.vivid = wanted && self.step == 0 && self.pale.is_none();
        self.vivid
    }

    /// Starts small on a link that is known to be very slow. A large keyframe would block it for seconds.
    pub fn begin(&mut self, bitrate: u64) {
        let Format { width, height, fps, .. } = self.full;
        if bitrate < Format::default_bitrate(width, height, fps) / 20 {
            self.step = STEPS.len() - 1;
        }
    }

    /// The picture that is shared has another size now.
    pub fn resize(&mut self, full: Format) {
        self.full = full;
    }

    /// There is not enough for the full picture.
    pub fn reduced(&self) -> bool {
        self.step > 0
    }

    /// Take only one in this many pictures.
    pub fn every(&self) -> u32 {
        self.full.fps.div_ceil(STEPS[self.step].1.min(if self.calm { CALM } else { u32::MAX }))
    }

    pub fn format(&self) -> Format {
        let Format { width, height, fps, bitrate } = self.full;
        let (w, h) = (width as f64, height as f64);
        // Some encoders and decoders refuse very narrow pictures.
        let least = (SMALLEST / (w * h)).sqrt().max(256.0 / w).max(144.0 / h);
        let scale = STEPS[self.step].0.max(least).min(1.0);
        let even = |length: f64| if scale == 1.0 { length as u32 } else { (length * scale / 2.0).round() as u32 * 2 };
        Format { width: even(w), height: even(h), fps: (fps / self.every()).max(1), bitrate }
    }

    /// About how many bits a step needs for the same quality, compared to the full picture. Twice the
    /// pictures do not need twice the bits, because neighbours are alike.
    fn cost(&self, step: usize) -> f64 {
        let format = Self { step, ..*self }.format();
        let pixels = |f: Format| f.width as f64 * f.height as f64;
        pixels(format) / pixels(self.full) * (format.fps as f64 / self.full.fps as f64).powf(0.7)
    }

    /// This bitrate is enough for anything at that step.
    fn ample(&self, step: usize, bitrate: u64) -> bool {
        let Format { width, height, fps, .. } = Self { step, ..*self }.format();
        bitrate as f64 >= AMPLE * width as f64 * height as f64 * fps as f64
    }

    pub fn skipped(&mut self) {
        self.skipped += 1;
    }

    /// Notes how coarse a picture came out. True if the format changes with the next one.
    pub fn encoded(&mut self, now: Instant, coarse: f64, key: bool, bitrate: u64) -> bool {
        if key {
            (self.key, self.paying) = (now, true);
        } else if self.paying && now - self.key >= SETTLE {
            // Whatever the keyframe left no room for says nothing about the pictures from here on.
            (self.since, self.judged, self.paying) = (now, now, false);
            (self.encoded, self.coarse, self.skipped) = (0, 0.0, 0);
        }
        // On a very slow link there may be nothing but keyframes, so do not wait for ever.
        let overdue = now - self.judged > Duration::from_secs(1) || now - self.verdict > Duration::from_secs(3);
        if now - self.key < SETTLE && !overdue {
            (self.since, self.encoded, self.coarse, self.skipped) = (now, 0, 0.0, 0);
            return false;
        }
        self.encoded += 1;
        self.coarse += coarse;
        // Where most have to be left out, there is no need to wait for more.
        let enough = self.encoded >= 3 || self.skipped > 20;
        if (now - self.since < LOOK || !enough) && !overdue {
            return false;
        }
        let coarse = self.coarse / self.encoded as f64;
        let fits = self.encoded as f64 / (self.encoded + self.skipped) as f64;
        (self.since, self.judged, self.verdict) = (now, now, now);
        (self.encoded, self.coarse, self.skipped) = (0, 0.0, 0);

        let hard = if now - self.began < START { fits < 0.5 } else { fits < 0.9 || coarse > FINE };
        if self.vivid && hard {
            // It waits longer each time that it was too much.
            self.pause = (self.pause * 2).min(MOST_PATIENCE);
            self.pale = Some(now);
            // The usual colours may well fit, so nothing else goes yet.
            return false;
        } else if coarse < RICH && fits >= 0.9 {
            self.pale.take_if(|since| now - *since > self.pause);
        }

        // With this much, the link is not what makes a picture hard, and motion matters most.
        let Format { width, height, fps, .. } = self.full;
        let plenty = bitrate >= Format::default_bitrate(width, height, fps) * 8 / 10;
        let bad = if now - self.began < START { fits < 0.5 } else { fits < 0.9 || coarse > UGLY };
        if !plenty && bad {
            self.room = None;
            // Straight to a step that needs few enough bits.
            let goal = self.cost(self.step) * fits * 2f64.powf((FINE - coarse).min(0.0) / 6.0);
            let last = (0..STEPS.len()).find(|&s| self.ample(s, bitrate)).unwrap_or(STEPS.len() - 1).max(self.step);
            let step = (self.step + 1..=last).find(|&s| self.cost(s) <= goal).unwrap_or(last);
            if step == self.step {
                return false;
            }
            self.patience = if self.rose && now - self.changed < Duration::from_secs(10) {
                (self.patience * 2).min(MOST_PATIENCE)
            } else {
                PATIENCE
            };
            (self.step, self.changed, self.rose) = (step, now, false);
            return true;
        }
        let better = (0..self.step)
            .find(|&s| plenty || self.ample(s, bitrate) || coarse + 6.0 * (self.cost(s) / self.cost(self.step)).log2() < FINE);
        let Some(step) = better else {
            self.room = None;
            return false;
        };
        if now - *self.room.get_or_insert(now) < self.patience {
            return false;
        }
        (self.step, self.changed, self.room, self.rose) = (step, now, None, true);
        true
    }
}

/// How coarse a picture of `size` bytes probably is, for encoders that do not say.
pub fn guess(format: Format, bitrate: u64, size: usize) -> f64 {
    // One that does not use its share is as good as the encoder can make it.
    if (size as u64 * 8 * format.fps as u64) < bitrate / 2 {
        return 0.0;
    }
    let per_pixel = bitrate as f64 / (format.width as f64 * format.height as f64 * format.fps as f64);
    (26.0 - 6.0 * (per_pixel / 0.06).log2()).clamp(0.0, 51.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Format = Format { width: 3440, height: 1440, fps: 120, bitrate: 35_000_000 };

    /// Runs a pretend encoder. `room` gives the bitrate at each second, and `needs` what the full picture
    /// takes to look good. Returns the step at each tick.
    fn watch(room: impl Fn(f64) -> f64, needs: impl Fn(f64) -> f64, seconds: u32) -> Vec<usize> {
        watch_with(room, needs, seconds, 6e4)
    }

    /// `key` is how many bits a keyframe of the full picture takes.
    fn watch_with(room: impl Fn(f64) -> f64, needs: impl Fn(f64) -> f64, seconds: u32, key: f64) -> Vec<usize> {
        let start = Instant::now();
        let (mut ladder, mut steps, mut excess) = (Ladder::new(FULL, start), Vec::new(), 0.0f64);
        let mut before = usize::MAX;
        for tick in 0..seconds * FULL.fps {
            steps.push(ladder.step);
            if !tick.is_multiple_of(ladder.every()) {
                continue;
            }
            let t = tick as f64 / FULL.fps as f64;
            let share = room(t) / (needs(t) * ladder.cost(ladder.step));
            let coarse = (30.0 - 6.0 * share.log2()).clamp(5.0, 51.0);
            // Beyond the coarsest picture, the encoder misses its bitrate.
            excess += (2f64.powf((30.0 - coarse) / 6.0) / share - 1.0).max(-1.0);
            excess = excess.max(0.0);
            if excess > 3.0 {
                excess -= 1.0;
                ladder.skipped();
            } else {
                let new = ladder.step != before;
                before = ladder.step;
                if new {
                    excess += key * ladder.cost(ladder.step) / (room(t) / ladder.format().fps as f64);
                }
                ladder.encoded(start + Duration::from_secs_f64(t), coarse, new, room(t) as u64);
            }
        }
        steps
    }

    #[test]
    fn a_pc_with_too_much_to_do_makes_fewer_pictures() {
        let mut ladder = Ladder::new(FULL, Instant::now());
        assert!(!ladder.calm(false));
        assert!(ladder.calm(true) && !ladder.calm(true));
        assert_eq!((ladder.every(), ladder.format()), (4, Format { fps: 30, ..FULL }));
        assert!(ladder.calm(false));
        assert_eq!(ladder.format(), FULL);
    }

    #[test]
    fn a_good_link_gets_everything() {
        assert!(watch(|_| 35e6, |_| 30e6, 20).iter().all(|s| *s == 0));
    }

    #[test]
    fn a_still_picture_stays_sharp_on_a_slow_link() {
        assert!(watch(|_| 1e6, |_| 0.8e6, 20).iter().all(|s| *s == 0));
        // A page of text can make a keyframe that takes seconds to pay for.
        assert!(watch_with(|_| 1e6, |_| 0.8e6, 20, 2e6).iter().all(|s| *s == 0));
    }

    #[test]
    fn motion_on_a_slow_link_gets_smaller_quickly_and_grows_back() {
        let steps = watch(|t| if (5.0..15.0).contains(&t) { 2e6 } else { 35e6 }, |_| 30e6, 40);
        assert_eq!(steps[5 * 120 - 1], 0);
        assert!(steps[7 * 120..15 * 120].iter().all(|s| *s >= 3), "too slow to react");
        assert_eq!(*steps.last().unwrap(), 0);
    }

    #[test]
    fn it_does_not_go_back_and_forth() {
        for mbps in [0.4, 1.0, 2.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0] {
            let steps = watch(|_| mbps * 1e6, |_| 30e6, 60);
            let changes = steps[5 * 120..].windows(2).filter(|w| w[0] != w[1]).count();
            assert!(changes <= 2, "{changes} changes at {mbps} Mbps");
        }
    }

    #[test]
    fn keyframes_all_the_time_do_not_hide_an_ugly_picture() {
        let start = Instant::now();
        let mut ladder = Ladder::new(FULL, start);
        for picture in 0..800 {
            let now = start + Duration::from_millis(picture * 10);
            ladder.encoded(now, 51.0, picture % 30 == 0, 5_000_000);
        }
        assert!(ladder.reduced());
    }

    #[test]
    fn full_colour_is_the_first_to_go_and_comes_back() {
        let start = Instant::now();
        let mut ladder = Ladder::new(FULL, start);
        let at = |ladder: &mut Ladder, tick: u64, coarse| {
            ladder.encoded(start + Duration::from_millis(tick * 10), coarse, tick == 0, 5_000_000);
            ladder.vivid(true)
        };
        assert!(ladder.vivid(true) && !ladder.vivid(false) && ladder.vivid(true));
        let gone = (0..1000).find(|&tick| !at(&mut ladder, tick, 51.0)).expect("it stayed");
        assert!(!ladder.reduced(), "nothing else goes with it");
        let back = (gone + 1..gone + 3000).find(|&tick| at(&mut ladder, tick, 20.0)).expect("it never came back");
        assert!(back - gone > 100, "it came back after {} ms", (back - gone) * 10);
    }

    #[test]
    fn only_a_very_slow_link_starts_small() {
        for (bitrate, small) in [(400_000, true), (8_750_000, false)] {
            let mut ladder = Ladder::new(FULL, Instant::now());
            ladder.begin(bitrate);
            assert_eq!(ladder.reduced(), small);
        }
    }

    #[test]
    fn nothing_gets_too_narrow() {
        let mut ladder = Ladder::new(Format { width: 2560, height: 200, ..FULL }, Instant::now());
        ladder.step = STEPS.len() - 1;
        let Format { width, height, .. } = ladder.format();
        assert!(width >= 256 && (144..=200).contains(&height), "{width}x{height}");
    }

    #[test]
    fn small_windows_stay_readable_and_sizes_even() {
        let mut ladder = Ladder::new(Format { width: 802, height: 602, ..FULL }, Instant::now());
        ladder.step = STEPS.len() - 1;
        let Format { width, height, fps, .. } = ladder.format();
        assert!(width * height >= 220_000 && width % 2 == 0 && height % 2 == 0 && fps == 30, "{width}x{height}@{fps}");
    }
}
