//! How something is shared: with its sound or without, and how good. What is chosen for a program comes back with it.
use beam::care::Care;
use beam::codec::Format;
use beam::engine::Limits;
use std::collections::HashMap;

/// How many programs are remembered. The oldest one makes room.
const MOST: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Manner {
    pub sound: bool,
    /// Automatic, best motion, sharpest text. With numbers of one's own, it still says what gives way on a slow connection.
    pub quality: usize,
    /// Numbers of one's own, in place of those of the quality.
    pub tune: Option<Tune>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tune {
    pub fps: u32,
    pub longest: Option<u32>,
    /// None goes along with the size and the pictures per second.
    pub mbps: Option<u32>,
}

const RATES: [u32; 4] = [30, 60, 90, 120];
const SIDES: [u32; 5] = [1280, 1920, 2560, 3440, 3840];
const MBPS: [u32; 12] = [4, 8, 12, 16, 24, 35, 50, 70, 100, 140, 200, 300];

/// How each quality is written down. 1 was "Save upload" in older versions, so it stays free, and no old choice turns into another.
const WRITTEN: [u32; 3] = [0, 2, 3];
const SAVE_UPLOAD: u32 = 1;

impl Default for Manner {
    fn default() -> Self {
        Self { sound: true, quality: 0, tune: None }
    }
}

impl Manner {
    /// What that comes to for something of this size.
    pub fn plan(&self, size: (u32, u32)) -> (Limits, Format) {
        // Numbers of one's own do not change what counts.
        let care = match self.quality {
            1 => Care::Motion,
            2 => Care::Sharp,
            _ => Care::Quality,
        };
        let (longest, fps, mbps) = match (&self.tune, self.quality) {
            (Some(tune), _) => (tune.longest, tune.fps, tune.mbps),
            (None, 1) => (Some(2560), 120, None),
            (None, 2) => (None, 60, None),
            _ => (None, 120, None),
        };
        let bitrate = mbps.map(|m| m as u64 * 1_000_000);
        let limits = Limits { longest, bitrate, aim: care.into(), ..Default::default() };
        (limits, limits.suit(size, fps))
    }

    /// Starts from the numbers that the quality stands for.
    pub fn fine_tune(&mut self, on: bool, size: (u32, u32)) {
        if on != self.tune.is_some() {
            let (limits, format) = self.plan(size);
            self.tune = on.then_some(Tune { fps: format.fps, longest: limits.longest, mbps: None });
        }
    }

    /// So many pictures per second, and this longest side, or 0 for that of the source. The rate is the usual one for
    /// that, unless it was set by hand.
    pub fn aim(&mut self, fps: u32, longest: u32) {
        let mbps = self.tune.and_then(|t| t.mbps);
        let fps = if RATES.contains(&fps) { fps } else { 120 };
        self.tune = Some(Tune { fps, longest: Some(longest).filter(|l| SIDES.contains(l)), mbps });
    }

    /// The rate one step up or down from what it is now. It takes the place of the quality.
    pub fn step(&mut self, up: bool, size: (u32, u32)) {
        let now = (self.plan(size).1.bitrate / 1_000_000) as u32;
        self.fine_tune(true, size);
        let next = if up { MBPS.iter().find(|m| **m > now) } else { MBPS.iter().rev().find(|m| **m < now) };
        if let (Some(tune), Some(mbps)) = (&mut self.tune, next) {
            tune.mbps = Some(*mbps);
        }
    }

    /// The rate goes along with the size and the pictures per second again. These stay.
    pub fn auto_rate(&mut self) {
        if let Some(tune) = &mut self.tune {
            tune.mbps = None;
        }
    }

    /// Whether it makes no difference which of the two it is.
    pub fn same(&self, other: &Self) -> bool {
        self == other
    }

    pub fn write(&self) -> String {
        let sound = if self.sound { "on" } else { "off" };
        let quality = WRITTEN[self.quality];
        let Some(Tune { fps, longest, mbps }) = self.tune else { return format!("{sound} {quality}") };
        format!("{sound} {quality}:{fps}:{}:{}", longest.unwrap_or(0), mbps.unwrap_or(0))
    }

    /// Reads it from its first two words. None if they make no sense.
    pub fn read(sound: &str, how: &str) -> Option<Self> {
        let sound = [("on", true), ("off", false)].into_iter().find(|(word, _)| *word == sound)?.1;
        let numbers: Vec<u32> = how.split(':').map(|n| n.parse().ok()).collect::<Option<_>>()?;
        let written = *numbers.first()?;
        // That one put motion first, too.
        let quality = if written == SAVE_UPLOAD { 1 } else { WRITTEN.iter().position(|w| *w == written)? };
        let tune = match numbers[1..] {
            [] if written == SAVE_UPLOAD => Some(Tune { fps: 60, longest: Some(1920), mbps: Some(4) }),
            [] => None,
            [fps, longest, mbps] if RATES.contains(&fps) => Some(Tune {
                fps,
                longest: Some(longest).filter(|l| SIDES.contains(l)),
                mbps: Some(mbps).filter(|m| (1..=300).contains(m)),
            }),
            _ => return None,
        };
        Some(Self { sound, quality, tune })
    }
}

/// What a choice belongs to. Never what a window is called, because that can say a lot.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Thing {
    Program(String),
    /// The first one is 1.
    Monitor(u32),
    /// It has no name to remember it by.
    Nameless,
}

impl Thing {
    /// What was made of a name for the list has to be the same the next time.
    pub fn program(name: &str) -> Self {
        let name: String = crate::state::plain(name).chars().take(80).collect();
        if name.trim().is_empty() { Self::Nameless } else { Self::Program(name.trim().into()) }
    }
}

/// The programs that were shared in another manner than usual, the newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept(Vec<(Thing, Manner)>);

impl Kept {
    pub fn all(&self) -> &[(Thing, Manner)] {
        &self.0
    }

    pub fn of(&self, thing: &Thing) -> Option<Manner> {
        self.0.iter().find(|(t, _)| t == thing).map(|(_, manner)| *manner)
    }

    /// It was shared like this. What is as usual does not have to be remembered.
    pub fn note(&mut self, thing: &Thing, manner: Manner, usual: &Manner) {
        self.0.retain(|(t, _)| t != thing);
        if !manner.same(usual) && *thing != Thing::Nameless {
            self.0.insert(0, (thing.clone(), manner));
            self.0.truncate(MOST);
        }
    }

    /// One for each, as `read` takes them.
    pub fn lines(&self) -> impl Iterator<Item = String> {
        let line = |(thing, manner): &(Thing, Manner)| {
            let thing = match thing {
                Thing::Program(name) => format!("program {name}"),
                Thing::Monitor(number) => format!("monitor {number}"),
                Thing::Nameless => return None,
            };
            Some(format!("{} {thing}", manner.write()))
        };
        self.0.iter().filter_map(line)
    }

    /// Takes over one line.
    pub fn read(&mut self, line: &str) {
        let mut parts = line.splitn(4, ' ');
        let mut next = || parts.next().unwrap_or_default();
        let Some(manner) = Manner::read(next(), next()) else { return };
        let thing = match (next(), next()) {
            ("program", name) => Thing::program(name),
            ("monitor", number) => number.parse().ok().filter(|n| *n > 0).map_or(Thing::Nameless, Thing::Monitor),
            _ => Thing::Nameless,
        };
        if thing != Thing::Nameless && self.of(&thing).is_none() && self.0.len() < MOST {
            self.0.push((thing, manner));
        }
    }
}

impl FromIterator<(Thing, Manner)> for Kept {
    fn from_iter<T: IntoIterator<Item = (Thing, Manner)>>(all: T) -> Self {
        Self(all.into_iter().collect())
    }
}

/// How what is chosen now stands to what is remembered and to what is usual.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Past {
    /// As usual, or there is nothing to say.
    Plain,
    /// As the last time.
    Last,
    /// Something new, which is kept once it is shared.
    New,
    /// As usual, although it was different the last time.
    Usual,
}

/// What is chosen for each thing while the picker is open. Going from one to another and back loses nothing.
#[derive(Default)]
pub struct Drafts {
    at: Option<Thing>,
    all: HashMap<Thing, Manner>,
}

impl Drafts {
    /// Goes to another thing, which begins with `first`. True if it is not the one before.
    pub fn go(&mut self, thing: &Thing, first: Manner) -> bool {
        self.all.entry(thing.clone()).or_insert(first);
        self.at.replace(thing.clone()).as_ref() != Some(thing)
    }

    pub fn now(&mut self) -> Option<&mut Manner> {
        self.at.as_ref().and_then(|at| self.all.get_mut(at))
    }
}

pub fn past(now: &Manner, last: Option<&Manner>, usual: &Manner) -> Past {
    let as_last = last.is_some_and(|last| last.same(now));
    match (now.same(usual), as_last) {
        (true, false) if last.is_some() => Past::Usual,
        (true, _) => Past::Plain,
        (false, true) => Past::Last,
        (false, false) => Past::New,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: (u32, u32) = (3440, 1440);

    #[test]
    fn each_quality_means_something_else() {
        let plan = |quality, size| {
            let f = Manner { quality, ..Default::default() }.plan(size).1;
            (f.width, f.height, f.fps, f.bitrate / 1_000_000)
        };
        assert_eq!(plan(0, WIDE), (3440, 1440, 120, 53));
        assert_eq!(plan(1, WIDE), (2560, 1072, 120, 19));
        assert_eq!(plan(2, WIDE), (3440, 1440, 60, 71));
        assert_eq!(plan(1, (1280, 720)).0, 1280, "nothing is made larger");
    }

    #[test]
    fn fine_tuning_starts_where_the_quality_was() {
        let mut manner = Manner { quality: 1, ..Default::default() };
        let before = manner.plan(WIDE).1;
        manner.fine_tune(true, WIDE);
        assert_eq!(manner.plan(WIDE).1, before);
        // All the way up and down, and never out of it.
        for (up, most) in [(true, 300_000_000), (false, 4_000_000)] {
            (0..20).for_each(|_| manner.step(up, WIDE));
            let now = manner.plan(WIDE).1;
            assert_eq!((now.width, now.fps, now.bitrate), (before.width, 120, most));
        }
        manner.fine_tune(false, WIDE);
        assert_eq!(manner.plan(WIDE).1.width, before.width);
    }

    #[test]
    fn a_target_takes_the_place_of_the_quality() {
        let mut manner = Manner { quality: 1, ..Default::default() };
        manner.aim(120, 0);
        let (limits, format) = manner.plan(WIDE);
        assert_eq!((limits.longest, limits.bitrate, format.fps, format.width), (None, None, 120, 3440));
        manner.aim(60, 1920);
        let format = manner.plan(WIDE).1;
        assert_eq!((format.fps, format.width, format.height), (60, 1920, 804));
        // A rate of one's own stays, and it can be written down.
        manner.step(false, WIDE);
        let mbps = manner.tune.unwrap().mbps;
        manner.aim(30, 1280);
        assert_eq!(manner.tune, Some(Tune { fps: 30, longest: Some(1280), mbps }));
        assert!(mbps.is_some());
        let written = manner.write();
        let (sound, how) = written.split_once(' ').unwrap();
        assert_eq!(Manner::read(sound, how), Some(manner));
        // Nothing else gets through.
        manner.aim(7, 5);
        assert_eq!(manner.tune, Some(Tune { fps: 120, longest: None, mbps }));
    }

    #[test]
    fn a_step_of_the_rate_starts_where_the_quality_was() {
        let mut manner = Manner { quality: 1, ..Default::default() };
        manner.step(true, WIDE);
        assert_eq!(manner.tune, Some(Tune { fps: 120, longest: Some(2560), mbps: Some(24) }));
        let mut manner = Manner::default();
        manner.step(false, WIDE);
        assert_eq!(manner.tune, Some(Tune { fps: 120, longest: None, mbps: Some(50) }));
    }

    #[test]
    fn a_rate_of_ones_own_can_be_given_back() {
        let mut manner = Manner::default();
        manner.auto_rate();
        assert_eq!(manner, Manner::default(), "there is nothing to give back");
        manner.aim(60, 1920);
        let automatic = manner;
        manner.step(false, WIDE);
        assert_ne!(manner, automatic);
        manner.auto_rate();
        assert_eq!(manner, automatic, "size and pictures per second stay");
        // From here on it goes along with them again.
        let before = manner.plan(WIDE).1.bitrate;
        manner.aim(120, 0);
        assert!(manner.plan(WIDE).1.bitrate > before);
    }

    #[test]
    fn what_gives_way_can_change_without_the_numbers() {
        let tune = Some(Tune { fps: 90, longest: Some(1920), mbps: Some(12) });
        for (quality, care) in [Care::Quality, Care::Motion, Care::Sharp].into_iter().enumerate() {
            let mut manner = Manner { quality, tune, ..Default::default() };
            // The page says that these numbers stay.
            manner.fine_tune(true, WIDE);
            assert_eq!(manner.tune, tune);
            let (limits, format) = manner.plan(WIDE);
            assert_eq!((limits.aim.care, limits.longest, format.fps, format.bitrate), (care, Some(1920), 90, 12_000_000));
            let text = manner.write();
            let (sound, how) = text.split_once(' ').unwrap();
            assert_eq!(Manner::read(sound, how), Some(manner), "{text}");
        }
    }

    #[test]
    fn what_was_written_with_save_upload_keeps_its_limits() {
        let read = |how: &str| Manner::read("on", how).unwrap();
        let saved = Tune { fps: 60, longest: Some(1920), mbps: Some(4) };
        assert_eq!(read("1"), Manner { sound: true, quality: 1, tune: Some(saved) });
        let (limits, format) = read("1").plan(WIDE);
        assert_eq!((limits.aim.care, format.width, format.fps, format.bitrate), (Care::Motion, 1920, 60, 4_000_000));
        // Numbers of one's own were there already.
        assert_eq!(read("1:30:1280:8").tune, Some(Tune { fps: 30, longest: Some(1280), mbps: Some(8) }));
        // The others mean the same as before, however often they are written.
        for (how, care) in [("0", Care::Quality), ("1", Care::Motion), ("2", Care::Motion), ("3", Care::Sharp)] {
            let again = read(how).write();
            assert_eq!(read(again.strip_prefix("on ").unwrap()), read(how), "{how}");
            assert_eq!(read(how).plan(WIDE).0.aim.care, care, "{how}");
        }
        assert_eq!((read("2").tune, read("3").tune), (None, None));
    }

    #[test]
    fn only_best_motion_puts_motion_first() {
        let care = |quality, tuned| {
            let mut manner = Manner { quality, ..Default::default() };
            manner.fine_tune(tuned, WIDE);
            manner.plan(WIDE).0.aim.care
        };
        for tuned in [false, true] {
            assert_eq!([0, 1, 2].map(|q| care(q, tuned)), [Care::Quality, Care::Motion, Care::Sharp]);
        }
    }

    fn manner(sound: bool, quality: usize) -> Manner {
        Manner { sound, quality, tune: None }
    }

    #[test]
    fn a_manner_can_be_written_down() {
        let mut tuned = manner(false, 2);
        tuned.fine_tune(true, WIDE);
        tuned.aim(60, 2560);
        for one in [manner(true, 0), manner(false, 1), tuned] {
            let text = one.write();
            let (sound, how) = text.split_once(' ').unwrap();
            assert_eq!(Manner::read(sound, how), Some(one), "{text}");
        }
        for (sound, how) in [("", ""), ("on", ""), ("on", "4"), ("maybe", "1"), ("on", "1:60"), ("on", "1:61:0:0"), ("off", "-1")]
        {
            assert_eq!(Manner::read(sound, how), None, "{sound} {how}");
        }
    }

    #[test]
    fn only_what_is_not_usual_is_remembered() {
        let (mut kept, usual) = (Kept::default(), Manner::default());
        let (editor, browser) = (Thing::program("Editor"), Thing::program(" Browser\n"));
        kept.note(&editor, usual, &usual);
        assert!(kept.all().is_empty());
        kept.note(&editor, manner(false, 2), &usual);
        kept.note(&browser, manner(true, 1), &usual);
        kept.note(&Thing::Monitor(2), manner(false, 0), &usual);
        kept.note(&Thing::program("\u{202e} "), manner(false, 0), &usual);
        assert_eq!(kept.all().len(), 3, "what has no name is not remembered");
        assert_eq!(kept.all()[0].0, Thing::Monitor(2), "the newest comes first");
        assert_eq!(kept.of(&Thing::program("Browser")), Some(manner(true, 1)));
        let mut again = Kept::default();
        kept.lines().for_each(|line| again.read(&line));
        assert_eq!(again, kept);
        // Shared as usual again, it is forgotten.
        kept.note(&browser, usual, &usual);
        assert_eq!(kept.of(&browser), None);
        for line in
            ["", "on", "on 0", "on 0 program", "on 0 program  ", "on 9 program Editor", "on 0 monitor 0", "on 0 window Mail"]
        {
            let mut none = Kept::default();
            none.read(line);
            assert_eq!(none, Kept::default(), "{line:?}");
        }
        (0..200).for_each(|n| kept.note(&Thing::Monitor(n), manner(false, 1), &usual));
        assert_eq!(kept.all().len(), MOST);
    }

    #[test]
    fn it_says_how_a_choice_stands_to_the_past() {
        let (usual, other, third) = (manner(true, 0), manner(false, 2), manner(false, 1));
        assert_eq!(past(&usual, None, &usual), Past::Plain);
        assert_eq!(past(&other, None, &usual), Past::New);
        assert_eq!(past(&other, Some(&other), &usual), Past::Last);
        assert_eq!(past(&third, Some(&other), &usual), Past::New);
        assert_eq!(past(&usual, Some(&other), &usual), Past::Usual);
    }

    #[test]
    fn a_draft_waits_while_another_one_is_looked_at() {
        let (mut drafts, one, two) = (Drafts::default(), Thing::Monitor(1), Thing::program("Editor"));
        assert!(drafts.now().is_none());
        assert!(drafts.go(&one, manner(true, 0)));
        drafts.now().unwrap().sound = false;
        assert!(!drafts.go(&one, manner(true, 0)));
        assert!(drafts.go(&two, manner(true, 2)));
        assert_eq!(*drafts.now().unwrap(), manner(true, 2));
        assert!(drafts.go(&one, manner(true, 0)));
        assert_eq!(*drafts.now().unwrap(), manner(false, 0));
    }
}
