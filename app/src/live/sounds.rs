//! The soundboard in the windows: in one's own share, in the small bar, over the video of a friend, and in the settings.
use super::*;
use crate::jam::{Entry, Jam, News, Status};
use crate::shelf::{self, Fate, Shelf, Theirs};
use beam::clip::{self, Clip, Label, Playing, SIGNS, Tape, Unfit};
use beam::event::{Brought, By, Played as Heard};
use beam::jukebox::{Sounds, WAIT};
use beam::pause::Key;
use slint::winit_030::winit::event::WindowEvent;
use std::path::PathBuf;
use std::sync::atomic::AtomicU32;

/// What is listened to when it is the one that is just being made.
const NEW: i32 = -2;
/// How many parts of a new sound are drawn.
const PARTS: usize = 110;

/// What there is to do with sounds, also while nothing is shared.
#[derive(Default)]
pub(super) struct Desk {
    shelf: RefCell<Shelf>,
    making: RefCell<Option<Making>>,
    /// Only this PC hears it. By its number, or `NEW`.
    trial: RefCell<Option<(i32, Playing)>>,
    /// Those from friends that somebody has listened to.
    known: RefCell<HashSet<u32>>,
    /// Tells apart files that are read, of which only the last one counts.
    reading: Cell<u64>,
    beat: Timer,
    ear: Arc<AtomicU32>,
}

/// A new sound.
struct Making {
    tape: Tape,
    ends: (f32, f32),
    key: Option<Key>,
}

/// How the soundboard of a share is, besides what the engine knows.
pub(super) struct Playful {
    pub friends_play: bool,
    /// What was said about everybody, for as long as nobody is there.
    hears: bool,
    plays: bool,
    /// Nothing is heard on this PC.
    deaf: bool,
    jam: Jam,
}

impl Playful {
    pub fn new(friends_play: bool) -> Self {
        Self { friends_play, hears: true, plays: friends_play, deaf: false, jam: Jam::default() }
    }
}

/// Lists that stay the same while what is in them changes.
fn lists(board: &Board) {
    board.set_all(ModelRc::new(VecModel::<Sound>::default()));
    board.set_gifts(ModelRc::new(VecModel::<Sound>::default()));
    board.set_mine(ModelRc::new(VecModel::<Sound>::default()));
    board.set_allowed(ModelRc::new(VecModel::<Sound>::default()));
    board.set_listeners(ModelRc::new(VecModel::<Listener>::default()));
    board.set_played(ModelRc::new(VecModel::<Played>::default()));
}

/// Changes only the lines that are different.
fn even<T: Clone + PartialEq + 'static>(list: &ModelRc<T>, rows: Vec<T>) {
    let Some(list) = list.as_any().downcast_ref::<VecModel<T>>() else { return };
    while list.row_count() > rows.len() {
        list.remove(list.row_count() - 1);
    }
    for (place, row) in rows.into_iter().enumerate() {
        match list.row_data(place) {
            Some(old) if old == row => {}
            Some(_) => list.set_row_data(place, row),
            None => list.push(row),
        }
    }
}

/// The last of these keys.
fn cap(key: Option<Key>) -> SharedString {
    let all = key.map(|k| k.to_string()).unwrap_or_default();
    all.rsplit('+').next().unwrap_or_default().into()
}

fn keys(key: Option<Key>) -> SharedString {
    key.map(|k| k.to_string()).unwrap_or_default().into()
}

/// Takes the files that somebody holds over the window or drops there.
pub(super) fn takes(event: &WindowEvent) {
    match event {
        WindowEvent::HoveredFile(_) => later(|app| app.window.global::<Maker>().set_over(app.takes_files())),
        WindowEvent::HoveredFileCancelled => later(|app| app.window.global::<Maker>().set_over(false)),
        WindowEvent::DroppedFile(file) => {
            let file = file.clone();
            later(move |app| app.dropped(file));
        }
        _ => {}
    }
}

impl App {
    pub(super) fn connect_sounds(&self) {
        let (board, maker) = (self.window.global::<Board>(), self.window.global::<Maker>());
        lists(&board);
        self.connect_board(&board);
        board.on_add(|| later(App::add_sound));
        board.on_bring_back(|| later(|app| app.change_shelf(Shelf::bring_back)));
        board.on_acted(|| later(App::act));
        board.on_let_hear(|id, yes| later(move |app| app.let_hear(id.parse().ok(), yes)));
        board.on_let_play(|id, yes| later(move |app| app.let_play(id.parse().ok(), yes)));
        board.on_try(|id| later(move |app| app.try_gift(id)));
        board.on_allow(|id, yes| {
            later(move |app| {
                app.hush_here();
                app.change_shelf(|shelf| shelf.allow(id as u32, yes));
            })
        });
        board.on_undo(|id| later(move |app| app.change_shelf(|shelf| shelf.undo(id as u32))));
        board.on_throw_away(|id| later(move |app| app.change_shelf(|shelf| shelf.throw_away(id as u32))));
        board.on_set_keys(|id| later(move |app| app.listen_for(id)));
        board.on_no_keys(|id| later(move |app| app.set_sound_key(id, None)));
        maker.set_all_signs(ModelRc::new(VecModel::from_iter(SIGNS.map(SharedString::from))));
        maker.on_choose(|| later(App::choose_sound));
        maker.on_listen(|| later(App::try_new));
        maker.on_move(|first, at| later(move |app| app.move_end(first, at)));
        maker.on_add(|| later(App::keep_new));
        maker.on_again(|| later(App::begin_new));
        maker.on_set_keys(|| later(|app| app.listen_for(-1)));
        maker.on_back(|| later(App::leave_new));
        // Making and reading them takes a moment.
        std::thread::spawn(|| {
            let shelf = Shelf::open(Settings::place("sounds"));
            later(move |app| {
                app.desk.shelf.replace(shelf);
                app.changed_shelf();
            });
        });
    }

    /// What every window with these buttons can do.
    fn connect_board(&self, board: &Board) {
        board.on_play(|id| later(move |app| app.play_sound(id as u32)));
        board.on_turn_deaf(|| later(App::turn_deaf));
        board.on_turned(|volume| later(move |app| app.set_ear(volume)));
    }

    pub(super) fn connect_bar(&self, bar: &BarWindow) {
        let board = bar.global::<Board>();
        lists(&board);
        self.connect_board(&board);
        board.on_acted(|| later(App::act));
        bar.on_sounds(|| {
            later(|app| {
                app.show_window();
                app.window.set_page(Page::Sharing);
                app.window.global::<Board>().set_view(View::People);
                app.window.global::<Room>().set_panel(Panel::Sounds);
            })
        });
    }

    // One's own share.

    /// What the engine needs to know of all this for a share.
    pub(super) fn sounds(&self, friends_play: bool, deaf: bool) -> Sounds {
        let (settings, board) = (self.settings.borrow(), self.window.global::<Board>());
        let volume = if deaf { 0 } else { settings.soundboard.own_volume };
        let all = self.desk.shelf.borrow().sounds(|n| board.invoke_starter(n as i32).into());
        Sounds { on: settings.soundboard.access != Access::Off, friends_play, volume, ..all }
    }

    /// Tells the share about it.
    pub(super) fn deal(&self) {
        let how = self.share.borrow().as_ref().map(|s| (s.playful.friends_play, s.playful.deaf));
        if let Some((friends_play, deaf)) = how {
            let sounds = self.sounds(friends_play, deaf);
            self.control(|c| c.sounds(sounds.clone()));
        }
    }

    /// Does something with the sounds that are kept, and shows that everywhere.
    fn change_shelf(&self, act: impl FnOnce(&mut Shelf)) {
        act(&mut self.desk.shelf.borrow_mut());
        self.changed_shelf();
    }

    pub(super) fn changed_shelf(&self) {
        self.deal();
        self.set_shortcuts();
        self.show_shelf();
        self.show_board();
    }

    /// Whatever was thrown away on the page that is left now is gone for good.
    pub(super) fn left_sounds(&self) {
        self.hush_here();
        self.desk.shelf.borrow_mut().tidy();
        self.show_shelf();
    }

    pub(super) fn forget_sounds(&self, tag: &str) {
        self.change_shelf(|shelf| shelf.forget(tag));
    }

    /// A friend has sent one. Nothing pops up, so only a small number says so.
    pub(super) fn brought(&self, new: Brought) {
        self.change_shelf(|shelf| _ = shelf.take(&new.tag, &new.print, new.label, new.clip));
    }

    pub(super) fn play_sound(&self, id: u32) {
        self.control(|c| c.play_sound(id));
        self.beat();
    }

    pub(super) fn heard_sound(&self, heard: Option<Heard>) {
        let found = heard.map(|heard| {
            let by = match heard.by {
                By::You | By::Host => None,
                By::Friend(_) | By::Someone => Some(self.player()),
            };
            (heard.label, by)
        });
        if let (Some((label, by)), Some(share)) = (found, self.share.borrow_mut().as_mut()) {
            share.playful.jam.played(label, by);
        }
        self.beat();
    }

    /// The viewer who plays right now.
    fn player(&self) -> (u64, String) {
        let share = self.share.borrow();
        let control = share.as_ref().and_then(|s| s.running.control.get());
        let id = control.and_then(|c| c.soundboard().now?.viewer).unwrap_or(u64::MAX);
        let watcher = control.and_then(|c| c.watchers().into_iter().find(|w| w.viewer.id == id));
        let someone = || self.window.global::<Board>().invoke_someone();
        (id, watcher.map_or_else(someone, |w| self.name_of(&w.viewer)).into())
    }

    fn let_hear(&self, viewer: Option<u64>, yes: bool) {
        self.control(|c| c.let_hear(viewer, yes));
        if let (None, Some(share)) = (viewer, self.share.borrow_mut().as_mut()) {
            share.playful.hears = yes;
        }
        self.show_board();
    }

    fn let_play(&self, viewer: Option<u64>, yes: bool) {
        let name = viewer.and_then(|id| self.names().into_iter().find(|(v, _)| *v == id));
        self.control(|c| c.let_play(viewer, yes));
        if let Some(share) = self.share.borrow_mut().as_mut() {
            match name {
                Some((id, name)) => share.playful.jam.let_play(id, name, yes),
                None if viewer.is_none() => share.playful.plays = yes,
                None => {}
            }
        }
        self.show_board();
    }

    /// Everybody who watches.
    fn names(&self) -> Vec<(u64, String)> {
        let share = self.share.borrow();
        let watchers = share.as_ref().and_then(|s| s.running.control.get()).map(Control::watchers).unwrap_or_default();
        watchers.iter().map(|w| (w.viewer.id, self.name_of(&w.viewer).into())).collect()
    }

    fn turn_deaf(&self) {
        if let Some(share) = self.share.borrow_mut().as_mut() {
            share.playful.deaf = !share.playful.deaf;
        }
        self.deal();
        self.show_board();
    }

    fn set_ear(&self, volume: f32) {
        let percent = (volume * 100.0).round() as u32;
        if self.settings.borrow().soundboard.own_volume != percent {
            self.settings.adjust(|s| s.soundboard.own_volume = percent);
            if let Some(share) = self.share.borrow_mut().as_mut() {
                share.playful.deaf = false;
            }
            self.other_ear();
        }
    }

    /// Our own sounds are louder or quieter here now.
    pub(super) fn other_ear(&self) {
        self.desk.ear.store(self.settings.borrow().soundboard.own_volume, SeqCst);
        self.deal();
        self.show_board();
    }

    /// What can be done about whatever the line beside the buttons says.
    fn act(&self) {
        match self.status() {
            Status::Stopped(id, _) => self.let_play(Some(id), true),
            Status::Plays(Entry { by: Some((id, _)), .. }) => self.let_play(Some(id), false),
            Status::Nothing => self.show_my_sounds(),
            _ => {}
        }
    }

    /// Where their keys are.
    fn show_my_sounds(&self) {
        self.show_window();
        self.window.set_page(Page::Settings);
        let name = self.window.global::<Index>().get_sounds().name;
        self.window.global::<Wish>().set_search(name);
    }

    fn status(&self) -> Status {
        let share = self.share.borrow();
        let Some(share) = share.as_ref() else { return Status::Nothing };
        let state = share.running.control.get().map(Control::soundboard).unwrap_or_default();
        share.playful.jam.status(&state, share.state.paused)
    }

    /// Shows how it is, wherever that can be seen.
    pub(super) fn show_board(&self) {
        self.show_own_board();
        if let Some(watch) = self.watch.borrow().as_ref() {
            watch.show_board(&self.settings.borrow());
        }
    }

    fn show_own_board(&self) {
        let status = self.status();
        let share = self.share.borrow();
        let w = &self.window;
        let say = w.global::<Board>();
        let settings = self.settings.borrow();
        let Some(share) = share.as_ref().filter(|_| settings.soundboard.access != Access::Off) else { return say.set_on(false) };
        let control = share.running.control.get();
        let state = control.map(Control::soundboard).unwrap_or_default();
        let (now, wait) = (state.now.as_ref(), state.wait);
        let paused = share.state.paused;
        let along = match now {
            Some(now) => now.since.as_secs_f32() / now.length.as_secs_f32().max(0.1),
            None => 1.0 - wait.as_secs_f32() / WAIT.as_secs_f32(),
        };
        let shelf = self.desk.shelf.borrow();
        let has_keys = shelf.mine.iter().any(|m| !m.gone && m.key.is_some());
        let (sign, line, act) = match &status {
            Status::Nothing if has_keys => ("", say.invoke_keys_work(), "".into()),
            Status::Nothing => ("", "".into(), if shelf.mine.is_empty() { "".into() } else { say.invoke_no_keys_yet() }),
            Status::Stopped(_, name) => ("", say.invoke_stopped(name.into()), say.invoke_undo_it()),
            Status::Paused => ("", say.invoke_wait_for_you(), "".into()),
            Status::Soon(seconds) => ("", say.invoke_again_in(*seconds as i32), "".into()),
            Status::Plays(entry) => {
                let who = entry.by.as_ref().map(|(_, name)| SharedString::from(name)).unwrap_or_default();
                let line = format!("{}, {}", entry.label.name, say.invoke_by(who.clone()));
                (&entry.label.sign[..], line.into(), if entry.by.is_some() { say.invoke_stop_them(who) } else { "".into() })
            }
        };
        let all: Vec<Sound> = shelf
            .mine
            .iter()
            .filter(|m| !m.gone)
            .map(|m| {
                let starter = m.starter.map(|n| Label::new(&say.invoke_starter(n as i32), &m.label.sign));
                let label = starter.as_ref().unwrap_or(&m.label);
                let (id, name, sign) = (m.id as i32, label.name.as_str().into(), label.sign.as_str().into());
                Sound { id, name, sign, keys: keys(m.key), cap: cap(m.key), ..Default::default() }
            })
            .collect();
        let (fresh, fresh_line) = self.fresh_from(&shelf, &say);
        let show = |board: Board| {
            board.set_on(true);
            even(&board.get_all(), all.clone());
            board.set_now(now.map_or(-1, |now| now.id as i32));
            board.set_waits(now.is_none() && !paused && !wait.is_zero());
            board.set_rests(now.is_some() || paused || !wait.is_zero());
            board.set_along(along);
            board.set_sign(sign.into());
            board.set_line(line.clone());
            board.set_act(act.clone());
            board.set_deaf(share.playful.deaf);
            board.set_fresh(fresh);
            board.set_fresh_line(fresh_line.clone());
        };
        show(w.global::<Board>());
        self.bar.borrow().as_ref().inspect(|bar| show(bar.global::<Board>()));
        if say.get_view() == View::People {
            self.show_people_of(share, &say);
        }
    }

    fn fresh_from(&self, shelf: &Shelf, board: &Board) -> (i32, SharedString) {
        let line = |count, gift: &Theirs, friend: String| {
            (count, board.invoke_fresh_from(count, gift.label.name.as_str().into(), friend.into()))
        };
        let mut pending = shelf.new_ones().peekable();
        let Some(first) = pending.next() else { return (0, "".into()) };
        let mut from_first = 1;
        while pending.next_if(|t| t.tag == first.tag).is_some() {
            from_first += 1;
        }
        if pending.peek().is_none() {
            let Some(friend) = self.friend_of(&first.tag) else { return (0, "".into()) };
            return line(from_first, first, friend);
        }

        // Keep the first gift in shelf order, even when the friends are listed in another order.
        let mut by_tag = HashMap::new();
        by_tag.insert(&first.tag, (0, first, from_first));
        for (i, gift) in pending.enumerate() {
            by_tag.entry(&gift.tag).or_insert((i + 1, gift, 0)).2 += 1;
        }
        let friends = self.friends.borrow();
        let mut earliest = None;
        let mut count = 0;
        for (name, tag) in friends.iter() {
            let Some((i, gift, n)) = by_tag.remove(tag) else { continue };
            count += n;
            if earliest.is_none_or(|(place, _, _)| i < place) {
                earliest = Some((i, gift, name));
            }
            if by_tag.is_empty() {
                break;
            }
        }
        let Some((_, gift, friend)) = earliest else { return (0, "".into()) };
        line(count, gift, state::plain(friend))
    }

    fn show_people_of(&self, share: &Shared, board: &Board) {
        let watchers = share.running.control.get().map(Control::watchers).unwrap_or_default();
        let none = watchers.is_empty();
        board.set_all_hear(if none { share.playful.hears } else { watchers.iter().all(|w| w.hears) });
        board.set_all_play(if none { share.playful.plays } else { watchers.iter().all(|w| w.plays) });
        let volume = self.settings.borrow().soundboard.own_volume as f32 / 100.0;
        // Not while somebody pulls it.
        if (board.get_volume() - volume).abs() > 0.01 {
            board.set_volume(volume);
        }
        let row = |w: &beam::event::Watcher| {
            let name = self.name_of(&w.viewer);
            let (letter, hue) = (hello::letter(&name).into(), hello::hue(&name));
            Listener { id: w.viewer.id.to_string().into(), name, letter, hue, hears: w.hears, plays: w.plays }
        };
        even(&board.get_listeners(), watchers.iter().map(row).collect());
        let log = share.playful.jam.log();
        let line = |(place, entry): (usize, &Entry)| {
            let who = entry.by.as_ref().map(|(_, name)| SharedString::from(name)).unwrap_or_default();
            // Once for each, and only if they are here and can play.
            let first = log.iter().position(|e| e.by == entry.by) == Some(place);
            let plays = |id: &u64| watchers.iter().any(|w| w.viewer.id == *id && w.plays);
            let id = entry.by.as_ref().map(|(id, _)| *id).filter(|id| first && plays(id));
            Played {
                sign: entry.label.sign.as_str().into(),
                name: entry.label.name.as_str().into(),
                about: board.invoke_by(who.clone()),
                ago: board.invoke_ago((entry.at.elapsed().as_secs() / 60) as i32),
                id: id.map(|id| id.to_string()).unwrap_or_default().into(),
                who,
            }
        };
        even(&board.get_played(), log.iter().enumerate().map(line).collect());
    }

    /// A paired friend, by what stands for them.
    fn friend_of(&self, tag: &str) -> Option<String> {
        self.friends.borrow().iter().find(|(_, t)| t == tag).map(|(name, _)| state::plain(name))
    }

    /// The lists: what is new from friends, one's own sounds, and those that are allowed.
    pub(super) fn show_shelf(&self) {
        let (shelf, board) = (self.desk.shelf.borrow(), self.window.global::<Board>());
        let gift = |t: &Theirs| {
            let by = self.friend_of(&t.tag)?;
            let name = SharedString::from(&t.label.name);
            let note = match t.fate {
                Fate::Stays | Fate::Replaced => "".into(),
                Fate::Allowed => board.invoke_can_play_it(by.as_str().into(), name.clone()),
                Fate::Gone => board.invoke_is_gone(name.clone()),
            };
            let (id, sign, other) = (t.id as i32, t.label.sign.as_str().into(), shelf.is_other(t));
            let heard = self.desk.known.borrow().contains(&t.id);
            Some(Sound { id, sign, name, by: by.into(), other, heard, note, ..Default::default() })
        };
        even(&board.get_gifts(), shelf.theirs.iter().filter(|t| t.is_new()).filter_map(gift).collect());
        // There it says enough that they are listed.
        let kept = |t| gift(t).map(|s| if t.fate == Fate::Gone { s } else { Sound { note: "".into(), ..s } });
        even(&board.get_allowed(), shelf.theirs.iter().filter(|t| t.is_kept()).filter_map(kept).collect());
        let mine = shelf.mine.iter().map(|m| {
            let name = m.starter.map_or_else(|| m.label.name.as_str().into(), |n| board.invoke_starter(n as i32));
            let note = if m.gone { board.invoke_is_gone(name.clone()) } else { "".into() };
            let (id, sign) = (m.id as i32, m.label.sign.as_str().into());
            Sound { id, sign, name, keys: keys(m.key), cap: cap(m.key), note, ..Default::default() }
        });
        even(&board.get_mine(), mine.collect());
        let trying = self.desk.trial.borrow().as_ref().map_or(-1, |(id, _)| *id);
        board.set_trying(trying);
    }

    /// While something plays or comes to an end, that is shown more often than the rest.
    pub(super) fn beat(&self) {
        self.show_board();
        self.show_trial();
        if !self.desk.beat.running() {
            self.desk.beat.start(TimerMode::Repeated, Duration::from_millis(100), || later(App::on_beat));
        }
    }

    fn on_beat(&self) {
        // Asked for first, so that the last thing shown is that it is over.
        let state = self.share.borrow().as_ref().and_then(|s| s.running.control.get()).map(Control::soundboard);
        let shared = state.is_some_and(|s| s.now.is_some() || !s.wait.is_zero());
        let watched = self.watch.borrow().as_ref().is_some_and(|w| w.jam.now().is_some() || !w.jam.wait().is_zero());
        self.show_board();
        self.show_trial();
        if !shared && !watched && self.desk.trial.borrow().is_none() {
            self.desk.beat.stop();
        }
    }

    // Listening to one that nobody else hears.

    fn try_here(&self, id: i32, clip: &Clip) {
        let Ok(samples) = clip.samples() else { return };
        // Whoever listens on purpose wants to hear something.
        self.desk.ear.store(self.settings.borrow().soundboard.own_volume.max(5), SeqCst);
        self.desk.trial.replace(Some((id, clip::play(samples, self.desk.ear.clone()))));
        self.show_shelf();
        self.beat();
    }

    fn hush_here(&self) {
        if self.desk.trial.take().is_some() {
            self.show_shelf();
            self.show_trial();
        }
    }

    fn try_gift(&self, id: i32) {
        let same = self.desk.trial.borrow().as_ref().is_some_and(|(playing, _)| *playing == id);
        self.hush_here();
        let clip = self.desk.shelf.borrow().theirs.iter().find(|t| t.id as i32 == id).map(|t| t.clip.clone());
        if let Some(clip) = clip.filter(|_| !same) {
            self.desk.known.borrow_mut().insert(id as u32);
            self.try_here(id, &clip);
        }
    }

    fn show_trial(&self) {
        if self.desk.trial.borrow().as_ref().is_some_and(|(_, playing)| playing.is_over()) {
            return self.hush_here();
        }
        let at = match (self.desk.trial.borrow().as_ref(), self.desk.making.borrow().as_ref()) {
            (Some((NEW, playing)), Some(making)) => making.ends.0 + playing.at().as_secs_f32(),
            _ => -1.0,
        };
        self.window.global::<Maker>().set_at(at);
    }

    // A new one, for ourselves or for the friend whom we watch.

    fn add_sound(&self) {
        self.window.global::<Maker>().set_friend("".into());
        self.begin_new();
        if self.window.get_page() == Page::Sharing {
            self.window.global::<Board>().set_view(View::Add);
            self.window.global::<Room>().set_panel(Panel::Sounds);
        } else {
            self.window.set_page(Page::Sound);
        }
    }

    pub(super) fn bring_sound(&self) {
        self.show_window();
        self.window.global::<Maker>().set_friend(self.window.get_who());
        self.begin_new();
        self.window.set_page(Page::Sound);
    }

    fn begin_new(&self) {
        self.forget_new();
        self.window.global::<Maker>().set_step(crate::Making::Drop);
        self.wrong("".into(), "".into());
    }

    fn forget_new(&self) {
        self.hush_here();
        if self.window.global::<Wish>().get_listening() == Keys::Sound {
            self.listen(Keys::Sound);
        }
        self.desk.making.take();
        self.desk.reading.set(self.desk.reading.get() + 1);
        let maker = self.window.global::<Maker>();
        maker.set_keys("".into());
        maker.set_signs(false);
        maker.set_over(false);
    }

    fn leave_new(&self) {
        self.forget_new();
        if self.window.get_page() == Page::Sound {
            let settings = self.window.global::<Maker>().get_friend().is_empty();
            self.window.global::<Wish>().set_tab(1);
            self.window.set_page(if settings { Page::Settings } else { Page::Home });
        } else {
            self.window.global::<Board>().set_view(View::Play);
        }
    }

    fn wrong(&self, what: SharedString, why: SharedString) {
        let maker = self.window.global::<Maker>();
        maker.set_wrong(what);
        maker.set_why(why);
    }

    fn choose_sound(&self) {
        let Some(window) = native::handle(self.window.window()) else { return };
        let kind = self.window.global::<Maker>().invoke_files();
        let endings = "*.mp3;*.wav;*.m4a;*.aac;*.flac;*.wma;*.mp4";
        native::choose_file(window, &kind, endings, self.covers(), |file| later(move |app| app.read_sound(file)));
    }

    /// Whether a sound can be dropped here.
    fn takes_files(&self) -> bool {
        match self.window.get_page() {
            Page::Sound => true,
            Page::Sharing => self.window.global::<Board>().get_on(),
            _ => false,
        }
    }

    fn dropped(&self, file: PathBuf) {
        self.window.global::<Maker>().set_over(false);
        if self.takes_files() {
            if self.window.get_page() == Page::Sharing && self.window.global::<Board>().get_view() != View::Add {
                self.add_sound();
            }
            self.read_sound(file);
        }
    }

    fn read_sound(&self, file: PathBuf) {
        self.forget_new();
        let (turn, maker) = (self.desk.reading.get(), self.window.global::<Maker>());
        maker.set_step(crate::Making::Reading);
        let name = state::plain(&file.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
        maker.set_file(name.as_str().into());
        std::thread::spawn(move || {
            let tape = catch_unwind(AssertUnwindSafe(|| Tape::open(&file))).unwrap_or_else(|_| Err(Unfit::NoSound.into()));
            later(move |app| {
                if app.desk.reading.get() == turn {
                    app.sound_read(&name, shelf::name_from(&file), tape);
                }
            });
        });
    }

    fn sound_read(&self, file: &str, name: String, tape: Result<Tape>) {
        let maker = self.window.global::<Maker>();
        let tape = match tape {
            Ok(tape) if tape.length() >= clip::SHORTEST => tape,
            other => {
                maker.set_step(crate::Making::Drop);
                return match other.err().and_then(|e| e.downcast_ref().copied()) {
                    Some(Unfit::TooLong(length)) => {
                        let seconds = length.as_secs_f32().round() as i32;
                        let why = maker.invoke_too_long_more(file.into(), seconds / 60, seconds % 60);
                        self.wrong(maker.invoke_too_long(), why);
                    }
                    _ => self.wrong(maker.invoke_no_sound(), maker.invoke_no_sound_more(file.into())),
                };
            }
        };
        let length = tape.length().as_secs_f32();
        maker.set_peaks(ModelRc::new(VecModel::from(tape.peaks(PARTS))));
        maker.set_length(length);
        maker.set_name(name.into());
        self.wrong("".into(), "".into());
        self.desk.making.replace(Some(Making { tape, ends: (0.0, length.min(10.0)), key: None }));
        self.show_ends();
        maker.set_step(crate::Making::Trim);
    }

    fn show_ends(&self) {
        if let Some(making) = self.desk.making.borrow().as_ref() {
            let maker = self.window.global::<Maker>();
            maker.set_from(making.ends.0);
            maker.set_to(making.ends.1);
        }
    }

    fn move_end(&self, first: bool, at: f32) {
        self.hush_here();
        if let Some(making) = self.desk.making.borrow_mut().as_mut() {
            making.ends = shelf::trim(making.ends, making.tape.length().as_secs_f32(), first, at);
        }
        self.show_ends();
    }

    /// The part between both ends.
    fn cut_new(&self) -> Option<Clip> {
        let making = self.desk.making.borrow();
        let making = making.as_ref()?;
        let at = |seconds: f32| Duration::from_secs_f32(seconds);
        making.tape.cut(at(making.ends.0), at(making.ends.1)).ok()
    }

    fn try_new(&self) {
        if self.desk.trial.borrow().is_some() {
            return self.hush_here();
        }
        if let Some(clip) = self.cut_new() {
            self.try_here(NEW, &clip);
        }
    }

    fn keep_new(&self) {
        let maker = self.window.global::<Maker>();
        let label = Label::new(&maker.get_name(), &maker.get_sign());
        if label.name.is_empty() {
            return;
        }
        let Some(clip) = self.cut_new() else { return self.wrong(maker.invoke_not_kept(), "".into()) };
        let (name, friend) = (SharedString::from(&label.name), maker.get_friend());
        if !friend.is_empty() {
            let watch = self.watch.borrow();
            let Some(watch) = watch.as_ref().filter(|w| w.jam.buttons.brings && self.window.get_who() == friend) else {
                return self.wrong(maker.invoke_not_kept(), maker.invoke_too_late());
            };
            watch.remote.bring(&label, &clip);
            maker.set_said(maker.invoke_it_waits(name, friend.clone()));
            maker.set_more(maker.invoke_it_waits_more(friend));
        } else {
            if self.desk.shelf.borrow().is_full() {
                return self.wrong(maker.invoke_full(), maker.invoke_full_more());
            }
            let key = self.desk.making.borrow().as_ref().and_then(|m| m.key);
            let kept = self.desk.shelf.borrow_mut().add(label, clip, key);
            if let Err(error) = kept {
                return self.wrong(maker.invoke_not_kept(), state::plain(&format!("{error:#}")).into());
            }
            maker.set_said(maker.invoke_is_there(name));
            maker.set_more(key.map_or_else(|| maker.invoke_can_set_keys(), |k| maker.invoke_plays_it(k.to_string().into())));
        }
        self.forget_new();
        maker.set_step(crate::Making::Done);
        self.changed_shelf();
    }

    // Keys.

    /// Waits for keys for this sound, or not any more.
    fn listen_for(&self, id: i32) {
        let wish = self.window.global::<Wish>();
        if wish.get_listening() == Keys::Sound && wish.get_listening_to() != id {
            self.listen(Keys::Sound);
        }
        wish.set_listening_to(id);
        self.listen(Keys::Sound);
    }

    /// The keys that the one has for which new ones are waited for.
    pub(super) fn sound_key(&self) -> Option<Key> {
        match self.window.global::<Wish>().get_listening_to() {
            id if id < 0 => self.desk.making.borrow().as_ref().and_then(|m| m.key),
            id => self.desk.shelf.borrow().mine.iter().find(|m| m.id as i32 == id).and_then(|m| m.key),
        }
    }

    /// What the sound is called that has these keys.
    pub(super) fn sound_with(&self, key: Key) -> Option<SharedString> {
        let (shelf, board) = (self.desk.shelf.borrow(), self.window.global::<Board>());
        let sound = shelf.key_of(key)?;
        Some(sound.starter.map_or_else(|| sound.label.name.as_str().into(), |n| board.invoke_starter(n as i32)))
    }

    pub(super) fn set_sound_key(&self, id: i32, key: Option<Key>) {
        self.window.global::<Wish>().set_keys_note("".into());
        if id >= 0 {
            return self.change_shelf(|shelf| shelf.set_key(id as u32, key));
        }
        if let Some(making) = self.desk.making.borrow_mut().as_mut() {
            making.key = key;
        }
        self.window.global::<Maker>().set_keys(keys(key));
    }

    /// The keys that work now, with the sounds they play.
    pub(super) fn sound_keys(&self) -> Vec<(u32, Key)> {
        if self.share.borrow().is_none() || self.settings.borrow().soundboard.access == Access::Off {
            return Vec::new();
        }
        self.desk.shelf.borrow().mine.iter().filter(|m| !m.gone).filter_map(|m| Some((m.id, m.key?))).collect()
    }
}

// The controls over the video of a friend.

impl App {
    pub(super) fn connect_drawer(&self, window: &ControlsWindow, friend: Option<&str>) {
        let board = window.global::<Board>();
        lists(&board);
        board.set_host(friend.map(state::plain).unwrap_or_default().into());
        board.on_play(|id| {
            later(move |app| {
                app.with_remote(|r| r.play_sound(id as u32));
                app.beat();
            })
        });
        board.on_turn_deaf(|| {
            later(|app| {
                let deaf = app.watch.borrow().as_ref().is_some_and(|w| w.deaf);
                // On a line of its own, because the settings must not be borrowed any more in there.
                let volume = app.settings.borrow().soundboard.friends_volume;
                app.hear_theirs(volume, !deaf);
            })
        });
        // Whoever makes them louder wants to hear them.
        board.on_turned(|volume| {
            later(move |app| {
                let percent = (volume * 100.0).round() as u32;
                if percent != app.settings.borrow().soundboard.friends_volume {
                    app.hear_theirs(percent, false);
                }
            })
        });
        window.on_bring(|| later(App::bring_sound));
    }

    /// How loud the sounds of the friend are here.
    pub(super) fn hear_theirs(&self, percent: u32, deaf: bool) {
        self.settings.adjust(|s| s.soundboard.friends_volume = percent);
        if let Some(watch) = self.watch.borrow_mut().as_mut() {
            watch.deaf = deaf;
            watch.remote.sounds(percent, deaf);
            watch.write(&self.window);
        }
        self.window.global::<Wish>().set_board_volume(percent as f32 / 100.0);
        self.show_board();
    }
}

impl Watched {
    /// What to say over the picture about sounds, one line each.
    pub(super) fn sound_lines(&self, window: &MainWindow) -> Vec<SharedString> {
        let (board, who) = (window.global::<Board>(), window.get_who());
        let mut lines = Vec::new();
        if let Some(heard) = self.jam.said().filter(|_| !self.deaf) {
            lines.push(format!("{} {}", heard.label.sign, played_by(&board, heard, &who)).into());
        }
        lines.extend(self.jam.news().map(|news| tell(&board, news, &who)));
        lines
    }

    fn show_board(&self, settings: &Settings) {
        let Some(window) = self.overlay.as_ref().map(|o| &o.window) else { return };
        let (board, buttons) = (window.global::<Board>(), &self.jam.buttons);
        board.set_on(buttons.on);
        board.set_plays(buttons.plays);
        board.set_brings(buttons.brings);
        let button = |b: &beam::event::Button| {
            let (id, name, sign) = (b.id as i32, b.label.name.as_str().into(), b.label.sign.as_str().into());
            Sound { id, name, sign, waits: b.waits, ..Default::default() }
        };
        even(&board.get_all(), buttons.all.iter().map(button).collect());
        let (now, wait) = (self.jam.now(), self.jam.wait());
        board.set_now(now.map_or(-1, |(heard, _)| heard.id as i32));
        board.set_ours(now.is_some_and(|(heard, _)| heard.by == By::You));
        board.set_waits(now.is_none() && !wait.is_zero());
        board.set_rests(now.is_some() || !wait.is_zero());
        board.set_along(match now {
            Some((heard, since)) => since.elapsed().as_secs_f32() / heard.length.as_secs_f32().max(0.1),
            None => 1.0 - wait.as_secs_f32() / WAIT.as_secs_f32(),
        });
        let host = board.get_host();
        board.set_line(match (now, self.jam.news()) {
            (_, Some(news)) => tell(&board, news, &host),
            (Some((heard, _)), _) => played_by(&board, heard, &host),
            _ if !buttons.hears => board.invoke_without_you(host),
            _ if !wait.is_zero() => board.invoke_again_in(wait.as_secs_f32().ceil() as i32),
            _ => "".into(),
        });
        board.set_deaf(self.deaf);
        let volume = settings.soundboard.friends_volume as f32 / 100.0;
        if (board.get_volume() - volume).abs() > 0.01 {
            board.set_volume(volume);
        }
    }
}

fn played_by(board: &Board, heard: &Heard, host: &SharedString) -> SharedString {
    let who = match &heard.by {
        By::You => "".into(),
        By::Host if host.is_empty() => board.invoke_your_friend(),
        By::Host => host.clone(),
        By::Friend(name) => state::plain(name).into(),
        By::Someone => board.invoke_someone(),
    };
    board.invoke_played_by(heard.label.name.as_str().into(), who)
}

fn tell(board: &Board, news: &News, host: &SharedString) -> SharedString {
    let who = || if host.is_empty() { board.invoke_your_friend() } else { host.clone() };
    match news {
        News::CanPlay => board.invoke_can_play(),
        News::Off => board.invoke_switched_off(host.clone()),
        News::Allowed(name) => board.invoke_allowed_it(who(), name.into()),
        News::Refused(name) => board.invoke_refused_it(who(), name.into()),
        News::Waits(name) => board.invoke_waits_for(who(), name.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, catch_up, share, watch};
    use super::*;
    use crate::demo::tests::{click, started, targets};

    #[test]
    fn own_board_keeps_labels_and_keys_and_counts_only_gifts_from_paired_friends() {
        let (app, _own) = app();
        share(&app, true);
        let board = app.window.global::<Board>();
        let mut shelf = Shelf::default();
        let clip = clip::Starter::Airhorn.clip().unwrap();
        shelf.add(Label::new("Hidden", SIGNS[0]), clip.clone(), None).unwrap();
        shelf.throw_away(shelf.mine[0].id);
        shelf.add(Label::default(), clip.clone(), None).unwrap();
        shelf.mine[1].starter = Some(0);
        shelf.add(Label::new("Bell", SIGNS[0]), clip.clone(), Some("Ctrl+Alt+5".parse().unwrap())).unwrap();
        shelf.take("old", "1", Label::new("Old", SIGNS[0]), clip.clone());
        shelf.take("paired", "2", Label::new("New", SIGNS[1]), clip.clone());
        let paired = shelf.theirs[1].id;
        shelf.take("old", "3", Label::new("Another", SIGNS[2]), clip);
        app.desk.shelf.replace(shelf);
        app.friends.replace(vec![("  Anna\nLee ".into(), "paired".into()), ("Duplicate".into(), "paired".into())]);
        app.show_own_board();

        let rows = board.get_all();
        let own = app.sounds(true, false).own;
        assert_eq!(rows.row_count(), 2);
        for (i, sound) in own.iter().enumerate() {
            let row = rows.row_data(i).unwrap();
            assert_eq!(row.id, sound.id as i32);
            assert_eq!(row.name, sound.label.name);
            assert_eq!(row.sign, sound.label.sign);
        }
        let bell = rows.row_data(1).unwrap();
        assert_eq!(bell.keys, "Ctrl+Alt+5");
        assert_eq!(bell.cap, "5");
        assert_eq!(board.get_fresh(), 1);
        assert_eq!(board.get_fresh_line(), board.invoke_fresh_from(1, "New".into(), "Anna Lee".into()));
        app.friends.borrow_mut().push(("Ben".into(), "old".into()));
        app.show_own_board();
        assert_eq!(board.get_fresh(), 3);
        app.desk.shelf.borrow_mut().throw_away(paired);
        app.show_own_board();
        assert_eq!(board.get_fresh(), 2);
        app.friends.borrow_mut().clear();
        app.show_own_board();
        assert_eq!(board.get_fresh(), 0);
        assert!(board.get_fresh_line().is_empty());
    }

    #[test]
    fn the_sounds_of_a_friend_go_off_and_on_with_the_mouse() {
        let (app, _own) = app();
        watch(&app, "Anna");
        app.settings.adjust(|s| s.soundboard.friends_volume = 40);
        let window = ControlsWindow::new().unwrap();
        app.connect_drawer(&window, Some("Anna"));
        window.global::<Board>().set_on(true);
        window.global::<Board>().set_plays(true);
        window.set_room(720.0);
        window.set_tray(true);
        window.set_shown(true);
        started(window.window(), 1360.0, 720.0);
        for deaf in [true, false] {
            let button = targets(&window).into_iter().find(|(name, _)| name == "Mute soundboard").unwrap();
            click(window.window(), button.1);
            catch_up();
            assert_eq!(app.watch.borrow().as_ref().unwrap().deaf, deaf);
            assert_eq!(app.settings.borrow().soundboard.friends_volume, 40);
        }
        // Whoever makes them louder hears them again.
        app.hear_theirs(40, true);
        window.global::<Board>().invoke_turned(0.7);
        catch_up();
        assert!(!app.watch.borrow().as_ref().unwrap().deaf);
        assert_eq!(app.settings.borrow().soundboard.friends_volume, 70);
    }
}
