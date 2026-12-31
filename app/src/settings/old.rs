//! Settings from versions up to 0.4.1, which kept them in another file and under other names. Only this file knows those, and names that changed since.

/// What that file is called.
pub const FILE: &str = "app.txt";

/// The same settings under the names of today. Whether the values make sense is seen when they are read.
pub fn translate(text: &str) -> String {
    let lines: Vec<(&str, &str)> = text.lines().filter_map(|line| line.split_once(' ')).collect();
    // The last one counts, as it always did.
    let last = |name: &str| lines.iter().rev().find(|(n, _)| *n == name).map(|(_, value)| *value);
    let mut new: Vec<String> = lines.iter().filter_map(|(name, value)| one(name, value)).collect();
    // Two switches each became one choice.
    let board = match (last("board"), last("board-friends")) {
        (Some("false"), _) => "off",
        (_, None | Some("true")) => "friends",
        _ => "me",
    };
    let popups = match (last("corner"), last("corner-games")) {
        (Some("false"), _) => "never",
        (_, Some("false")) => "notInGames",
        _ => "always",
    };
    new.extend([format!("soundboard.access {board}"), format!("notifications.popups {popups}")]);
    new.join("\n")
}

/// Version 2 of the settings had these in other groups.
pub fn renamed(name: &str) -> &str {
    match name {
        "friends.joinApproval" => "privacy.joinApproval",
        "advanced.showBeamInCapture" => "privacy.showBeamInCapture",
        "advanced.privateNetwork" => "privacy.privateNetwork",
        "advanced.openRouterPort" => "privacy.openRouterPort",
        _ => name,
    }
}

fn one(name: &str, value: &str) -> Option<String> {
    let key = match name {
        "theme" => "general.theme",
        "start" => "general.startWithWindows",
        "tray" => "general.keepRunningOnClose",
        "updates" => "general.checkForUpdates",
        "remember" => "sharing.rememberPerProgram",
        "upload" => "sharing.uploadLimitMbps",
        "voice" => "sharing.excludedVoiceApp",
        "away" => "sharing.pauseWhenLocked",
        "gif" => "sharing.useOwnPauseGif",
        "choose" => "sharing.viewersChooseSource",
        "bar" => "sharing.floatingBar",
        "ear" => "soundboard.ownVolume",
        "hear-board" => "soundboard.hearFriends",
        "board-volume" => "soundboard.friendsVolume",
        "asks" => "friends.allowShareRequests",
        "tell" => "friends.sendShareAlerts",
        "hear" => "friends.receiveShareAlerts",
        "hello" => "friends.privateShareAudience",
        "corner-sound" => "notifications.sound",
        "pause" => "shortcuts.pause",
        "swap" => "shortcuts.swap",
        "open" => "shortcuts.openBeam",
        "mute" => "shortcuts.muteWatched",
        "private" => "privacy.privateNetwork",
        "ports" => "privacy.openRouterPort",
        "relay" => "advanced.relayUrl",
        "engine" => "advanced.videoEngine",
        "visible" => "privacy.showBeamInCapture",
        "explained" => "state.trayHintShown",
        "offered" => "state.shareRequestsOffered",
        "kept" => "remembered.program",
        "volume" => "remembered.friendVolume",
        "not-from" => "remembered.shareRequestsBlocked",
        "ask" => {
            let whom = match value {
                "false" => "decidePerFriend",
                "never" => "never",
                _ => "always",
            };
            return Some(format!("privacy.joinApproval {whom}"));
        }
        "language" => {
            let code = [("English", "en"), ("Deutsch", "de"), ("Español", "es"), ("Français", "fr")];
            return code.iter().find(|(old, _)| *old == value).map(|(_, code)| format!("general.language {code}"));
        }
        "usual" => {
            let (sound, quality) = value.split_once(' ')?;
            let quality = ["automatic", "saveUpload", "bestMotion", "sharpestText"].get(quality.parse::<usize>().ok()?)?;
            // What has gone since is translated where the names are read.
            return Some(format!("sharing.defaultAudio {}\nsharing.defaultQuality {quality}", sound != "off"));
        }
        _ => return None,
    };
    Some(format!("{key} {value}"))
}

#[cfg(test)]
mod tests {
    use super::super::tests::Own;
    use super::super::*;
    use super::{FILE, translate};
    use crate::manner::Tune;
    use std::fs;
    use std::time::Duration;

    /// Everything that 0.4.1 could write, and nothing of it as it is at first.
    const FULL: &str = "visible true\nprivate true\nask never\nupload 20\nvoice Zoom\npause Ctrl+Shift+F9\ntheme light\n\
        tray false\nexplained true\nstart true\ntell true\nhear true\naway false\ngif true\nchoose true\nswap Ctrl+Shift+F8\n\
        board true\nboard-friends false\near 11\nhear-board false\nboard-volume 12\nasks true\noffered true\nports false\n\
        corner true\ncorner-sound true\ncorner-games false\nbar true\nengine gstreamer\nhello only 17 42\n\
        remember false\nusual off 3\nupdates true\nlanguage Deutsch\nrelay https://relay.example.org/\nopen Ctrl+Alt+B\n\
        mute Ctrl+Shift+M\nvolume 0123456789abcdef 70\nnot-from fedcba9876543210\nkept off 1:60:1920:8 program My Editor\n\
        kept on 2 monitor 2\n";

    fn full() -> Settings {
        let tuned = Manner { sound: false, quality: 1, tune: Some(Tune { fps: 60, longest: Some(1920), mbps: Some(8) }) };
        let moving = Manner { sound: true, quality: 1, tune: None };
        Settings {
            general: General {
                theme: Theme::Light,
                language: Some(1),
                start_with_windows: true,
                keep_running_on_close: false,
                check_for_updates: Some(true),
            },
            profile: Profile::default(),
            sharing: Sharing {
                default_audio: false,
                default_quality: 2,
                remember_per_program: false,
                upload_limit_mbps: 20,
                excluded_voice_app: 4,
                pause_when_locked: false,
                use_own_pause_gif: true,
                viewers_choose_source: true,
                floating_bar: true,
            },
            soundboard: Soundboard { access: Access::Me, own_volume: 11, hear_friends: false, friends_volume: 12 },
            friends: Friends {
                allow_share_requests: true,
                send_share_alerts: true,
                receive_share_alerts: true,
                private_share_audience: Hello::Only(vec!["17".into(), "42".into()]),
            },
            privacy: Privacy {
                join_approval: Asks::Nobody,
                show_beam_in_capture: true,
                private_network: true,
                open_router_port: false,
            },
            notifications: Notifications { popups: Popups::NotInGames, sound: true },
            shortcuts: Shortcuts {
                pause: "Ctrl+Shift+F9".parse().unwrap(),
                swap: "Ctrl+Shift+F8".parse().unwrap(),
                open_beam: "Ctrl+Alt+B".parse().ok(),
                mute_watched: "Ctrl+Shift+M".parse().ok(),
            },
            advanced: Advanced { relay_url: "https://relay.example.org/".into(), video_engine: Engine::Gstreamer },
            state: State { tray_hint_shown: true, share_requests_offered: true },
            remembered: Remembered {
                programs: [(Thing::program("My Editor"), tuned), (Thing::Monitor(2), moving)].into_iter().collect(),
                friend_volumes: [("0123456789abcdef".to_string(), 70)].into(),
                share_requests_blocked: ["fedcba9876543210".to_string()].into(),
            },
        }
    }

    fn put(name: &str, text: &str) {
        let file = Settings::place(name).unwrap();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn is_there(name: &str) -> bool {
        Settings::place(name).unwrap().exists()
    }

    #[test]
    fn every_old_setting_comes_along() {
        let read = |text: &str| Settings::read_all(&translate(text));
        assert_eq!(read(FULL), full());
        assert_eq!(read(""), Settings::default());
        for (text, access) in [
            ("board false\nboard-friends true", Access::Off),
            ("board true\nboard-friends false", Access::Me),
            ("board true\nboard-friends true", Access::Friends),
            // Only a clear yes lets others do something here.
            ("board-friends maybe", Access::Me),
        ] {
            assert_eq!(read(text).soundboard.access, access, "{text}");
        }
        for (text, popups) in [
            ("corner false\ncorner-games true", Popups::Never),
            ("corner true\ncorner-games false", Popups::NotInGames),
            ("corner true\ncorner-games true", Popups::Always),
        ] {
            assert_eq!(read(text).notifications.popups, popups, "{text}");
        }
        for (text, whom) in [("ask true", Asks::Everyone), ("ask false", Asks::Each), ("ask maybe", Asks::Everyone)] {
            assert_eq!(read(text).privacy.join_approval, whom, "{text}");
        }
        for (text, quality) in [("usual on 0", 0), ("usual on 1", 0), ("usual on 2", 1), ("usual on 3", 2)] {
            assert_eq!(read(text).sharing.default_quality, quality, "{text}");
        }
        for nonsense in
            ["upload 7", "voice nothing", "theme pink", "language Klingon", "usual", "usual on 7", "open M", "private"]
        {
            assert_eq!(read(nonsense), Settings::default(), "{nonsense}");
        }
    }

    #[test]
    fn what_moved_to_privacy_comes_along() {
        let settings = Settings::read_all(
            "settingsVersion 2\nfriends.joinApproval never\nadvanced.showBeamInCapture true\n\
            advanced.privateNetwork true\nadvanced.openRouterPort false\n",
        );
        assert_eq!(settings, Settings { privacy: full().privacy, ..Default::default() });
    }

    #[test]
    fn the_old_file_goes_only_once_the_new_version_works() {
        let _own = Own::new();
        put(FILE, FULL);
        assert_eq!(Settings::load(), full());
        assert!(is_there(FILE), "a version that does not start has to leave the old one its settings");
        let new = fs::read_to_string(Settings::file().unwrap()).unwrap();
        assert!(
            new.starts_with("settingsVersion 3\n") && new.lines().all(|l| l.starts_with("settingsVersion") || l.contains('.'))
        );
        Settings::forget_old();
        assert!(!is_there(FILE));
        assert_eq!(Settings::load(), full());
    }

    #[test]
    fn what_the_old_version_changed_after_it_came_back_counts() {
        let _own = Own::new();
        put(FILE, FULL);
        Settings::load();
        std::thread::sleep(Duration::from_millis(50));
        put(FILE, "private true\nupload 5\n");
        let settings = Settings::load();
        assert_eq!((settings.sharing.upload_limit_mbps, settings.sharing.floating_bar), (5, false));
        assert!(settings.privacy.private_network);
    }

    #[test]
    fn the_old_file_stays_if_the_new_one_cannot_be_written() {
        let _own = Own::new();
        put(FILE, FULL);
        let new = Settings::file().unwrap().with_extension("new");
        fs::create_dir(&new).unwrap();
        assert_eq!(Settings::load(), full());
        Settings::forget_old();
        assert!(is_there(FILE));
        fs::remove_dir(new).unwrap();
        assert_eq!(Settings::load(), full());
        Settings::forget_old();
        assert!(!is_there(FILE));
    }

    #[test]
    fn a_clock_that_was_ahead_does_not_bring_the_old_ones_back() {
        let _own = Own::new();
        put(FILE, FULL);
        let old = fs::File::options().write(true).open(Settings::place(FILE).unwrap()).unwrap();
        old.set_modified(std::time::SystemTime::now() + Duration::from_secs(3600)).unwrap();
        drop(old);
        Settings::load();
        Settings::forget_old();
        assert!(!is_there(FILE));
    }
}
