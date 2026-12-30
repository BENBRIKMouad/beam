//! What there is of the app besides its window: the icon beside the clock, the small bar, shortcuts, and friends who tell that
//! they share.
use super::*;
use crate::tray::{Dot, Pick, Shown};
use beam::net::Net;
use slint::winit_030::WinitWindowAccessor;

/// Between two things that pop up about the same friend, whose connection may come and go.
const PATIENCE: Duration = Duration::from_secs(5 * 60);
/// A share whose connection broke is back within this time, or it is a new one. That is what the engine needs if its first
/// try fails.
const BREAK: Duration = Duration::from_secs(90);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Chooses what the app speaks. None is as Windows, and what beam does not know is English.
pub fn speak(language: Option<usize>) {
    let name = language.map_or_else(|| native::language().unwrap_or_default(), |n| LANGUAGES[n].1);
    _ = slint::select_bundled_translation(name);
}

impl App {
    pub(super) fn begin_around(&self) {
        self.tray.replace(Tray::new(self.shown(), |pick| later(move |app| app.picked(pick))));
        // It may lie somewhere else by now.
        if self.settings.borrow().general.start_with_windows {
            native::start_with_windows(true);
        }
        self.hang_line();
        self.set_shortcuts();
        self.look_for_versions();
        self.daily.start(TimerMode::Repeated, DAY, || later(App::look_for_versions));
    }

    /// The first page that anybody sees, until they have chosen something there.
    pub(super) fn welcome(&self) {
        self.window.set_page(Page::Welcome);
        std::thread::spawn(|| {
            let able = catch_unwind(engine::able).ok().and_then(Result::ok);
            later(move |app| {
                let say = app.window.global::<Say>();
                app.window.set_able(match able {
                    Some(able) => say.invoke_able(state::plain(&able.gpu).into(), able.share, able.watch),
                    None => say.invoke_unable(),
                });
            });
        });
    }

    pub(super) fn welcomed(&self, look: bool) {
        self.window.global::<Wish>().set_updates(look);
        self.settle();
    }

    // The window, and what is there without it.

    pub(super) fn show_window(&self) {
        self.away.set(false);
        self.bar.take().inspect(|bar| _ = bar.hide());
        _ = self.window.show();
        if let Some(handle) = native::handle(self.window.window()) {
            native::set_visible(handle, true);
            self.window.window().set_minimized(false);
            native::to_front(handle);
        }
        // The first page looks around again.
        if self.window.get_page() == Page::Home && self.chooses.get() == Choosing::Nothing {
            self.went(Page::Home);
        }
        self.tick();
        self.tend();
    }

    fn hide_window(&self) {
        self.away.set(true);
        // Nothing goes on there that nobody sees: no looking around, no pairing and no waiting.
        if self.window.get_page() == Page::Waiting {
            self.stop_watching();
        }
        self.window.set_page(if self.share.borrow().is_some() { Page::Sharing } else { Page::Home });
        // Nor does the first page look at anything.
        self.went(self.window.get_page());
        native::handle(self.window.window()).inspect(|h| native::set_visible(*h, false));
    }

    /// Somebody closed the window. A share goes on, with the small bar if that is wanted.
    pub(super) fn close(&self) {
        if !self.settings.borrow().general.keep_running_on_close || self.tray.borrow().is_none() {
            return self.quit();
        }
        if self.share.borrow().is_some() && self.settings.borrow().sharing.floating_bar {
            return self.shrink();
        }
        self.hide_window();
        if !self.settings.borrow().state.tray_hint_shown {
            self.settings.change(|s| s.state.tray_hint_shown = true);
            let say = self.window.global::<Say>();
            if native::notifies() {
                self.pop_up(say.invoke_still_here(), say.invoke_still_here_more(), None);
            } else {
                native::tell(format!("{}\n\n{}", say.invoke_still_here(), say.invoke_still_here_more()));
            }
        }
    }

    pub(super) fn quit(&self) {
        self.stop_sharing();
        self.stop_watching();
        self.stop_pairing();
        self.tray.take();
        self.line.take();
        self.corner.take();
        self.shortcuts.take();
        // Volumes may have changed since the last time.
        self.settings.save();
        _ = self.window.hide();
        _ = slint::quit_event_loop();
    }

    /// The bar takes the place of a window that was minimized too, so that one of the two is always there.
    pub(super) fn keep_bar(&self) {
        let minimized = || native::handle(self.window.window()).is_some_and(native::is_minimized);
        if self.settings.borrow().sharing.floating_bar && !self.away.get() && minimized() {
            self.shrink();
        }
    }

    /// Leaves only a small bar of a share. It stays on top, for example beside a game. No viewer ever sees it, whatever
    /// they may see of our other windows.
    pub(super) fn shrink(&self) {
        if self.share.borrow().is_none() || self.bar.borrow().is_some() {
            return;
        }
        crate::quiet_window();
        let Ok(bar) = BarWindow::new() else { return };
        bar.on_pause(|| later(|app| app.control(Control::pause)));
        bar.on_stop(|| later(|app| app.picked(Pick::Stop)));
        bar.on_expand(|| later(App::show_window));
        let weak = bar.as_weak();
        bar.on_drag(move || _ = weak.upgrade().and_then(|b| b.window().with_winit_window(|w| w.drag_window().ok())));
        bar.window().on_close_requested(|| slint::CloseRequestResponse::KeepWindowShown);
        self.motion.allow(&bar, &self.light, |_| true);
        let wide = self.window.global::<Both>().get_there();
        bar.set_wide(wide);
        self.connect_bar(&bar);
        bar.global::<Both>().on_swap(|| later(|app| app.control(Control::swap)));
        let weak = bar.as_weak();
        self.bar.replace(Some(bar));
        self.show_share();
        self.show_board();
        _ = slint::spawn_local(async move {
            let Some(bar) = weak.upgrade() else { return };
            let Some(handle) = native::made(bar.window()).await else { return };
            // It may be over again by now.
            let Some(app) = APP.with_borrow(Weak::upgrade).filter(|a| a.bar.borrow().is_some()) else { return };
            native::hide_from_capture(handle, true);
            native::move_to(handle, native::corner(bar.get_across(), 48.0, true));
            if bar.show().is_ok() {
                native::never_activate(handle);
                app.hide_window();
            }
        });
    }

    fn shown(&self) -> Shown {
        let say = self.window.global::<Say>();
        let share = self.share.borrow();
        let (live, paused) = (share.is_some(), share.as_ref().is_some_and(|s| s.state.paused));
        let mut menu = vec![(Pick::Open, say.invoke_menu_open())];
        if live {
            menu.extend([(Pick::Pause, say.invoke_menu_pause(paused)), (Pick::Stop, say.invoke_menu_stop())]);
        } else {
            menu.push((Pick::Share, say.invoke_menu_share()));
        }
        menu.push((Pick::Quit, say.invoke_menu_quit()));
        Shown {
            tip: say.invoke_tip(live, paused, self.window.get_watching()).into(),
            menu: menu.into_iter().map(|(pick, name)| (pick, name.into())).collect(),
            dot: if paused {
                Dot::Paused
            } else if live {
                Dot::Live
            } else {
                Dot::None
            },
        }
    }

    /// The icon and the small bar say how it is.
    pub(super) fn show_around(&self) {
        self.show_busy();
        self.tray.borrow().as_ref().inspect(|t| t.show(self.shown()));
        let share = self.share.borrow();
        if let Some(share) = share.as_ref() {
            if let Some(bar) = self.bar.borrow().as_ref() {
                bar.set_viewers(self.window.get_watching());
                bar.global::<Theme>().set_paused(share.state.paused);
            }
            return;
        }
        drop(share);
        if let Some(bar) = self.bar.take() {
            _ = bar.hide();
            if !self.settings.borrow().general.keep_running_on_close || self.tray.borrow().is_none() {
                self.show_window();
            }
        }
    }

    /// Somebody watches, and nobody was asked about it just now. That should not go unseen.
    pub(super) fn came(&self, viewer: beam::event::Viewer) {
        let say = self.window.global::<Say>();
        let name = self.name_of(&viewer).to_string();
        native::ring();
        if let Some(bar) = self.bar.borrow().as_ref() {
            let short = if name.chars().count() > 8 { name.chars().take(7).chain(['…']).collect() } else { name };
            self.news(bar, say.invoke_came(short.into()));
        } else if !native::in_front() {
            // Whoever sees our monitor also sees what pops up on it.
            let name = if self.monitors.borrow().is_empty() { name } else { String::new() };
            self.pop_up(say.invoke_came(name.into()), say.invoke_shares_more("".into()), None);
        }
    }

    /// Somebody is back at this PC, and may see only the small bar.
    pub(super) fn tell_bar(&self) {
        let Some((how, minutes)) = self.share.borrow().as_ref().map(|s| s.state.returned()) else { return };
        if let Some(bar) = self.bar.borrow().as_ref() {
            self.news(bar, self.window.global::<Say>().invoke_returned_short(how, minutes));
        }
    }

    /// Says something in the small bar for a moment.
    pub(super) fn news(&self, bar: &BarWindow, text: SharedString) {
        bar.set_news(text);
        let weak = bar.as_weak();
        Timer::single_shot(Duration::from_secs(8), move || _ = weak.upgrade().inspect(|b| b.set_news("".into())));
    }

    fn picked(&self, pick: Pick) {
        match pick {
            Pick::Open => self.show_window(),
            Pick::Share => {
                self.show_window();
                if self.share.borrow().is_some() {
                    self.window.set_page(Page::Sharing);
                } else {
                    self.begin_choosing(None);
                }
            }
            Pick::Pause => self.control(Control::pause),
            Pick::Stop => {
                self.stop_sharing();
                self.window.set_page(Page::Home);
            }
            Pick::Quit => self.quit(),
            Pick::Note => {
                // The first page asks everybody anew, so this is found out before.
                let friend = self.note.take().filter(|n| self.is_sharing(n));
                self.show_window();
                if let Some(name) = friend {
                    self.watch_friend(&name);
                }
            }
        }
    }

    /// `friend` is watched with a click on it.
    pub(super) fn pop_up(&self, title: SharedString, text: SharedString, friend: Option<String>) {
        self.note.replace(friend);
        self.tray.borrow().as_ref().inspect(|t| t.note(title.into(), text.into()));
    }

    // Friends who tell that they share.

    /// Connects to the friends whose beam is open too. In private mode only over Tailscale, which knows where they are.
    pub(super) fn hang_line(&self) {
        let wanted = {
            let settings = &self.settings.borrow();
            (
                settings.privacy.private_network,
                settings.privacy.open_router_port,
                settings.advanced.relay_url.clone(),
                settings.friends.receive_share_alerts && !settings.privacy.private_network,
            )
        };
        if self.line.borrow().as_ref().is_some_and(|(is, _)| *is == wanted) {
            return;
        }
        // It says goodbye, which may take a moment.
        self.line.take().map(|old| std::thread::spawn(move || drop(old)));
        self.lose_test();
        let id = self.next();
        self.hung.set(id);
        let (private, hear) = (wanted.0, wanted.3);
        let net = if private {
            let networks: Vec<_> = beam::private::networks().into_iter().filter(|n| n.tailscale).collect();
            (!networks.is_empty()).then(|| Net::Private(networks.into()))
        } else {
            Some(self.internet())
        };
        // Tests stay on this PC.
        if let Some(net) = net.filter(|_| !cfg!(test)) {
            let tell = move |name, word| later(move |app| app.heard(id, name, word));
            let line = Book::open().and_then(|book| Phone::open(net, book, hear, tell));
            self.line.replace(line.ok().map(|line| (wanted, line)));
        }
        if self.line.borrow().is_none() {
            self.again.start(TimerMode::SingleShot, Duration::from_secs(60), || later(App::hang_line));
        }
        self.sharing.borrow_mut().clear();
        self.pals.borrow_mut().values_mut().for_each(asking::Pal::away);
        self.list_friends();
    }

    /// Something about them has popped up not long ago.
    pub(super) fn was_noted(&self, name: &str) -> bool {
        self.noted.borrow().get(name).is_some_and(|t| t.elapsed() < PATIENCE)
    }

    /// They do not share any more, or only the connection broke, for example because its address changes every day. If they
    /// are back in a moment, that is no news.
    pub(super) fn breaks_off(&self, name: &str) {
        let Some(then) = Instant::now().checked_sub(PATIENCE - BREAK) else { return };
        self.noted.borrow_mut().entry(name.into()).and_modify(|t| *t = then.max(*t)).or_insert(then);
    }

    pub(super) fn friend_shares(&self, name: String, shares: bool) {
        if shares {
            self.sharing.borrow_mut().insert(name.clone());
        } else if self.sharing.borrow_mut().remove(&name) {
            self.breaks_off(&name);
        }
        self.show_cards();
        let watched = self.watch.borrow().as_ref().is_some_and(|w| w.friend.as_ref() == Some(&name));
        if !shares || watched || self.was_noted(&name) || native::in_front() {
            return;
        }
        self.noted.borrow_mut().insert(name.clone(), Instant::now());
        // Whoever sees our monitor also sees what pops up on it.
        let seen = !self.monitors.borrow().is_empty();
        let shown = SharedString::from(if seen { String::new() } else { state::plain(&name) });
        let say = self.window.global::<Say>();
        self.pop_up(say.invoke_shares(shown.clone()), say.invoke_shares_more(shown), (!seen).then_some(name));
    }

    // Shortcuts.

    pub(super) fn set_shortcuts(&self) {
        // The keys have to be free before they can be taken again.
        self.shortcuts.take();
        let wish = self.window.global::<Wish>();
        let (open, mute) = {
            let settings = &self.settings.borrow();
            (settings.shortcuts.open_beam, settings.shortcuts.mute_watched)
        };
        let (sounds, keys): (Vec<u32>, Vec<_>) = self.sound_keys().into_iter().unzip();
        if wish.get_listening() != Keys::None || (open.or(mute).is_none() && keys.is_empty()) {
            return;
        }
        let all = [open, mute].into_iter().chain(keys.iter().copied().map(Some)).collect();
        let shortcuts = native::Shortcuts::new(all, {
            let sounds = sounds.clone();
            move |place| {
                let sound = place.checked_sub(2).map(|n| sounds[n]);
                later(move |app| match (place, sound) {
                    (_, Some(id)) => app.play_sound(id),
                    (0, _) => app.show_window(),
                    _ => app.with_overlay(Overlay::mute),
                })
            }
        });
        if let Some(key) = shortcuts.taken.first() {
            let sound = keys.iter().position(|k| k == key).map(|n| sounds[n] as i32);
            sound.inspect(|id| wish.set_listening_to(*id));
            let other = if open == Some(*key) { Keys::Open } else { Keys::Mute };
            wish.set_keys_noted(if sound.is_some() { Keys::Sound } else { other });
            wish.set_keys_note(self.window.global::<Say>().invoke_keys_blocked(key.to_string().into()));
        }
        self.shortcuts.replace(Some(shortcuts));
    }

    /// Waits for new keys, or not any more.
    pub(super) fn listen(&self, which: Keys) {
        let wish = self.window.global::<Wish>();
        let on = wish.get_listening() != which;
        wish.set_listening(if on { which } else { Keys::None });
        wish.set_keys_note("".into());
        if on {
            // Whatever was pressed before does not count.
            native::pressed();
            self.ear.start(TimerMode::Repeated, Duration::from_millis(30), || later(App::hear_keys));
        } else {
            self.ear.stop();
        }
        self.set_shortcuts();
    }

    fn hear_keys(&self) {
        let (wish, say) = (self.window.global::<Wish>(), self.window.global::<Say>());
        let which = wish.get_listening();
        let Some(key) = native::pressed().filter(|_| which != Keys::None && native::in_front()) else { return };
        let name = SharedString::from(key.to_string());
        let all = {
            let settings = &self.settings.borrow();
            [
                (Keys::Pause, Some(settings.shortcuts.pause)),
                (Keys::Swap, Some(settings.shortcuts.swap)),
                (Keys::Open, settings.shortcuts.open_beam),
                (Keys::Mute, settings.shortcuts.mute_watched),
            ]
        };
        let note = |text| {
            wish.set_keys_noted(which);
            wish.set_keys_note(text);
        };
        if all.contains(&(which, Some(key))) || (which == Keys::Sound && self.sound_key() == Some(key)) {
            return self.listen(which);
        }
        if !key.is_fine() {
            return note(say.invoke_keys_few());
        }
        if settings::is_answer(key) {
            return note(say.invoke_keys_answer(name));
        }
        if all.iter().any(|(_, other)| *other == Some(key)) {
            return note(say.invoke_keys_own(name));
        }
        if let Some(sound) = self.sound_with(key) {
            return note(self.window.global::<Board>().invoke_keys_of(sound));
        }
        // Before our own ones are there again.
        let free = key.is_free();
        self.listen(which);
        if free {
            self.set_keys(which, Some(key));
        } else {
            note(say.invoke_keys_taken(name));
        }
    }

    pub(super) fn set_keys(&self, which: Keys, key: Option<beam::pause::Key>) {
        if which == Keys::Sound {
            return self.set_sound_key(self.window.global::<Wish>().get_listening_to(), key);
        }
        self.keep_reset();
        self.settings.change(|Settings { shortcuts, .. }| match which {
            Keys::Pause => shortcuts.pause = key.unwrap_or(shortcuts.pause),
            Keys::Swap => shortcuts.swap = key.unwrap_or(shortcuts.swap),
            Keys::Open => shortcuts.open_beam = key,
            Keys::Mute => shortcuts.mute_watched = key,
            Keys::Sound | Keys::None => {}
        });
        self.window.global::<Wish>().set_keys_note("".into());
        show_settings(&self.window, &self.settings.borrow());
        self.steer();
        self.set_shortcuts();
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, catch_up};
    use super::*;
    use beam::line::Word;

    impl App {
        pub(in crate::live) fn picked_for_test(&self, pick: Pick) {
            self.picked(pick);
        }
    }

    #[test]
    fn a_click_on_the_answer_of_a_friend_watches_them() {
        let (app, _own) = app();
        app.asked_before("Anna");
        app.note_word("Anna".into(), Word::Come(true));
        assert_eq!(app.note.borrow().as_deref(), Some("Anna"));
        app.picked(Pick::Note);
        assert_eq!(app.window.get_page(), Page::Waiting);
        assert_eq!(app.watch.borrow().as_ref().unwrap().friend.as_deref(), Some("Anna"));
        app.stop_watching();
        // Not any more once they have stopped.
        app.note_word("Anna".into(), Word::Come(false));
        app.note.replace(Some("Anna".into()));
        app.picked(Pick::Note);
        catch_up();
        assert!(app.watch.borrow().is_none());
    }
}
