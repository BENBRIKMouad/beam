//! Two things in one share: choosing them, swapping them, and choosing between them as a viewer.
use super::*;
use crate::state::{Part, Said};
use beam::event::Watcher;

impl App {
    pub(super) fn connect_two(&self) {
        let both = self.window.global::<Both>();
        both.on_begin(|on| later(move |app| app.pair_up(|picks| picks.add(on))));
        both.on_add(|place| {
            later(move |app| {
                app.pair_up(|picks| match usize::try_from(place) {
                    Ok(place) => picks.choose_second(place),
                    Err(_) => picks.only_one(),
                });
            })
        });
        both.on_turn(|| later(|app| app.pair_up(Picks::turn)));
        both.on_swap(|| later(|app| app.control(Control::swap)));
        both.on_take_away(|| later(App::take_away));
        both.on_let_choose(|| later(App::let_choose));
    }

    /// Does something with both choices in the picker. What is on the page belongs to the first one until then.
    fn pair_up(&self, act: impl FnOnce(&mut Picks)) {
        self.weigh();
        act(&mut self.picks.borrow_mut());
        self.window.set_search(self.picks.borrow().searched().into());
        self.show_picks();
    }

    /// What is shared already cannot be chosen again.
    pub(super) fn open_two(&self) {
        let (instead, both) = (self.window.get_instead(), self.window.global::<Both>());
        let share = self.share.borrow();
        let taken = match share.as_ref().filter(|_| instead).map(|s| &s.state) {
            Some(state) if both.get_more() || state.other().is_some() => state.parts.each_ref().map(|p| p.as_ref().map(|p| p.id)),
            _ => [None; 2],
        };
        self.picks.borrow_mut().take(taken);
        both.set_choose(share.as_ref().map_or(self.settings.borrow().sharing.viewers_choose_source, |s| s.choose));
    }

    /// Both choices, with their pictures.
    pub(super) fn show_pair(&self) {
        let (picks, both) = (self.picks.borrow(), self.window.global::<Both>());
        let part = |found: Option<&Found>, other: Option<&Found>| {
            let Some(found) = found else { return Default::default() };
            let name = self.name_for_friends(found, other.map(|f| self.name_for_friends(f, None)).as_deref());
            crate::Part { name: name.into(), picture: self.picture_of(found.target.id()) }
        };
        let second = picks.second();
        let first = picks.chosen().filter(|_| second.is_some() || picks.is_adding());
        both.set_first(part(first, None));
        both.set_next(part(second, first));
        both.set_second(picks.second_place().map_or(-1, |place| place as i32));
        both.set_adding(picks.is_adding());
    }

    /// The picture that the picker has of it.
    pub(super) fn picture_of(&self, id: isize) -> Image {
        let id = id.to_string();
        let mut all = self.window.get_windows().iter().chain(self.window.get_monitors().iter()).collect::<Vec<_>>().into_iter();
        all.find(|s| s.id == id).map(|s| s.picture).unwrap_or_default()
    }

    /// Never what the window is called, which may say more than friends should know. `other` has the same name perhaps.
    pub(super) fn name_for_friends(&self, found: &Found, other: Option<&str>) -> String {
        let name = state::plain(&self.called_here(&self.picks.borrow().thing_of(Some(found))));
        let name = if name.is_empty() { self.window.global::<Say>().invoke_a_window().into() } else { name };
        if other == Some(&name) { format!("{name} (2)") } else { name }
    }

    pub(super) fn part(&self, found: &Found, manner: &Manner, other: Option<&str>) -> Part {
        let monitor = !found.target.is_window();
        let title = if monitor {
            self.window.global::<Say>().invoke_monitor(self.picks.borrow().number(found) as i32).into()
        } else {
            state::plain(&found.target.name)
        };
        let name = self.name_for_friends(found, other);
        Part { title, name, id: found.target.id(), monitor, most: manner.plan(found.size).1.bitrate }
    }

    /// Shares something else, or something more, for the same people.
    pub(super) fn go_on_with(&self, found: Found, more: bool) {
        let Some((id, manner, other)) = self.share.borrow().as_ref().map(|s| {
            let other = if more { s.state.now() } else { s.state.other() };
            (s.id, s.manner, other.map(|p| p.name.clone()))
        }) else {
            return;
        };
        let part = self.part(&found, &manner, other.as_deref());
        if part.monitor {
            self.cover_from(id);
        }
        let picture = self.picture_of(part.id);
        if let Some(share) = self.share.borrow_mut().as_mut()
            && let Some(control) = share.running.control.get()
        {
            let place = if more {
                control.second(Some((found.target, part.name.clone())))
            } else {
                control.limit(manner.plan(found.size).0);
                control.switch(found.target, part.name.clone())
            };
            share.state.put(place, part);
            share.pictures[place] = if share.state.paused { Image::default() } else { picture };
        }
    }

    fn take_away(&self) {
        if let Some(share) = self.share.borrow_mut().as_mut()
            && let Some(control) = share.running.control.get()
        {
            let place = control.second(None);
            share.state.parts[place] = None;
        }
        self.show_share();
    }

    /// The switch on the page of the share is only about that one.
    pub(super) fn let_choose(&self) {
        if let Some(share) = self.share.borrow_mut().as_mut() {
            share.choose = self.window.global::<Both>().get_choose();
        }
        self.steer();
        self.tick();
    }

    /// Shows both on the page of the share and in the small bar.
    pub(super) fn show_both(&self, share: &Shared) {
        let say = self.window.global::<Say>();
        let state = &share.state;
        let name = |part: Option<&Part>| SharedString::from(part.map(|p| p.name.as_str()).unwrap_or_default());
        let note = match state.said() {
            Some(Said::Closed(name)) => say.invoke_was_closed(name.into()),
            Some(Said::Shows(name)) => say.invoke_friends_see(name.into()),
            Some(Said::Calmer(name)) => say.invoke_calmer(name.into()),
            None => "".into(),
        };
        let there = state.now().is_some() && state.other().is_some();
        let key = if there && Pause::has_swap_key() { self.window.global::<Wish>().get_swap() } else { "".into() };
        let show = |both: Both| {
            both.set_there(there);
            both.set_shown(state.shown as i32 + 1);
            both.set_name(name(state.now()));
            both.set_other(crate::Part { name: name(state.other()), picture: share.pictures[1 - state.shown].clone() });
            both.set_key(key.clone());
            both.set_note(note.clone());
        };
        show(self.window.global::<Both>());
        self.bar.borrow().as_ref().inspect(|bar| show(bar.global::<Both>()));
    }

    /// Who sees the one that waits.
    pub(super) fn show_who(&self, share: &Shared, watchers: &[Watcher]) {
        let theirs: Vec<_> = watchers.iter().filter(|w| w.sees != share.state.shown).collect();
        let name = theirs.first().map(|w| self.name_of(&w.viewer)).unwrap_or_default();
        let who = self.window.global::<Say>().invoke_watch_other(theirs.len() as i32, name);
        self.window.global::<Both>().set_who(who);
    }

    /// Friends see something else because what they saw was closed. It may be private, so that must not go unseen.
    pub(super) fn took_over(&self, name: String) {
        let say = self.window.global::<Say>();
        let text = say.invoke_friends_see(name.into());
        if let Some(bar) = self.bar.borrow().as_ref() {
            self.news(bar, text);
        } else if !native::in_front() {
            self.pop_up(text, say.invoke_shares_more("".into()), None);
        }
    }

    // As a viewer.

    pub(super) fn connect_offer(&self, window: &ControlsWindow) {
        let both = window.global::<Both>();
        both.on_pick(|n| later(move |app| app.with_remote(|r| r.choose(usize::try_from(n - 1).ok()))));
        both.on_pick_other(|| later(App::pick_other));
    }

    /// The other thing, or again whatever the friend shows.
    pub(super) fn pick_other(&self) {
        if let Some(watch) = self.watch.borrow().as_ref()
            && let Some(pick) = watch.state.offer.other()
        {
            watch.remote.choose(pick);
        }
    }
}

impl Watched {
    /// What there is to choose from, in the controls over the video.
    pub(super) fn show_offer(&self, window: &MainWindow) {
        let Some(overlay) = &self.overlay else { return };
        let (offer, both) = (&self.state.offer, overlay.window.global::<Both>());
        let name = |place: usize| SharedString::from(offer.names[place].as_deref().unwrap_or_default());
        let all = if offer.is_open() {
            vec![window.global::<Say>().invoke_pick_of(window.get_who()), name(0), name(1)]
        } else {
            Vec::new()
        };
        // The same list, because a new one would take the keyboard away.
        if !both.get_offered().iter().eq(all.iter().cloned()) {
            both.set_offered(ModelRc::new(VecModel::from(all)));
        }
        both.set_picked(offer.pick.map_or(0, |place| place as i32 + 1));
        both.set_other(crate::Part { name: name(1 - offer.seen()), ..Default::default() });
    }
}
