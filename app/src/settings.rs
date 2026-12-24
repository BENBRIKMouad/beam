//! What is set once and kept, whatever is shared. Each share has choices of its own, see picks.rs.
use beam::engine::{App, DISCORD};
use beam::net::Net;
use beam::nudge::Hello;
use beam::pause::Key;
use std::collections::BTreeMap;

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
    text.starts_with("https://") && text.len() < 200 && matches!(through(text), Net::Internet { relay: Some(_) })
}

/// The internet, through this relay where there is no direct way. Without one, through n0's.
pub fn through(relay: &str) -> Net {
    Net::Internet { relay: relay.parse().ok() }
}

pub fn is_answer(key: Key) -> bool {
    ANSWERS.contains(&key)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Our windows stay visible to whatever captures the screen, also while a monitor is shared.
    pub visible: bool,
    /// Only through Tailscale or the local network, without any public server.
    pub private: bool,
    /// Asks about paired friends too, every time, whatever is set for them.
    pub ask_all: bool,
    /// Who hears of a private share. By what Tailscale calls them, and without their names.
    pub hello: Hello,
    pub upload: u32,
    /// One of `VOICES`.
    pub voice: usize,
    pub pause: Key,
    /// None is as Windows.
    pub light: Option<bool>,
    /// Closing the window leaves the app beside the clock.
    pub tray: bool,
    /// Whether that has been explained.
    pub explained: bool,
    /// Starts with Windows.
    pub start: bool,
    /// Paired friends are told when we share with them, if they want to be.
    pub tell: bool,
    /// We want to be told.
    pub hear: bool,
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
            ask_all: true,
            hello: Hello::Everyone,
            upload: 0,
            voice: 0,
            pause: Key::USUAL,
            light: None,
            tray: true,
            explained: false,
            start: false,
            tell: false,
            hear: false,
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

    pub fn write(&self) -> String {
        let Self { visible, private, ask_all, upload, voice, pause, light, tray, explained, start, tell, hear, relay, .. } = self;
        let theme = light.map_or("windows", |l| if l { "light" } else { "dark" });
        let voice = VOICES[*voice].0;
        let mut text = format!(
            "visible {visible}\nprivate {private}\nask {ask_all}\nupload {upload}\nvoice {voice}\npause {pause}\ntheme {theme}\n"
        );
        text += &format!("tray {tray}\nexplained {explained}\nstart {start}\ntell {tell}\nhear {hear}\n");
        let updates = self.updates.map(|on| format!("updates {on}\n"));
        let language = self.language.map(|n| format!("language {}\n", LANGUAGES[n].0));
        let relay = (!relay.is_empty()).then(|| format!("relay {relay}\n"));
        let keys = [("open", self.open_key), ("mute", self.mute_key)];
        let keys = keys.into_iter().filter_map(|(name, key)| Some(format!("{name} {}\n", key?)));
        let volumes = self.volumes.iter().map(|(tag, percent)| format!("volume {tag} {percent}\n"));
        let hello = match &self.hello {
            Hello::Everyone => "all".into(),
            Hello::Only(ids) => format!("only {}", ids.join(" ")),
        };
        text += &format!("hello {}\n", hello.trim_end());
        text.extend(updates.into_iter().chain(language).chain(relay).chain(keys).chain(volumes));
        text
    }

    /// Takes over one line, if it makes sense.
    pub fn read(&mut self, line: &str) {
        let Some((name, value)) = line.split_once(' ') else { return };
        match name {
            "visible" => self.visible = value == "true",
            "private" => self.private = value == "true",
            // Only a clear no lets anybody in without a question.
            "ask" => self.ask_all = value != "false",
            "hello" => {
                let mut words = value.split(' ');
                let is_id = |id: &&str| !id.is_empty() && id.len() < 21 && id.bytes().all(|b| b.is_ascii_digit());
                self.hello = match words.next() {
                    Some("only") => Hello::Only(words.filter(is_id).map(Into::into).collect()),
                    _ => Hello::Everyone,
                }
            }
            "upload" => self.upload = value.parse().ok().filter(|u| UPLOADS.contains(u)).unwrap_or(0),
            "voice" => self.voice = VOICES.iter().position(|v| v.0 == value).unwrap_or(0),
            "pause" => self.pause = value.parse().ok().filter(|k| !is_answer(*k)).unwrap_or(Key::USUAL),
            "tray" => self.tray = value != "false",
            "explained" => self.explained = value == "true",
            "start" => self.start = value == "true",
            "tell" => self.tell = value == "true",
            "hear" => self.hear = value == "true",
            "updates" => self.updates = Some(value == "true"),
            "language" => self.language = LANGUAGES.iter().position(|l| l.0 == value),
            "relay" if is_relay(value) => self.relay = value.into(),
            "open" => self.open_key = value.parse().ok().filter(|k| !is_answer(*k)),
            "mute" => self.mute_key = value.parse().ok().filter(|k| !is_answer(*k)),
            "volume" => {
                let one = value.split_once(' ').and_then(|(tag, percent)| Some((tag, percent.parse().ok()?)));
                let is_tag = |tag: &str| tag.len() == 16 && tag.bytes().all(|b| b.is_ascii_hexdigit());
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
mod tests {
    use super::*;

    fn read(text: &str) -> Settings {
        let mut settings = Settings::default();
        text.lines().for_each(|line| settings.read(line));
        settings
    }

    #[test]
    fn settings_are_kept_and_nonsense_is_not() {
        assert_eq!(read(&Settings::default().write()), Settings::default());
        for voice in 0..VOICES.len() {
            let pause = "Ctrl+Shift+F9".parse().unwrap();
            let settings = Settings {
                visible: true,
                private: true,
                ask_all: voice % 2 == 0,
                hello: Hello::Only(["17", "4132091516275892"].iter().take(voice % 3).map(|id| id.to_string()).collect()),
                upload: 20,
                voice,
                pause,
                light: Some(voice % 2 == 0),
                tray: false,
                explained: true,
                start: true,
                tell: true,
                hear: true,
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
            "theme pink",
            "private",
            "private 1",
            "language Klingon",
            "relay http://a.example",
            "relay https://",
            "open Ctrl+Alt+N",
            "mute M",
            "volume Anna 50",
            "volume 0123456789abcdef 900",
            "volume 0123456789abcdef",
            "tray maybe",
            "hello",
            "hello anna",
            "hello all 17",
        ] {
            assert_eq!(read(text), Settings::default(), "{text}");
        }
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
