//! Pairing and the friends that come of it. Their list belongs to the engine, and the command line has the same one.
use super::*;
use beam::engine::{Pairing, Partner};
use beam::event::{Failure, Invitation, Place};

/// A pairing that goes on. There is none without its page.
pub(super) struct Paired {
    id: u64,
    code: String,
    places: Vec<Place>,
    partner: Partner,
    thread: JoinHandle<()>,
}

/// A friend on the first page, of whom only this is known.
pub fn card(name: &str, sharing: bool, for_us: bool) -> Friend {
    let letter = name.chars().take(1).collect::<String>().to_uppercase().into();
    Friend { name: name.into(), letter, hue: super::hello::hue(name), sharing, for_us, ..Default::default() }
}

/// Puts the friends onto the first page. Only what is different changes.
pub fn show_friends(window: &MainWindow, friends: Vec<Friend>) {
    if window.get_friends().as_any().downcast_ref::<VecModel<Friend>>().is_none() {
        window.set_friends(ModelRc::new(VecModel::<Friend>::default()));
        window.set_sharers(ModelRc::new(VecModel::<Friend>::default()));
    }
    let sharers: Vec<Friend> = friends.iter().filter(|f| f.sharing).cloned().collect();
    window.global::<Room>().set_caller(sharers.first().map(|f| f.name.clone()).unwrap_or_default());
    fill(&window.get_sharers(), sharers);
    fill(&window.get_friends(), friends);
}

impl super::Row for Friend {
    fn id(&self) -> &str {
        &self.name
    }
}

impl App {
    pub(super) fn connect_friends(&self) {
        let pals = self.window.global::<Pals>();
        pals.on_invite(|| later(|app| app.pair(None)));
        pals.on_join(|| later(|app| app.pair(Some(app.pals().get_code().to_string()))));
        pals.on_code_edited(|text| later(move |app| app.pair_typed(&text)));
        pals.on_copy(|| later(|app| app.copy_pair_code(None)));
        pals.on_copy_way(|row| later(move |app| app.copy_pair_code(Some(row as usize))));
        pals.on_same(|same| later(move |app| app.compared(same)));
        pals.on_call_them(|| later(App::call_them));
        // At once, because the page comes up in the same moment.
        pals.on_open(|name| {
            if let Some(app) = APP.with_borrow(Weak::upgrade) {
                app.open_friend(&name)
            }
        });
        pals.on_rename(|| later(App::rename));
        pals.on_ask_changed(|| later(App::ask_changed));
        pals.on_may_ask_changed(|| later(App::may_ask_changed));
        pals.on_forget(|| later(App::forget));
        pals.on_address_edited(|text| later(move |app| app.pals().set_address_ready(code::address(&text).is_some())));
        self.list_friends();
    }

    fn pals(&self) -> Pals<'_> {
        self.window.global::<Pals>()
    }

    /// Reads the list anew. Somebody may have paired or forgotten in a terminal.
    pub(super) fn list_friends(&self) {
        let friends = Book::open().and_then(|b| b.friends());
        let say = self.window.global::<Say>();
        let trouble = friends.as_ref().err().map(|e| say.invoke_unreadable(state::plain(&format!("{e:#}")).into()));
        self.pals().set_unreadable(trouble.unwrap_or_default());
        // While the list cannot be read, those we knew are still friends, and what they say still counts.
        if let Ok(friends) = friends {
            self.friends.replace(friends.into_iter().map(|f| (f.name.clone(), f.tag())).collect());
        }
        let some = !self.friends.borrow().is_empty();
        // The page of a share still has to know whom that one is for.
        if self.share.borrow().is_none() {
            self.window.set_friends_only(some && self.window.get_friends_only());
        }
        self.keep_pals();
        self.show_cards();
        self.show_shelf();
        self.show_offer();
        self.line.borrow().as_ref().inspect(|(_, line)| line.look());
        self.allow();
        self.show_free();
    }

    /// Whether the pages have to say that some friends get in without a question.
    pub(super) fn show_free(&self) {
        let join = self.settings.borrow().join;
        let free = |f: &beam::friends::Friend| join == Asks::Nobody || join == Asks::Each && !f.ask;
        let free = Book::open().and_then(|b| b.friends()).is_ok_and(|all| all.iter().any(free));
        self.window.global::<Wish>().set_free(free);
    }

    // Pairing.

    /// With the code of the other side, or with a new one of our own.
    pub(super) fn pair(&self, theirs: Option<String>) {
        self.stop_pairing();
        let pals = self.pals();
        let (code, address) = match &theirs {
            None => (beam::code::generate(), None),
            Some(text) => match code::read(text) {
                Typed::Whole(code) => (code, code::address(text)),
                _ => return,
            },
        };
        let visiting = theirs.is_some();
        pals.set_step(if visiting { Step::Joining } else { Step::Opening });
        // It works only once, so nobody needs to see it again.
        pals.set_code("".into());
        self.pair_typed("");
        self.window.set_page(Page::Pair);
        self.last.replace(Some(Goal::Pair));

        let (id, private, internet) = (self.next(), self.is_private(), self.internet());
        let (partner, whom) = (Partner::default(), self.whom());
        let tell: Tell = Arc::new(move |event| {
            if let Event::Invitation(Invitation::Code { places, .. }) = event {
                later(move |app| app.invited(id, places.unwrap_or_default()));
            }
        });
        let thread = std::thread::spawn({
            let (partner, code) = (partner.clone(), code.clone());
            move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    let net = match (visiting, address) {
                        (true, Some(address)) => private::viewer(address)?,
                        (false, _) if private => private::host()?,
                        _ => internet,
                    };
                    let show = move |number: String| later(move |app| app.compare(id, number));
                    Pairing::open(net, &code, visiting, address, whom, tell)?.follow(&partner, show)
                }));
                let result = result.unwrap_or_else(|_| Err(anyhow::anyhow!("beam made a mistake")));
                later(move |app| app.pair_ended(id, result));
            }
        });
        self.pairing.replace(Some(Paired { id, code, places: Vec::new(), partner, thread }));
    }

    /// Leaves the page as it is.
    pub(super) fn stop_pairing(&self) {
        if let Some(pairing) = self.pairing.take() {
            pairing.partner.stop();
            self.leaving.borrow_mut().push(pairing.thread);
        }
    }

    /// The page was left, or comes up.
    pub(super) fn pair_page(&self, there: bool) {
        if there && self.pairing.borrow().is_none() {
            let pals = self.pals();
            pals.set_step(Step::Start);
            self.pair_typed(&pals.get_code());
        } else if !there {
            self.stop_pairing();
            self.pals().set_lines(ModelRc::default());
        }
    }

    fn pair_typed(&self, text: &str) {
        let (note, wrong, ready) = judge(&self.window, text, None, self.is_private());
        let pals = self.pals();
        pals.set_code_note(note);
        pals.set_code_wrong(wrong);
        pals.set_code_ready(ready);
    }

    /// Whether this is still about the pairing that goes on.
    fn pairs(&self, id: u64) -> bool {
        self.pairing.borrow().as_ref().is_some_and(|p| p.id == id)
    }

    fn invited(&self, id: u64, places: Vec<Place>) {
        let mut pairing = self.pairing.borrow_mut();
        let Some(pairing) = pairing.as_mut().filter(|p| p.id == id) else { return };
        let pals = self.pals();
        pals.set_lines(ModelRc::new(VecModel::from_iter(code::lines(&pairing.code).into_iter().map(SharedString::from))));
        pals.set_copied(false);
        pals.set_step(Step::Inviting);
        pairing.places = places;
        self.look_at_doors(pairing.places.iter());
        pals.set_ways(self.ways(pairing.places.iter().map(|p| ("", p))));
    }

    pub(super) fn show_pair_ways(&self) {
        let pairing = self.pairing.borrow();
        let Some(pairing) = pairing.as_ref() else { return };
        self.pals().set_ways(self.ways(pairing.places.iter().map(|p| ("", p))));
    }

    fn copy_pair_code(&self, row: Option<usize>) {
        let text = self.pairing.borrow().as_ref().and_then(|p| {
            let address = row.map(|row| p.places.get(row).map(|p| p.address));
            // Gone, if there is a row without an address.
            (address != Some(None)).then(|| code::for_pairing(&p.code, address.flatten()))
        });
        if text.is_some_and(|t| engine::copy(&t).is_ok()) {
            self.pals().set_copied(row.is_none());
            self.pals().set_copied_way(row.map_or(-1, |r| r as i32));
            Timer::single_shot(Duration::from_secs(3), || {
                later(|app| {
                    app.pals().set_copied(false);
                    app.pals().set_copied_way(-1);
                })
            });
        }
    }

    fn compare(&self, id: u64, number: String) {
        if self.pairs(id) {
            // The code is used up.
            self.pals().set_lines(ModelRc::default());
            self.pals().set_number(number.into());
            self.pals().set_step(Step::Number);
            native::ring();
        }
    }

    fn compared(&self, same: bool) {
        let pals = self.pals();
        if pals.get_step() != Step::Number {
            return;
        }
        if same {
            pals.set_name("".into());
            pals.set_name_note("".into());
            pals.set_step(Step::Name);
        } else if let Some(pairing) = self.pairing.borrow().as_ref() {
            pairing.partner.answer(None);
        }
    }

    fn call_them(&self) {
        let pals = self.pals();
        let name = pals.get_name().trim().to_string();
        if pals.get_step() != Step::Name {
            return;
        }
        if let Err(error) = Pairing::check_name(&name) {
            return pals.set_name_note(self.name_trouble(&error));
        }
        pals.set_name_note("".into());
        pals.set_name(name.as_str().into());
        pals.set_step(Step::Agreeing);
        self.pairing.borrow().as_ref().inspect(|p| p.partner.answer(Some(name)));
    }

    fn name_trouble(&self, error: &anyhow::Error) -> SharedString {
        let say = self.window.global::<Say>();
        match error.downcast_ref() {
            Some(Failure::BadName) => say.invoke_name_bad(),
            Some(Failure::NameTaken(_)) => say.invoke_name_taken(),
            _ => say.invoke_not_saved(state::plain(&format!("{error:#}")).into()),
        }
    }

    fn pair_ended(&self, id: u64, result: Result<String>) {
        // It may have worked in the moment in which somebody gave up.
        self.list_friends();
        if !self.pairs(id) {
            return;
        }
        self.stop_pairing();
        match result {
            Ok(name) => {
                self.pals().set_name(name.into());
                self.pals().set_step(Step::Done);
            }
            Err(error) => self.complain(state::trouble(&error, false), false),
        }
    }

    // One friend.

    pub(super) fn open_friend(&self, name: &str) {
        let pals = self.pals();
        pals.set_friend(name.into());
        pals.set_name(name.into());
        pals.set_name_note("".into());
        pals.set_forgetting(false);
        pals.set_private(self.is_private());
        pals.set_address("".into());
        pals.set_address_ready(false);
        self.open_connection(name);
        pals.set_ask(Book::open().and_then(|b| b.find(name)).is_ok_and(|f| f.ask));
        pals.set_may_ask(Self::tag(name).is_none_or(|tag| !self.settings.borrow().not_from.contains(&tag)));
    }

    /// What stands for a friend in the settings.
    pub(super) fn tag(name: &str) -> Option<String> {
        Some(Book::open().ok()?.find(name).ok()?.tag())
    }

    fn rename(&self) {
        let pals = self.pals();
        let (old, new) = (pals.get_friend(), pals.get_name().trim().to_string());
        match Book::open().and_then(|b| b.rename(&old, &new)) {
            Ok(()) => {
                self.renamed(&old, &new);
                self.open_connection(&new);
                pals.set_name(new.as_str().into());
                pals.set_friend(new.into());
                pals.set_name_note("".into());
                self.list_friends();
            }
            Err(error) => pals.set_name_note(self.name_trouble(&error)),
        }
    }

    fn ask_changed(&self) {
        let pals = self.pals();
        let (name, ask) = (pals.get_friend(), pals.get_ask());
        // It also says so when a page comes up.
        let set = Book::open().and_then(|b| if b.find(&name)?.ask == ask { Ok(()) } else { b.ask_about(&name, ask) });
        if let Err(error) = set {
            pals.set_name_note(self.name_trouble(&error));
            pals.set_ask(!ask);
        }
        self.show_free();
    }

    fn may_ask_changed(&self) {
        let pals = self.pals();
        let Some(tag) = Self::tag(&pals.get_friend()) else { return };
        {
            let not_from = &mut self.settings.borrow_mut().not_from;
            if pals.get_may_ask() { _ = not_from.remove(&tag) } else { _ = not_from.insert(tag) }
        }
        _ = self.settings.borrow().save();
        self.allow();
    }

    /// The engine throws them out of a share that runs, at once. What they show us ends here.
    fn forget(&self) {
        let pals = self.pals();
        let name = pals.get_friend();
        let tag = Self::tag(&name);
        if let Err(error) = Book::open().and_then(|b| b.forget(&name)) {
            pals.set_forgetting(false);
            return pals.set_name_note(self.name_trouble(&error));
        }
        self.control(Control::look_at_friends);
        if self.watch.borrow().as_ref().is_some_and(|w| w.tag.is_some() && w.tag == tag) {
            self.stop_watching();
        }
        if let Some(tag) = tag {
            {
                let settings = &mut self.settings.borrow_mut();
                settings.volumes.remove(&tag);
                settings.not_from.remove(&tag);
            }
            _ = self.settings.borrow().save();
            self.forget_sounds(&tag);
        }
        self.list_friends();
        self.window.set_page(Page::Home);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, catch_up, share, watch};
    use super::*;

    #[test]
    fn whoever_asked_for_a_share_can_be_renamed() {
        let (app, own) = app();
        own.befriend(&["Anna", "Ben"]);
        share(&app, true);
        app.share.borrow_mut().as_mut().unwrap().asker = Some("Anna".into());
        for (old, new) in [("Ben", "Benny"), ("Anna", "Anne")] {
            app.open_friend(old);
            app.pals().set_name(new.into());
            app.pals().invoke_rename();
            catch_up();
            let asker = app.share.borrow().as_ref().unwrap().asker.clone();
            assert_eq!(asker.as_deref(), Some(if old == "Ben" { "Anna" } else { "Anne" }));
        }
    }

    #[test]
    fn a_friend_who_is_watched_can_be_renamed_and_forgotten() {
        let (app, own) = app();
        own.befriend(&["Anna", "Ben"]);
        watch(&app, "Anna");
        app.open_friend("Anna");
        app.pals().set_name("Anne".into());
        app.pals().invoke_rename();
        catch_up();
        assert_eq!(app.pals().get_friend(), "Anne");
        assert_eq!(app.watch.borrow().as_ref().unwrap().friend.as_deref(), Some("Anne"));
        assert!(matches!(app.last.borrow().as_ref(), Some(Goal::Friend(name, None)) if name == "Anne"));
        // Forgetting somebody else ends nothing.
        app.open_friend("Ben");
        app.pals().invoke_forget();
        catch_up();
        assert!(app.watch.borrow().is_some());
        app.open_friend("Anne");
        app.pals().invoke_forget();
        catch_up();
        assert!(app.watch.borrow().is_none() && app.friends.borrow().is_empty());
    }
}
