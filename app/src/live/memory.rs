//! What beam remembers about programs, as the settings show it.
use super::*;

/// Puts sound and quality onto the page of the picker.
pub(super) fn show_manner(window: &MainWindow, manner: &Manner) {
    window.set_sound(manner.sound);
    window.set_quality(manner.quality as i32);
    window.set_vivid(manner.tune.is_some_and(|tune| tune.vivid));
    window.set_tune(manner.tune.is_some());
}

fn called(window: &MainWindow, thing: &Thing) -> SharedString {
    match thing {
        Thing::Program(name) => name.into(),
        Thing::Monitor(number) => window.global::<Say>().invoke_monitor(*number as i32),
        Thing::Nameless => "".into(),
    }
}

/// Lists what is remembered. The ones that are marked were forgotten just now, and can still come back.
pub fn show_known(window: &MainWindow, known: &[(Thing, Manner, bool)]) {
    let say = window.global::<Say>();
    let line = |(thing, manner, gone): &(Thing, Manner, bool)| {
        let tune = manner.tune.map(|t| (t.fps as i32, t.longest.unwrap_or(0) as i32, t.mbps.unwrap_or(0) as i32));
        let (fps, longest, mbps) = tune.unwrap_or_default();
        Remembered {
            name: called(window, thing),
            about: say.invoke_manner(
                manner.sound,
                manner.quality as i32,
                fps,
                longest,
                mbps,
                manner.tune.is_some_and(|t| t.vivid),
            ),
            gone: *gone,
        }
    };
    let (rows, wish) = (known.iter().map(line), window.global::<Wish>());
    // The same list, because a new one would take the keyboard away.
    match wish.get_known() {
        all if all.row_count() == known.len() => rows.enumerate().for_each(|(n, row)| all.set_row_data(n, row)),
        _ => wish.set_known(ModelRc::new(VecModel::from_iter(rows))),
    }
}

impl App {
    pub(super) fn connect_memory(&self) {
        let wish = self.window.global::<Wish>();
        wish.on_forget(|row| later(move |app| app.forget_choice(row as usize)));
        wish.on_forget_all(|| later(App::forget_choices));
        wish.on_undo_forgetting(|| later(App::remember_choices));
    }

    pub(super) fn called_here(&self, thing: &Thing) -> SharedString {
        called(&self.window, thing)
    }

    /// Whatever was forgotten the last time is gone for good now.
    pub(super) fn open_memory(&self) {
        let known = self.settings.borrow().kept.all().iter().map(|(thing, manner)| (thing.clone(), *manner, false)).collect();
        self.known.replace(known);
        self.window.global::<Wish>().set_all_gone(false);
        show_known(&self.window, &self.known.borrow());
    }

    /// Forgets one of them, or remembers it again.
    fn forget_choice(&self, row: usize) {
        if let Some((_, _, gone)) = self.known.borrow_mut().get_mut(row) {
            *gone = !*gone;
        }
        self.keep_known();
    }

    fn forget_choices(&self) {
        {
            let mut known = self.known.borrow_mut();
            known.retain(|(_, _, gone)| !gone);
            known.iter_mut().for_each(|(_, _, gone)| *gone = true);
        }
        self.window.global::<Wish>().set_all_gone(true);
        self.keep_known();
    }

    fn remember_choices(&self) {
        self.known.borrow_mut().iter_mut().for_each(|(_, _, gone)| *gone = false);
        self.window.global::<Wish>().set_all_gone(false);
        self.keep_known();
    }

    fn keep_known(&self) {
        let known = self.known.borrow();
        self.settings.borrow_mut().kept = known.iter().filter(|(_, _, gone)| !gone).map(|(t, m, _)| (t.clone(), *m)).collect();
        _ = self.settings.borrow().save();
        show_known(&self.window, &known);
    }
}
