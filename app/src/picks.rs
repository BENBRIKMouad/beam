//! What there is to share.
use crate::manner::Thing;
use crate::native::{self, Program};
use beam::capture::{self, Target};
use beam::peek::{Previews, Small, Tools};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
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
pub struct Looker {
    over: Arc<AtomicBool>,
}

impl Drop for Looker {
    fn drop(&mut self) {
        self.over.store(true, Relaxed);
    }
}

/// Between two previews. Each takes the graphics card a moment, and some of their drivers a little memory that they
/// give back late. So it is quick only until everything has a picture.
const REST: Duration = Duration::from_millis(400);
const QUICK: Duration = Duration::from_millis(40);
/// For how long to leave something alone that shows nothing.
const TIRED: Duration = Duration::from_secs(5);

/// The tools for the first look. They take longer than the window, so they are made beside it.
pub type Early = std::thread::JoinHandle<Option<Tools>>;

pub fn begin() -> Early {
    std::thread::spawn(|| Tools::new().ok())
}

pub fn look(mut early: Option<Early>, tell: impl Fn(Seen) + Send + 'static) -> Looker {
    let over = Arc::new(AtomicBool::new(false));
    let looker = Looker { over: over.clone() };
    std::thread::spawn(move || {
        let (mut all, mut listed) = (Vec::<Found>::new(), None::<Instant>);
        let mut programs = HashMap::new();
        let mut looks = HashMap::<isize, u64>::new();
        let mut tired = HashMap::<isize, Instant>::new();
        let (mut previews, mut next, mut before) = (None::<Previews>, 0, None::<Instant>);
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
            if previews.is_none() {
                let made = early.take().and_then(|t| t.join().ok()).flatten();
                previews = made.or_else(|| Tools::new().ok()).map(Previews::new);
            }
            let id = |f: &Found| f.target.id();
            let seen = all.iter().all(|f| looks.contains_key(&id(f)) || tired.contains_key(&id(f)));
            let turn = !seen || before.is_none_or(|t| t.elapsed() > REST);
            if turn {
                (next, before) = (next + 1, Some(Instant::now()));
            }
            if let Some(found) = all.get(next % all.len().max(1)).filter(|_| turn) {
                let id = found.target.id();
                if tired.get(&id).is_none_or(|t| t.elapsed() > TIRED) {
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
            std::thread::sleep(if seen { REST } else { QUICK });
            // The first page is there all the time, and somebody may play a game beside it. That gets the whole graphics card.
            while seen && !native::in_front() && !over.load(Relaxed) {
                std::thread::sleep(REST);
            }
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
        // Some programs keep a window of a pixel or so, in which there is nothing to see.
        if target.is_window() && size.0.min(size.1) < 32 {
            continue;
        }
        let program =
            process.map(|id| programs.entry(id).or_insert_with(|| Arc::new(native::program(id))).clone()).unwrap_or_default();
        now.push(Found { target, size, program });
    }
    // The first list already has windows before monitors.
    if !before.is_empty() && now.len() > 1 {
        keep_order(before, &mut now);
    }
    now
}

fn keep_order(before: &[Found], now: &mut [Found]) {
    let key = |f: &Found| (f.target.id(), f.target.is_window());
    if before.iter().map(key).eq(now.iter().map(key)) {
        return;
    }
    let mut places = HashMap::with_capacity(before.len());
    for (i, found) in before.iter().enumerate() {
        places.entry(found.target.id()).or_insert(i);
    }
    now.sort_by_cached_key(|f| (!f.target.is_window(), places.get(&f.target.id()).copied().unwrap_or(usize::MAX)));
}

/// What the picker shows, and what is chosen there.
#[derive(Default)]
pub struct Picks {
    all: Vec<Found>,
    search: String,
    chosen: Option<isize>,
    /// The other one of two things, and whether the next click chooses it.
    second: Option<isize>,
    adding: bool,
    /// What is shared already, by its place there. It cannot be chosen once more.
    taken: [Option<isize>; 2],
}

impl Picks {
    pub fn update(&mut self, all: Vec<Found>) {
        let first = self.all.is_empty();
        self.all = all;
        if first && self.chosen.is_none() {
            self.first();
        }
        // Something else must not take the place of what is gone while somebody is about to click.
        let there = |id: &isize| self.all.iter().any(|f| f.target.id() == *id);
        let (chosen, second) = (self.chosen.filter(there), self.second.filter(there));
        (self.chosen, self.second) = (chosen, second.filter(|_| chosen.is_some()));
        self.adding &= chosen.is_some();
        if !self.is_pair() && self.place().is_none() {
            self.chosen = None;
        }
    }

    /// Two things are chosen, or will be. Then a search takes neither of them away.
    fn is_pair(&self) -> bool {
        self.adding || self.second.is_some()
    }

    pub fn search(&mut self, text: &str) {
        self.search = text.trim().to_lowercase();
        if !self.is_pair() && self.place().is_none() {
            self.first();
        }
    }

    /// What was typed there.
    pub fn searched(&self) -> &str {
        &self.search
    }

    /// The first window, and never a whole monitor, which takes a click of its own.
    fn first(&mut self) {
        let first = self.shown().find(|f| f.target.is_window() && self.taken(f).is_none()).map(|f| f.target.id());
        self.chosen = first;
    }

    /// First the windows that fit the search, and then the monitors.
    pub fn shown(&self) -> impl Iterator<Item = &Found> {
        self.all.iter().filter(|f| !f.target.is_window() || self.fits(f))
    }

    /// How large what is chosen can get. A window can fill the largest monitor later, however small it is now.
    pub fn most(&self) -> Option<(u32, u32)> {
        let chosen = self.chosen()?;
        let monitors = self.all.iter().filter(|f| chosen.target.is_window() && !f.target.is_window());
        monitors.map(|f| f.size).chain([chosen.size]).max_by_key(|size| (size.0.max(size.1), size.0.min(size.1)))
    }

    /// How many windows there are, whatever is searched for.
    pub fn windows(&self) -> usize {
        self.all.iter().filter(|f| f.target.is_window()).count()
    }

    fn fits(&self, found: &Found) -> bool {
        [&found.target.name, &found.program.name].iter().any(|text| text.to_lowercase().contains(&self.search))
    }

    pub fn choose(&mut self, place: usize) {
        let chosen = self.shown().nth(place).filter(|f| self.taken(f).is_none()).map(|f| f.target.id());
        if chosen.is_none() || chosen != self.second {
            self.chosen = chosen;
        }
    }

    /// These are shared already.
    pub fn take(&mut self, taken: [Option<isize>; 2]) {
        self.taken = taken;
    }

    /// The place of what is shared already.
    pub fn taken(&self, found: &Found) -> Option<usize> {
        self.taken.iter().position(|id| *id == Some(found.target.id()))
    }

    /// The next click chooses the second one, or does not any more.
    pub fn add(&mut self, adding: bool) {
        self.adding = adding && self.chosen.is_some();
    }

    pub fn is_adding(&self) -> bool {
        self.adding
    }

    /// This is the second one. Everything is shown again, so that both can be seen.
    pub fn choose_second(&mut self, place: usize) {
        let second = self.shown().nth(place).map(|f| f.target.id()).filter(|id| Some(*id) != self.chosen);
        if second.is_some() {
            (self.second, self.adding) = (second, false);
            self.search.clear();
        }
    }

    pub fn only_one(&mut self) {
        (self.second, self.adding) = (None, false);
        if self.place().is_none() {
            self.first();
        }
    }

    /// The second one comes first.
    pub fn turn(&mut self) {
        if self.second.is_some() {
            std::mem::swap(&mut self.chosen, &mut self.second);
        }
    }

    /// Where the chosen one is among those that are shown.
    pub fn place(&self) -> Option<usize> {
        self.shown().position(|f| Some(f.target.id()) == self.chosen)
    }

    pub fn second_place(&self) -> Option<usize> {
        self.shown().position(|f| Some(f.target.id()) == self.second)
    }

    pub fn chosen(&self) -> Option<&Found> {
        self.all.iter().find(|f| Some(f.target.id()) == self.chosen)
    }

    pub fn second(&self) -> Option<&Found> {
        self.all.iter().find(|f| Some(f.target.id()) == self.second)
    }

    /// What the choices for the chosen one belong to.
    pub fn thing(&self) -> Thing {
        self.thing_of(self.chosen())
    }

    pub fn thing_of(&self, found: Option<&Found>) -> Thing {
        match found {
            Some(found) if found.target.is_window() => Thing::program(&found.program.name),
            Some(found) => Thing::Monitor(self.number(found)),
            None => Thing::Nameless,
        }
    }

    /// The first monitor is 1.
    pub fn number(&self, monitor: &Found) -> u32 {
        let mut monitors = self.shown().filter(|f| !f.target.is_window());
        monitors.position(|f| f.target.id() == monitor.target.id()).unwrap_or(0) as u32 + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: (u32, u32) = (3440, 1440);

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
        assert_eq!(picks.thing(), Thing::Monitor(1));
        // It is unplugged.
        picks.update(Vec::new());
        assert!(picks.chosen().is_none() && picks.place().is_none());
    }

    fn window(id: isize, name: &str) -> Found {
        Found { target: Target::window(name.into(), id), size: WIDE, program: Default::default() }
    }

    #[test]
    fn old_windows_keep_their_places_and_new_ones_keep_their_order() {
        let before = [window(1, "First"), window(2, "Closed"), window(3, "Third"), window(1, "Duplicate")];
        let mut now = [window(5, "New"), window(3, "Third"), window(4, "Also new"), window(1, "First"), window(1, "Duplicate")];
        keep_order(&before, &mut now);
        assert_eq!(now.map(|f| f.target.name), ["First", "Duplicate", "Third", "New", "Also new"]);
    }

    #[test]
    fn a_window_can_get_as_large_as_the_largest_monitor() {
        let window = |size| Found { target: Target::window("Notes".into(), 1), size, program: Default::default() };
        let monitor = |size| Found { size, ..found(&["Monitor"]).remove(0) };
        let most = |all: Vec<Found>, place| {
            let mut picks = Picks::default();
            picks.update(all);
            picks.choose(place);
            picks.most()
        };
        let all = |size| vec![window(size), monitor((1920, 1080)), monitor((3440, 1440)), monitor((1080, 1920))];
        assert_eq!(most(all((400, 300)), 0), Some((3440, 1440)));
        // It reaches over more than one of them.
        assert_eq!(most(all((5000, 1000)), 0), Some((5000, 1000)));
        // A monitor stays as large as it is.
        assert_eq!(most(all((400, 300)), 1), Some((1920, 1080)));
        assert_eq!(most(vec![window((400, 300))], 0), Some((400, 300)));
    }

    #[test]
    fn two_things_stay_chosen_whatever_is_searched_for() {
        let some = [window(1, "Glider"), window(2, "Browser"), window(3, "Notes")];
        let mut picks = Picks::default();
        picks.update(some.to_vec());
        let ids = |picks: &Picks| [picks.chosen(), picks.second()].map(|f| f.map(|f| f.target.id()));
        assert_eq!(ids(&picks), [Some(1), None]);
        picks.add(true);
        // The same one cannot be both.
        picks.choose_second(0);
        assert!(picks.is_adding());
        picks.search("brow");
        assert_eq!((ids(&picks), picks.place()), ([Some(1), None], None));
        picks.choose_second(0);
        assert_eq!((ids(&picks), picks.is_adding(), picks.second_place()), ([Some(1), Some(2)], false, Some(1)));
        picks.search("notes");
        assert_eq!(ids(&picks), [Some(1), Some(2)]);
        picks.search("");
        picks.choose(1);
        assert_eq!(ids(&picks), [Some(1), Some(2)], "the second one does not come first by accident");
        picks.turn();
        assert_eq!(ids(&picks), [Some(2), Some(1)]);
        picks.choose(2);
        assert_eq!(ids(&picks), [Some(3), Some(1)]);
        // One of them closes.
        picks.update(some[1..].to_vec());
        assert_eq!(ids(&picks), [Some(3), None]);
        // What is shared already is out of reach.
        let mut picks = Picks::default();
        picks.take([Some(1), None]);
        picks.update(some.to_vec());
        assert_eq!(ids(&picks), [Some(2), None]);
        picks.choose(0);
        assert_eq!(ids(&picks), [None; 2]);
    }
}
