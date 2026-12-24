//! The choice of who hears of a private share, see nudge.rs.
use super::*;
use crate::{Hello, Someone};
use beam::nudge::Hello as Whom;
use beam::tailscale::{self, Person};

/// Longer names are cut. They come from other people.
const LONGEST: usize = 60;

pub fn show_people(window: &MainWindow, people: &[Person], whom: &Whom, unknown: usize) {
    let on = |person: &Person| match whom {
        Whom::Everyone => true,
        Whom::Only(ids) => ids.contains(&person.id),
    };
    let say = window.global::<Say>();
    let rows: Vec<_> = people
        .iter()
        .map(|p| {
            let name: String = state::plain(&p.name).chars().take(LONGEST).collect();
            let name = if p.mine {
                say.invoke_own_pcs()
            } else if name.is_empty() {
                "?".into()
            } else {
                name.into()
            };
            Someone { name, on: on(p) }
        })
        .collect();
    let hello = window.global::<Hello>();
    hello.set_everyone(*whom == Whom::Everyone);
    let chosen: Vec<_> = rows.iter().filter(|r| r.on).map(|r| r.name.as_str()).collect();
    hello.set_chosen(chosen.join(", ").into());
    hello.set_unknown(unknown as i32);
    // A new list would take the keyboard away from whoever is in it.
    let old = hello.get_people();
    if old.row_count() == rows.len() {
        rows.into_iter().enumerate().for_each(|(i, row)| old.set_row_data(i, row));
    } else {
        hello.set_people(ModelRc::new(VecModel::from(rows)));
    }
}

/// What a click on somebody makes of the choice. From everyone it takes only them out.
fn turned(whom: &Whom, people: &[Person], id: &str) -> Whom {
    let mut ids = match whom {
        Whom::Everyone => people.iter().map(|p| p.id.clone()).collect(),
        Whom::Only(ids) => ids.clone(),
    };
    if ids.iter().any(|i| i == id) {
        ids.retain(|i| i != id)
    } else {
        ids.push(id.into())
    }
    Whom::Only(ids)
}

impl App {
    pub(super) fn connect_people(&self) {
        let hello = self.window.global::<Hello>();
        hello.on_turn(|row| {
            later(move |app| {
                let whom = app.whom();
                let people = app.people.borrow();
                let turned = people.get(row as usize).map(|p| turned(&whom, &people, &p.id));
                drop(people);
                turned.into_iter().for_each(|t| app.say_hello_to(t));
            });
        });
        hello.on_turn_everyone(|| {
            later(|app| {
                let whom = if app.whom() == Whom::Everyone { Whom::Only(Vec::new()) } else { Whom::Everyone };
                app.say_hello_to(whom);
            });
        });
    }

    pub(super) fn whom(&self) -> Whom {
        self.choices.borrow().settings.hello.clone()
    }

    fn say_hello_to(&self, whom: Whom) {
        self.choices.borrow_mut().settings.hello = whom;
        _ = self.choices.borrow().save();
        self.show_people();
    }

    /// Finds out who there is, which can take a moment.
    pub(super) fn look_for_people(&self) {
        if !self.is_private() {
            self.people.take();
            return self.show_people();
        }
        std::thread::spawn(|| {
            let here = private::networks().iter().any(|n| n.tailscale);
            let people = if here { tailscale::people().unwrap_or_default() } else { Vec::new() };
            later(|app| {
                app.people.replace(if app.is_private() { people } else { Vec::new() });
                app.show_people();
            });
        });
    }

    fn show_people(&self) {
        let unknown = || {
            let book = Book::open()?;
            let owners = book.owners()?;
            anyhow::Ok(book.friends()?.iter().filter(|f| !owners.contains_key(&f.tag())).count())
        };
        let people = self.people.borrow();
        let unknown = if people.is_empty() { 0 } else { unknown().unwrap_or(0) };
        show_people(&self.window, &people, &self.whom(), unknown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_takes_out_only_that_one() {
        let person = |id: &str| Person { id: id.into(), name: String::new(), mine: false, pcs: Vec::new() };
        let (people, only) = ([person("1"), person("2")], |ids: &[&str]| Whom::Only(ids.iter().map(|i| i.to_string()).collect()));
        assert_eq!(turned(&Whom::Everyone, &people, "1"), only(&["2"]));
        assert_eq!(turned(&only(&["2"]), &people, "2"), only(&[]));
        // All of them one by one are not everyone, because somebody new would be.
        assert_eq!(turned(&only(&["2"]), &people, "1"), only(&["2", "1"]));
        // Somebody who is not here now stays chosen.
        assert_eq!(turned(&only(&["9"]), &people, "1"), only(&["9", "1"]));
    }
}
