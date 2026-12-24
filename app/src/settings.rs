//! What is set once and kept, whatever is shared. Each share has choices of its own, see picks.rs.
use beam::engine::{App, DISCORD};
use beam::pause::Key;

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

/// The question uses these.
const ANSWERS: [Key; 2] = [
    Key { ctrl: true, alt: true, shift: false, code: b'Y' as u16 },
    Key { ctrl: true, alt: true, shift: false, code: b'N' as u16 },
];

pub fn is_answer(key: Key) -> bool {
    ANSWERS.contains(&key)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Our windows stay visible to whatever captures the screen, also while a monitor is shared.
    pub visible: bool,
    /// Only through Tailscale or the local network, without any public server.
    pub private: bool,
    pub upload: u32,
    /// One of `VOICES`.
    pub voice: usize,
    pub pause: Key,
    /// None is as Windows.
    pub light: Option<bool>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { visible: false, private: false, upload: 0, voice: 0, pause: Key::USUAL, light: None }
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
        let Self { visible, private, upload, voice, pause, light } = self;
        let theme = light.map_or("windows", |l| if l { "light" } else { "dark" });
        let voice = VOICES[*voice].0;
        format!("visible {visible}\nprivate {private}\nupload {upload}\nvoice {voice}\npause {pause}\ntheme {theme}\n")
    }

    /// Takes over one line, if it makes sense.
    pub fn read(&mut self, line: &str) {
        let Some((name, value)) = line.split_once(' ') else { return };
        match name {
            "visible" => self.visible = value == "true",
            "private" => self.private = value == "true",
            "upload" => self.upload = value.parse().ok().filter(|u| UPLOADS.contains(u)).unwrap_or(0),
            "voice" => self.voice = VOICES.iter().position(|v| v.0 == value).unwrap_or(0),
            "pause" => self.pause = value.parse().ok().filter(|k| !is_answer(*k)).unwrap_or(Key::USUAL),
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
            let settings = Settings { visible: true, private: true, upload: 20, voice, pause, light: Some(voice % 2 == 0) };
            assert_eq!(read(&settings.write()), settings);
        }
        for text in
            ["", "upload 7", "upload -3", "voice nothing", "pause P", "pause Ctrl+Alt+Y", "theme pink", "private", "private 1"]
        {
            assert_eq!(read(text), Settings::default(), "{text}");
        }
    }

    #[test]
    fn programs_are_looked_for_in_small_letters() {
        for name in VOICES.iter().flat_map(|v| v.1) {
            assert!(name.ends_with(".exe") && *name == name.to_lowercase(), "{name}");
        }
    }
}
