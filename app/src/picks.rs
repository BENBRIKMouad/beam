//! What there is to share, and how it was chosen.
use crate::native::{self, Program};
use crate::settings::Settings;
use anyhow::Result;
use beam::capture::{self, Target};
use beam::codec::Format;
use beam::engine::Limits;
use beam::peek::{Previews, Small};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// A window or a monitor that can be shared.
#[derive(Clone)]
pub struct Found {
    pub target: Target,
    pub size: (u32, u32),
    pub program: Arc<Program>,
}

pub enum Seen {
    /// All there is now. What was there before keeps its place.
    All(Vec<Found>),
    Picture(isize, Small),
}

/// Looks around on a thread of its own, until it is dropped.
pub struct Looker(Arc<AtomicBool>);

impl Drop for Looker {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

/// Between two previews. Each takes the graphics card a moment, and some of their drivers a little memory that they
/// give back late. So it is quick only until everything has a picture.
const REST: Duration = Duration::from_millis(400);
const QUICK: Duration = Duration::from_millis(40);
/// For how long to leave something alone that shows nothing.
const TIRED: Duration = Duration::from_secs(5);

pub fn look(tell: impl Fn(Seen) + Send + 'static) -> Looker {
    let over = Arc::new(AtomicBool::new(false));
    let looker = Looker(over.clone());
    std::thread::spawn(move || {
        let (mut all, mut listed) = (Vec::<Found>::new(), None::<Instant>);
        let mut programs = HashMap::new();
        let mut looks = HashMap::<isize, u64>::new();
        let mut tired = HashMap::<isize, Instant>::new();
        let (mut previews, mut next) = (None, 0);
        while !over.load(Relaxed) {
            if listed.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
                let now = list(&all, &mut programs);
                let same =
                    |a: &Found, b: &Found| (a.target.id(), &a.target.name, a.size) == (b.target.id(), &b.target.name, b.size);
                if listed.is_none() || now.len() != all.len() || !now.iter().zip(&all).all(|(a, b)| same(a, b)) {
                    tell(Seen::All(now.clone()));
                }
                (all, listed) = (now, Some(Instant::now()));
            }
            next += 1;
            if let Some(found) = all.get(next % all.len().max(1)) {
                let id = found.target.id();
                if tired.get(&id).is_none_or(|t| t.elapsed() > TIRED) {
                    if previews.is_none() {
                        previews = Previews::new().ok();
                    }
                    match previews.as_mut().map(|p| p.of(&found.target)) {
                        Some(Ok(small)) => {
                            let mut hasher = DefaultHasher::new();
                            small.rgba.hash(&mut hasher);
                            if looks.insert(id, hasher.finish()) != Some(hasher.finish()) {
                                tell(Seen::Picture(id, small));
                            }
                        }
                        _ => _ = tired.insert(id, Instant::now()),
                    }
                }
            }
            let id = |f: &Found| f.target.id();
            let seen = all.iter().all(|f| looks.contains_key(&id(f)) || tired.contains_key(&id(f)));
            std::thread::sleep(if seen { REST } else { QUICK });
        }
    });
    looker
}

/// Everything but our own windows. New ones come last, so that nothing moves away under the mouse.
fn list(before: &[Found], programs: &mut HashMap<u32, Arc<Program>>) -> Vec<Found> {
    let mut now = Vec::new();
    for target in capture::windows().into_iter().chain(capture::monitors()) {
        let process = target.program();
        if process == Some(std::process::id()) {
            continue;
        }
        let Ok(size) = target.size() else { continue };
        let program =
            process.map(|id| programs.entry(id).or_insert_with(|| Arc::new(native::program(id))).clone()).unwrap_or_default();
        now.push(Found { target, size, program });
    }
    let place = |f: &Found| before.iter().position(|b| b.target.id() == f.target.id()).unwrap_or(usize::MAX);
    now.sort_by_key(|f| (!f.target.is_window(), place(f)));
    now
}

/// What the picker shows, and what is chosen there.
#[derive(Default)]
pub struct Picks {
    all: Vec<Found>,
    search: String,
    chosen: Option<isize>,
}

impl Picks {
    pub fn update(&mut self, all: Vec<Found>) {
        let first = self.all.is_empty();
        self.all = all;
        if first && self.chosen.is_none() {
            self.first();
        }
        // Something else must not take the place of what is gone while somebody is about to click.
        self.chosen = self.chosen.filter(|id| self.shown().any(|f| f.target.id() == *id));
    }

    pub fn search(&mut self, text: &str) {
        self.search = text.trim().to_lowercase();
        if self.place().is_none() {
            self.first();
        }
    }

    /// The first window, and never a whole monitor, which takes a click of its own.
    fn first(&mut self) {
        let first = self.shown().find(|f| f.target.is_window()).map(|f| f.target.id());
        self.chosen = first;
    }

    /// First the windows that fit the search, and then the monitors.
    pub fn shown(&self) -> impl Iterator<Item = &Found> {
        self.all.iter().filter(|f| !f.target.is_window() || self.fits(f))
    }

    fn fits(&self, found: &Found) -> bool {
        [&found.target.name, &found.program.name].iter().any(|text| text.to_lowercase().contains(&self.search))
    }

    pub fn choose(&mut self, place: usize) {
        let chosen = self.shown().nth(place).map(|f| f.target.id());
        self.chosen = chosen;
    }

    /// Where the chosen one is among those that are shown.
    pub fn place(&self) -> Option<usize> {
        self.shown().position(|f| Some(f.target.id()) == self.chosen)
    }

    pub fn chosen(&self) -> Option<&Found> {
        self.shown().find(|f| Some(f.target.id()) == self.chosen)
    }
}

/// How to share. Kept for the next time, but never what was shared.
#[derive(Clone, Debug, PartialEq)]
pub struct Choices {
    /// With the paired friends, and not with a code.
    pub friends: bool,
    pub people: usize,
    pub sound: bool,
    /// Automatic, save upload, best motion, sharpest text.
    pub quality: usize,
    /// Numbers of one's own, in place of the quality.
    pub tune: Option<Tune>,
    pub settings: Settings,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tune {
    fps: u32,
    longest: Option<u32>,
    mbps: Option<u32>,
}

const RATES: [u32; 4] = [30, 60, 90, 120];
const SIDES: [u32; 5] = [1280, 1920, 2560, 3440, 3840];
const MBPS: [u32; 12] = [4, 8, 12, 16, 24, 35, 50, 70, 100, 140, 200, 300];

impl Default for Choices {
    fn default() -> Self {
        Self { friends: false, people: 4, sound: true, quality: 0, tune: None, settings: Settings::default() }
    }
}

impl Choices {
    /// What that comes to for something of this size.
    pub fn plan(&self, size: (u32, u32)) -> (Limits, Format) {
        let plain = |longest, fps| (Limits { longest, ..Default::default() }, fps);
        let (mut limits, fps) = match (&self.tune, self.quality) {
            (Some(tune), _) => plain(tune.longest, tune.fps),
            (None, 1) => plain(Some(1920), 60),
            (None, 2) => plain(Some(2560), 120),
            (None, 3) => plain(None, 60),
            _ => plain(None, 120),
        };
        let format = limits.suit(size, fps);
        limits.bitrate = match (&self.tune, self.quality) {
            (Some(tune), _) => tune.mbps.map(|m| m as u64 * 1_000_000),
            (None, 1) => Some(format.bitrate / 2),
            // As much as for twice the pictures, so each of them gets more.
            (None, 3) => Some(limits.suit(size, 120).bitrate),
            _ => None,
        };
        (limits, limits.suit(size, fps))
    }

    /// Starts from the numbers that the quality stands for.
    pub fn fine_tune(&mut self, on: bool, size: (u32, u32)) {
        if on != self.tune.is_some() {
            let (limits, format) = self.plan(size);
            let mbps = limits.bitrate.map(|b| (b / 1_000_000) as u32);
            self.tune = on.then_some(Tune { fps: format.fps, longest: limits.longest, mbps });
        }
    }

    /// One step up or down, for the pictures per second, the size or the rate.
    pub fn step(&mut self, which: i32, up: bool, size: (u32, u32)) {
        let (_, now) = self.plan(size);
        let Some(tune) = &mut self.tune else { return };
        let next = |steps: &[u32], from: u32| {
            if up { steps.iter().find(|s| **s > from) } else { steps.iter().rev().find(|s| **s < from) }.copied()
        };
        let own = size.0.max(size.1);
        match which {
            0 => tune.fps = next(&RATES, tune.fps).unwrap_or(tune.fps),
            1 => {
                let from = tune.longest.unwrap_or(own).min(own);
                let to = next(&SIDES, from);
                // Nothing gets sharper than it is.
                tune.longest = if up { to.filter(|t| *t < own) } else { to.or(tune.longest) };
            }
            _ => tune.mbps = next(&MBPS, (now.bitrate / 1_000_000) as u32).or(tune.mbps),
        }
    }

    fn file() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("beam").join("app.txt"))
    }

    /// Whether the app has ever been used on this PC.
    pub fn exist() -> bool {
        Self::file().is_some_and(|f| f.exists())
    }

    pub fn load() -> Self {
        Self::file().and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(Self::default, |text| Self::read(&text))
    }

    /// Losing them would do no harm.
    pub fn save(&self) -> Result<()> {
        let Some(file) = Self::file() else { return Ok(()) };
        std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
        Ok(std::fs::write(file, self.write())?)
    }

    fn write(&self) -> String {
        let Self { friends, people, sound, quality, tune, settings } = self;
        let mut text = format!("friends {friends}\npeople {people}\nsound {sound}\nquality {quality}\n");
        if let Some(Tune { fps, longest, mbps }) = tune {
            text += &format!("tune {fps} {} {}\n", longest.unwrap_or(0), mbps.unwrap_or(0));
        }
        text + &settings.write()
    }

    /// Whatever makes no sense is left as it usually is.
    fn read(text: &str) -> Self {
        let mut all = Self::default();
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            let number = |n: usize| words.get(n).and_then(|w| w.parse::<u32>().ok());
            match (words[0], number(1)) {
                ("friends", _) => all.friends = words.get(1) == Some(&"true"),
                ("people", Some(n @ 1..=16)) => all.people = n as usize,
                ("sound", _) => all.sound = words.get(1) != Some(&"false"),
                ("quality", Some(n @ 0..=3)) => all.quality = n as usize,
                ("tune", Some(fps)) if RATES.contains(&fps) => {
                    let longest = number(2).filter(|l| SIDES.contains(l));
                    all.tune = Some(Tune { fps, longest, mbps: number(3).filter(|m| (1..=300).contains(m)) });
                }
                _ => all.settings.read(line),
            }
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: (u32, u32) = (3440, 1440);

    #[test]
    fn each_quality_means_something_else() {
        let plan = |quality, size| {
            let f = Choices { quality, ..Default::default() }.plan(size).1;
            (f.width, f.height, f.fps, f.bitrate / 1_000_000)
        };
        assert_eq!(plan(0, WIDE), (3440, 1440, 120, 35));
        assert_eq!(plan(1, WIDE), (1920, 804, 60, 4));
        assert_eq!(plan(2, WIDE), (2560, 1072, 120, 19));
        assert_eq!(plan(3, WIDE), (3440, 1440, 60, 35));
        assert_eq!(plan(1, (1280, 720)), (1280, 720, 60, 4), "nothing is made larger");
    }

    #[test]
    fn fine_tuning_starts_where_the_quality_was() {
        let mut choices = Choices { quality: 1, ..Default::default() };
        let before = choices.plan(WIDE).1;
        choices.fine_tune(true, WIDE);
        assert_eq!(choices.plan(WIDE).1.width, before.width);
        assert_eq!(choices.plan(WIDE).1.fps, 60);
        choices.step(0, true, WIDE);
        choices.step(1, true, WIDE);
        choices.step(2, true, WIDE);
        let now = choices.plan(WIDE).1;
        assert_eq!((now.width, now.fps, now.bitrate), (2560, 90, 8_000_000));
        // All the way up and down, and never out of it.
        for up in [true, false] {
            for which in 0..3 {
                for _ in 0..20 {
                    choices.step(which, up, WIDE);
                }
            }
            let now = choices.plan(WIDE).1;
            let most = if up { (3440, 120, 300_000_000) } else { (1280, 30, 4_000_000) };
            assert_eq!((now.width, now.fps, now.bitrate), most);
        }
        choices.fine_tune(false, WIDE);
        assert_eq!(choices.plan(WIDE).1.width, before.width);
    }

    #[test]
    fn choices_are_kept_and_nonsense_is_not() {
        let mut choices = Choices {
            friends: true,
            people: 7,
            sound: false,
            quality: 2,
            tune: None,
            settings: Settings { visible: true, ..Default::default() },
        };
        assert_eq!(Choices::read(&choices.write()), choices);
        choices.fine_tune(true, WIDE);
        choices.step(2, true, WIDE);
        assert_eq!(Choices::read(&choices.write()), choices);
        for text in [
            "",
            "people 0\nquality 9",
            "tune 1000 5 5",
            "people\ntune\n\n \u{0}",
            "people -4",
            "visible\nvisible 1",
            "friends",
            "friends 1",
        ] {
            assert_eq!(Choices::read(text), Choices::default(), "{text:?}");
        }
    }

    fn found(names: &[&str]) -> Vec<Found> {
        // Real ones cannot be made up, but their names can.
        let monitor = capture::monitors().into_iter().next().expect("a monitor");
        names
            .iter()
            .map(|name| {
                let mut target = monitor.clone();
                target.name = (*name).into();
                Found { target, size: WIDE, program: Default::default() }
            })
            .collect()
    }

    #[test]
    fn a_monitor_is_never_chosen_by_itself() {
        let mut picks = Picks::default();
        picks.update(found(&["Main monitor"]));
        assert!(picks.chosen().is_none());
        picks.search("nothing");
        assert!(picks.chosen().is_none());
        picks.choose(0);
        assert!(picks.chosen().is_some());
        // It is unplugged.
        picks.update(Vec::new());
        assert!(picks.chosen().is_none() && picks.place().is_none());
    }
}
