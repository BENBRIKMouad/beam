//! From this version to a newer one, as the app sees it. How it is done is in updates.rs.
use super::*;
use crate::{Broke, Stage, Version};
use beam::release;

impl App {
    /// The daily look, if somebody wants it.
    pub(super) fn look_for_versions(&self) {
        if self.settings.borrow().general.check_for_updates == Some(true) && !self.is_private() {
            self.look();
        }
    }

    /// Somebody wants to know, although private mode is on. It counts until they leave the page, and not during a share.
    pub(super) fn look_outside(&self) {
        if !self.show_busy() {
            self.window.global::<Wish>().set_outside(true);
            self.look();
        }
    }

    /// Private mode is on, and nobody has said that this once is fine.
    fn is_shut(&self) -> bool {
        self.is_private() && !self.window.global::<Wish>().get_outside()
    }

    /// Asks GitHub for the newest version. In private mode only after a click.
    pub(super) fn look(&self) {
        let wish = self.window.global::<Wish>();
        if self.is_shut() {
            return wish.set_version(Version::Unasked);
        }
        // What is under way goes on with the version that it began with. An update that is done is not under way.
        let idle = matches!(wish.get_stage(), Stage::None | Stage::Failed | Stage::Done);
        if wish.get_version() == Version::Asking || !idle {
            return;
        }
        wish.set_version(Version::Asking);
        wish.set_stage(Stage::None);
        std::thread::spawn(|| {
            let found = updates::look();
            later(move |app| app.looked(found));
        });
    }

    fn looked(&self, found: Result<Option<Release>, Broke>) {
        let wish = self.window.global::<Wish>();
        wish.set_version(match &found {
            Ok(Some(_)) => Version::Newer,
            Ok(None) => Version::Newest,
            Err(_) => Version::Unknown,
        });
        // Something came that nobody signed. That is worth more than "could not find out".
        if matches!(found, Err(Broke::Wrong)) {
            self.broke(Broke::Wrong);
        }
        let found = found.ok().flatten();
        wish.set_newer(found.as_ref().map(|f| release::write(f.version)).unwrap_or_default().into());
        wish.set_megabytes(found.as_ref().map_or(0, |f| f.size.div_ceil(1_000_000) as i32));
        self.found.replace(found);
    }

    /// The page about it. Whoever comes here wants to know, also if beam does not look by itself.
    pub(super) fn update_page(&self) {
        let wish = self.window.global::<Wish>();
        if wish.get_stage() == Stage::Failed && wish.get_broke() != Broke::Back {
            wish.set_stage(Stage::None);
        }
        if wish.get_version() != Version::Newer && !matches!(wish.get_stage(), Stage::Done | Stage::Failed) {
            self.look();
        }
        self.show_busy();
    }

    /// The news of an update that worked has been read. It would hide the next version.
    pub(super) fn left_update(&self) {
        let wish = self.window.global::<Wish>();
        wish.set_outside(false);
        if wish.get_stage() == Stage::Done {
            wish.set_stage(Stage::None);
        }
    }

    /// Whether a restart would end something that others take part in.
    pub(super) fn show_busy(&self) -> bool {
        let busy = self.share.borrow().is_some()
            || self.watch.borrow().is_some()
            || self.pairing.borrow().is_some()
            || !self.monitors.borrow().is_empty();
        self.window.global::<Wish>().set_busy(busy);
        busy
    }

    /// The click that everything waits for.
    pub(super) fn update(&self) {
        let wish = self.window.global::<Wish>();
        if wish.get_stage() == Stage::Ready {
            return self.restart();
        }
        let Some(release) = self.found.borrow().clone() else { return self.look() };
        if self.is_shut() || self.getting.borrow().is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.getting.replace(Some(stop.clone()));
        wish.set_got(0);
        wish.set_stage(Stage::Getting);
        std::thread::spawn(move || {
            let got =
                updates::get(&release, &stop, |percent| later(move |app| app.window.global::<Wish>().set_got(percent as i32)));
            later(move |app| app.got(got));
        });
    }

    pub(super) fn stop_update(&self) {
        self.getting.borrow().as_ref().inspect(|stop| stop.store(true, SeqCst));
    }

    fn got(&self, got: Result<(), Broke>) {
        self.getting.take();
        let wish = self.window.global::<Wish>();
        match got {
            Ok(()) => {
                wish.set_stage(Stage::Ready);
                self.restart();
            }
            Err(Broke::Stopped) => wish.set_stage(Stage::None),
            Err(why) => self.broke(why),
        }
    }

    fn broke(&self, why: Broke) {
        let wish = self.window.global::<Wish>();
        wish.set_broke(why);
        wish.set_stage(Stage::Failed);
    }

    /// Ends this beam, so that a copy of it can put the new one into its place. Not while somebody shares or watches.
    fn restart(&self) {
        if self.show_busy() {
            return;
        }
        match updates::hand_over() {
            Ok(()) => {
                self.window.global::<Wish>().set_stage(Stage::Going);
                // Long enough to be read.
                Timer::single_shot(Duration::from_millis(700), || later(App::quit));
            }
            Err(why) => self.broke(why),
        }
    }

    /// The first start after an update, or after one that did not work.
    pub(super) fn updated(&self, worked: bool) {
        if worked {
            updates::fine();
            self.window.global::<Wish>().set_stage(Stage::Done);
        } else {
            self.broke(Broke::Back);
        }
        self.window.set_page(Page::Update);
    }
}
