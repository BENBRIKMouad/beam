//! The sounds of the soundboard as they are kept on this PC: one's own, and those that friends have brought.
use anyhow::Result;
use beam::clip::{Clip, Label, Starter};
use beam::jukebox::{Gift, MOST_GIFTS, MOST_WAITING, Own, Sounds};
use beam::pause::Key;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// So many that all of them, and those of a friend, fit onto the buttons of whoever watches.
pub const MOST: usize = 40;

/// One's own sound.
#[derive(Clone, Debug, PartialEq)]
pub struct Mine {
    pub id: u32,
    /// One of those that come with beam. It is called what the app calls it in its language.
    pub starter: Option<usize>,
    pub label: Label,
    pub clip: Clip,
    pub key: Option<Key>,
    /// Thrown away just now, and can still come back.
    pub gone: bool,
}

/// What became of the sound of a friend just now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fate {
    /// Nothing.
    Stays,
    Allowed,
    Gone,
    /// There is a yes for another one that is called the same.
    Replaced,
}

/// A sound from a friend.
#[derive(Clone, Debug, PartialEq)]
pub struct Theirs {
    pub id: u32,
    /// See `Friend::tag`.
    pub tag: String,
    /// Stands for the file. See `clip::print`.
    pub print: String,
    pub label: Label,
    pub clip: Clip,
    pub allowed: bool,
    pub fate: Fate,
    /// Whether it was allowed before that.
    before: bool,
}

impl Theirs {
    fn is_there(&self) -> bool {
        matches!(self.fate, Fate::Stays | Fate::Allowed)
    }

    /// It waits for a yes, or did so until a moment ago.
    pub fn is_new(&self) -> bool {
        match self.fate {
            Fate::Stays => !self.allowed,
            Fate::Allowed | Fate::Gone => !self.before,
            Fate::Replaced => false,
        }
    }

    /// There is a yes for it, or was one until a moment ago.
    pub fn is_kept(&self) -> bool {
        self.allowed && (self.is_there() || self.fate == Fate::Gone)
    }

    fn is_named_like(&self, other: &Self) -> bool {
        self.tag == other.tag && self.label.name.to_lowercase() == other.label.name.to_lowercase()
    }
}

#[derive(Default)]
pub struct Shelf {
    /// Where they are kept. Without it, only as long as beam runs.
    folder: Option<PathBuf>,
    pub mine: Vec<Mine>,
    pub theirs: Vec<Theirs>,
    last: u32,
    /// Something in the list could not be understood, so it is laid aside before a new one takes its place.
    damaged: bool,
    /// Files that such a list may have named. Nobody has thrown them away, so they stay.
    strays: Vec<u32>,
}

/// Only a name can have spaces in it, and that is always the last.
fn split(line: &str) -> Option<(&str, &str)> {
    line.split_once(' ')
}

impl Shelf {
    /// What was kept there. The first time, those that come with beam.
    pub fn open(folder: Option<PathBuf>) -> Self {
        let list = folder.as_ref().map(|f| std::fs::read(f.join("list.txt")));
        let first = list.as_ref().is_none_or(|l| l.as_ref().is_err_and(|e| e.kind() == ErrorKind::NotFound));
        let mut shelf = Self { folder, ..Default::default() };
        match list {
            // One damaged letter costs only the line that it is in.
            Some(Ok(bytes)) => {
                for line in String::from_utf8_lossy(&bytes).lines() {
                    shelf.damaged |= shelf.read(line).is_none();
                }
            }
            _ => shelf.damaged = !first,
        }
        if shelf.damaged || shelf.folder.as_ref().is_some_and(|f| f.join("list.old").exists()) {
            shelf.strays = shelf.files().into_iter().map(|(id, _)| id).filter(|id| !shelf.has(*id)).collect();
            // Nothing else gets their numbers.
            shelf.last = shelf.strays.iter().copied().fold(shelf.last, u32::max);
        }
        shelf.tidy();
        if first {
            shelf.bring_back();
        }
        shelf
    }

    fn has(&self, id: u32) -> bool {
        self.mine.iter().any(|m| m.id == id) || self.theirs.iter().any(|t| t.id == id)
    }

    /// The sounds in the folder, whether the list names them or not.
    fn files(&self) -> Vec<(u32, PathBuf)> {
        let Some(files) = self.folder.as_ref().and_then(|f| f.read_dir().ok()) else { return Vec::new() };
        let sounds = files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "sound"));
        sounds.filter_map(|path| Some((path.file_stem()?.to_str()?.parse().ok()?, path))).collect()
    }

    fn file(folder: &Path, id: u32) -> PathBuf {
        folder.join(format!("{id}.sound"))
    }

    fn next(&mut self) -> u32 {
        self.last += 1;
        self.last
    }

    fn read(&mut self, line: &str) -> Option<()> {
        let (what, rest) = split(line)?;
        let (id, rest) = split(rest)?;
        let id: u32 = id.parse().ok()?;
        // Also of one that is damaged, so that nothing else gets its number.
        self.last = self.last.max(id);
        let bytes = std::fs::read(Self::file(self.folder.as_ref()?, id)).ok()?;
        let clip = Clip::from_bytes(&bytes).ok()?;
        let label = |rest: &str| split(rest).map(|(sign, name)| Label::new(name, sign));
        match what {
            "mine" => {
                let (key, rest) = split(rest)?;
                let (starter, rest) = split(rest)?;
                let starter = starter.parse().ok().filter(|n: &usize| *n < Starter::ALL.len());
                // An older beam may have kept another one there.
                let clip = starter.and_then(|n| Starter::ALL[n].clip().ok()).unwrap_or(clip);
                self.mine.push(Mine { id, starter, label: label(rest)?, clip, key: key.parse().ok(), gone: false });
            }
            "theirs" => {
                let (tag, rest) = split(rest)?;
                let (print, rest) = split(rest)?;
                let (allowed, rest) = split(rest)?;
                let (tag, print, label) = (tag.into(), print.into(), label(rest)?);
                self.theirs.push(Theirs {
                    id,
                    tag,
                    print,
                    label,
                    clip,
                    allowed: allowed == "yes",
                    fate: Fate::Stays,
                    before: false,
                });
            }
            _ => return None,
        }
        Some(())
    }

    fn write(&self) -> String {
        let mine = self.mine.iter().filter(|m| !m.gone).map(|m| {
            let key = m.key.map_or("-".into(), |k| k.to_string());
            let starter = m.starter.map_or("-".into(), |n| n.to_string());
            format!("mine {} {key} {starter} {} {}\n", m.id, m.label.sign, m.label.name)
        });
        let theirs = self.theirs.iter().filter(|t| t.is_there()).map(|t| {
            let allowed = if t.allowed { "yes" } else { "no" };
            format!("theirs {} {} {} {allowed} {} {}\n", t.id, t.tag, t.print, t.label.sign, t.label.name)
        });
        mine.chain(theirs).collect()
    }

    /// Writes down what there is. The sounds themselves are written once each.
    fn keep(&mut self) -> Result<()> {
        let Some(folder) = &self.folder else { return Ok(()) };
        std::fs::create_dir_all(folder)?;
        let all = self.mine.iter().map(|m| (m.id, &m.clip)).chain(self.theirs.iter().map(|t| (t.id, &t.clip)));
        for (id, clip) in all {
            let file = Self::file(folder, id);
            if !file.exists() {
                std::fs::write(file, clip.to_bytes())?;
            }
        }
        // All of it or nothing, whatever happens to the PC meanwhile.
        let (list, new) = (folder.join("list.txt"), folder.join("list.new"));
        std::fs::write(&new, self.write())?;
        if self.damaged {
            std::fs::rename(&list, folder.join("list.old"))?;
            self.damaged = false;
        }
        Ok(std::fs::rename(new, list)?)
    }

    /// Losing the last change does no harm.
    fn note(&mut self) {
        _ = self.keep();
    }

    /// Whatever was thrown away is gone for good now.
    pub fn tidy(&mut self) {
        self.mine.retain(|m| !m.gone);
        self.theirs.retain(Theirs::is_there);
        self.theirs.iter_mut().for_each(|t| t.fate = Fate::Stays);
        for (id, path) in self.files() {
            if !self.has(id) && !self.strays.contains(&id) {
                _ = std::fs::remove_file(path);
            }
        }
    }

    /// Those that come with beam, as far as they are not there.
    pub fn bring_back(&mut self) {
        for (n, starter) in Starter::ALL.into_iter().enumerate() {
            if let Some(there) = self.mine.iter_mut().find(|m| m.starter == Some(n)) {
                there.gone = false;
            } else if let Ok(clip) = starter.clip() {
                let (id, label) = (self.next(), Label::new(&format!("{starter:?}"), starter.sign()));
                self.mine.push(Mine { id, starter: Some(n), label, clip, key: None, gone: false });
            }
        }
        self.note();
    }

    pub fn is_full(&self) -> bool {
        self.mine.iter().filter(|m| !m.gone).count() >= MOST
    }

    pub fn add(&mut self, label: Label, clip: Clip, key: Option<Key>) -> Result<()> {
        let id = self.next();
        self.mine.push(Mine { id, starter: None, label, clip, key, gone: false });
        self.keep().inspect_err(|_| _ = self.mine.pop())
    }

    /// A friend has brought one. Returns whether it is new. A yes counts for exactly this sound, and nobody is asked twice.
    pub fn take(&mut self, tag: &str, print: &str, label: Label, clip: Clip) -> bool {
        // They bring it once more, so what was said about it a moment ago is not the last word.
        self.theirs.retain(|t| t.is_there() || t.tag != tag || t.print != print);
        let has = || self.theirs.iter().filter(|t| t.tag == tag && t.is_there());
        if has().any(|t| t.print == print) || has().count() >= MOST_GIFTS || has().filter(|t| !t.allowed).count() >= MOST_WAITING
        {
            return false;
        }
        let (tag, print) = (tag.into(), print.into());
        let id = self.next();
        self.theirs.push(Theirs { id, tag, print, label, clip, allowed: false, fate: Fate::Stays, before: false });
        self.note();
        true
    }

    /// For each row, whether this friend may play another sound with the same name.
    pub fn other_allowed(&self) -> impl Fn(&Theirs) -> bool {
        fn key(t: &Theirs) -> (&str, String) {
            (&t.tag, t.label.name.to_lowercase())
        }
        let mut names = HashMap::new();
        for t in self.theirs.iter().filter(|t| t.allowed && t.is_there()) {
            // A damaged list can repeat an id. None means at least two different ids have this name.
            let only = names.entry(key(t)).or_insert(Some(t.id));
            if *only != Some(t.id) {
                *only = None;
            }
        }
        move |t| !names.is_empty() && names.get(&key(t)).is_some_and(|only| *only != Some(t.id))
    }

    /// Says yes or no to one. A yes takes the place of one that is called the same.
    pub fn allow(&mut self, id: u32, yes: bool) {
        let Some(place) = self.theirs.iter().position(|t| t.id == id) else { return };
        if yes {
            let new = self.theirs[place].clone();
            let old = |t: &&mut Theirs| t.id != id && t.allowed && t.is_named_like(&new);
            self.theirs.iter_mut().filter(old).for_each(|t| t.fate = Fate::Replaced);
        }
        let gift = &mut self.theirs[place];
        gift.before = gift.allowed;
        (gift.allowed, gift.fate) = (yes, if yes { Fate::Allowed } else { Fate::Gone });
        self.note();
    }

    /// Throws one away, or takes a yes back. Both can be undone.
    pub fn throw_away(&mut self, id: u32) {
        self.mine.iter_mut().filter(|m| m.id == id).for_each(|m| m.gone = true);
        self.theirs.iter_mut().filter(|t| t.id == id).for_each(|t| (t.fate, t.before) = (Fate::Gone, t.allowed));
        self.note();
    }

    /// As it was before the last word about it.
    pub fn undo(&mut self, id: u32) {
        self.mine.iter_mut().filter(|m| m.id == id).for_each(|m| m.gone = false);
        if let Some(place) = self.theirs.iter().position(|t| t.id == id) {
            let was = self.theirs[place].clone();
            if was.fate == Fate::Allowed {
                // The one before it can be played again.
                let old = |t: &&mut Theirs| t.id != id && t.fate == Fate::Replaced && t.is_named_like(&was);
                self.theirs.iter_mut().filter(old).for_each(|t| t.fate = Fate::Stays);
            }
            (self.theirs[place].allowed, self.theirs[place].fate) = (was.before, Fate::Stays);
        }
        self.note();
    }

    /// We are not paired with them any more.
    pub fn forget(&mut self, tag: &str) {
        self.theirs.retain(|t| t.tag != tag);
        self.note();
        self.tidy();
    }

    pub fn key_of(&self, key: Key) -> Option<&Mine> {
        self.mine.iter().find(|m| !m.gone && m.key == Some(key))
    }

    pub fn set_key(&mut self, id: u32, key: Option<Key>) {
        self.mine.iter_mut().filter(|m| m.id == id).for_each(|m| m.key = key);
        self.note();
    }

    /// Those that wait for a yes.
    pub fn new_ones(&self) -> impl Iterator<Item = &Theirs> {
        self.theirs.iter().filter(|t| !t.allowed && t.is_there())
    }

    /// What a share needs of it. `name` is what those from beam are called.
    pub fn sounds(&self, name: impl Fn(usize) -> String) -> Sounds {
        let label = |m: &Mine| m.starter.map_or_else(|| m.label.clone(), |n| Label::new(&name(n), &m.label.sign));
        let own = |m: &Mine| Own { id: m.id, label: label(m), clip: m.clip.clone() };
        let gift = |t: &Theirs| Gift {
            id: t.id,
            friend: t.tag.clone(),
            label: t.label.clone(),
            clip: t.clip.clone(),
            allowed: t.allowed,
        };
        Sounds {
            own: self.mine.iter().filter(|m| !m.gone).map(own).collect(),
            gifts: self.theirs.iter().filter(|t| t.is_there()).map(gift).collect(),
            ..Default::default()
        }
    }
}

/// Where both ends are once one of them has been moved to `at`, in seconds. They stay between 0.3 and 10 seconds apart,
/// and the other one gives way for that.
pub fn trim((from, to): (f32, f32), length: f32, first: bool, at: f32) -> (f32, f32) {
    let least = 0.3f32.min(length);
    if first {
        let from = at.clamp(0.0, (to - least).max(0.0));
        (from, to.min(from + 10.0))
    } else {
        let to = at.clamp((from + least).min(length), length);
        (from.max(to - 10.0), to)
    }
}

/// What a sound from this file is called, until somebody says otherwise.
pub fn name_from(file: &Path) -> String {
    let stem = file.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
    let words = stem.split(|c: char| c == '_' || c == '-' || c == '.' || c.is_whitespace()).filter(|w| !w.is_empty());
    let name = words.collect::<Vec<_>>().join(" ");
    let first = name.chars().next().map(|c| c.to_uppercase().chain(name.chars().skip(1)).collect::<String>());
    Label::new(&first.unwrap_or_default(), "").name
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("beam-shelf-{name}-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&folder);
            Self(folder)
        }

        fn open(&self) -> Shelf {
            Shelf::open(Some(self.0.clone()))
        }

        fn sounds(&self) -> usize {
            self.0.read_dir().unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "sound")).count()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn clip() -> Clip {
        Clip::new(&vec![[0.5; 2]; 24_000]).unwrap()
    }

    fn label(name: &str) -> Label {
        Label::new(name, "🔔")
    }

    #[test]
    fn sounds_are_kept_with_their_keys_and_only_as_long_as_somebody_wants_them() {
        let folder = Folder::new("kept");
        let mut shelf = folder.open();
        assert_eq!((shelf.mine.len(), folder.sounds()), (4, 4), "those from beam");
        assert!(shelf.mine.iter().all(|m| m.key.is_none()), "no keys at first");
        let key: Key = "Ctrl+Alt+5".parse().unwrap();
        shelf.add(label("Door bell of mine"), clip(), Some(key)).unwrap();
        shelf.throw_away(1);
        assert!(shelf.take("0123456789abcdef", "ff00", label("Boing"), clip()));
        let again = folder.open();
        assert_eq!(again.mine, shelf.mine[1..].to_vec());
        assert_eq!(again.theirs, shelf.theirs);
        assert_eq!(again.key_of(key).unwrap().label.name, "Door bell of mine");
        assert_eq!((again.mine.len(), folder.sounds()), (4, 5), "nothing is left of what was thrown away");
        // Undone, as long as it is still there.
        shelf.throw_away(2);
        shelf.undo(2);
        assert!(shelf.mine.iter().find(|m| m.id == 2).is_some_and(|m| !m.gone));
        // All of them can go, and those from beam can come back.
        let mut shelf = folder.open();
        (0..9).for_each(|id| shelf.throw_away(id));
        let mut shelf = folder.open();
        assert!(shelf.mine.is_empty() && shelf.theirs.is_empty() && folder.sounds() == 0);
        shelf.bring_back();
        assert_eq!(folder.open().mine.len(), 4);
    }

    #[test]
    fn those_from_beam_are_always_the_ones_of_this_version() {
        let folder = Folder::new("older");
        drop(folder.open());
        std::fs::write(folder.0.join("1.sound"), clip().to_bytes()).unwrap();
        let mine = folder.open().mine;
        assert_eq!((mine.len(), &mine[0].clip), (4, &Starter::Airhorn.clip().unwrap()));
    }

    #[test]
    fn a_damaged_list_is_no_reason_to_stop() {
        let folder = Folder::new("damaged");
        drop(folder.open());
        std::fs::write(folder.0.join("2.sound"), "nonsense").unwrap();
        let list = std::fs::read_to_string(folder.0.join("list.txt")).unwrap();
        std::fs::write(folder.0.join("list.txt"), format!("{list}mine\nmine x\nmine 77 - - 🔔 Away\ntheirs 3\nnonsense 4 5\n"))
            .unwrap();
        let mut shelf = folder.open();
        assert_eq!(shelf.mine.iter().map(|m| m.id).collect::<Vec<_>>(), [1, 3, 4]);
        assert_eq!(shelf.next(), 78, "no number is used twice");
    }

    #[test]
    fn a_damaged_list_costs_no_sounds() {
        let folder = Folder::new("spared");
        let list = folder.0.join("list.txt");
        let ids = |shelf: &Shelf| shelf.mine.iter().map(|m| m.id).collect::<Vec<_>>();
        drop(folder.open());
        let bytes = std::fs::read(&list).unwrap();
        // One letter of the third line is not a letter any more.
        let third = bytes.iter().enumerate().filter(|(_, b)| **b == b'\n').nth(1).unwrap().0 + 1;
        let mut damaged = bytes.clone();
        damaged[third] = 0xff;
        std::fs::write(&list, &damaged).unwrap();
        let mut shelf = folder.open();
        assert_eq!((ids(&shelf), folder.sounds()), (vec![1, 2, 4], 4));
        // Only what is thrown away goes, also after the list was written anew.
        shelf.add(label("Boing"), clip(), None).unwrap();
        shelf.throw_away(1);
        shelf.tidy();
        assert_eq!((ids(&shelf), folder.sounds()), (vec![2, 4, 5], 4));
        assert_eq!(std::fs::read(folder.0.join("list.old")).unwrap(), damaged);
        assert_eq!((ids(&folder.open()), folder.sounds()), (vec![2, 4, 5], 4));
    }

    #[test]
    fn a_list_that_cannot_be_read_is_not_the_first_time() {
        let folder = Folder::new("unread");
        let list = folder.0.join("list.txt");
        drop(folder.open());
        std::fs::remove_file(&list).unwrap();
        // Nobody can read a folder as a file.
        std::fs::create_dir(&list).unwrap();
        let mut shelf = folder.open();
        assert_eq!((shelf.mine.len(), folder.sounds()), (0, 4));
        // A new one does not take over the file of another one.
        shelf.add(label("Boing"), clip(), None).unwrap();
        assert_eq!((folder.open().mine, folder.sounds()), (shelf.mine, 5));
    }

    #[test]
    fn a_yes_counts_for_exactly_one_sound() {
        let (anna, tom) = ("0123456789abcdef", "fedcba9876543210");
        let mut shelf = Shelf::default();
        assert!(shelf.take(anna, "one", label("Boing"), clip()));
        assert!(!shelf.sounds(|_| String::new()).gifts[0].allowed);
        assert!(!shelf.take(anna, "one", label("Boing"), clip()), "it waits already");
        shelf.allow(1, true);
        assert!(shelf.sounds(|_| String::new()).gifts[0].allowed);
        assert!(!shelf.take(anna, "one", label("Something else"), clip()), "nobody is asked twice");
        assert!(shelf.take(tom, "one", label("Boing"), clip()), "it was for Anna");
        // Anna changed the file. The old one stays until there is a yes for the new one.
        assert!(shelf.take(anna, "two", label("boing"), clip()));
        assert_eq!(shelf.theirs.iter().map(shelf.other_allowed()).collect::<Vec<_>>(), [false, false, true]);
        assert_eq!(shelf.new_ones().map(|t| t.id).collect::<Vec<_>>(), [2, 3]);
        let theirs = |shelf: &Shelf| {
            let gifts = shelf.sounds(|_| String::new()).gifts.into_iter().filter(|g| g.friend == anna);
            gifts.map(|g| (g.id, g.allowed)).collect::<Vec<_>>()
        };
        shelf.allow(3, true);
        assert_eq!(theirs(&shelf), [(3, true)]);
        shelf.undo(3);
        assert_eq!(theirs(&shelf), [(1, true), (3, false)]);
        shelf.allow(3, false);
        assert_eq!(theirs(&shelf), [(1, true)]);
        // Taken back, and brought again.
        shelf.throw_away(1);
        shelf.undo(1);
        assert_eq!(theirs(&shelf), [(1, true)]);
        shelf.throw_away(1);
        assert!(theirs(&shelf).is_empty());
        assert!(shelf.take(anna, "one", label("Boing"), clip()));
        shelf.forget(anna);
        assert_eq!(shelf.theirs.iter().map(|t| &t.tag[..]).collect::<Vec<_>>(), [tom]);
    }

    #[test]
    fn another_allowed_sound_has_the_same_friend_and_name_but_a_different_id() {
        let mut shelf = Shelf::default();
        let sound = clip();
        for (tag, print, name) in [("a", "1", "ÉLAN"), ("b", "2", "élan"), ("a", "3", "élan"), ("a", "4", "Elan")] {
            assert!(shelf.take(tag, print, label(name), sound.clone()));
        }
        let check = |shelf: &Shelf| {
            let other = shelf.other_allowed();
            for gift in &shelf.theirs {
                let expected = shelf.theirs.iter().any(|t| t.id != gift.id && t.allowed && t.is_there() && t.is_named_like(gift));
                assert_eq!(other(gift), expected, "gift {}", gift.id);
            }
        };
        check(&shelf);
        shelf.allow(1, true);
        check(&shelf);
        shelf.allow(3, true);
        check(&shelf);
        shelf.undo(3);
        check(&shelf);
        shelf.throw_away(1);
        check(&shelf);
        shelf.undo(1);
        check(&shelf);
        // A list on disk can repeat one id or contain two allowed sounds with the same name.
        shelf.theirs.push(shelf.theirs[0].clone());
        check(&shelf);
        shelf.theirs.last_mut().unwrap().id = 5;
        check(&shelf);
    }

    #[test]
    fn a_friend_cannot_bring_any_number_of_them() {
        let mut shelf = Shelf::default();
        let bring = |shelf: &mut Shelf, n: usize| shelf.take("0123456789abcdef", &n.to_string(), label("Boing"), clip());
        assert_eq!((0..20).filter(|n| bring(&mut shelf, *n)).count(), MOST_WAITING);
        shelf.theirs.iter_mut().enumerate().for_each(|(n, t)| (t.allowed, t.label) = (true, label(&n.to_string())));
        assert_eq!((20..40).filter(|n| bring(&mut shelf, *n)).count(), MOST_GIFTS - MOST_WAITING);
    }

    #[test]
    fn a_sound_has_at_most_ten_seconds() {
        assert_eq!(trim((0.0, 3.0), 40.0, false, 25.0), (15.0, 25.0));
        assert_eq!(trim((15.0, 25.0), 40.0, true, 2.0), (2.0, 12.0));
        assert_eq!(trim((2.0, 12.0), 40.0, true, 30.0), (11.7, 12.0));
        assert_eq!(trim((2.0, 12.0), 40.0, false, -5.0), (2.0, 2.3));
        assert_eq!(trim((2.0, 12.0), 40.0, false, 99.0), (30.0, 40.0));
        assert_eq!(trim((0.0, 0.2), 0.2, true, 0.1), (0.0, 0.2));
    }

    #[test]
    fn a_file_gives_a_sound_its_name() {
        assert_eq!(name_from(Path::new("C:/a/door-bell_2.wav")), "Door bell 2");
        assert_eq!(name_from(Path::new("élan.mp3")), "Élan");
        assert_eq!(name_from(Path::new("a-very-long-name-that-goes-on-and-on.mp3")).chars().count(), 24);
    }
}
