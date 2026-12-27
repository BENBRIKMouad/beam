//! What is set once and kept, whatever is shared. Each share has choices of its own, see manner.rs.
use crate::manner::{Kept, Manner, Thing};
use anyhow::Result;
use beam::codec::Engine;
use beam::engine::{App, DISCORD};
use beam::friends::Asks;
use beam::net::Net;
use beam::nudge::Hello;
use beam::pause::Key;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// The programs that friends talk in, and what their files are called. Whatever they start belongs to them.
pub const VOICES: [(&str, App); 9] = [
    ("Discord", DISCORD),
    ("TeamSpeak", &["ts3client_win64.exe", "ts3client_win32.exe", "teamspeak.exe"]),
    ("Mumble", &["mumble.exe"]),
    ("Microsoft Teams", &["ms-teams.exe", "teams.exe"]),
    ("Zoom", &["zoom.exe"]),
    ("WhatsApp", &["whatsapp.exe", "whatsapp.root.exe"]),
    ("Telegram", &["telegram.exe"]),
    ("Signal", &["signal.exe"]),
    ("Slack", &["slack.exe"]),
];

/// Mbps for everyone together. 0 is no limit.
pub const UPLOADS: [u32; 7] = [0, 3, 5, 10, 20, 40, 80];

/// What the app speaks: how they call it themselves, and what Slint and Windows call it. English is what it is written in.
pub const LANGUAGES: [(&str, &str); 4] = [("English", ""), ("Deutsch", "de"), ("Español", "es"), ("Français", "fr")];

/// The question uses these.
const ANSWERS: [Key; 2] = [
    Key { ctrl: true, alt: true, shift: false, code: b'Y' as u16 },
    Key { ctrl: true, alt: true, shift: false, code: b'N' as u16 },
];

/// Whether this can be the address of a relay.
pub fn is_relay(text: &str) -> bool {
    text.starts_with("https://") && text.len() < 200 && matches!(Net::through(text, true), Net::Internet { relay: Some(_), .. })
}

pub fn is_answer(key: Key) -> bool {
    ANSWERS.contains(&key)
}

/// What stands for a friend, see `Friend::tag`.
fn is_tag(text: &str) -> bool {
    text.len() == 16 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Our windows stay visible to whatever captures the screen, also while a monitor is shared.
    pub visible: bool,
    /// Only through Tailscale or the local network, without any public server.
    pub private: bool,
    /// Which paired friends need a yes before they get in.
    pub join: Asks,
    /// Who hears of a private share. By what Tailscale calls them, and without their names.
    pub hello: Hello,
    pub upload: u32,
    /// How things are shared of which nothing else is known.
    pub usual: Manner,
    /// Programs come back with what was chosen for them the last time, which is in `kept`.
    pub remember: bool,
    pub kept: Kept,
    /// One of `VOICES`.
    pub voice: usize,
    /// Pauses while nobody is at this PC.
    pub away: bool,
    /// Viewers see a GIF of one's own during a pause, see live/rest.rs.
    pub gif: bool,
    /// Friends may choose which of two things to see.
    pub choose: bool,
    /// The soundboard: whether there is one, whether paired friends may play it, and how loud it is here, in percent.
    pub board: bool,
    pub friends_play: bool,
    pub ear: u32,
    /// Whether we hear that of a friend, and how loud.
    pub hear_board: bool,
    pub board_volume: u32,
    pub pause: Key,
    /// Swaps two things.
    pub swap: Key,
    /// None is as Windows.
    pub light: Option<bool>,
    /// The old home page, with one window at a time.
    pub slides: bool,
    /// Closing the window during a share leaves a small bar on top of everything.
    pub bar: bool,
    /// Closing the window leaves the app beside the clock.
    pub tray: bool,
    /// Whether that has been explained.
    pub explained: bool,
    /// Starts with Windows.
    pub start: bool,
    /// What encodes and decodes the video here.
    pub engine: Engine,
    /// Paired friends are told when we share with them, if they want to be.
    pub tell: bool,
    /// We want to be told.
    pub hear: bool,
    /// Friends can ask to see this screen, and we can ask them. `offered` is whether the first page has said so.
    pub asks: bool,
    pub offered: bool,
    /// Those who cannot ask all the same. By their tags, like `volumes`.
    pub not_from: BTreeSet<String>,
    /// How questions from friends come: in the corner of the screen, with a sound, and over full-screen games too.
    pub corner: bool,
    pub corner_sound: bool,
    pub corner_games: bool,
    /// The router may be asked to open a port.
    pub ports: bool,
    /// Empty for n0's.
    pub relay: String,
    /// Asks now and then whether there is a newer version. None is before the first page has asked about it.
    pub updates: Option<bool>,
    /// One of `LANGUAGES`. None is as Windows.
    pub language: Option<usize>,
    /// Keys that open the window, and that mute what we watch.
    pub open_key: Option<Key>,
    pub mute_key: Option<Key>,
    /// How loud each friend is, in percent. Their names stand only in the encrypted list, so this has their tags.
    pub volumes: BTreeMap<String, u32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            visible: false,
            private: false,
            join: Asks::Everyone,
            hello: Hello::Everyone,
            upload: 0,
            usual: Manner::default(),
            remember: true,
            kept: Kept::default(),
            voice: 0,
            away: true,
            gif: false,
            choose: false,
            board: true,
            friends_play: true,
            ear: 30,
            hear_board: true,
            board_volume: 60,
            pause: Key::USUAL,
            swap: Key::SWAP,
            light: None,
            slides: false,
            bar: false,
            tray: true,
            explained: false,
            start: false,
            engine: Engine::default(),
            tell: false,
            hear: false,
            asks: false,
            offered: false,
            not_from: BTreeSet::new(),
            corner: true,
            corner_sound: false,
            corner_games: true,
            ports: true,
            relay: String::new(),
            updates: None,
            language: None,
            open_key: None,
            mute_key: None,
            volumes: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn leave_out(&self) -> App {
        VOICES[self.voice].1
    }

    /// Bits per second.
    pub fn most(&self) -> Option<u64> {
        (self.upload > 0).then_some(self.upload as u64 * 1_000_000)
    }

    /// What this was shared with the last time, unless nothing is to be remembered.
    pub fn last(&self, thing: &Thing) -> Option<Manner> {
        self.kept.of(thing).filter(|_| self.remember)
    }

    /// It is shared like this now.
    pub fn note(&mut self, thing: &Thing, manner: Manner) {
        if self.remember {
            self.kept.note(thing, manner, &self.usual);
        }
    }

    /// Where the app keeps what is this user's.
    pub fn place(name: &str) -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("beam").join(name))
    }

    fn file() -> Option<PathBuf> {
        Self::place("app.txt")
    }

    pub fn load() -> Self {
        let bytes = Self::file().and_then(|f| std::fs::read(f).ok());
        // One damaged letter costs only the line that it is in.
        bytes.map_or_else(Self::default, |bytes| Self::read_all(&String::from_utf8_lossy(&bytes)))
    }

    /// The internet, through the relay where there is no direct way.
    pub fn internet(&self) -> Net {
        Net::through(&self.relay, self.ports)
    }

    /// Losing them would do no harm.
    pub fn save(&self) -> Result<()> {
        let Some(file) = Self::file() else { return Ok(()) };
        std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
        // All of them or nothing, whatever happens to the PC meanwhile.
        let new = file.with_extension("new");
        std::fs::write(&new, self.write())?;
        Ok(std::fs::rename(new, file)?)
    }

    fn write(&self) -> String {
        let Self { visible, private, upload, voice, pause, light, tray, explained, start, tell, hear, relay, .. } = self;
        // An older beam asks about everybody if it does not know the word.
        let ask = match self.join {
            Asks::Everyone => "true",
            Asks::Each => "false",
            Asks::Nobody => "never",
        };
        let theme = light.map_or("windows", |l| if l { "light" } else { "dark" });
        let voice = VOICES[*voice].0;
        let mut text = format!(
            "visible {visible}\nprivate {private}\nask {ask}\nupload {upload}\nvoice {voice}\npause {pause}\ntheme {theme}\n"
        );
        text += &format!("tray {tray}\nexplained {explained}\nstart {start}\ntell {tell}\nhear {hear}\n");
        text += &format!("away {}\ngif {}\nchoose {}\nswap {}\n", self.away, self.gif, self.choose, self.swap);
        text += &format!("board {}\nboard-friends {}\near {}\n", self.board, self.friends_play, self.ear);
        text += &format!("hear-board {}\nboard-volume {}\n", self.hear_board, self.board_volume);
        text += &format!("asks {}\noffered {}\nports {}\n", self.asks, self.offered, self.ports);
        text += &format!("corner {}\ncorner-sound {}\ncorner-games {}\n", self.corner, self.corner_sound, self.corner_games);
        text += &format!("slides {}\nbar {}\nengine {}\n", self.slides, self.bar, self.engine.name());
        let updates = self.updates.map(|on| format!("updates {on}\n"));
        let language = self.language.map(|n| format!("language {}\n", LANGUAGES[n].0));
        let relay = (!relay.is_empty()).then(|| format!("relay {relay}\n"));
        let keys = [("open", self.open_key), ("mute", self.mute_key)];
        let keys = keys.into_iter().filter_map(|(name, key)| Some(format!("{name} {}\n", key?)));
        let volumes = self.volumes.iter().map(|(tag, percent)| format!("volume {tag} {percent}\n"));
        let not_from = self.not_from.iter().map(|tag| format!("not-from {tag}\n"));
        let hello = match &self.hello {
            Hello::Everyone => "all".into(),
            Hello::Only(ids) => format!("only {}", ids.join(" ")),
        };
        text += &format!("hello {}\nremember {}\nusual {}\n", hello.trim_end(), self.remember, self.usual.write());
        text.extend(updates.into_iter().chain(language).chain(relay).chain(keys).chain(volumes).chain(not_from));
        text + &self.kept.write()
    }

    fn read_all(text: &str) -> Self {
        let mut all = Self::default();
        text.lines().for_each(|line| all.read(line));
        // Somebody may have had these keys for something else before there was anything to swap.
        if [Some(all.pause), all.open_key, all.mute_key].contains(&Some(all.swap)) {
            all.swap = Key { shift: true, ..Key::SWAP };
        }
        all
    }

    /// Takes over one line, if it makes sense.
    fn read(&mut self, line: &str) {
        let Some((name, value)) = line.split_once(' ') else { return };
        match name {
            "visible" => self.visible = value == "true",
            "private" => self.private = value == "true",
            // Only a clear word lets anybody in without a question.
            "ask" => {
                self.join = match value {
                    "false" => Asks::Each,
                    "never" => Asks::Nobody,
                    _ => Asks::Everyone,
                }
            }
            "hello" => {
                let mut words = value.split(' ');
                let is_id = |id: &&str| !id.is_empty() && id.len() < 21 && id.bytes().all(|b| b.is_ascii_digit());
                self.hello = match words.next() {
                    Some("only") => Hello::Only(words.filter(is_id).map(Into::into).collect()),
                    _ => Hello::Everyone,
                }
            }
            "usual" => {
                let how = value.split_once(' ').and_then(|(sound, how)| Manner::read(sound, how));
                self.usual = how.unwrap_or_default();
            }
            "remember" => self.remember = value != "false",
            "kept" => self.kept.read(value),
            "upload" => self.upload = value.parse().ok().filter(|u| UPLOADS.contains(u)).unwrap_or(0),
            "voice" => self.voice = VOICES.iter().position(|v| v.0 == value).unwrap_or(0),
            "pause" => self.pause = value.parse().ok().filter(|k| !is_answer(*k)).unwrap_or(Key::USUAL),
            "swap" => self.swap = value.parse().ok().filter(|k| !is_answer(*k)).unwrap_or(Key::SWAP),
            "choose" => self.choose = value == "true",
            "board" => self.board = value != "false",
            // Only a clear yes lets others do something here.
            "board-friends" => self.friends_play = value == "true",
            "ear" => self.ear = value.parse().ok().filter(|v| *v <= 100).unwrap_or(30),
            "hear-board" => self.hear_board = value != "false",
            "board-volume" => self.board_volume = value.parse().ok().filter(|v| *v <= 100).unwrap_or(60),
            "tray" => self.tray = value != "false",
            "away" => self.away = value != "false",
            "gif" => self.gif = value == "true",
            "explained" => self.explained = value == "true",
            "slides" => self.slides = value == "true",
            "bar" => self.bar = value == "true",
            "start" => self.start = value == "true",
            "engine" => self.engine = Engine::named(value).unwrap_or_default(),
            "tell" => self.tell = value == "true",
            "hear" => self.hear = value == "true",
            "asks" => self.asks = value == "true",
            "offered" => self.offered = value == "true",
            "not-from" if is_tag(value) => _ = self.not_from.insert(value.into()),
            "corner" => self.corner = value != "false",
            "corner-sound" => self.corner_sound = value == "true",
            "corner-games" => self.corner_games = value != "false",
            "updates" => self.updates = Some(value == "true"),
            "language" => self.language = LANGUAGES.iter().position(|l| l.0 == value),
            "ports" => self.ports = value != "false",
            "relay" if is_relay(value) => self.relay = value.into(),
            "open" => self.open_key = value.parse().ok().filter(|k| !is_answer(*k)),
            "mute" => self.mute_key = value.parse().ok().filter(|k| !is_answer(*k)),
            "volume" => {
                let one = value.split_once(' ').and_then(|(tag, percent)| Some((tag, percent.parse().ok()?)));
                if let Some((tag, percent @ 0..=100)) = one.filter(|(tag, _)| is_tag(tag)) {
                    self.volumes.insert(tag.into(), percent);
                }
            }
            "theme" => self.light = ["dark", "light"].iter().position(|t| *t == value).map(|n| n == 1),
            _ => {}
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use beam::friends::{Book, Friend};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    static ONE: Mutex<()> = Mutex::new(());

    /// A folder of its own for whatever beam keeps, so that a test never gets at that of the user. For one test at a time.
    pub struct Own(PathBuf, #[expect(dead_code)] MutexGuard<'static, ()>);

    impl Own {
        pub fn new() -> Self {
            let turn = ONE.lock().unwrap_or_else(PoisonError::into_inner);
            let folder = std::env::temp_dir().join(format!("beam-own-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&folder);
            // Nothing is unsafe about it on Windows.
            unsafe { std::env::set_var("LOCALAPPDATA", &folder) };
            Self(folder, turn)
        }

        pub fn befriend(&self, names: &[&str]) {
            for (n, name) in names.iter().enumerate() {
                let friend = Friend { name: name.to_string(), secret: [n as u8 + 1; 32], first: true, ask: true };
                Book::open().unwrap().add(friend).unwrap();
            }
        }
    }

    impl Drop for Own {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_damaged_letter_costs_only_its_line() {
        let _own = Own::new();
        let settings = Settings { private: true, tray: false, relay: "https://a.example/".into(), ..Default::default() };
        settings.save().unwrap();
        let file = Settings::file().unwrap();
        let mut bytes = std::fs::read(&file).unwrap();
        let place = bytes.windows(9).position(|w| w == b"a.example").unwrap();
        bytes[place] = 0xff;
        std::fs::write(&file, bytes).unwrap();
        assert_eq!(Settings::load(), Settings { relay: String::new(), ..settings });
    }

    #[test]
    fn settings_that_cannot_be_written_stay_as_they_were() {
        let own = Own::new();
        assert_eq!(Settings::load(), Settings::default());
        let (one, two) = (Settings { upload: 20, ..Default::default() }, Settings { upload: 40, ..Default::default() });
        one.save().unwrap();
        assert_eq!(Settings::load(), one);
        // The new ones have no place to go to, and that is seen before the old ones are touched.
        let new = own.0.join("beam").join("app.new");
        std::fs::create_dir(&new).unwrap();
        assert!(two.save().is_err());
        assert_eq!(Settings::load(), one);
        std::fs::remove_dir(&new).unwrap();
        two.save().unwrap();
        assert_eq!(Settings::load(), two);
        assert!(!new.exists());
    }

    fn read(text: &str) -> Settings {
        Settings::read_all(text)
    }

    #[test]
    fn nothing_is_remembered_while_that_is_off() {
        let (editor, quiet) = (Thing::program("Editor"), Manner { sound: false, ..Default::default() });
        let mut settings = Settings::default();
        settings.note(&editor, quiet);
        assert_eq!(settings.last(&editor), Some(quiet));
        settings.remember = false;
        assert_eq!(settings.last(&editor), None, "it starts as usual");
        settings.note(&editor, Manner::default());
        settings.note(&Thing::Monitor(1), quiet);
        assert_eq!(settings.kept.all().len(), 1, "nothing new is kept, and nothing is lost");
        settings.remember = true;
        assert_eq!(settings.last(&editor), Some(quiet));
    }

    #[test]
    fn who_can_watch_is_never_written_down() {
        let text = Settings { visible: true, ..Default::default() }.write();
        assert!(!text.lines().any(|l| l.starts_with("friends") || l.starts_with("people")), "{text}");
        // An older beam did, and also kept whatever was shared last.
        assert_eq!(read("friends true\npeople 7\nsound false\nquality 2\ntune 60 0 16"), Settings::default());
    }

    #[test]
    fn settings_are_kept_and_nonsense_is_not() {
        assert_eq!(read(&Settings::default().write()), Settings::default());
        for voice in 0..VOICES.len() {
            let pause = "Ctrl+Shift+F9".parse().unwrap();
            let settings = Settings {
                visible: true,
                private: true,
                join: [Asks::Everyone, Asks::Each, Asks::Nobody][voice % 3],
                hello: Hello::Only(["17", "4132091516275892"].iter().take(voice % 3).map(|id| id.to_string()).collect()),
                upload: 20,
                usual: Manner { sound: voice % 2 == 0, quality: voice % 4, tune: None },
                remember: voice % 2 == 0,
                kept: Kept::default(),
                voice,
                away: voice % 2 == 0,
                gif: voice % 2 == 1,
                choose: voice % 2 == 0,
                board: voice % 2 == 1,
                friends_play: voice % 2 == 0,
                ear: voice as u32,
                hear_board: voice % 2 == 0,
                board_volume: 100 - voice as u32,
                pause,
                swap: "Ctrl+Shift+F8".parse().unwrap(),
                light: Some(voice % 2 == 0),
                slides: voice % 2 == 1,
                bar: voice % 2 == 0,
                tray: false,
                explained: true,
                start: true,
                engine: Engine::ALL[voice % 2],
                tell: true,
                hear: true,
                asks: voice % 2 == 1,
                offered: voice % 2 == 0,
                not_from: ["fedcba9876543210".to_string()].into(),
                corner: voice % 2 == 0,
                corner_sound: voice % 2 == 1,
                corner_games: voice % 2 == 0,
                ports: voice % 2 == 1,
                relay: "https://relay.example.org/".into(),
                updates: Some(voice % 2 == 0),
                language: Some(voice % LANGUAGES.len()),
                open_key: "Ctrl+Alt+B".parse().ok(),
                mute_key: "Ctrl+Shift+M".parse().ok(),
                volumes: [("0123456789abcdef".to_string(), 70)].into(),
            };
            assert_eq!(read(&settings.write()), settings);
        }
        for text in [
            "",
            "upload 7",
            "upload -3",
            "voice nothing",
            "pause P",
            "pause Ctrl+Alt+Y",
            "swap S",
            "swap Ctrl+Alt+N",
            "choose maybe",
            "board maybe",
            "ear 101",
            "ear loud",
            "hear-board maybe",
            "board-volume -1",
            "theme pink",
            "private",
            "private 1",
            "ask maybe",
            "language Klingon",
            "ports maybe",
            "relay http://a.example",
            "relay https://",
            "open Ctrl+Alt+N",
            "mute M",
            "volume Anna 50",
            "volume 0123456789abcdef 900",
            "volume 0123456789abcdef",
            "tray maybe",
            "slides maybe",
            "engine maybe",
            "bar maybe",
            "asks maybe",
            "not-from Anna",
            "corner maybe",
            "corner-sound maybe",
            "corner-games maybe",
            "usual",
            "usual on 7",
            "remember maybe",
            "kept on 0 window Mail",
            "hello",
            "hello anna",
            "hello all 17",
        ] {
            assert_eq!(read(text), Settings::default(), "{text}");
        }
    }

    #[test]
    fn settings_from_before_the_slideshow_was_a_choice_have_it_off() {
        let text = Settings { slides: true, tray: false, ..Default::default() }.write();
        assert!(read(&text).slides);
        let older = read(&text.replace("slides true\n", ""));
        assert_eq!(older, Settings { tray: false, ..Default::default() });
    }

    #[test]
    fn keys_that_somebody_has_chosen_already_stay_theirs() {
        let settings = read("mute Ctrl+Alt+S");
        assert_eq!((settings.mute_key, settings.swap), (Some(Key::SWAP), "Ctrl+Alt+Shift+S".parse().unwrap()));
        assert_eq!(read("mute Ctrl+Alt+S\nswap Ctrl+Shift+F8").swap, "Ctrl+Shift+F8".parse().unwrap());
    }

    /// What stands between the quotes behind each of these, as it is written there.
    fn quoted(text: &str, before: &str) -> Vec<String> {
        let mut found = Vec::new();
        for part in text.split(before).skip(1) {
            let Some(rest) = part.trim_start().strip_prefix('"') else { continue };
            let mut escaped = false;
            let end = rest.find(|c| {
                let over = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                over
            });
            found.push(rest[..end.unwrap()].to_string());
        }
        found
    }

    #[test]
    fn everything_is_translated() {
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let read = |file: std::path::PathBuf| std::fs::read_to_string(file).unwrap();
        let pages: String = here
            .join("ui")
            .read_dir()
            .unwrap()
            .map(|f| f.unwrap().path())
            .filter(|f| f.extension().is_some_and(|e| e == "slint"))
            .map(read)
            .collect::<Vec<_>>()
            .join("\n");
        let used: std::collections::BTreeSet<String> = quoted(&pages, "@tr(").into_iter().collect();
        assert!(used.len() > 300);
        for (_, language) in LANGUAGES.iter().filter(|l| !l.1.is_empty()) {
            let text = read(here.join("lang").join(language).join("LC_MESSAGES").join("beam-app.po"));
            // Without the first one, which is about the file.
            let (from, to) = (quoted(&text, "\nmsgid "), quoted(&text, "\nmsgstr "));
            let known: BTreeMap<_, _> = from.iter().zip(&to).skip(1).collect();
            for text in &used {
                let there = known.get(text).unwrap_or_else(|| panic!("{language} does not have {text}"));
                assert!(!there.is_empty() && there.matches("{}").count() == text.matches("{}").count(), "{language}: {there}");
            }
            assert_eq!(
                (known.len(), from.len(), to.len()),
                (used.len(), used.len() + 1, used.len() + 1),
                "{language} has too many"
            );
        }
    }

    #[test]
    fn programs_are_looked_for_in_small_letters() {
        for name in VOICES.iter().flat_map(|v| v.1) {
            assert!(name.ends_with(".exe") && *name == name.to_lowercase(), "{name}");
        }
    }
}
