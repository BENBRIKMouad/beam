//! What is set once and kept, whatever is shared: every setting there is, with its name, what it is at first, and what makes
//! sense for it. Each share has choices of its own, see manner.rs.
//!
//! Secrets are not in here. Those of friends are in the encrypted files of `beam::friends`.
mod old;
mod store;

pub use store::Store;

use crate::manner::{Kept, Manner, Thing};
use crate::state;
use anyhow::Result;
use beam::codec::Engine;
use beam::engine::{App, DISCORD};
use beam::friends::{self, Asks};
use beam::net::Net;
use beam::nudge::Hello;
use beam::pause::Key;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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

/// What stands behind the first letter of a name, in the order of `Theme.faces`.
const COLOURS: [&str; 6] = ["blue", "teal", "brown", "purple", "red", "green"];
/// The longest name for a profile, in letters.
const LONGEST_NAME: usize = 40;

/// A name as it can be shown and written down. It may be empty.
pub fn name_that_fits(text: &str) -> String {
    state::plain(text).chars().take(LONGEST_NAME).collect::<String>().trim_end().into()
}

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

const FILE: &str = "settings.txt";
/// Goes up when names or values change their meaning. 1 was the file that old.rs knows.
const VERSION: u32 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Theme {
    #[default]
    Windows,
    Dark,
    Light,
}

impl Theme {
    pub const ALL: [Self; 3] = [Self::Windows, Self::Dark, Self::Light];

    /// None is as Windows.
    pub fn light(self) -> Option<bool> {
        (self != Self::Windows).then_some(self == Self::Light)
    }
}

/// Who can use the soundboard while we share.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Access {
    Off,
    Me,
    /// Paired friends too.
    #[default]
    Friends,
}

impl Access {
    pub const ALL: [Self; 3] = [Self::Off, Self::Me, Self::Friends];
}

/// When a question from a friend comes up in the corner of the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Popups {
    #[default]
    Always,
    NotInGames,
    Never,
}

impl Popups {
    pub const ALL: [Self; 3] = [Self::Always, Self::NotInGames, Self::Never];
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub general: General,
    pub profile: Profile,
    pub sharing: Sharing,
    pub soundboard: Soundboard,
    pub friends: Friends,
    pub privacy: Privacy,
    pub notifications: Notifications,
    pub shortcuts: Shortcuts,
    pub advanced: Advanced,
    /// Nobody chooses the last two. They stay when everything else is reset.
    pub state: State,
    pub remembered: Remembered,
}

#[derive(Clone, Debug, PartialEq)]
pub struct General {
    pub theme: Theme,
    /// One of `LANGUAGES`. None is as Windows.
    pub language: Option<usize>,
    pub start_with_windows: bool,
    /// Closing the window leaves the app beside the clock.
    pub keep_running_on_close: bool,
    /// Asks now and then whether there is a newer version. None is before the first page has asked about it.
    pub check_for_updates: Option<bool>,
}

impl Default for General {
    fn default() -> Self {
        Self {
            theme: Theme::Windows,
            language: None,
            start_with_windows: false,
            keep_running_on_close: true,
            check_for_updates: None,
        }
    }
}

/// Whoever uses this PC, as our own window shows them. No friend gets any of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    /// Empty for the name of the user in Windows.
    pub name: String,
    /// One of `COLOURS`.
    pub colour: usize,
    /// A picture instead of the first letter, see live/profile.rs.
    pub own_picture: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sharing {
    /// How things are shared of which nothing else is known. The quality is one of those in manner.rs.
    pub default_audio: bool,
    pub default_quality: usize,
    /// Programs come back with what was chosen for them the last time, which is in `Remembered`.
    pub remember_per_program: bool,
    /// For everyone together, one of `UPLOADS`.
    pub upload_limit_mbps: u32,
    /// One of `VOICES`.
    pub excluded_voice_app: usize,
    pub pause_when_locked: bool,
    /// Viewers see a GIF of one's own during a pause, see live/rest.rs.
    pub use_own_pause_gif: bool,
    /// Friends may choose which of two things to see.
    pub viewers_choose_source: bool,
    /// Closing the window during a share leaves a small bar on top of everything.
    pub floating_bar: bool,
}

impl Default for Sharing {
    fn default() -> Self {
        Self {
            default_audio: true,
            default_quality: 0,
            remember_per_program: true,
            upload_limit_mbps: 0,
            excluded_voice_app: 0,
            pause_when_locked: true,
            use_own_pause_gif: false,
            viewers_choose_source: false,
            floating_bar: false,
        }
    }
}

/// The volumes are in percent.
#[derive(Clone, Debug, PartialEq)]
pub struct Soundboard {
    pub access: Access,
    /// How loud our own is here.
    pub own_volume: u32,
    /// Whether we hear that of a friend, and how loud.
    pub hear_friends: bool,
    pub friends_volume: u32,
}

impl Default for Soundboard {
    fn default() -> Self {
        Self { access: Access::Friends, own_volume: 30, hear_friends: true, friends_volume: 60 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Friends {
    /// Friends can ask to see this screen, and we can ask them.
    pub allow_share_requests: bool,
    /// Paired friends are told when we share with them, if they want to be.
    pub send_share_alerts: bool,
    pub receive_share_alerts: bool,
    /// Who hears of a private share. By what Tailscale calls them, and without their names.
    pub private_share_audience: Hello,
}

impl Default for Friends {
    fn default() -> Self {
        Self {
            allow_share_requests: false,
            send_share_alerts: false,
            receive_share_alerts: false,
            private_share_audience: Hello::Everyone,
        }
    }
}

/// Who gets in, what they see of beam, and how much of this PC the network learns.
#[derive(Clone, Debug, PartialEq)]
pub struct Privacy {
    /// Which paired friends need a yes before they get in.
    pub join_approval: Asks,
    /// Our windows stay visible to whatever captures the screen, also while a monitor is shared.
    pub show_beam_in_capture: bool,
    /// Only through Tailscale or the local network, without any public server.
    pub private_network: bool,
    pub open_router_port: bool,
}

impl Default for Privacy {
    fn default() -> Self {
        Self { join_approval: Asks::Everyone, show_beam_in_capture: false, private_network: false, open_router_port: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notifications {
    pub popups: Popups,
    pub sound: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shortcuts {
    pub pause: Key,
    /// Swaps two things.
    pub swap: Key,
    pub open_beam: Option<Key>,
    pub mute_watched: Option<Key>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self { pause: Key::USUAL, swap: Key::SWAP, open_beam: None, mute_watched: None }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Advanced {
    /// Empty for n0's.
    pub relay_url: String,
    /// What encodes and decodes the video here.
    pub video_engine: Engine,
}

/// What the app has said once already.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// That closing the window leaves it beside the clock.
    pub tray_hint_shown: bool,
    /// That friends can ask to see this screen.
    pub share_requests_offered: bool,
}

/// What belongs to single programs and friends. Names of friends stand only in the encrypted list, so this has their tags.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Remembered {
    pub programs: Kept,
    /// In percent.
    pub friend_volumes: BTreeMap<String, u32>,
    /// Those who cannot ask to see this screen, although friends can.
    pub share_requests_blocked: BTreeSet<String>,
}

/// How a value is written down, and how it is read. None writes nothing, or keeps what is there.
struct Form<T>(fn(&T) -> Option<String>, fn(&str) -> Option<T>);

const SWITCH: Form<bool> = Form(|on| Some(on.to_string()), |text| text.parse().ok());
const ANSWER: Form<Option<bool>> = Form(|on| on.map(|on| on.to_string()), |text| text.parse().ok().map(Some));
const PERCENT: Form<u32> = Form(|n| Some(n.to_string()), |text| text.parse().ok().filter(|n| *n <= 100));
const UPLOAD: Form<u32> = Form(|n| Some(n.to_string()), |text| text.parse().ok().filter(|n| UPLOADS.contains(n)));
const KEY: Form<Key> = Form(|key| Some(key.to_string()), |text| text.parse().ok().filter(|key| !is_answer(*key)));
const MAYBE_KEY: Form<Option<Key>> = Form(|key| key.map(|k| k.to_string()), |text| (KEY.1)(text).map(Some));
const VOICE: Form<usize> = Form(|n| Some(VOICES[*n].0.into()), |text| VOICES.iter().position(|v| v.0 == text));
const ENGINE: Form<Engine> = Form(|engine| Some(engine.name().into()), Engine::named);
const RELAY: Form<String> = Form(|url| Some(url.clone()).filter(|u| !u.is_empty()), |text| is_relay(text).then(|| text.into()));

const NAME: Form<String> =
    Form(|name| Some(name.clone()).filter(|n| !n.is_empty()), |text| Some(name_that_fits(text)).filter(|n| !n.is_empty()));
const COLOUR: Form<usize> = Form(|n| Some(COLOURS[*n].into()), |text| COLOURS.iter().position(|c| *c == text));

const QUALITIES: [&str; 3] = ["automatic", "bestMotion", "sharpestText"];
/// "Save upload" is gone. Its limits have no place here, so it became the first one.
const QUALITY: Form<usize> = Form(
    |n| Some(QUALITIES[*n].into()),
    |text| if text == "saveUpload" { Some(0) } else { QUALITIES.iter().position(|q| *q == text) },
);

const THEMES: [&str; 3] = ["windows", "dark", "light"];
const THEME: Form<Theme> =
    Form(|theme| Some(THEMES[*theme as usize].into()), |text| Some(Theme::ALL[THEMES.iter().position(|t| *t == text)?]));

/// English has no name in Slint.
const LANGUAGE: Form<Option<usize>> = Form(
    |language| Some(language.map_or("windows", |n| Some(LANGUAGES[n].1).filter(|l| !l.is_empty()).unwrap_or("en")).into()),
    |text| LANGUAGES.iter().position(|l| if l.1.is_empty() { text == "en" } else { l.1 == text }).map(Some),
);

const ACCESSES: [&str; 3] = ["off", "me", "friends"];
/// Only a clear yes lets others do something here.
const ACCESS: Form<Access> = Form(
    |access| Some(ACCESSES[*access as usize].into()),
    |text| Some(ACCESSES.iter().position(|a| *a == text).map_or(Access::Me, |n| Access::ALL[n])),
);

const POPUP: [&str; 3] = ["always", "notInGames", "never"];
const POPUPS: Form<Popups> =
    Form(|popups| Some(POPUP[*popups as usize].into()), |text| Some(Popups::ALL[POPUP.iter().position(|p| *p == text)?]));

/// Only a clear word lets anybody in without a question.
const JOIN: Form<Asks> = Form(
    |asks| {
        let word = match asks {
            Asks::Everyone => "always",
            Asks::Each => "decidePerFriend",
            Asks::Nobody => "never",
        };
        Some(word.into())
    },
    |text| match text {
        "always" => Some(Asks::Everyone),
        "decidePerFriend" => Some(Asks::Each),
        "never" => Some(Asks::Nobody),
        _ => None,
    },
);

const AUDIENCE: Form<Hello> = Form(
    |whom| match whom {
        Hello::Everyone => Some("all".into()),
        Hello::Only(ids) => Some(format!("only {}", ids.join(" ")).trim_end().into()),
    },
    |text| {
        let mut words = text.split(' ');
        let is_id = |id: &&str| !id.is_empty() && id.len() < 21 && id.bytes().all(|b| b.is_ascii_digit());
        match words.next() {
            Some("only") => Some(Hello::Only(words.filter(is_id).map(Into::into).collect())),
            _ => Some(Hello::Everyone),
        }
    },
);

/// Each name stands here once, for writing and for reading.
macro_rules! settings {
    ($($name:literal => $part:ident.$field:ident as $form:ident;)*) => {
        #[cfg(test)]
        const NAMES: &[&str] = &[$($name),*];

        impl Settings {
            fn write_each(&self, text: &mut String) {
                $(if let Some(value) = ($form.0)(&self.$part.$field) {
                    *text += &format!("{} {value}\n", $name);
                })*
            }

            /// What makes no sense changes nothing.
            fn read_one(&mut self, name: &str, value: &str) {
                match name {
                    $($name => if let Some(value) = ($form.1)(value) { self.$part.$field = value },)*
                    _ => {}
                }
            }
        }
    };
}

settings! {
    "general.theme" => general.theme as THEME;
    "general.language" => general.language as LANGUAGE;
    "general.startWithWindows" => general.start_with_windows as SWITCH;
    "general.keepRunningOnClose" => general.keep_running_on_close as SWITCH;
    "general.checkForUpdates" => general.check_for_updates as ANSWER;
    "profile.name" => profile.name as NAME;
    "profile.color" => profile.colour as COLOUR;
    "profile.useOwnPicture" => profile.own_picture as SWITCH;
    "sharing.defaultAudio" => sharing.default_audio as SWITCH;
    "sharing.defaultQuality" => sharing.default_quality as QUALITY;
    "sharing.rememberPerProgram" => sharing.remember_per_program as SWITCH;
    "sharing.uploadLimitMbps" => sharing.upload_limit_mbps as UPLOAD;
    "sharing.excludedVoiceApp" => sharing.excluded_voice_app as VOICE;
    "sharing.pauseWhenLocked" => sharing.pause_when_locked as SWITCH;
    "sharing.useOwnPauseGif" => sharing.use_own_pause_gif as SWITCH;
    "sharing.viewersChooseSource" => sharing.viewers_choose_source as SWITCH;
    "sharing.floatingBar" => sharing.floating_bar as SWITCH;
    "soundboard.access" => soundboard.access as ACCESS;
    "soundboard.ownVolume" => soundboard.own_volume as PERCENT;
    "soundboard.hearFriends" => soundboard.hear_friends as SWITCH;
    "soundboard.friendsVolume" => soundboard.friends_volume as PERCENT;
    "friends.allowShareRequests" => friends.allow_share_requests as SWITCH;
    "friends.sendShareAlerts" => friends.send_share_alerts as SWITCH;
    "friends.receiveShareAlerts" => friends.receive_share_alerts as SWITCH;
    "friends.privateShareAudience" => friends.private_share_audience as AUDIENCE;
    "privacy.joinApproval" => privacy.join_approval as JOIN;
    "privacy.showBeamInCapture" => privacy.show_beam_in_capture as SWITCH;
    "privacy.privateNetwork" => privacy.private_network as SWITCH;
    "privacy.openRouterPort" => privacy.open_router_port as SWITCH;
    "notifications.popups" => notifications.popups as POPUPS;
    "notifications.sound" => notifications.sound as SWITCH;
    "shortcuts.pause" => shortcuts.pause as KEY;
    "shortcuts.swap" => shortcuts.swap as KEY;
    "shortcuts.openBeam" => shortcuts.open_beam as MAYBE_KEY;
    "shortcuts.muteWatched" => shortcuts.mute_watched as MAYBE_KEY;
    "advanced.relayUrl" => advanced.relay_url as RELAY;
    "advanced.videoEngine" => advanced.video_engine as ENGINE;
    "state.trayHintShown" => state.tray_hint_shown as SWITCH;
    "state.shareRequestsOffered" => state.share_requests_offered as SWITCH;
}

// These have a line for each program or friend.
const PROGRAM: &str = "remembered.program";
const VOLUME: &str = "remembered.friendVolume";
const BLOCKED: &str = "remembered.shareRequestsBlocked";

impl Settings {
    /// Everything as at first, but for what `now` knows of friends and programs. Whether to ask GitHub was a question of its
    /// own, and whom a private share is for is chosen there, so both stay too.
    pub fn reset(now: &Self) -> Self {
        Self::default().keeping(now)
    }

    /// These settings, with what a reset leaves alone as it is in `now`.
    pub fn keeping(mut self, now: &Self) -> Self {
        self.general.check_for_updates = now.general.check_for_updates;
        self.friends.private_share_audience = now.friends.private_share_audience.clone();
        self.state = now.state.clone();
        self.remembered = now.remembered.clone();
        self
    }

    pub fn leave_out(&self) -> App {
        VOICES[self.sharing.excluded_voice_app].1
    }

    /// Bits per second.
    pub fn most(&self) -> Option<u64> {
        (self.sharing.upload_limit_mbps > 0).then_some(self.sharing.upload_limit_mbps as u64 * 1_000_000)
    }

    /// How things are shared of which nothing else is known. Numbers of one's own are only for single programs.
    pub fn usual(&self) -> Manner {
        Manner { sound: self.sharing.default_audio, quality: self.sharing.default_quality, tune: None }
    }

    /// What this was shared with the last time, unless nothing is to be remembered.
    pub fn last(&self, thing: &Thing) -> Option<Manner> {
        self.remembered.programs.of(thing).filter(|_| self.sharing.remember_per_program)
    }

    /// It is shared like this now.
    pub fn note(&mut self, thing: &Thing, manner: Manner) {
        if self.sharing.remember_per_program {
            let usual = self.usual();
            self.remembered.programs.note(thing, manner, &usual);
        }
    }

    /// Where the app keeps what is this user's.
    pub fn place(name: &str) -> Option<PathBuf> {
        Some(friends::folder()?.join(name))
    }

    fn file() -> Option<PathBuf> {
        Self::place(FILE)
    }

    /// The file of an older version, if nothing newer has been written since.
    fn old_file() -> Option<PathBuf> {
        let written = |file: &PathBuf| std::fs::metadata(file).and_then(|f| f.modified()).ok();
        let (old, new) = (Self::place(old::FILE)?, Self::file()?);
        Some(old).filter(|old| written(old) > written(&new))
    }

    /// Takes over the settings of an older version once. Its file stays until `forget_old`, because that version comes back
    /// if this one does not start.
    pub fn load() -> Self {
        // One damaged letter costs only the line that it is in.
        let read = |file| std::fs::read(file).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        let old = Self::old_file().and_then(|file| Some((read(file.clone())?, file)));
        let Some((text, old)) = old else {
            return Self::file().and_then(read).map_or_else(Self::default, |text| Self::read_all(&text));
        };
        let settings = Self::read_all(&old::translate(&text));
        if settings.save().is_ok() {
            _ = Self::make_newer_than(&old);
        }
        settings
    }

    /// Our file counts from now on, also if the clock was ahead when the other file was written.
    fn make_newer_than(old: &Path) -> Option<()> {
        let written = std::fs::metadata(old).ok()?.modified().ok()?;
        let new = std::fs::File::options().write(true).open(Self::file()?).ok()?;
        new.set_modified(written.max(SystemTime::now())).ok()
    }

    /// This version works, so nobody needs the file of the old one any more.
    pub fn forget_old() {
        if Self::file().is_some_and(|f| f.exists()) && Self::old_file().is_none() {
            _ = Self::place(old::FILE).map(std::fs::remove_file);
        }
    }

    /// The internet, through the relay where there is no direct way.
    pub fn internet(&self) -> Net {
        Net::through(&self.advanced.relay_url, self.privacy.open_router_port)
    }

    fn save(&self) -> Result<()> {
        let Some(file) = Self::file() else { return Ok(()) };
        std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
        // All of them or nothing, whatever happens to the PC meanwhile.
        let new = file.with_extension("new");
        std::fs::write(&new, self.write())?;
        Ok(std::fs::rename(new, file)?)
    }

    fn write(&self) -> String {
        let mut text = format!("settingsVersion {VERSION}\n");
        self.write_each(&mut text);
        let Remembered { programs, friend_volumes, share_requests_blocked } = &self.remembered;
        text.extend(programs.lines().map(|line| format!("{PROGRAM} {line}\n")));
        text.extend(friend_volumes.iter().map(|(tag, percent)| format!("{VOLUME} {tag} {percent}\n")));
        text.extend(share_requests_blocked.iter().map(|tag| format!("{BLOCKED} {tag}\n")));
        text
    }

    fn read_all(text: &str) -> Self {
        let mut all = Self::default();
        text.lines().filter_map(|line| line.split_once(' ')).for_each(|(name, value)| all.read(old::renamed(name), value));
        // Somebody may have had these keys for something else before there was anything to swap.
        let Shortcuts { pause, swap, open_beam, mute_watched } = &mut all.shortcuts;
        if [Some(*pause), *open_beam, *mute_watched].contains(&Some(*swap)) {
            *swap = Key { shift: true, ..Key::SWAP };
        }
        all
    }

    fn read(&mut self, name: &str, value: &str) {
        match name {
            PROGRAM => self.remembered.programs.read(value),
            VOLUME => {
                let one = value.split_once(' ').and_then(|(tag, percent)| Some((tag, (PERCENT.1)(percent)?)));
                if let Some((tag, percent)) = one.filter(|(tag, _)| is_tag(tag)) {
                    self.remembered.friend_volumes.insert(tag.into(), percent);
                }
            }
            BLOCKED if is_tag(value) => _ = self.remembered.share_requests_blocked.insert(value.into()),
            _ => self.read_one(name, value),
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
        let mut settings = Settings::default();
        settings.privacy.private_network = true;
        settings.general.keep_running_on_close = false;
        settings.advanced.relay_url = "https://a.example/".into();
        settings.save().unwrap();
        let file = Settings::file().unwrap();
        let good = std::fs::read(&file).unwrap();
        let damage = |part: &[u8]| {
            let mut bytes = good.clone();
            let place = bytes.windows(part.len()).position(|w| w == part).unwrap();
            bytes[place] = 0xff;
            std::fs::write(&file, bytes).unwrap();
        };
        damage(b"settingsVersion");
        assert_eq!(Settings::load(), settings);
        damage(b"a.example");
        settings.advanced.relay_url.clear();
        assert_eq!(Settings::load(), settings);
    }

    #[test]
    fn settings_that_cannot_be_written_stay_as_they_were() {
        let own = Own::new();
        assert_eq!(Settings::load(), Settings::default());
        let store = Store::new(Settings::default());
        let limit = || Settings::load().sharing.upload_limit_mbps;
        store.change(|s| s.sharing.upload_limit_mbps = 20);
        assert!(store.save() && limit() == 20);
        // The new ones have no place to go to, and that is seen before the old ones are touched.
        let new = own.0.join("beam").join("settings.new");
        std::fs::create_dir(&new).unwrap();
        store.change(|s| s.sharing.upload_limit_mbps = 40);
        assert!(!store.save() && limit() == 20);
        std::fs::remove_dir(&new).unwrap();
        assert!(store.save() && limit() == 40, "it is tried again");
        assert!(!new.exists());
    }

    #[test]
    fn what_goes_on_changing_is_written_later() {
        let _own = Own::new();
        let store = Store::new(Settings::default());
        store.adjust(|s| s.soundboard.own_volume = 80);
        assert_eq!((store.borrow().soundboard.own_volume, Settings::load().soundboard.own_volume), (80, 30));
        assert!(store.save());
        assert_eq!(Settings::load().soundboard.own_volume, 80);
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
        settings.sharing.remember_per_program = false;
        assert_eq!(settings.last(&editor), None, "it starts as usual");
        settings.note(&editor, Manner::default());
        settings.note(&Thing::Monitor(1), quiet);
        assert_eq!(settings.remembered.programs.all().len(), 1, "nothing new is kept, and nothing is lost");
        settings.sharing.remember_per_program = true;
        assert_eq!(settings.last(&editor), Some(quiet));
    }

    /// A value for each setting that it does not have at first.
    const OTHERS: [(&str, &str); 39] = [
        ("general.theme", "dark"),
        ("general.language", "en"),
        ("general.startWithWindows", "true"),
        ("general.keepRunningOnClose", "false"),
        ("general.checkForUpdates", "false"),
        ("profile.name", "Anna of the lake"),
        ("profile.color", "green"),
        ("profile.useOwnPicture", "true"),
        ("sharing.defaultAudio", "false"),
        ("sharing.defaultQuality", "bestMotion"),
        ("sharing.rememberPerProgram", "false"),
        ("sharing.uploadLimitMbps", "80"),
        ("sharing.excludedVoiceApp", "Microsoft Teams"),
        ("sharing.pauseWhenLocked", "false"),
        ("sharing.useOwnPauseGif", "true"),
        ("sharing.viewersChooseSource", "true"),
        ("sharing.floatingBar", "true"),
        ("soundboard.access", "off"),
        ("soundboard.ownVolume", "0"),
        ("soundboard.hearFriends", "false"),
        ("soundboard.friendsVolume", "100"),
        ("friends.allowShareRequests", "true"),
        ("friends.sendShareAlerts", "true"),
        ("friends.receiveShareAlerts", "true"),
        ("friends.privateShareAudience", "only 17 4132091516275892"),
        ("privacy.joinApproval", "decidePerFriend"),
        ("privacy.showBeamInCapture", "true"),
        ("privacy.privateNetwork", "true"),
        ("privacy.openRouterPort", "false"),
        ("notifications.popups", "never"),
        ("notifications.sound", "true"),
        ("shortcuts.pause", "Ctrl+Shift+F9"),
        ("shortcuts.swap", "Ctrl+Shift+F8"),
        ("shortcuts.openBeam", "Ctrl+Alt+B"),
        ("shortcuts.muteWatched", "Ctrl+Shift+M"),
        ("advanced.relayUrl", "https://relay.example.org/"),
        ("advanced.videoEngine", "gstreamer"),
        ("state.trayHintShown", "true"),
        ("state.shareRequestsOffered", "true"),
    ];

    #[test]
    fn a_name_fits_on_its_line() {
        assert_eq!(name_that_fits(" Anna\nprivacy.privateNetwork  true "), "Anna privacy.privateNetwork true");
        assert_eq!(name_that_fits(&"ä ".repeat(40)).chars().count(), 39, "no space at the end");
        let profile = Profile { name: "é".repeat(LONGEST_NAME), colour: 3, own_picture: true };
        let settings = Settings { profile, ..Default::default() };
        assert_eq!(read(&settings.write()), settings);
    }

    #[test]
    fn settings_are_kept_and_nonsense_is_not() {
        let usual = Settings::default();
        assert_eq!(read(&usual.write()), usual);
        assert!(OTHERS.iter().map(|o| o.0).eq(NAMES.iter().copied()));
        let mut all = String::new();
        for (name, value) in OTHERS {
            let line = format!("{name} {value}");
            let settings = read(&line);
            assert_ne!(settings, usual, "{line}");
            assert!(settings.write().lines().any(|l| l == line), "{line}");
            assert_eq!(read(&settings.write()), settings, "{line}");
            all += &format!("{line}\n");
            // What is damaged leaves everything as at first. Only one becomes stricter, and a name can be any word.
            let nonsense = read(&format!("{name} maybe"));
            assert!(nonsense == usual || ["soundboard.access", "profile.name"].contains(&name), "{name}");
        }
        assert_eq!(read("soundboard.access maybe").soundboard.access, Access::Me);
        all += "remembered.program off 3 program Mail\nremembered.friendVolume 0123456789abcdef 70\n\
            remembered.shareRequestsBlocked fedcba9876543210\n";
        assert_eq!(read(&all).write(), format!("settingsVersion 3\n{all}"));
        for text in [
            "",
            "sharing.uploadLimitMbps 7",
            "profile.name \u{202e} ",
            "profile.color 3",
            "sharing.uploadLimitMbps -3",
            "shortcuts.pause P",
            "shortcuts.pause Ctrl+Alt+Y",
            "shortcuts.swap Ctrl+Alt+N",
            "shortcuts.openBeam Ctrl+Alt+N",
            "soundboard.ownVolume 101",
            "soundboard.friendsVolume -1",
            "privacy.privateNetwork",
            "privacy.privateNetwork 1",
            "advanced.relayUrl http://a.example",
            "advanced.relayUrl https://",
            "friends.privateShareAudience all 17",
            "remembered.friendVolume Anna 50",
            "remembered.friendVolume 0123456789abcdef 900",
            "remembered.friendVolume 0123456789abcdef",
            "remembered.shareRequestsBlocked Anna",
            "remembered.program on 0 window Mail",
            // Names from before do not count here.
            "private true",
            "upload 20",
        ] {
            assert_eq!(read(text), usual, "{text}");
        }
    }

    #[test]
    fn a_quality_from_before_stays_what_it_was() {
        for (name, quality) in [("automatic", 0), ("saveUpload", 0), ("bestMotion", 1), ("sharpestText", 2)] {
            // Whatever was read before it does not count.
            let settings = read(&format!("sharing.defaultQuality sharpestText\nsharing.defaultQuality {name}"));
            assert_eq!(settings.usual(), Manner { quality, ..Default::default() }, "{name}");
            assert_eq!(read(&settings.write()), settings, "{name}");
        }
        let settings = read("remembered.program off 1 program Mail\nremembered.program on 2 program Glider");
        assert!(settings.write().contains("remembered.program off 2:60:1920:4 program Mail\n"));
        assert!(settings.write().contains("remembered.program on 2 program Glider\n"));
        assert_eq!(read(&settings.write()), settings);
    }

    #[test]
    fn a_reset_leaves_friends_and_programs_alone() {
        let all: String = OTHERS.iter().map(|(name, value)| format!("{name} {value}\n")).collect();
        let before = read(&(all + "remembered.program off 3 program Mail\nremembered.friendVolume 0123456789abcdef 70\n"));
        let reset = Settings::reset(&before);
        for (name, value) in OTHERS {
            let stays = name.starts_with("state.") || ["general.checkForUpdates", "friends.privateShareAudience"].contains(&name);
            assert_eq!(reset.write().contains(&format!("{name} {value}\n")), stays, "{name}");
        }
        assert_eq!(reset.remembered, before.remembered);
        assert_eq!(before.clone().keeping(&reset), before, "and it can be undone");
    }

    #[test]
    fn keys_that_somebody_has_chosen_already_stay_theirs() {
        let shortcuts = read("shortcuts.muteWatched Ctrl+Alt+S").shortcuts;
        assert_eq!((shortcuts.mute_watched, shortcuts.swap), (Some(Key::SWAP), "Ctrl+Alt+Shift+S".parse().unwrap()));
        let shortcuts = read("shortcuts.muteWatched Ctrl+Alt+S\nshortcuts.swap Ctrl+Shift+F8").shortcuts;
        assert_eq!(shortcuts.swap, "Ctrl+Shift+F8".parse().unwrap());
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
            let text = read(here.join("lang").join(language).join("LC_MESSAGES").join("beam-ui.po"));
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
