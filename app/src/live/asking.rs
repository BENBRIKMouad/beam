//! Questions to whoever sits here, and friends whom we ask to show us their screen.
//!
//! A question comes in the corner of the screen, one at a time, and waits on the pages of the app as well. How often a
//! friend can ask to see this screen is counted here too, see turns.rs.
use super::*;
use crate::settings::Notifications;
use crate::turns::{ROUND, Turns};
use crate::{Ask, Askable, Wants};
use beam::line::{MAY_ASK, Say as Tell, Word};

/// How long the question to share stays in the corner. After that it waits in the app.
const CORNER: Duration = Duration::from_secs(15);
/// A question that was sent in time can arrive so much too early.
const SLACK: Duration = Duration::from_secs(4);
/// Between two sounds for a question that something in full screen hides.
const RING: Duration = Duration::from_secs(10);

/// What is known about a paired friend from their beam, and who has asked whom.
#[derive(Default)]
pub(super) struct Pal {
    here: bool,
    /// What they let us ask for.
    allows: u8,
    /// Our questions to them and theirs to us, and when we asked last.
    ours: Turns,
    theirs: Turns,
    at: String,
    /// Their last question. It may arrive twice.
    heard: Option<u32>,
    /// They share because we asked.
    comes: bool,
    /// We have asked since they were last seen to do that.
    asked: bool,
}

impl Pal {
    /// Nothing is known of them any more.
    pub(super) fn away(&mut self) {
        (self.here, self.allows, self.comes) = (false, 0, false);
    }
}

/// A friend would like to see this screen.
pub(super) struct Want {
    friend: String,
    at: String,
    until: Instant,
    /// It is not in the corner any more.
    missed: bool,
}

/// What a question is about: somebody who wants to join the share, or a friend who wants to see this screen.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum About {
    Join(u64),
    Test(String),
    /// A test that a friend asked for, while it runs.
    Runs(String),
    Show(String),
}

/// The question in the corner of the screen.
pub(super) struct Corner {
    id: u64,
    about: About,
    window: QuestionWindow,
    since: Instant,
    most: Duration,
    /// Since when it can be seen, and the keys that answer it, which work only from then on.
    seen: Option<(Instant, native::Keys)>,
}

impl Drop for Corner {
    fn drop(&mut self) {
        _ = self.window.hide();
    }
}

impl Corner {
    pub(super) fn window(&self) -> &slint::Window {
        self.window.window()
    }

    pub(super) fn dress(&self, light: Option<bool>) {
        motion::dress(&self.window, light);
    }
}

impl About {
    /// As the pages know it.
    fn id(&self) -> String {
        match self {
            About::Join(id) => format!("join {id}"),
            About::Test(friend) => format!("test {friend}"),
            About::Runs(friend) => format!("runs {friend}"),
            About::Show(friend) => format!("show {friend}"),
        }
    }
}

impl super::Row for Ask {
    fn id(&self) -> &str {
        &self.id
    }
}

/// So that nobody clicks too early because a minute has not quite passed.
fn clock_at(until: Instant, now: Instant) -> SharedString {
    native::time_in(until.saturating_duration_since(now) + Duration::from_secs(59)).into()
}

impl App {
    pub(super) fn connect_asking(&self) {
        let w = &self.window;
        w.set_asks(ModelRc::new(VecModel::<Ask>::default()));
        w.on_answer(|id, yes| later(move |app| app.answer_by_id(&id, yes)));
        w.on_ask_friend(|name| later(move |app| app.ask_friend(&name)));
        w.on_offered(|on| {
            later(move |app| {
                app.settings.adjust(|s| s.state.share_requests_offered = true);
                app.window.global::<Wish>().set_asks(on);
                app.settle();
                app.show_offer();
            })
        });
    }

    /// Whether friends can ask each other to share now.
    fn asks(&self) -> bool {
        let settings = &self.settings.borrow();
        settings.friends.allow_share_requests && !settings.privacy.private_network
    }

    /// Only once, and only where there is somebody to ask.
    pub(super) fn show_offer(&self) {
        let settings = &self.settings.borrow();
        let new = !settings.friends.allow_share_requests && !settings.state.share_requests_offered;
        let new = new && !settings.privacy.private_network;
        self.window.set_offers(new && self.window.get_friends().row_count() > 0);
    }

    /// Tells each friend what they may ask for now.
    pub(super) fn allow(&self) {
        let on = self.asks();
        if !on {
            self.wants.borrow_mut().clear();
        }
        let line = self.line.borrow();
        let Some((_, line)) = line.as_ref() else { return };
        let settings = self.settings.borrow();
        let may = |tag: &String| if on && !settings.remembered.share_requests_blocked.contains(tag) { MAY_ASK } else { 0 };
        line.allow(self.friends.borrow().iter().map(|(name, tag)| (name.clone(), may(tag))).collect());
    }

    fn say(&self, friend: &str, what: Tell) -> bool {
        #[cfg(test)]
        tests::SAID.with_borrow_mut(|all| all.push((friend.into(), what)));
        self.line.borrow().as_ref().is_some_and(|(_, line)| line.say(friend, what))
    }

    /// The names of friends have changed, or one is gone.
    pub(super) fn keep_pals(&self) {
        let friends = self.friends.borrow();
        let known = |name: &String| friends.iter().any(|(n, _)| n == name);
        // Somebody else may get the name of a friend who is gone.
        self.sharing.borrow_mut().retain(known);
        self.noted.borrow_mut().retain(|name, _| known(name));
        self.pals.borrow_mut().retain(|name, _| known(name));
        self.wants.borrow_mut().retain(|w| known(&w.friend));
        self.results.borrow_mut().retain(|name, _| known(name));
        if self.going.borrow().as_ref().is_some_and(|g| !known(&g.friend)) {
            self.lose_test();
        }
    }

    pub(super) fn renamed(&self, old: &str, new: &str) {
        let mut results = self.results.borrow_mut();
        if let Some(last) = results.remove(old) {
            results.insert(new.into(), last);
        }
        let mut pals = self.pals.borrow_mut();
        if let Some(pal) = pals.remove(old) {
            // The line to them begins anew.
            pals.insert(new.into(), Pal { here: false, allows: 0, comes: false, ..pal });
        }
        self.wants.borrow_mut().iter_mut().filter(|w| w.friend == old).for_each(|w| w.friend = new.into());
        let mut noted = self.noted.borrow_mut();
        if let Some(when) = noted.remove(old) {
            noted.insert(new.into(), when);
        }
        if let Some(watch) = self.watch.borrow_mut().as_mut().filter(|w| w.friend.as_deref() == Some(old)) {
            watch.friend = Some(new.into());
            self.window.set_who(state::plain(new).into());
        }
        if let Some(share) = self.share.borrow_mut().as_mut().filter(|s| s.asker.as_deref() == Some(old)) {
            share.asker = Some(new.into());
        }
        if let Some(Goal::Friend(name, _)) = self.last.borrow_mut().as_mut()
            && name == old
        {
            *name = new.into();
        }
    }

    /// Something came from a friend, over the line with this number. An older one may still say something about how it was.
    pub(super) fn heard(&self, line: u64, name: String, word: Word) {
        if self.hung.get() != line || !self.friends.borrow().iter().any(|(n, _)| *n == name) {
            return;
        }
        if let Word::Shares(shares) = word {
            return self.friend_shares(name, shares);
        }
        self.note_word(name, word);
        self.tend();
    }

    pub(super) fn note_word(&self, name: String, word: Word) {
        let now = Instant::now();
        let mut pals = self.pals.borrow_mut();
        let pal = pals.entry(name.clone()).or_default();
        match word {
            Word::Shares(_) => {}
            Word::Test(how) => {
                drop(pals);
                self.heard_test(name, how);
            }
            Word::Here(here) => {
                if std::mem::take(&mut pal.comes) {
                    self.breaks_off(&name);
                }
                (pal.here, pal.allows) = (here, 0);
                let share = self.share.borrow();
                if here && share.as_ref().is_some_and(|s| s.state.open && s.asker.as_ref() == Some(&name)) {
                    self.say(&name, Tell::Come(true));
                }
            }
            Word::Allows(allows) => pal.allows = allows,
            Word::NotNow(seconds) => pal.ours.hold(now + Duration::from_secs(seconds.into()).min(ROUND * 32)),
            Word::Come(comes) => {
                // Whoever was not asked has no reason to say that.
                let new = comes && !pal.comes && !pal.at.is_empty();
                pal.comes = comes && !pal.at.is_empty();
                if new {
                    pal.ours.clear();
                    let (at, asked) = (pal.at.clone(), std::mem::take(&mut pal.asked));
                    drop(pals);
                    self.friend_shows(name, &at, asked);
                }
            }
            Word::Ask(id) => {
                if pal.heard.replace(id) != Some(id) {
                    drop(pals);
                    self.asked_by(name, now);
                }
            }
        }
    }

    // A friend asks us.

    fn asked_by(&self, name: String, now: Instant) {
        let blocked = |tag| self.settings.borrow().remembered.share_requests_blocked.contains(tag);
        let refused = self.friends.borrow().iter().any(|(n, tag)| *n == name && blocked(tag));
        // Their beam does not know yet, or does not care.
        if !self.asks() || refused {
            return;
        }
        // This crossed our answer on the way. The share is theirs already, or will be in a moment.
        let theirs = self.share.borrow().as_ref().filter(|s| s.asker.as_ref() == Some(&name)).map(|s| s.state.open);
        if let Some(open) = theirs {
            if open {
                self.say(&name, Tell::Come(true));
            }
            return;
        }
        let mut pals = self.pals.borrow_mut();
        let turns = &mut pals.entry(name.clone()).or_default().theirs;
        if let Err(wait) = turns.ask(now, SLACK) {
            self.say(&name, Tell::NotNow(wait.as_secs() as u32 + 1));
            return;
        }
        let until = turns.round(now).map_or(now + ROUND, |(_, end)| end);
        drop(pals);
        let mut wants = self.wants.borrow_mut();
        wants.retain(|w| w.friend != name);
        // Whoever chooses something for them already does not need to see it again.
        let missed = self.only.borrow().as_ref() == Some(&(name.clone(), true));
        wants.push(Want { friend: name, at: native::time_of_day(), until, missed });
        drop(wants);
        if self.settings.borrow().notifications.sound && !missed && self.share.borrow().is_none() {
            native::ring();
        }
    }

    /// The first page comes up, for only this friend. Nothing is shared before something is chosen there.
    fn pick_for(&self, name: &str) {
        self.wants.borrow_mut().iter_mut().filter(|w| w.friend == name).for_each(|w| w.missed = true);
        self.show_window();
        self.begin_choosing(Some((name.into(), true)));
    }

    fn not_now(&self, name: &str) {
        self.wants.borrow_mut().retain(|w| w.friend != name);
        let wait = self.pals.borrow_mut().entry(name.into()).or_default().theirs.end_round(Instant::now());
        self.say(name, Tell::NotNow(wait.as_secs() as u32 + 1));
    }

    /// The share with this number can be seen now. Whoever asked for it hears that, unless it is over again.
    pub(super) fn shows(&self, share: u64) {
        let asker = self.share.borrow().as_ref().filter(|s| s.id == share).and_then(|s| s.asker.clone());
        let Some(name) = asker.as_deref() else { return };
        self.wants.borrow_mut().retain(|w| w.friend != name);
        if let Some(pal) = self.pals.borrow_mut().get_mut(name) {
            pal.theirs.clear();
        }
        self.say(name, Tell::Come(true));
    }

    pub(super) fn shows_no_more(&self, name: &str) {
        self.say(name, Tell::Come(false));
    }

    /// Somebody was removed from the share. If it was the one who asked for it, they do not learn that it goes on.
    pub(super) fn is_removed(&self, name: &str) {
        let asker = self.share.borrow_mut().as_mut().and_then(|s| s.asker.take_if(|asker| asker == name));
        asker.inspect(|name| self.shows_no_more(name));
    }

    // We ask a friend.

    fn ask_friend(&self, name: &str) {
        let now = Instant::now();
        let mut pals = self.pals.borrow_mut();
        let Some(pal) = pals.get_mut(name).filter(|p| p.here && p.allows & MAY_ASK != 0) else { return };
        // The number only has to be another one than the last time, also after a new start.
        let id = std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_millis() as u32);
        if self.asks() && pal.ours.next(now) <= now && self.say(name, Tell::Ask(id)) {
            _ = pal.ours.ask(now, Duration::ZERO);
            pal.at = native::time_of_day();
            pal.asked = true;
        }
        drop(pals);
        self.tend();
    }

    /// The answer to a question always pops up. After that it is as with any share, see `friend_shares`.
    fn friend_shows(&self, name: String, at: &str, asked: bool) {
        if !asked && self.was_noted(&name) {
            return;
        }
        self.noted.borrow_mut().insert(name.clone(), Instant::now());
        if native::in_front() && self.window.get_page() == Page::Home {
            return;
        }
        // Whoever sees our monitor also sees what pops up on it.
        let seen = !self.monitors.borrow().is_empty();
        let say = self.window.global::<Say>();
        let shown = SharedString::from(if seen { String::new() } else { state::plain(&name) });
        let more = if seen { say.invoke_shares_more(shown.clone()) } else { say.invoke_you_asked(at.into()) };
        self.pop_up(say.invoke_shares(shown), more, (!seen).then_some(name));
    }

    /// They have told that they share, to all their friends or because we asked.
    pub(super) fn is_sharing(&self, name: &str) -> bool {
        self.sharing.borrow().contains(name) || self.pals.borrow().get(name).is_some_and(|p| p.comes)
    }

    /// Puts onto the cards of friends what is known about them now.
    pub(super) fn show_cards(&self) {
        let (now, on) = (Instant::now(), self.asks());
        let (pals, say) = (self.pals.borrow(), self.window.global::<Say>());
        let routes = self.line.borrow().as_ref().map(|(_, line)| line.routes()).unwrap_or_default();
        let nothing = Pal::default();
        let card = |(name, _): &(String, String)| {
            let pal = pals.get(name).unwrap_or(&nothing);
            let shares = self.is_sharing(name);
            let next = pal.ours.next(now);
            let round = pal.ours.round(now);
            let count = round.map_or(0, |r| r.0 as i32);
            let note = if pal.ours.is_held(now) {
                say.invoke_held(clock_at(next, now))
            } else if next > now + crate::turns::APART {
                say.invoke_asked_enough(count, clock_at(next, now))
            } else if count > 0 {
                say.invoke_asked(count, pal.at.as_str().into())
            } else {
                Default::default()
            };
            let can = on && pal.here && pal.allows & MAY_ASK != 0 && !shares;
            let askable = if !can || next > now + crate::turns::APART {
                Askable::No
            } else if next > now {
                Askable::Soon
            } else {
                Askable::Now
            };
            let ping = || routes.get(name).map(|r| say.invoke_ping(r.relayed, r.rtt.as_millis() as i32)).unwrap_or_default();
            Friend {
                note: if can && !note.is_empty() { note } else { ping() },
                askable,
                ..friends::card(name, shares, pal.comes)
            }
        };
        friends::show_friends(&self.window, self.friends.borrow().iter().map(card).collect());
    }

    // What waits for an answer.

    /// Everything that waits, and what comes first comes first. During a share nobody else is shown anything, so those
    /// questions wait until it is over.
    fn waiting(&self) -> Vec<About> {
        let share = self.share.borrow();
        let join = share.as_ref().and_then(|s| s.state.question.as_ref()).map(|q| About::Join(q.id));
        let going = self.going.borrow();
        let test = going.as_ref().filter(|g| !g.ours).map(|g| match g.progress {
            Some(_) => About::Runs(g.friend.clone()),
            None => About::Test(g.friend.clone()),
        });
        let wants = self.wants.borrow();
        let shows = wants.iter().filter(|_| share.is_none()).map(|w| About::Show(w.friend.clone()));
        join.into_iter().chain(test).chain(shows).collect()
    }

    /// How a question looks, in the corner and on the pages.
    fn words(&self, about: &About) -> Option<Ask> {
        let say = self.window.global::<Say>();
        let ask = |wants, name: SharedString, line| Ask {
            id: about.id().into(),
            wants,
            letter: hello::letter(&name).into(),
            hue: hello::hue(&name),
            name,
            line,
            number: Default::default(),
        };
        match about {
            About::Show(friend) => {
                let wants = self.wants.borrow();
                let want = wants.iter().find(|w| w.friend == *friend)?;
                Some(ask(Wants::Show, state::plain(friend).into(), say.invoke_nothing_yet(want.at.as_str().into())))
            }
            About::Test(friend) => Some(ask(Wants::Test, state::plain(friend).into(), say.invoke_test_costs())),
            About::Runs(friend) => {
                let ran = self.going.borrow().as_ref().and_then(|g| g.progress)?.ran;
                let left = beam::speed::LONG.saturating_sub(ran).as_secs_f32().ceil() as i32;
                Some(ask(Wants::Runs, state::plain(friend).into(), say.invoke_seconds_left(left)))
            }
            About::Join(id) => {
                let share = self.share.borrow();
                let question = share.as_ref()?.state.question.as_ref().filter(|q| q.id == *id)?;
                if let Some(friend) = &question.friend {
                    return Some(ask(Wants::Join, state::plain(friend).into(), say.invoke_paired()));
                }
                let owner = question.from.and_then(|ip| self.owner(ip)).map(|p| self.called(&p));
                let from = question.from.map(|ip| ip.to_string()).unwrap_or_default();
                let line = owner.map_or_else(|| say.invoke_from_address(from.into()), |owner| say.invoke_from_owner(owner));
                Some(Ask { number: question.number.as_str().into(), ..ask(Wants::Guest, "?".into(), line) })
            }
        }
    }

    /// Looks after everything that waits, here and at friends. It runs again as long as there is something to look at.
    pub(super) fn tend(&self) {
        let now = Instant::now();
        self.wants.borrow_mut().retain(|w| w.until > now);
        let waiting = self.waiting();
        self.tend_corner(&waiting);
        let rows = waiting.iter().filter_map(|about| self.words(about)).collect();
        fill(&self.window.get_asks(), rows);
        self.bar.borrow().as_ref().inspect(|bar| bar.set_asks(self.asked_short(&waiting)));
        let cards = self.window.get_page() == Page::Home && !self.away.get() && self.line.borrow().is_some();
        if cards {
            self.show_cards();
        }
        let connection = matches!(self.window.get_page(), Page::Friend | Page::Test) && !self.away.get();
        if connection {
            self.show_connection();
        }
        if waiting.is_empty() && !cards && !connection {
            self.tending.stop();
        } else if !self.tending.running() {
            self.tending.start(TimerMode::Repeated, Duration::from_millis(500), || later(App::tend));
        }
    }

    fn tend_corner(&self, waiting: &[About]) {
        let Notifications { popups, sound } = self.settings.borrow().notifications.clone();
        let wanted = popups != Popups::Never;
        // It has been there long enough.
        if let Some(Corner { about: About::Show(friend), seen: Some((since, _)), .. }) = self.corner.borrow().as_ref()
            && since.elapsed() > CORNER
        {
            self.wants.borrow_mut().iter_mut().filter(|w| w.friend == *friend).for_each(|w| w.missed = true);
        }
        let missed = |about: &&About| match about {
            About::Show(friend) => self.wants.borrow().iter().any(|w| w.friend == *friend && w.missed),
            _ => false,
        };
        let next = waiting.iter().filter(|_| wanted).find(|about| !missed(about));
        let stays = |c: &Corner| {
            // What can be read already is not taken away for another one.
            if c.seen.is_some() { wanted && waiting.contains(&c.about) && !missed(&&c.about) } else { next == Some(&c.about) }
        };
        if !self.corner.borrow().as_ref().is_some_and(stays) {
            drop(self.corner.take());
            if let Some(about) = next {
                self.corner.replace(self.open_corner(about.clone()).ok());
            }
        }
        let corner = self.corner.borrow();
        let Some(corner) = corner.as_ref() else { return };
        let since = match (&corner.about, &corner.seen) {
            (About::Show(_), Some((since, _))) => *since,
            (About::Show(_), None) => Instant::now(),
            _ => corner.since,
        };
        corner.window.set_left(corner.most.saturating_sub(since.elapsed()).as_secs_f32().ceil() as i32);
        if let (About::Runs(_), Some(ask)) = (&corner.about, self.words(&corner.about)) {
            corner.window.set_ask(ask);
        }
        corner.window.set_ready(corner.seen.as_ref().is_some_and(|(since, _)| since.elapsed() > READING));
        // Something in full screen hides it. Whoever wants to hear of questions hears of this one now and then.
        if corner.seen.is_none() && sound && self.rang.get().is_none_or(|t| t.elapsed() > RING) {
            self.rang.set(Some(Instant::now()));
            native::ring();
        }
    }

    /// Asks in a window that is on top of everything and never takes the keyboard.
    fn open_corner(&self, about: About) -> Result<Corner> {
        crate::quiet_window();
        let window = QuestionWindow::new()?;
        let ask = self.words(&about).unwrap_or_default();
        let most = match &about {
            About::Show(_) => CORNER,
            About::Test(_) => beam::speed::PATIENCE,
            About::Runs(_) => beam::speed::LONG,
            About::Join(_) => self.share.borrow().as_ref().and_then(|s| s.state.question.as_ref()).map_or(CORNER, |q| q.patience),
        };
        // It is right there, so it needs no time.
        let line =
            if matches!(about, About::Show(_)) { self.window.global::<Say>().invoke_nothing_yet("".into()) } else { ask.line };
        let size = (356.0, if ask.number.is_empty() { 160.0 } else { 344.0 });
        window.set_ask(Ask { line, ..ask });
        window.set_most(most.as_secs() as i32);
        window.set_left(most.as_secs() as i32);
        window.set_ready(false);
        let id = self.next();
        window.on_answer(move |yes| later(move |app| app.answer_corner(id, yes)));
        // Only an answer takes the question away.
        window.window().on_close_requested(|| slint::CloseRequestResponse::KeepWindowShown);
        self.motion.allow(&window, &self.light, |_| true);
        let weak = window.as_weak();
        slint::spawn_local(async move {
            let Some(window) = weak.upgrade() else { return };
            let Some(handle) = native::made(window.window()).await else { return };
            later(move |app| app.show_corner(id, handle, size));
        })?;
        self.rang.set(Some(Instant::now()));
        Ok(Corner { id, about, window, since: Instant::now(), most, seen: None })
    }

    /// Any window would throw a game out of exclusive full screen. The question waits until the player has left it.
    /// Nothing can answer it before it was seen.
    fn show_corner(&self, id: u64, handle: isize, size: (f32, f32)) {
        let mut corner = self.corner.borrow_mut();
        let Some(corner) = corner.as_mut().filter(|c| c.id == id) else { return };
        if native::screen_is_taken(self.settings.borrow().notifications.popups != Popups::Always) {
            return Timer::single_shot(Duration::from_millis(500), move || {
                later(move |app| app.show_corner(id, handle, size));
            });
        }
        native::hide_from_capture(handle, self.covers());
        native::move_to(handle, native::corner(size.0, size.1, false));
        let keys = native::Keys::new(move |yes| later(move |app| app.answer_corner(id, yes)));
        corner.window.set_keys(keys.work);
        if corner.window.show().is_ok() {
            native::never_activate(handle);
        }
        corner.seen = Some((Instant::now(), keys));
        Timer::single_shot(READING + Duration::from_millis(10), || later(App::tend));
    }

    fn answer_corner(&self, id: u64, yes: bool) {
        let about = {
            let corner = self.corner.borrow();
            let Some(corner) = corner.as_ref().filter(|c| c.id == id) else { return };
            // Too quick to have been read.
            if corner.seen.as_ref().is_none_or(|(since, _)| since.elapsed() < READING) {
                return;
            }
            corner.about.clone()
        };
        self.answer(&about, yes);
    }

    fn answer_by_id(&self, id: &str, yes: bool) {
        if let Some(about) = self.waiting().into_iter().find(|about| about.id() == id) {
            self.answer(&about, yes);
        }
    }

    fn answer(&self, about: &About, yes: bool) {
        match about {
            About::Join(id) => self.let_in(*id, yes),
            About::Test(friend) => self.answer_test(friend, yes),
            About::Runs(_) if yes => {}
            About::Runs(_) => self.stop_test(),
            About::Show(friend) if yes => self.pick_for(friend),
            About::Show(friend) => self.not_now(friend),
        }
        self.tend();
    }

    fn let_in(&self, id: u64, yes: bool) {
        let mut share = self.share.borrow_mut();
        let Some(share) = share.as_mut().filter(|s| s.state.question.as_ref().is_some_and(|q| q.id == id)) else { return };
        let answered = share.running.control.get().map(|c| c.answer(id, yes));
        // Too quick to have been read. The question stays.
        if !matches!(answered, Some(Err(beam::event::NoAnswer::TooQuick))) {
            share.state.question = None;
            share.yes = yes.then(Instant::now).or(share.yes);
        }
    }

    /// What the question in the corner is about, for the small bar.
    fn asked_short(&self, waiting: &[About]) -> SharedString {
        let first = waiting.first().and_then(|about| self.words(about));
        first.map(|ask| self.window.global::<Say>().invoke_asks(ask.wants, ask.name)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, catch_up, share, watch};
    use super::*;
    use crate::settings::tests::Own;
    use crate::tray::Pick;

    thread_local! {
        /// What was said to friends. Tests have no line.
        pub static SAID: RefCell<Vec<(String, Tell)>> = RefCell::default();
    }

    /// What was said to this friend since the last time.
    fn said_to(friend: &str) -> Vec<Tell> {
        SAID.take().into_iter().filter(|(name, _)| name == friend).map(|(_, what)| what).collect()
    }

    /// The app with these friends, who may ask to see this screen.
    fn with_friends(names: &[&str]) -> (Rc<App>, Own) {
        let (app, own) = app();
        own.befriend(names);
        app.settings.change(|s| {
            s.friends.allow_share_requests = true;
            s.notifications.popups = crate::settings::Popups::Never;
            s.notifications.sound = false;
        });
        app.list_friends();
        SAID.take();
        (app, own)
    }

    fn wants(app: &App) -> Vec<String> {
        app.wants.borrow().iter().map(|w| w.friend.clone()).collect()
    }

    /// As if Anna had asked for this share.
    fn share_for_anna(app: &App) -> u64 {
        let id = share(app, true);
        let mut share = app.share.borrow_mut();
        let share = share.as_mut().unwrap();
        (share.asker, share.state.open) = (Some("Anna".into()), true);
        id
    }

    #[test]
    fn a_share_that_was_stopped_while_it_opened_is_never_announced() {
        let (app, _own) = with_friends(&["Anna"]);
        let id = share_for_anna(&app);
        // The engine says that it can be found, and somebody stops it before the app has time for that.
        app.share_told(id, Event::Reachable);
        app.stop_sharing();
        catch_up();
        assert_eq!(said_to("Anna").last(), Some(&Tell::Come(false)));
    }

    #[test]
    fn a_question_that_crosses_the_answer_is_not_asked_later() {
        let (app, _own) = with_friends(&["Anna"]);
        share_for_anna(&app);
        app.note_word("Anna".into(), Word::Ask(1));
        assert_eq!((said_to("Anna"), wants(&app)), (vec![Tell::Come(true)], vec![]));
        app.stop_sharing();
        catch_up();
        assert!(app.window.get_asks().row_count() == 0, "nobody waits for anything any more");
    }

    #[test]
    fn somebody_with_the_name_of_a_friend_who_shared_does_not_share() {
        let (app, own) = with_friends(&["Anna"]);
        app.friend_shares("Anna".into(), true);
        app.asked_before("Anna");
        app.note_word("Anna".into(), Word::Come(true));
        app.note_word("Anna".into(), Word::Ask(1));
        app.open_friend("Anna");
        app.window.global::<crate::Pals>().set_name("Anne".into());
        app.window.global::<crate::Pals>().invoke_rename();
        catch_up();
        assert_eq!(wants(&app), ["Anne"], "the question is still theirs");
        // The line to them begins anew, and says so if they still share.
        assert!(!app.is_sharing("Anne"));
        // Pairs with somebody else, who gets the old name.
        own.befriend(&["Anna"]);
        app.list_friends();
        assert!(!app.is_sharing("Anna"));
    }

    #[test]
    fn a_click_on_somebody_who_is_watched_already_does_not_begin_anew() {
        let (app, _own) = with_friends(&["Anna", "Ben"]);
        watch(&app, "Anna");
        let id = || app.watch.borrow().as_ref().unwrap().id;
        app.watch.borrow_mut().as_mut().unwrap().overlay = Some(Overlay::new(ControlsWindow::new().unwrap(), 0));
        let before = id();
        app.watch_friend("Anna");
        assert_eq!(id(), before);
        app.watch_friend("Ben");
        let bens = id();
        assert_ne!(bens, before);
        // Also while they are still being called.
        assert_eq!(app.window.get_page(), Page::Waiting);
        app.watch_friend("Ben");
        assert_eq!(id(), bens);
        app.stop_watching();
    }

    #[test]
    fn a_friend_whose_connection_breaks_for_a_moment_is_no_news() {
        let (app, _own) = with_friends(&["Anna"]);
        app.friend_shares("Anna".into(), true);
        // Hours later, for example when the day ends and with it the address of the line.
        app.noted.borrow_mut().clear();
        app.note.take();
        app.friend_shares("Anna".into(), false);
        app.friend_shares("Anna".into(), true);
        assert!(app.note.take().is_none());
    }

    #[test]
    fn whoever_is_not_there_is_not_asked() {
        let (app, _own) = with_friends(&["Anna"]);
        let counted = || app.pals.borrow().get("Anna").and_then(|p| p.ours.round(Instant::now())).is_some();
        app.ask_friend("Anna");
        app.note_word("Anna".into(), Word::Here(true));
        app.ask_friend("Anna");
        assert_eq!(said_to("Anna"), [], "they do not allow it");
        app.note_word("Anna".into(), Word::Allows(MAY_ASK));
        app.note_word("Anna".into(), Word::Here(false));
        app.ask_friend("Anna");
        assert!(said_to("Anna").is_empty() && !counted());
        // The answer to a question goes with them.
        app.asked_before("Anna");
        app.note_word("Anna".into(), Word::Come(true));
        assert!(app.is_sharing("Anna"));
        app.note_word("Anna".into(), Word::Here(false));
        assert!(!app.is_sharing("Anna"));
        app.note.replace(Some("Anna".into()));
        app.picked_for_test(Pick::Note);
        assert!(app.watch.borrow().is_none());
    }

    #[test]
    fn whoever_asked_and_was_removed_does_not_learn_that_the_share_goes_on() {
        let (app, _own) = with_friends(&["Anna", "Ben"]);
        let id = share_for_anna(&app);
        app.is_removed("Ben");
        assert_eq!(said_to("Anna"), []);
        app.is_removed("Anna");
        assert_eq!(said_to("Anna"), [Tell::Come(false)]);
        // Nor when their beam is back, or once the share is found.
        app.note_word("Anna".into(), Word::Here(true));
        app.share_told(id, Event::Reachable);
        catch_up();
        assert_eq!(said_to("Anna"), []);
    }

    #[test]
    fn a_list_that_cannot_be_read_for_a_moment_changes_nothing() {
        let (app, _own) = with_friends(&["Anna"]);
        app.friend_shares("Anna".into(), true);
        let place = crate::settings::Settings::place("friends").unwrap();
        let good = std::fs::read(&place).unwrap();
        std::fs::write(&place, b"broken").unwrap();
        app.list_friends();
        assert!(app.is_sharing("Anna"));
        // What they say in the meantime counts, or it would look for ever as if they shared.
        app.heard(app.hung.get(), "Anna".into(), Word::Shares(false));
        std::fs::write(&place, good).unwrap();
        app.list_friends();
        assert!(!app.is_sharing("Anna"));
    }

    #[test]
    fn an_older_line_says_nothing_about_now() {
        let (app, _own) = with_friends(&["Anna"]);
        app.hang_line();
        let old = app.hung.get();
        app.settings.change(|s| s.privacy.open_router_port ^= true);
        app.hang_line();
        app.heard(old, "Anna".into(), Word::Shares(true));
        assert!(!app.is_sharing("Anna"));
        app.heard(app.hung.get(), "Anna".into(), Word::Shares(true));
        assert!(app.is_sharing("Anna"));
    }

    #[test]
    fn a_friend_who_may_not_ask_is_not_heard_and_nobody_can_flood() {
        let (app, _own) = with_friends(&["Anna", "Ben"]);
        app.settings.change(|s| s.remembered.share_requests_blocked.insert(App::tag("Ben").unwrap()));
        for id in 0..50 {
            app.note_word("Anna".into(), Word::Ask(id));
            app.note_word("Ben".into(), Word::Ask(id));
        }
        assert_eq!(wants(&app), ["Anna"]);
        // Forgotten, and with that the question.
        app.open_friend("Anna");
        app.window.global::<crate::Pals>().invoke_forget();
        catch_up();
        app.heard(app.hung.get(), "Anna".into(), Word::Ask(99));
        assert!(wants(&app).is_empty());
    }

    impl App {
        /// As if we had asked them just now.
        pub(in crate::live) fn asked_before(&self, friend: &str) {
            let mut pals = self.pals.borrow_mut();
            let pal = pals.entry(friend.into()).or_default();
            (pal.at, pal.asked) = ("12:00".into(), true);
        }

        /// As if their test had its window in the corner, which needs a loop to come up by itself.
        pub(in crate::live) fn corner_for_test(&self, friend: &str) {
            let (about, window) = (About::Runs(friend.into()), QuestionWindow::new().unwrap());
            let (id, since, most) = (self.next(), Instant::now(), beam::speed::LONG);
            self.corner.replace(Some(Corner { id, about, window, since, most, seen: None }));
        }
    }

    #[test]
    fn a_friend_cannot_make_something_pop_up_again_and_again() {
        let (app, _own) = app();
        let comes = |on| app.note_word("Anna".into(), Word::Come(on));
        let popped = || app.note.take().is_some();
        comes(true);
        assert!(!popped(), "nobody has asked them");
        app.asked_before("Anna");
        comes(true);
        assert!(popped());
        for _ in 0..3 {
            comes(false);
            comes(true);
            assert!(!popped());
        }
        // What comes of a new question is news, however soon.
        comes(false);
        app.asked_before("Anna");
        comes(true);
        assert!(popped());
    }
}
