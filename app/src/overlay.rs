//! The controls over the video. The video has a window and a thread of its own, which belong to the engine. This is
//! another window, right in front of the lower edge of that one, and only there while somebody needs it.
use crate::{ControlsWindow, native};
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

const STAY: Duration = Duration::from_secs(2);

pub struct Overlay {
    pub window: ControlsWindow,
    video: isize,
    handle: Cell<Option<isize>>,
    /// Until when they stay if nothing happens. None while they are away.
    until: Cell<Option<Instant>>,
    /// Somebody finds their way with the keyboard, so nothing may vanish under them.
    by_keyboard: Cell<bool>,
    /// Until when a second Esc counts.
    leaving: Cell<Option<Instant>>,
    /// Where the small video is held, seen from its corner.
    held: Cell<(i32, i32)>,
    timer: Timer,
    me: Weak<Self>,
}

impl Overlay {
    pub fn new(window: ControlsWindow, video: isize) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            window,
            video,
            handle: Default::default(),
            until: Default::default(),
            by_keyboard: Default::default(),
            leaving: Default::default(),
            held: Default::default(),
            timer: Default::default(),
            me: me.clone(),
        })
    }

    /// The window exists now, and has been shown to nobody yet.
    pub fn ready(&self, handle: isize, hide: bool) {
        self.handle.set(Some(handle));
        // The engine makes the video so that nothing can capture it. From here on, that is up to the app.
        self.cover(hide);
        self.lie_down(handle);
        // Slint draws only what it takes to be visible.
        _ = self.window.show();
        native::keep_aside(handle);
        self.stir();
    }

    /// Over the lower edge of the video, as high as they are now.
    fn lie_down(&self, handle: isize) {
        self.window.set_room(native::height_of(self.video));
        native::cover_foot(handle, self.video, self.window.get_high());
    }

    /// Keeps the video and these out of whatever captures the screen, or not.
    pub fn cover(&self, hide: bool) {
        for window in self.handle.get().into_iter().chain([self.video]) {
            native::hide_from_capture(window, hide);
        }
    }

    /// Shows them, for as long as something goes on.
    pub fn stir(&self) {
        let Some(handle) = self.handle.get() else { return };
        if self.until.replace(Some(Instant::now() + STAY)).is_some() {
            return;
        }
        self.window.set_small(native::is_mini(self.video));
        self.window.set_full(native::is_full_screen(self.video));
        self.lie_down(handle);
        native::set_visible(handle, true);
        self.window.set_shown(true);
        self.window.window().request_redraw();
        let me = self.me.clone();
        self.timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
            if let Some(me) = me.upgrade() {
                me.look();
            }
        });
    }

    fn look(&self) {
        let (Some(handle), Some(until)) = (self.handle.get(), self.until.get()) else { return };
        if self.leaving.get().is_some_and(|t| Instant::now() > t) {
            self.leaving.set(None);
            self.window.set_leaving(false);
        }
        if native::is_minimized(self.video) {
            return self.hide();
        }
        let used = self.by_keyboard.get() && native::is_front(handle);
        if used || self.leaving.get().is_some() || native::mouse_over_foot(handle, self.window.get_plate()) {
            self.until.set(Some(Instant::now() + STAY));
        } else if Instant::now() > until + Duration::from_millis(250) {
            self.hide();
        } else if Instant::now() > until {
            // Fades first, if things may move.
            self.window.set_shown(false);
        } else {
            self.window.set_shown(true);
        }
    }

    fn hide(&self) {
        let Some(handle) = self.handle.get() else { return };
        self.until.set(None);
        self.by_keyboard.set(false);
        self.timer.stop();
        self.window.set_shown(false);
        self.window.set_tray(false);
        // The keys belong to the video again.
        if native::is_front(handle) {
            native::to_front(self.video);
        }
        native::set_visible(handle, false);
    }

    /// The video is somewhere else, or something else is in front.
    pub fn follow(&self) {
        if let (Some(handle), Some(_)) = (self.handle.get(), self.until.get()) {
            self.window.set_small(native::is_mini(self.video));
            self.window.set_full(native::is_full_screen(self.video));
            self.lie_down(handle);
        }
    }

    /// Somebody wants to see the video, wherever it is.
    pub fn come_forward(&self) {
        native::bring_back(self.video);
    }

    /// Our window lies over most of the small video, so it has to pass on that somebody moves it.
    pub fn grab(&self) {
        self.held.set(native::mouse_in(self.video));
    }

    pub fn pull(&self) {
        native::pull(self.video, self.held.get());
    }

    pub fn mute(&self) {
        self.window.set_muted(!self.window.get_muted());
        self.stir();
    }

    pub fn mini(&self) {
        native::toggle_mini(self.video);
    }

    /// Tab was pressed in the video.
    pub fn take_keyboard(&self) {
        self.stir();
        if let Some(handle) = self.handle.get() {
            self.by_keyboard.set(true);
            native::to_front(handle);
        }
    }

    pub fn full_screen(&self) {
        native::toggle_full_screen(self.video);
    }

    /// True if somebody wants to stop watching: the second time, and not in full screen or the small window.
    pub fn escape(&self) -> bool {
        if native::is_full_screen(self.video) {
            self.full_screen();
            return false;
        }
        if native::is_mini(self.video) {
            self.mini();
            return false;
        }
        if self.leaving.get().is_some_and(|t| Instant::now() < t) {
            return true;
        }
        self.leaving.set(Some(Instant::now() + Duration::from_secs(4)));
        self.window.set_leaving(true);
        self.stir();
        false
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        _ = self.window.hide();
    }
}
