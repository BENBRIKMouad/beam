//! What there is to share.
use crate::manner::Thing;
use crate::native::{self, Program};
use beam::capture::{self, Target};
use beam::peek::{Previews, SMALL, Small, Tools};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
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
    /// The one that somebody looks at closely, as sharp as it is shown.
    Sharp(isize, Small),
}

/// Looks around on a thread of its own, until it is dropped.
pub struct Looker {
    over: Arc<AtomicBool>,
    eye: Eye,
}

/// What is looked at closely, and how wide and high it is shown.
type Eye = Arc<Mutex<Option<(isize, (u32, u32))>>>;

impl Looker {
    /// This one is in the middle now, and is shown that large. It gets new pictures all the time.
    pub fn look_at(&self, what: Option<(isize, (u32, u32))>) {
        *self.eye.lock().unwrap() = what;
    }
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
/// Between two pictures of what is looked at closely.
const CLOSE: Duration = Duration::from_millis(60);
/// For how long to leave something alone that shows nothing.
const TIRED: Duration = Duration::from_secs(5);

/// How old a list may get.
const OLD: Duration = Duration::from_secs(1);

type Programs = HashMap<u32, Arc<Program>>;

/// What the first look begins with. It takes longer than the window, so it is made beside it.
pub struct Early {
    list: JoinHandle<(Vec<Found>, Programs, Instant)>,
    tools: JoinHandle<Option<Tools>>,
}

impl Early {
    pub fn begin() -> Self {
        let list = std::thread::spawn(|| {
            let mut programs = Programs::new();
            (list(&[], &mut programs), programs, Instant::now())
        });
        Self { list, tools: std::thread::spawn(|| Tools::new().ok()) }
    }
}

pub fn look(early: Option<Early>, tell: impl Fn(Seen) + Send + 'static) -> Looker {
    let over = Arc::new(AtomicBool::new(false));
    let eye = Eye::default();
    let looker = Looker { over: over.clone(), eye: eye.clone() };
    std::thread::spawn(move || {
        let (mut all, mut listed) = (Vec::<Found>::new(), None::<Instant>);
        let (mut early, mut tools) = early.map(|e| (e.list, e.tools)).unzip();
        let mut programs = Programs::new();
        let mut looks = HashMap::<isize, u64>::new();
        let mut tired = HashMap::<isize, Instant>::new();
        let (mut previews, mut next, mut before) = (None::<Previews>, 0, None::<Instant>);
        while !over.load(Relaxed) {
            if listed.is_none_or(|t| t.elapsed() > OLD) {
                // If the window came late, some of it may be gone by now.
                let early = early.take().and_then(|t| t.join().ok()).filter(|(.., made)| made.elapsed() < OLD);
                let now = match early {
                    Some((now, known, _)) => {
                        programs = known;
                        now
                    }
                    None => list(&all, &mut programs),
                };
                let same =
                    |a: &Found, b: &Found| (a.target.id(), &a.target.name, a.size) == (b.target.id(), &b.target.name, b.size);
                if listed.is_none() || now.len() != all.len() || !now.iter().zip(&all).all(|(a, b)| same(a, b)) {
                    tell(Seen::All(now.clone()));
                }
                (all, listed) = (now, Some(Instant::now()));
            }
            if previews.is_none() {
                let made = tools.take().and_then(|t| t.join().ok()).flatten();
                previews = made.or_else(|| Tools::new().ok()).map(Previews::new);
            }
            let close = eye.lock().unwrap().and_then(|(id, size)| Some((all.iter().find(|f| f.target.id() == id)?, size)));
            if let Some(previews) = previews.as_mut() {
                let id = close.map_or(0, |(f, _)| f.target.id());
                let rests = tired.get(&id).is_some_and(|t| t.elapsed() < TIRED);
                let (target, room) = close.filter(|_| !rests).map_or((None, SMALL), |(f, size)| (Some(&f.target), size));
                match previews.close_up(target, room) {
                    Ok(Some(sharp)) => tell(Seen::Sharp(id, sharp)),
                    Ok(None) => {}
                    Err(_) => _ = tired.insert(id, Instant::now()),
                }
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
            std::thread::sleep(if !seen {
                QUICK
            } else if close.is_some() {
                CLOSE
            } else {
                REST
            });
            // The room is there all the time, and somebody may play a game beside it. That gets the whole graphics card.
            while seen && !native::in_front() && !over.load(Relaxed) {
                std::thread::sleep(REST);
            }
        }
    });
    looker
}

/// Everything but our own windows. New ones come last, so that nothing moves away under the mouse.
fn list(before: &[Found], programs: &mut Programs) -> Vec<Found> {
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

    #[test]
    fn an_early_list_counts_only_while_it_is_new() {
        let first = |list: JoinHandle<_>| {
            let (tell, told) = std::sync::mpsc::channel();
            // Without tools, as if the graphics card had failed.
            let early = Early { list, tools: std::thread::spawn(|| None) };
            let _looker = look(Some(early), move |seen| _ = tell.send(seen));
            match told.recv_timeout(Duration::from_secs(20)) {
                Ok(Seen::All(all)) => all.iter().any(|f| f.target.name == "Made up"),
                _ => panic!("it begins with a list"),
            }
        };
        let made = |ago| std::thread::spawn(move || (found(&["Made up"]), Programs::new(), Instant::now() - ago));
        assert!(first(made(Duration::ZERO)));
        assert!(!first(made(OLD)));
        assert!(!first(std::thread::spawn(|| std::panic::resume_unwind(Box::new("it failed")))));
    }

    #[test]
    fn two_things_stay_chosen_whatever_is_searched_for() {
        let window = |id, name: &str| Found { target: Target::window(name.into(), id), size: WIDE, program: Default::default() };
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
