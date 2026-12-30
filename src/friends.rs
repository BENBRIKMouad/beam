//! The people this PC is paired with, kept encrypted on disk.
use crate::code::Secrets;
use crate::event::Failure;
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::*;
use windows::core::PCWSTR;

#[derive(Clone, PartialEq, Debug)]
pub struct Friend {
    pub name: String,
    /// Only the two PCs have it, and each pair has its own. So nobody else can pose as either of them, not
    /// even another friend, and nothing about it is the same for two friends.
    pub secret: [u8; 32],
    /// We began the pairing, and not they. Tells the two apart.
    pub first: bool,
    /// Only gets in after a yes, each time.
    pub ask: bool,
}

/// Which paired friends need a yes before they get in.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Asks {
    #[default]
    Everyone,
    /// Those for whom it is set.
    Each,
    Nobody,
}

impl Friend {
    /// Changes every day, so that the public servers cannot recognise a PC by it.
    pub fn secrets(&self, we_share: bool, day: u64) -> Secrets {
        Secrets::pair(&self.secret, self.first == we_share, day)
    }

    /// For telling the other one that we share, or for hearing that they do.
    pub fn bell(&self, we_ring: bool, day: u64) -> Secrets {
        Secrets::bell(&self.secret, self.first == we_ring, day)
    }

    /// For saying that it is them, or us, at a share with a code.
    pub fn known(&self, we_share: bool) -> Secrets {
        Secrets::known(&self.secret, self.first == we_share)
    }

    /// Stands for this friend where their name should not be written down. It stays when they are renamed.
    pub fn tag(&self) -> String {
        to_hex(&Sha256::new_with_prefix(b"beam friend tag").chain_update(self.secret).finalize()[..8])
    }
}

/// Where beam keeps what is this user's.
pub fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("beam"))
}

/// Days since 1970, the same everywhere.
pub fn today() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400)
}

pub fn check_name(name: &str) -> Result<()> {
    let fine = (1..=30).contains(&name.chars().count())
        && name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        && !name.starts_with('-');
    ensure!(fine, Failure::BadName);
    Ok(())
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

#[derive(Clone)]
pub struct Book {
    folder: PathBuf,
}

const TITLE: &str = "beam friends 1";

impl Book {
    pub fn open() -> Result<Self> {
        Ok(Self::at(folder().context("Windows has no folder for the data of programs")?))
    }

    pub fn at(folder: PathBuf) -> Self {
        Self { folder }
    }

    pub fn friends(&self) -> Result<Vec<Friend>> {
        self.friends_from(self.encrypted("friends")?.as_deref())
    }

    /// Reads the file on every call. Returns the first list (empty if missing), then only changes.
    /// Remember only the encrypted bytes and only after the whole list was read successfully.
    pub(crate) fn changes(&self) -> impl FnMut() -> Result<Option<Vec<Friend>>> {
        let mut previous = None;
        move || {
            let data = self.encrypted("friends")?;
            if previous.as_ref() == Some(&data) {
                return Ok(None);
            }
            let friends = self.friends_from(data.as_deref())?;
            previous = Some(data);
            Ok(Some(friends))
        }
    }

    fn friends_from(&self, data: Option<&[u8]>) -> Result<Vec<Friend>> {
        let Some(data) = data else { return Ok(Vec::new()) };
        let text = String::from_utf8(self.decrypt("friends", data)?).ok();
        let read = |line: &str| {
            let mut parts = line.splitn(4, ' ');
            let first = parts.next()? == "1";
            let secret = from_hex(parts.next()?)?;
            let name = parts.next()?.into();
            // Versions before 0.1.5 take this for a part of the name, and keep it.
            let ask = parts.next().map(|word| word == "ask");
            (ask != Some(false)).then_some(Friend { first, secret, name, ask: ask.is_some() })
        };
        let lines = text.as_deref().and_then(|t| t.strip_prefix(TITLE)).context("the list of friends is from another version")?;
        lines.lines().skip(1).map(|l| read(l).context("the list of friends is damaged")).collect()
    }

    pub fn find(&self, name: &str) -> Result<Friend> {
        let friends = self.friends()?;
        ensure!(!friends.is_empty(), Failure::NoFriends);
        let names = friends.iter().map(|f| f.name.clone()).collect::<Vec<_>>().join(", ");
        let found = friends.into_iter().find(|f| same(&f.name, name));
        found.with_context(|| Failure::NoSuchFriend { name: name.into(), friends: names })
    }

    pub fn is_free(&self, name: &str) -> Result<bool> {
        Ok(!self.friends()?.iter().any(|f| same(&f.name, name)))
    }

    pub fn add(&self, friend: Friend) -> Result<()> {
        check_name(&friend.name)?;
        let _lock = self.lock()?;
        let mut friends = self.friends()?;
        ensure!(!friends.iter().any(|f| same(&f.name, &friend.name)), Failure::NameTaken(friend.name));
        friends.push(friend);
        self.write(&friends)
    }

    /// Fails now if adding a friend would fail later, when the other side has already added us.
    pub fn check(&self) -> Result<()> {
        let _lock = self.lock()?;
        self.write(&self.friends()?)
    }

    pub fn forget(&self, name: &str) -> Result<()> {
        let _lock = self.lock()?;
        let gone = self.find(name)?;
        let mut friends = self.friends()?;
        friends.retain(|f| f.secret != gone.secret);
        self.write(&friends)?;
        let owners = self.owners()?;
        if owners.is_empty() { Ok(()) } else { self.keep(owners) }
    }

    pub fn rename(&self, name: &str, new: &str) -> Result<()> {
        check_name(new)?;
        self.change(name, |friends, one| {
            let taken = friends.iter().enumerate().any(|(i, f)| i != one && same(&f.name, new));
            ensure!(!taken, Failure::NameTaken(new.into()));
            friends[one].name = new.into();
            Ok(())
        })
    }

    /// Whether they only get in after a yes.
    pub fn ask_about(&self, name: &str, ask: bool) -> Result<()> {
        self.change(name, |friends, one| {
            friends[one].ask = ask;
            Ok(())
        })
    }

    fn change(&self, name: &str, how: impl FnOnce(&mut [Friend], usize) -> Result<()>) -> Result<()> {
        let _lock = self.lock()?;
        let secret = self.find(name)?.secret;
        let mut friends = self.friends()?;
        let one = friends.iter().position(|f| f.secret == secret).context("they were just removed")?;
        how(&mut friends, one)?;
        self.write(&friends)
    }

    /// Whom Tailscale knows these friends as, by their tags. So a private share can say hello to them and to nobody else.
    pub fn owners(&self) -> Result<HashMap<String, String>> {
        let text = self.read("owners")?.and_then(|data| String::from_utf8(data).ok()).unwrap_or_default();
        Ok(text.lines().filter_map(|l| l.split_once(' ')).map(|(tag, id)| (tag.into(), id.into())).collect())
    }

    /// This friend has come from a PC of that person, or shared from it.
    pub fn met(&self, friend: &Friend, owner: &str) -> Result<()> {
        ensure!(!owner.is_empty() && owner.bytes().all(|b| b.is_ascii_digit()), "that is not how Tailscale calls somebody");
        let _lock = self.lock()?;
        let mut owners = self.owners()?;
        if owners.insert(friend.tag(), owner.into()).as_deref() == Some(owner) {
            return Ok(());
        }
        self.keep(owners)
    }

    /// Without those who are not friends any more.
    fn keep(&self, owners: HashMap<String, String>) -> Result<()> {
        let tags: Vec<_> = self.friends()?.iter().map(Friend::tag).collect();
        let lines = owners.iter().filter(|(tag, _)| tags.contains(tag)).map(|(tag, id)| format!("{tag} {id}\n"));
        self.save("owners", lines.collect::<String>().as_bytes())
    }

    /// A secret that stands for this PC, for hosts to recognise it when it comes back with the same code.
    pub fn this_pc(&self) -> Result<[u8; 32]> {
        let _lock = self.lock()?;
        if let Some(secret) = self.read("this-pc")? {
            return secret.try_into().ok().context("the file this-pc is damaged");
        }
        let secret: [u8; 32] = rand::random();
        self.save("this-pc", &secret)?;
        Ok(secret)
    }

    /// Two beams at once must not undo each other's changes.
    fn lock(&self) -> Result<File> {
        fs::create_dir_all(&self.folder)?;
        let file = File::options().create(true).truncate(false).write(true).open(self.folder.join("lock"))?;
        file.lock()?;
        Ok(file)
    }

    fn write(&self, friends: &[Friend]) -> Result<()> {
        let mut text = TITLE.to_string() + "\n";
        for friend in friends {
            let ask = if friend.ask { " ask" } else { "" };
            text += &format!("{} {} {}{ask}\n", friend.first as u8, to_hex(&friend.secret), friend.name);
        }
        self.save("friends", text.as_bytes())
    }

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.encrypted(name)?.map(|data| self.decrypt(name, &data)).transpose()
    }

    fn encrypted(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let path = self.folder.join(name);
        match fs::read(&path) {
            Ok(data) => Ok(Some(data)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    fn decrypt(&self, name: &str, data: &[u8]) -> Result<Vec<u8>> {
        crypt(data, false)
            .with_context(|| format!("{} was made by another user or PC, or is damaged", self.folder.join(name).display()))
    }

    /// The old file stays until the new one is complete.
    fn save(&self, name: &str, data: &[u8]) -> Result<()> {
        let new = self.folder.join(format!("{name}.new"));
        let mut file = File::create(&new)?;
        file.write_all(&crypt(data, true)?)?;
        // Otherwise a power cut could leave the name without the contents.
        file.sync_all()?;
        drop(file);
        fs::rename(&new, self.folder.join(name)).context("could not save")
    }
}

/// Windows encrypts for this user on this PC. That stops other users and whoever gets hold of the disk or a
/// backup, but not programs that this user runs.
fn crypt(data: &[u8], lock: bool) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as _ };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if lock {
            CryptProtectData(&input, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)?;
        }
        if output.pbData.is_null() {
            bail!("Windows gave nothing back");
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        _ = LocalFree(Some(HLOCAL(output.pbData as _)));
        Ok(result)
    }
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Option<[u8; 32]> {
    let digits = text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit());
    let mut out = [0; 32];
    for (i, byte) in out.iter_mut().enumerate().take_while(|_| digits) {
        *byte = u8::from_str_radix(&text[2 * i..][..2], 16).ok()?;
    }
    digits.then_some(out)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A folder of its own for each test, gone afterwards.
    pub(crate) struct Scratch(PathBuf);

    impl Scratch {
        pub fn new() -> Self {
            Self(std::env::temp_dir().join(format!("beam test {}", to_hex(&rand::random::<[u8; 8]>()))))
        }

        pub fn book(&self) -> Book {
            Book::at(self.0.clone())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    pub fn friend(name: &str) -> Friend {
        Friend { name: name.into(), secret: rand::random(), first: true, ask: false }
    }

    #[test]
    fn each_watcher_sees_the_first_list_and_every_change_even_at_the_same_size() {
        let scratch = Scratch::new();
        let book = scratch.book();
        let path = scratch.0.join("friends");
        let mut poll = book.changes();
        assert_eq!(poll().unwrap(), Some(vec![]));
        assert_eq!(poll().unwrap(), None);

        let anna = friend("Anna");
        book.add(anna.clone()).unwrap();
        let first = fs::read(&path).unwrap();
        assert_eq!(poll().unwrap(), Some(vec![anna.clone()]));
        assert_eq!(poll().unwrap(), None);
        let mut other = book.changes();
        assert_eq!(other().unwrap(), Some(vec![anna.clone()]));

        book.rename("Anna", "Emma").unwrap();
        assert_eq!(fs::read(&path).unwrap().len(), first.len());
        assert_eq!(poll().unwrap(), Some(vec![Friend { name: "Emma".into(), ..anna.clone() }]));
        book.ask_about("Emma", true).unwrap();
        assert!(poll().unwrap().unwrap()[0].ask);
        book.forget("Emma").unwrap();
        assert_eq!(poll().unwrap(), Some(vec![]));
        assert_eq!(poll().unwrap(), None);

        fs::remove_file(&path).unwrap();
        assert_eq!(other().unwrap(), Some(vec![]));
        fs::write(&path, first).unwrap();
        assert_eq!(other().unwrap(), Some(vec![anna]));
    }

    #[test]
    fn a_watcher_retries_damaged_files_and_keeps_the_last_good_list() {
        let scratch = Scratch::new();
        let book = scratch.book();
        let path = scratch.0.join("friends");
        book.add(friend("Anna")).unwrap();
        let good = fs::read(&path).unwrap();
        let mut poll = book.changes();
        assert!(poll().unwrap().is_some());
        let mut damaged = good.clone();
        *damaged.last_mut().unwrap() ^= 1;
        let malformed = crypt(b"beam friends 1\nbroken\n", true).unwrap();
        for data in [vec![], damaged, malformed] {
            fs::write(&path, data).unwrap();
            assert!(poll().is_err());
            assert!(poll().is_err());
            fs::write(&path, &good).unwrap();
            assert_eq!(poll().unwrap(), None);
        }
        book.forget("Anna").unwrap();
        assert_eq!(poll().unwrap(), Some(vec![]));
    }

    #[test]
    fn friends_are_kept_until_they_are_removed() {
        let scratch = Scratch::new();
        let (anna, jose) = (friend("Anna"), friend("José_2"));
        assert_eq!(scratch.book().friends().unwrap(), []);
        scratch.book().add(anna.clone()).unwrap();
        scratch.book().add(jose.clone()).unwrap();
        assert_eq!(scratch.book().friends().unwrap(), [anna.clone(), jose.clone()]);
        assert_eq!(scratch.book().find("anna").unwrap(), anna);
        assert!(scratch.book().add(friend("ANNA")).is_err());
        assert!(scratch.book().add(friend("two words")).is_err() && scratch.book().add(friend("a\n1")).is_err());
        assert!(scratch.book().forget("ann").is_err());
        scratch.book().forget("ANNA").unwrap();
        assert_eq!(scratch.book().friends().unwrap(), [jose]);
    }

    #[test]
    fn a_change_touches_only_the_one_it_is_for() {
        let scratch = Scratch::new();
        let (anna, ben) = (friend("Anna"), friend("Ben"));
        scratch.book().add(anna.clone()).unwrap();
        scratch.book().add(ben.clone()).unwrap();
        scratch.book().ask_about("ben", true).unwrap();
        scratch.book().rename("anna", "ANNA-2").unwrap();
        let now = [Friend { name: "ANNA-2".into(), ..anna.clone() }, Friend { ask: true, ..ben.clone() }];
        assert_eq!(scratch.book().friends().unwrap(), now);
        for (name, new) in [("Ben", "anna-2"), ("Ben", "two words"), ("Ben", ""), ("nobody", "Cleo")] {
            assert!(scratch.book().rename(name, new).is_err(), "{name} to {new}");
        }
        assert_eq!(scratch.book().friends().unwrap(), now);
        // Only the size of a letter.
        scratch.book().rename("Ben", "ben").unwrap();
        scratch.book().ask_about("ben", false).unwrap();
        assert_eq!(scratch.book().find("BEN").unwrap(), Friend { name: "ben".into(), ..ben });
    }

    #[test]
    fn who_they_are_in_tailscale_goes_with_them() {
        let (scratch, anna, ben) = (Scratch::new(), friend("Anna"), friend("Ben"));
        scratch.book().add(anna.clone()).unwrap();
        scratch.book().add(ben.clone()).unwrap();
        scratch.book().met(&anna, "17").unwrap();
        scratch.book().met(&ben, "4132091516275892").unwrap();
        scratch.book().met(&anna, "18").unwrap();
        assert!(scratch.book().met(&anna, "1 2").is_err() && scratch.book().met(&anna, "").is_err());
        // Somebody who is no friend, or not any more, is not kept.
        scratch.book().met(&friend("Cleo"), "5").unwrap();
        let both = [(anna.tag(), "18".to_string()), (ben.tag(), "4132091516275892".to_string())];
        assert_eq!(scratch.book().owners().unwrap(), both.clone().into());
        scratch.book().forget("Anna").unwrap();
        assert_eq!(scratch.book().owners().unwrap(), both[1..].iter().cloned().collect());
    }

    #[test]
    fn friends_from_older_versions_are_still_there() {
        let (scratch, anna, ben) = (Scratch::new(), friend("Anna"), Friend { first: false, ..friend("Ben") });
        fs::create_dir_all(&scratch.0).unwrap();
        // What 0.1.4 and before have written.
        let old = format!("beam friends 1\n1 {} Anna\n0 {} Ben\n", to_hex(&anna.secret), to_hex(&ben.secret));
        scratch.book().save("friends", old.as_bytes()).unwrap();
        assert_eq!(scratch.book().friends().unwrap(), [anna, ben]);
        // And without a new kind of friend, this version writes the same.
        scratch.book().check().unwrap();
        assert_eq!(scratch.book().read("friends").unwrap().unwrap(), old.as_bytes());
        for wrong in ["ask ask", "asks", ""] {
            scratch.book().save("friends", format!("{} {wrong}\n", old.trim_end()).as_bytes()).unwrap();
            assert!(scratch.book().friends().is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_disk_holds_no_readable_secret() {
        let scratch = Scratch::new();
        let anna = friend("Anna");
        scratch.book().add(anna.clone()).unwrap();
        let pc = scratch.book().this_pc().unwrap();
        assert_eq!(scratch.book().this_pc().unwrap(), pc);
        for file in fs::read_dir(&scratch.0).unwrap() {
            let data = fs::read(file.unwrap().path()).unwrap();
            for secret in [&anna.secret[..], to_hex(&anna.secret).as_bytes(), b"Anna", &pc] {
                assert!(!data.windows(secret.len()).any(|w| w == secret));
            }
        }
        // A damaged file is an error, and not an empty list that the next change would save.
        let path = scratch.0.join("friends");
        let mut data = fs::read(&path).unwrap();
        *data.last_mut().unwrap() ^= 1;
        fs::write(&path, data).unwrap();
        assert!(scratch.book().friends().is_err() && scratch.book().add(friend("Ben")).is_err());
    }

    #[test]
    fn only_the_two_of_a_pair_agree_and_only_for_a_day() {
        let (ours, other) = (friend("them"), friend("someone"));
        let theirs = Friend { name: "us".into(), first: false, ..ours };
        let host = |f: &Friend, share, day| f.secrets(share, day).host.to_bytes();
        assert_eq!(host(&ours, true, 5), host(&theirs, false, 5));
        assert_eq!(host(&ours, false, 5), host(&theirs, true, 5));
        // Who shares, the day and the friend each make a difference.
        assert_ne!(host(&ours, true, 5), host(&ours, false, 5));
        assert_ne!(host(&ours, true, 5), host(&ours, true, 6));
        assert_ne!(host(&ours, true, 5), host(&other, true, 5));
    }
}
