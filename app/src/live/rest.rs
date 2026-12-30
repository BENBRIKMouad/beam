//! What viewers see during a pause. It plays in our own window as well, and may be a GIF of one's own.
use super::*;
use beam::gifs::{self, Unfit};
use std::path::Path;

/// Where it is kept. A copy, so that it stays the same whatever becomes of the file that was chosen.
fn kept() -> Option<std::path::PathBuf> {
    Settings::place("pause.gif")
}

impl App {
    /// Without the file, it is the one from beam again.
    pub(super) fn load_gif(&self) {
        let wanted = self.settings.borrow().sharing.use_own_pause_gif;
        let gif = kept().filter(|_| wanted).and_then(|file| gifs::load(&file).ok());
        self.settings.adjust(|s| s.sharing.use_own_pause_gif = gif.is_some());
        self.window.global::<Wish>().set_own_gif(gif.is_some());
        self.gif.replace(gif);
    }

    pub(super) fn choose_gif(&self) {
        let Some(window) = native::handle(self.window.window()) else { return };
        let kind = self.window.global::<Say>().invoke_gifs();
        native::choose_file(window, &kind, "*.gif", self.covers(), |file| {
            let result = take(&file);
            later(move |app| app.gif_chosen(result));
        });
    }

    fn gif_chosen(&self, result: Result<()>) {
        let (wish, say) = (self.window.global::<Wish>(), self.window.global::<Say>());
        let note = match result {
            Ok(()) => {
                self.keep_reset();
                self.settings.adjust(|s| s.sharing.use_own_pause_gif = true);
                self.other_gif();
                "".into()
            }
            Err(error) => match error.downcast_ref::<Unfit>() {
                Some(Unfit::TooHeavy) => say.invoke_gif_too_heavy(),
                Some(Unfit::TooWide) => say.invoke_gif_too_wide(),
                Some(Unfit::NotOne) => say.invoke_not_a_gif(),
                None => say.invoke_not_saved(state::plain(&format!("{error:#}")).into()),
            },
        };
        wish.set_gif_note(note);
    }

    /// The one of one's own that was chosen before is still there. Without one, somebody has to choose it first.
    pub(super) fn use_gif(&self, own: bool) {
        if own && !kept().is_some_and(|file| gifs::load(&file).is_ok()) {
            return self.choose_gif();
        }
        self.keep_reset();
        self.settings.adjust(|s| s.sharing.use_own_pause_gif = own);
        self.window.global::<Wish>().set_gif_note("".into());
        self.other_gif();
    }

    /// Viewers get it at once, and see it from the next pause on.
    pub(super) fn other_gif(&self) {
        self.load_gif();
        self.settings.save();
        self.control(|c| c.show_in_pause(self.gif.borrow().clone()));
        self.playing.take();
        self.play(false);
    }

    /// The switch on the page of the share is only about that one.
    pub(super) fn mind(&self) {
        if let Some(share) = self.share.borrow_mut().as_mut() {
            share.minds = self.window.get_minds();
        }
        self.steer();
    }

    /// Plays while somebody can see it.
    pub(super) fn play(&self, page_changed: bool) {
        let w = &self.window;
        let paused = w.global::<Theme>().get_paused();
        let seen = !w.window().is_minimized() && !self.away.get();
        let wanted = seen && (w.get_page() == Page::Settings || paused && w.get_page() == Page::Sharing);
        if !wanted {
            if self.playing.take().is_some() && !paused {
                // Until there is a picture of the share again.
                w.set_preview(Image::default());
            }
            return self.player.stop();
        }
        let starting = self.playing.borrow().is_none();
        if starting {
            let gif = self.gif.borrow().clone().unwrap_or_else(gifs::own);
            self.playing.replace(Gif::new(gif, !self.motion.wanted()).ok());
        }
        // Settings and Sharing have separate previews. A still has no next frame to fill the other one.
        if starting || page_changed {
            self.show_gif();
        }
        if !self.player.running() {
            self.player.start(TimerMode::Repeated, Duration::from_millis(40), || later(App::go_on_playing));
        }
    }

    fn go_on_playing(&self) {
        if self.playing.borrow_mut().as_mut().is_some_and(|gif| gif.step(Instant::now())) {
            self.show_gif();
        }
    }

    fn show_gif(&self) {
        let Some(shown) = self.playing.borrow().as_ref().map(|gif| picture(gif.size, &gif.rgba)) else { return };
        if self.window.get_page() == Page::Settings {
            self.window.global::<Wish>().set_gif(shown);
        } else {
            self.window.set_preview(shown);
        }
    }
}

/// Checks a file, and keeps a copy of it.
fn take(file: &Path) -> Result<()> {
    let gif = gifs::load(file)?;
    let kept = kept().ok_or_else(|| anyhow::anyhow!("LOCALAPPDATA is not set"))?;
    std::fs::create_dir_all(kept.parent().unwrap_or(&kept))?;
    Ok(std::fs::write(kept, &gif)?)
}

#[cfg(test)]
mod tests {
    use super::super::tests::app;
    use super::*;

    #[test]
    fn a_still_follows_us_between_sharing_and_settings() {
        let (app, _own) = app();
        let w = &app.window;
        w.global::<Theme>().set_paused(true);
        let visit = |page| {
            w.set_page(page);
            app.went(page);
        };
        visit(Page::Sharing);
        let size = w.get_preview().size();
        assert!(size.width > 1);
        visit(Page::Settings);
        assert_eq!(w.global::<Wish>().get_gif().size(), size);

        // Choose a one-pixel GIF while still paused.
        let pixel = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        std::fs::write(kept().unwrap(), pixel).unwrap();
        app.gif_chosen(Ok(()));
        assert_eq!(w.global::<Wish>().get_gif().size().width, 1);
        visit(Page::Sharing);
        assert_eq!(w.get_preview().size().width, 1);
    }
}
