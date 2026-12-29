//! Which frame rate and picture size suit the link right now.
//!
//! A bitrate alone says little: a still desktop looks perfect at 1 Mbps, and a game looks terrible. So
//! this goes by how coarse the encoder had to make the picture. When that gets ugly, it first sends
//! fewer pictures and then smaller ones, and goes back once there is room. `care` says what is ugly.
use crate::care::{Aim, Care, Step};
use crate::codec::Format;
use std::time::{Duration, Instant};

/// The most pictures per second while this PC has too much to do.
const CALM: u32 = 30;
/// Smaller than this, text cannot be read.
const SMALLEST: f64 = 640.0 * 360.0;
/// How long to look before judging.
const LOOK: Duration = Duration::from_millis(250);
/// A keyframe is large and coarse, and the pictures after it too. They say nothing about the rest.
const SETTLE: Duration = Duration::from_millis(150);
/// With this many bits per pixel, a smaller picture gains nothing any more.
const AMPLE: f64 = 0.06;
/// The bitrate climbs at first, so only react to the worst.
const START: Duration = Duration::from_secs(2);
/// The longest patience before trying a better picture.
const MOST_PATIENCE: Duration = Duration::from_secs(30);

pub struct Ladder {
    full: Format,
    aim: Aim,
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
    /// Since when the pictures are ugly.
    bad: Option<Instant>,
    /// Since when a better step looks possible.
    room: Option<Instant>,
    patience: Duration,
    /// The last change was for the better.
    rose: bool,
    /// This PC has too much to do, whatever the link takes.
    calm: bool,
}

impl Ladder {
    pub fn new(full: Format, now: Instant) -> Self {
        Self {
            full,
            aim: Care::Motion.into(),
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
            bad: None,
            room: None,
            patience: Duration::ZERO,
            rose: false,
            calm: false,
        }
    }

    fn steps(&self) -> &'static [Step] {
        self.aim.care.policy().steps
    }

    /// Something else counts from now on. True if that changes the format.
    pub fn mind(&mut self, aim: Aim) -> bool {
        if aim == self.aim {
            return false;
        }
        let before = (self.format(), self.every());
        if aim.care != self.aim.care {
            (self.step, self.bad, self.room, self.patience) = (0, None, None, Duration::ZERO);
        }
        self.aim = aim;
        (self.format(), self.every()) != before
    }

    /// Whether this PC has too much to do for all the pictures. True if that changes something.
    pub fn calm(&mut self, calm: bool) -> bool {
        let before = self.every();
        self.calm = calm;
        self.every() != before
    }

    /// Starts small on a link that is known to be very slow. A large keyframe would block it for seconds.
    pub fn begin(&mut self, bitrate: u64) {
        let Format { width, height, fps, .. } = self.full;
        if bitrate >= Format::default_bitrate(width, height, fps) / 20 {
            return;
        }
        let steps = self.steps();
        // The first picture gets this many bits for each pixel. With less, not even text can be read.
        let room = bitrate as f64 * self.aim.care.policy().scarce / (width as f64 * height as f64);
        self.step = if self.aim.care != Care::Motion && room > 0.06 {
            steps.iter().rposition(|s| s.size == 1.0).unwrap_or(0)
        } else {
            steps.len() - 1
        };
    }

    /// There were no pictures for a while, which says nothing about those from here on.
    pub fn go_on(&mut self, now: Instant) {
        (self.since, self.judged, self.verdict) = (now, now, now);
        (self.encoded, self.coarse, self.skipped, self.bad, self.room) = (0, 0.0, 0, None, None);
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
        let most = self.aim.care.policy().floats.unwrap_or(self.steps()[self.step].fps);
        self.full.fps.div_ceil(most.min(if self.calm { CALM } else { u32::MAX }))
    }

    /// Where pictures wait for their bits: share these out as if so many came each second.
    pub fn each(&self) -> Option<u32> {
        self.aim.care.policy().floats.map(|_| self.steps()[self.step].fps)
    }

    pub fn format(&self) -> Format {
        let Format { width, height, fps, bitrate } = self.full;
        let (w, h) = (width as f64, height as f64);
        // Some encoders and decoders refuse very narrow pictures.
        let least = (SMALLEST / (w * h)).sqrt().max(256.0 / w).max(144.0 / h);
        let scale = self.steps()[self.step].size.max(least).min(1.0);
        let even = |length: f64| if scale == 1.0 { length as u32 } else { (length * scale / 2.0).round() as u32 * 2 };
        Format { width: even(w), height: even(h), fps: (fps / self.every()).max(1), bitrate }
    }

    /// About how many bits a step needs for the same quality, compared to the full picture. Twice the
    /// pictures do not need twice the bits, because neighbours are alike.
    fn cost(&self, step: usize) -> f64 {
        let format = Self { step, ..*self }.format();
        let pixels = |f: Format| f.width as f64 * f.height as f64;
        let steps = self.steps();
        let share = match self.aim.care.policy().floats {
            Some(_) => steps[step].fps as f64 / steps[0].fps as f64,
            None => format.fps as f64 / self.full.fps as f64,
        };
        pixels(format) / pixels(self.full) * share.powf(0.7)
    }

    /// This bitrate is enough for anything at that step.
    fn ample(&self, step: usize, bitrate: u64) -> bool {
        let Format { width, height, fps, .. } = Self { step, ..*self }.format();
        bitrate as f64 >= AMPLE * width as f64 * height as f64 * fps as f64
    }

    /// A picture was left out. Where each one waits for its bits, that is as it should be.
    pub fn skipped(&mut self) {
        self.skipped += self.aim.care.policy().floats.is_none() as u32;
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

        // With this much, the link is not what makes a picture hard, and motion matters most.
        let policy = self.aim.care.policy();
        let Format { width, height, fps, .. } = self.full;
        let plenty = policy.rushes && bitrate >= Format::default_bitrate(width, height, fps) * 8 / 10;
        let ugly = coarse > self.aim.ugly(self.step);
        let bad = if now - self.began < START { fits < 0.5 } else { fits < 0.9 || ugly };
        // How coarse the pictures would probably be at another step.
        let costs: Vec<f64> = (0..policy.steps.len()).map(|s| self.cost(s)).collect();
        let (at, aim) = (self.step, self.aim);
        let expected = |s: usize, fits: f64| coarse + 6.0 * (costs[s] / (costs[at] * fits)).log2();
        if !plenty && bad {
            self.room = None;
            // Straight to a step that needs few enough bits.
            let last = policy.steps.len() - 1;
            let last =
                if policy.rushes { (0..last).find(|&s| self.ample(s, bitrate)).unwrap_or(last) } else { last }.max(self.step);
            let good = |s: &usize| expected(*s, fits) <= (aim.ugly(*s) - policy.fall).min(coarse);
            let mut step = (self.step + 1..=last).find(good).unwrap_or(last);
            let size = |s: usize| policy.steps[s].size;
            let bad = now - *self.bad.get_or_insert(now);
            if bad < policy.fewer {
                return false;
            }
            if size(step) < size(at) && bad < policy.smaller {
                // It may only be a moment. A smaller picture is the last thing to try.
                step = (at..=last).rfind(|&s| size(s) == size(at)).unwrap_or(at);
            }
            if step == self.step {
                return false;
            }
            self.patience = if self.rose && now - self.changed < Duration::from_secs(10) {
                (self.patience.max(policy.patience) * 2).min(MOST_PATIENCE)
            } else {
                policy.patience
            };
            (self.step, self.changed, self.bad, self.rose) = (step, now, self.bad.filter(|_| size(step) == size(at)), false);
            return true;
        }
        self.bad = None;
        let better = (0..self.step)
            .find(|&s| plenty || policy.rushes && self.ample(s, bitrate) || expected(s, 1.0) < aim.ugly(s) - policy.rise);
        let Some(step) = better else {
            self.room = None;
            return false;
        };
        if now - *self.room.get_or_insert(now) < self.patience.max(policy.patience) {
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

    /// The same with another aim. Returns the format at each tick.
    fn watch_for(care: Care, room: impl Fn(f64) -> f64, needs: impl Fn(f64) -> f64, seconds: u32) -> Vec<Format> {
        let start = Instant::now();
        let full = Format { fps: if care == Care::Sharp { 60 } else { FULL.fps }, ..FULL };
        // Where pictures wait for their bits, each gets as many as if there were only so many.
        let mut ladder = Ladder::new(full, start);
        ladder.mind(care.into());
        let fewer = ladder.each().map_or(1.0, |each| (each as f64 / full.fps as f64).powf(0.7));
        let mut formats = Vec::new();
        for tick in 0..seconds * full.fps {
            let format = ladder.format();
            formats.push(Format { fps: ladder.each().unwrap_or(format.fps), ..format });
            if tick.is_multiple_of(ladder.every()) {
                let t = tick as f64 / full.fps as f64;
                let share = room(t) / (needs(t) * fewer * ladder.cost(ladder.step));
                let coarse = (30.0 - 6.0 * share.log2()).clamp(5.0, 51.0);
                ladder.encoded(start + Duration::from_secs_f64(t), coarse, tick == 0, room(t) as u64);
            }
        }
        formats
    }

    #[test]
    fn full_size_goes_last_and_comes_back_first() {
        for care in [Care::Quality, Care::Sharp] {
            let last = |mbps: f64| *watch_for(care, |_| mbps * 1e6, |_| 30e6, 30).last().unwrap();
            for mbps in [3.0, 6.0, 12.0, 24.0] {
                let now = last(mbps);
                assert_eq!((now.width, now.height), (FULL.width, FULL.height), "{care} at {mbps} Mbps: {now:?}");
            }
            assert!(last(3.0).fps <= 20, "{care}: {:?}", last(3.0));
            // Hopeless for a while, and then better bit by bit.
            let slow = |t: f64| if t < 10.0 { 2e5 } else { 2e5 * 1.12f64.powf(t - 10.0) };
            let all = watch_for(care, slow, |_| 30e6, 70);
            assert!(all.iter().any(|f| f.width < FULL.width), "{care} never got smaller");
            let back = all.iter().rposition(|f| f.width < FULL.width).unwrap() + 1;
            let least = all.iter().map(|f| f.fps).min().unwrap();
            assert_eq!(all[back].fps, least, "{care} went back to more pictures before the full size");
        }
    }

    #[test]
    fn whoever_wants_quality_never_goes_back_and_forth() {
        for care in [Care::Quality, Care::Sharp] {
            for mbps in [0.4, 1.0, 2.0, 4.0, 8.0, 12.0, 16.0, 24.0, 35.0, 50.0] {
                let formats = watch_for(care, |_| mbps * 1e6, |_| 30e6, 60);
                let changes = formats[formats.len() / 10..].windows(2).filter(|w| w[0] != w[1]).count();
                assert!(changes <= 2, "{care}: {changes} changes at {mbps} Mbps");
            }
        }
    }

    #[test]
    fn a_coarse_keyframe_after_a_break_changes_nothing() {
        let start = Instant::now();
        let after = |go_on: bool| {
            let (mut ladder, minute) = (Ladder::new(FULL, start), start + Duration::from_secs(60));
            for n in 0..4 {
                ladder.encoded(start + LOOK * n, 20.0, n == 0, 5_000_000);
            }
            if go_on {
                ladder.go_on(minute);
            }
            ladder.encoded(minute, 50.0, true, 5_000_000)
        };
        assert_eq!((after(false), after(true)), (true, false));
    }

    #[test]
    fn a_calm_picture_keeps_all_its_pictures() {
        for care in [Care::Quality, Care::Sharp] {
            let most = watch_for(care, |_| 2e6, |_| 0.5e6, 20);
            assert_eq!(most.iter().map(|f| f.fps).min(), Some(most[0].fps), "{care}");
        }
    }

    #[test]
    fn a_stricter_limit_moves_all_others_too() {
        let aim = Aim { care: Care::Quality, coarse: Some(27) };
        let usual = Aim::from(Care::Quality);
        assert!((0..9).all(|s| aim.ugly(s) == usual.ugly(s) - 5.0));
        let mut ladder = Ladder::new(FULL, Instant::now());
        assert!(!ladder.mind(aim) && !ladder.mind(aim));
        assert!(ladder.mind(Care::Sharp.into()), "at most 60 pictures a second");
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
        ladder.step = ladder.steps().len() - 1;
        let Format { width, height, .. } = ladder.format();
        assert!(width >= 256 && (144..=200).contains(&height), "{width}x{height}");
    }

    #[test]
    fn small_windows_stay_readable_and_sizes_even() {
        let mut ladder = Ladder::new(Format { width: 802, height: 602, ..FULL }, Instant::now());
        ladder.step = ladder.steps().len() - 1;
        let Format { width, height, fps, .. } = ladder.format();
        assert!(width * height >= 220_000 && width % 2 == 0 && height % 2 == 0 && fps == 30, "{width}x{height}@{fps}");
    }
}
