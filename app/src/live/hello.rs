//! Whom a private share is for, see nudge.rs, and who of them is there.
use super::*;
use crate::{Crowd, Doorway, Hello, Is, Someone};
use beam::tailscale;
use beam::{firewall, private};

/// Longer names are cut. They come from other people.
const LONGEST: usize = 60;
/// So long can what someone is called for short be, and two of them on one button together.
const SHORT: usize = 14;
const PAIR: usize = 18;
/// So often to look who is there.
const LOOK: Duration = Duration::from_secs(5);

/// What there is to see of the people in our Tailscale.
pub struct Crew<'a> {
    pub crowd: Crowd,
    pub people: &'a [Person],
    pub whom: &'a Whom,
    pub search: &'a str,
    pub faces: &'a Faces,
}

fn is_on(person: &Person) -> bool {
    person.pcs.iter().any(|(_, on)| *on)
}

/// The name of somebody without anything that could disturb. Never empty.
fn tidy(name: &str) -> String {
    let name: String = state::plain(name).trim().chars().take(LONGEST).collect();
    if name.is_empty() { "?".into() } else { name }
}

/// As one would call them.
fn short(name: &str) -> String {
    let first = name.split_whitespace().next().unwrap_or(name);
    if first.chars().count() > SHORT { first.chars().take(SHORT - 1).chain(['…']).collect() } else { first.into() }
}

pub(super) fn letter(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map_or("?".into(), |c| c.to_uppercase().collect())
}

/// The same for somebody each time.
pub(super) fn hue(id: &str) -> i32 {
    id.bytes().map(i32::from).sum::<i32>() % 6
}

/// The two names for the button, if there are one or two and they fit. The user's own PCs have none.
fn called(chosen: &[&Person]) -> [String; 2] {
    let names: Vec<_> = chosen.iter().filter(|p| !p.mine).map(|p| short(&tidy(&p.name))).collect();
    let long: usize = names.iter().map(|n| n.chars().count()).sum();
    match &names[..] {
        [one] if chosen.len() <= 2 => [one.clone(), String::new()],
        [one, two] if chosen.len() == 2 && long <= PAIR && one.to_lowercase() != two.to_lowercase() => [one.clone(), two.clone()],
        _ => Default::default(),
    }
}

/// Those whose PCs are on come first, and otherwise it stays as it is.
fn ordered(people: &[Person]) -> Vec<&Person> {
    let (on, off): (Vec<_>, Vec<_>) = people.iter().partition(|p| is_on(p));
    [on, off].concat()
}

/// The lines of the list that the search leaves over.
fn lines(crew: &Crew, own: &str) -> Vec<Someone> {
    let search = crew.search.trim().to_lowercase();
    let mut lines: Vec<_> = ordered(crew.people)
        .into_iter()
        .map(|p| Someone { picture: faces::face(p, crew.faces), ..someone(p, own, is_on(p) && crew.whom.is_for(p)) })
        .filter(|s| s.name.to_lowercase().contains(&search))
        .collect();
    for i in 1..lines.len() {
        if lines[i - 1].on && lines[i].on {
            (lines[i - 1].below, lines[i].above) = (true, true);
        }
    }
    lines
}

fn someone(person: &Person, own: &str, on: bool) -> Someone {
    let name = if person.mine { own.into() } else { tidy(&person.name) };
    Someone {
        id: person.id.as_str().into(),
        letter: letter(&name).into(),
        mine: person.mine,
        hue: hue(&person.id),
        here: is_on(person),
        on,
        name: name.into(),
        ..Default::default()
    }
}

pub fn show_people(window: &MainWindow, crew: &Crew) {
    let (say, hello) = (window.global::<Say>(), window.global::<Hello>());
    let people = ordered(crew.people);
    let chosen: Vec<_> = people.iter().copied().filter(|p| is_on(p) && crew.whom.is_for(p)).collect();
    let own = say.invoke_own_pcs();
    hello.set_crowd(crew.crowd);
    hello.set_everyone(*crew.whom == Whom::Everyone);
    hello.set_count(people.len() as i32);
    hello.set_chosen(chosen.len() as i32);
    let [first, second] = called(&chosen);
    hello.set_first(first.into());
    hello.set_second(second.into());
    hello.set_own(chosen.iter().any(|p| p.mine));
    // Only what is different changes, so that the keyboard stays where it is.
    if hello.get_people().as_any().downcast_ref::<VecModel<Someone>>().is_none() {
        hello.set_people(ModelRc::new(VecModel::<Someone>::default()));
        hello.set_faces(ModelRc::new(VecModel::<Someone>::default()));
    }
    fill(&hello.get_people(), lines(crew, &own));
    let face = |p: &&Person| Someone { picture: faces::face(p, crew.faces), ..someone(p, &own, false) };
    fill(&hello.get_faces(), people.iter().take(3).map(face).collect());
    let names = people.iter().take(3).map(|p| match p.mine {
        true => say.invoke_own_pcs_too(),
        false => short(&tidy(&p.name)).into(),
    });
    hello.set_names(ModelRc::new(VecModel::from_iter(names)));
}

/// All who can be chosen now.
fn all(people: &[Person]) -> Vec<String> {
    people.iter().filter(|p| is_on(p)).map(|p| p.id.clone()).collect()
}

/// What a click on somebody makes of the choice.
fn turned(whom: &Whom, id: &str) -> Whom {
    let mut ids = match whom {
        Whom::Everyone => Vec::new(),
        Whom::Only(ids) => ids.clone(),
    };
    if ids.iter().any(|i| i == id) {
        ids.retain(|i| i != id)
    } else {
        ids.push(id.into())
    }
    Whom::Only(ids)
}

/// Those of the choice whose PCs are on. Nobody else was to be seen as chosen.
fn seen(whom: &Whom, people: &[Person]) -> Whom {
    match whom {
        Whom::Everyone => Whom::Everyone,
        Whom::Only(_) => Whom::Only(people.iter().filter(|p| is_on(p) && whom.is_for(p)).map(|p| p.id.clone()).collect()),
    }
}

impl super::Row for Someone {
    fn id(&self) -> &str {
        &self.id
    }
}

impl App {
    pub(super) fn connect_people(&self) {
        let hello = self.window.global::<Hello>();
        hello.on_turn(|id| later(move |app| app.say_hello_to(turned(&app.whom(), &id))));
        hello.on_choose(|some| {
            later(move |app| {
                let hello = app.window.global::<Hello>();
                let whom = match app.whom() {
                    // Whoever was chosen a moment ago still is. Otherwise a short list starts with everyone.
                    Whom::Everyone if some => Whom::Only(match app.dropped.take() {
                        ids if ids.is_empty() && !hello.get_is_long() => all(&app.people.borrow()),
                        ids => ids,
                    }),
                    Whom::Only(ids) if !some => {
                        app.dropped.replace(ids);
                        Whom::Everyone
                    }
                    same => same,
                };
                app.say_hello_to(whom);
            })
        });
        hello.on_searched(|| later(App::show_people));
        hello.on_invite(|| native::open(Site::Invite));
        hello.on_get_tailscale(|| native::open(Site::Tailscale));
        hello.on_open_tailscale(|| {
            tailscale::program().inspect(|p| native::start(p));
        });
    }

    pub(super) fn whom(&self) -> Whom {
        self.settings.borrow().friends.private_share_audience.clone()
    }

    fn say_hello_to(&self, whom: Whom) {
        self.settings.change(|s| s.friends.private_share_audience = whom);
        self.show_people();
    }

    /// Whether the next share is a private one.
    pub(super) fn is_crew(&self) -> bool {
        self.is_private() && !self.window.get_apart()
    }

    /// Whom a share is for that begins now.
    pub(super) fn chosen_now(&self) -> Whom {
        let usable = self.window.global::<Hello>().get_usable();
        if usable { seen(&self.whom(), &self.people.borrow()) } else { Whom::Everyone }
    }

    /// Another page comes up, and perhaps the choice.
    pub(super) fn meet(&self, page: Page) {
        let hello = self.window.global::<Hello>();
        self.eyes.stop();
        let next = self.chooses.get() == Choosing::Next;
        if next {
            self.window.set_apart(false);
            // Nobody is taken over from the last share. But whoever asked is chosen.
            let only = self.only.borrow().clone();
            self.window.set_friends_only(only.is_some());
            self.window.set_only_them(only.is_some());
            let (name, asked) = only.unwrap_or_default();
            self.window.set_only(name.into());
            self.window.set_only_asked(asked);
            self.window.set_people(self.usual_people());
        }
        if !next && page != Page::Pair {
            return;
        }
        hello.set_search("".into());
        hello.set_crowd(Crowd::Looking);
        hello.set_door(Doorway::Open);
        self.gate().set_asked(Asked::No);
        self.counted.set(0);
        if !self.is_private() {
            self.people.take();
            return self.show_people();
        }
        self.look_for_people();
        self.eyes.start(TimerMode::Repeated, LOOK, || {
            later(|app| {
                if !app.window.window().is_minimized() && native::in_front() {
                    app.look_for_people();
                }
            })
        });
        // What the firewall does with them takes longer to find out.
        std::thread::spawn(|| {
            let own = private::networks().into_iter().find(|n| n.tailscale).map(|n| IpAddr::V4(n.address.addr()));
            let door = own.and_then(|ip| Some((ip, firewall::doors(&[ip]).ok()?.pop()?)));
            later(move |app| app.show_doors(door.into_iter().collect()));
        });
    }

    /// Friends count too, so that none of them is left out until somebody says otherwise.
    fn usual_people(&self) -> i32 {
        PEOPLE.max(self.friends.borrow().len().min(16) as i32)
    }

    /// This one share goes without private mode, as they chose.
    pub(super) fn go_apart(&self) {
        self.window.set_apart(true);
        self.window.set_people(self.usual_people());
        self.window.set_friends_only(false);
    }

    /// Finds out who there is, which can take a moment.
    pub(super) fn look_for_people(&self) {
        if self.looks.replace(true) {
            return;
        }
        std::thread::spawn(|| {
            let networks = private::networks();
            let here = networks.iter().any(|n| n.tailscale);
            let people = if here { tailscale::people().ok() } else { None };
            let there = tailscale::program().is_some();
            later(move |app| {
                app.looks.set(false);
                let hello = app.window.global::<Hello>();
                hello.set_near(networks.iter().any(|n| !n.tailscale));
                hello.set_crowd(match &people {
                    None if there || here => Crowd::Off,
                    None => Crowd::Missing,
                    Some(people) if people.is_empty() => Crowd::Nobody,
                    Some(people) if !people.iter().any(is_on) => Crowd::AllAway,
                    Some(_) => Crowd::Some,
                });
                app.people.replace(people.filter(|_| app.is_private()).unwrap_or_default());
                app.show_people();
                app.look_for_faces();
            });
        });
    }

    pub(super) fn show_people(&self) {
        let unknown = || {
            let book = Book::open()?;
            let owners = book.owners()?;
            anyhow::Ok(book.friends()?.iter().filter(|f| !owners.contains_key(&f.tag())).count())
        };
        let (people, whom) = (self.people.borrow(), self.whom());
        let hello = self.window.global::<Hello>();
        hello.set_unknown(if people.is_empty() { 0 } else { unknown().unwrap_or(0) as i32 });
        let search = hello.get_search();
        let faces = self.faces.borrow();
        let crowd = hello.get_crowd();
        show_people(&self.window, &Crew { crowd, people: &people, whom: &whom, search: &search, faces: &faces });
        // As many are expected as are chosen or paired, until somebody says otherwise.
        let count = if whom == Whom::Everyone { people.len() } else { hello.get_chosen() as usize };
        if self.is_crew() && count > 0 && self.counted.replace(count) != count {
            self.window.set_people(count.max(self.friends.borrow().len()).min(16) as i32);
        }
    }

    // While it is shared.

    /// Whose PC this is, as Tailscale says. This only names them, and never takes the place of the number.
    pub(super) fn owner(&self, ip: IpAddr) -> Option<Person> {
        let people = self.people.borrow();
        people.iter().find(|p| p.pcs.iter().any(|(pc, _)| IpAddr::V4(*pc) == ip.to_canonical())).cloned()
    }

    pub(super) fn called(&self, person: &Person) -> SharedString {
        if person.mine { self.window.global::<Say>().invoke_own_pcs_too() } else { tidy(&person.name).into() }
    }

    /// The name of a paired friend, that of whoever has their PC, or a number.
    pub(super) fn name_of(&self, viewer: &beam::event::Viewer) -> SharedString {
        if let Some(name) = &viewer.friend {
            return state::plain(name).into();
        }
        let owner = viewer.from.filter(|_| !self.window.get_exposed()).and_then(|ip| self.owner(ip));
        let say = self.window.global::<Say>();
        match owner {
            Some(owner) if owner.mine => say.invoke_own_pcs(),
            Some(owner) => tidy(&owner.name).into(),
            None => say.invoke_viewer(viewer.id as i32),
        }
    }

    /// Everybody for whom a private share is, and what they do. Those who watch are in `rows` already.
    pub(super) fn introduce(&self, share: &Shared, watchers: &[beam::event::Watcher], rows: &mut Vec<Viewer>) {
        let Some(whom) = &share.whom else { return };
        let say = self.window.global::<Say>();
        let mut there = HashSet::new();
        for (row, watcher) in rows.iter_mut().zip(watchers) {
            let owner = watcher.viewer.from.and_then(|ip| self.owner(ip));
            row.letter = letter(&row.name).into();
            row.about = match share.state.parts[watcher.sees].as_ref().filter(|_| watcher.picked) {
                Some(part) => say.invoke_sees(part.name.as_str().into(), row.delay.clone()),
                None => say.invoke_watches(row.delay.clone()),
            };
            if let Some(owner) = owner {
                row.mine = owner.mine;
                if watcher.viewer.friend.is_none() {
                    row.hue = hue(&owner.id);
                }
                there.insert(owner.id);
            }
        }
        // Whoever can see this must not learn who else is invited.
        if self.window.get_exposed() || !share.state.open {
            return;
        }
        if let Some(question) = &share.state.question {
            let owner = question.from.and_then(|ip| self.owner(ip));
            // Who they are to us is certain, and whose PC it is only what Tailscale says.
            let name = match (&question.friend, &owner) {
                (Some(friend), _) => state::plain(friend).into(),
                (None, Some(owner)) if owner.mine => say.invoke_own_pcs(),
                (None, Some(owner)) => tidy(&owner.name).into(),
                (None, None) => say.invoke_somebody(),
            };
            rows.push(Viewer {
                id: "asks".into(),
                letter: letter(&name).into(),
                hue: owner.as_ref().map_or(0, |p| hue(&p.id)),
                mine: owner.as_ref().is_some_and(|p| p.mine),
                name,
                about: say.invoke_wants(),
                is: Is::Asking,
                ..Default::default()
            });
            there.extend(owner.map(|p| p.id));
        }
        // Once all who were expected are in, nobody else can come.
        if share.state.shut {
            return;
        }
        let own = say.invoke_own_pcs();
        let people = self.people.borrow();
        for person in ordered(&people).into_iter().filter(|p| whom.is_for(p) && !there.contains(&p.id)) {
            let Someone { id, name, letter, mine, hue, .. } = someone(person, &own, false);
            let id = format!("p{id}").into();
            rows.push(Viewer { id, name, letter, mine, hue, about: say.invoke_not_here(), is: Is::Away, ..Default::default() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn person(id: &str, name: &str, on: bool) -> Person {
        Person { id: id.into(), name: name.into(), mine: id == "0", pcs: vec![(Ipv4Addr::LOCALHOST, on)], picture: None }
    }

    fn only(ids: &[&str]) -> Whom {
        Whom::Only(ids.iter().map(|i| i.to_string()).collect())
    }

    #[test]
    fn a_click_changes_only_that_one() {
        assert_eq!(turned(&only(&["2"]), "1"), only(&["2", "1"]));
        assert_eq!(turned(&only(&["2", "1"]), "2"), only(&["1"]));
        assert_eq!(turned(&only(&["2"]), "2"), only(&[]));
        assert_eq!(turned(&Whom::Everyone, "2"), only(&["2"]));
    }

    #[test]
    fn a_short_list_starts_with_everyone_who_is_on() {
        let people = [person("1", "Sam", true), person("2", "Tom", true), person("3", "Mika", false)];
        assert_eq!(all(&people), ["1", "2"]);
    }

    #[test]
    fn nobody_is_chosen_unseen() {
        let people = [person("1", "Sam", true), person("2", "Mika", false)];
        // Mika was chosen the last time, but cannot be seen as chosen, so the share is not for Mika.
        assert_eq!(seen(&only(&["1", "2", "9"]), &people), only(&["1"]));
        assert_eq!(seen(&Whom::Everyone, &people), Whom::Everyone);
    }

    #[test]
    fn those_next_to_each_other_look_like_one() {
        let people =
            [person("1", "Sam", true), person("2", "Mika", false), person("3", "Samira", true), person("4", "Tom", true)];
        let whom = only(&["1", "2", "3"]);
        let look = |search: &str| {
            let crew = Crew { crowd: Crowd::Some, people: &people, whom: &whom, search, faces: &Faces::default() };
            let line = |s: &Someone| {
                format!(
                    "{}{}{}{}",
                    s.name,
                    [" -", " on"][s.on as usize],
                    ["", "^"][s.above as usize],
                    ["", "v"][s.below as usize]
                )
            };
            lines(&crew, "own").iter().map(line).collect::<Vec<_>>()
        };
        assert_eq!(look(""), ["Sam onv", "Samira on^", "Tom -", "Mika -"]);
        assert_eq!(look(" SAMI"), ["Samira on"]);
        assert!(look("x").is_empty());
    }

    #[test]
    fn names_from_others_always_fit() {
        for (name, tidied, shortened, first) in [
            ("Sam Keller", "Sam Keller", "Sam", "S"),
            ("", "?", "?", "?"),
            ("  \u{202e}\n ", "?", "?", "?"),
            ("🦊 élodie", "🦊 élodie", "🦊", "É"),
            ("Maximiliane-Alexandra O.", "Maximiliane-Alexandra O.", "Maximiliane-A…", "M"),
        ] {
            assert_eq!(
                (&tidy(name)[..], &short(&tidy(name))[..], &letter(&tidy(name))[..]),
                (tidied, shortened, first),
                "{name}"
            );
        }
        assert_eq!(tidy(&"x".repeat(500)).len(), LONGEST);
    }

    #[test]
    fn the_button_names_one_or_two() {
        let names = |all: &[(&str, &str)]| {
            let people: Vec<_> = all.iter().map(|(id, name)| person(id, name, true)).collect();
            called(&people.iter().collect::<Vec<_>>()).join("|")
        };
        assert_eq!(names(&[("1", "Sam Keller")]), "Sam|");
        assert_eq!(names(&[("1", "Sam Keller"), ("2", "Tom")]), "Sam|Tom");
        assert_eq!(names(&[("1", "Sam Keller"), ("0", "Me")]), "Sam|");
        // Two of the same name, two long ones, and more than two are counted instead.
        assert_eq!(names(&[("1", "Sam Keller"), ("2", "sam")]), "|");
        assert_eq!(names(&[("1", "Maximiliane"), ("2", "Konstantin")]), "|");
        assert_eq!(names(&[("1", "Sam"), ("2", "Tom"), ("3", "Lena")]), "|");
        assert_eq!(names(&[("0", "Me")]), "|");
    }
}
