//! Every screen in every state, with made-up people, programs and pictures.
use crate::code;
use crate::live::{
    Crew, Faces, card, explain, show_friends, show_known, show_outcome, show_people, show_profile, show_settings, show_test,
    shrink,
};
use crate::manner::{Manner, Thing, Tune};
use crate::motion::{self, Motion};
use crate::settings::{Profile, Settings};
use crate::*;
use anyhow::{Context, bail};
use beam::gifs::{self, Gif};
use beam::nudge::Hello as Whom;
use beam::speed::Outcome;
use beam::tailscale::Person;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Image, LogicalPosition, Model, ModelRc, SharedPixelBuffer, SharedString, VecModel, Window};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

pub const SCREENS: [&str; 206] = [
    "home",
    "home-empty",
    "home-asks",
    "home-asked",
    "home-asked-narrow",
    "home-offer",
    "home-code",
    "home-wrong",
    "home-friend",
    "home-middle",
    "home-narrow",
    "home-many",
    "home-sharing",
    "home-newer",
    "home-old",
    // Whoever uses this PC.
    "home-profile",
    "home-profile-picture",
    "home-profile-narrow",
    "welcome",
    "welcome-looking",
    "update",
    "update-getting",
    "update-ready",
    "update-failed",
    "update-done",
    "update-needed",
    "update-private",
    "who",
    "who-code",
    "manner",
    "manner-monitor",
    "picker-only",
    "picker-many",
    "picker-monitors",
    "picker-quality",
    "picker-limits",
    "picker-who",
    "picker-small",
    "picker-nothing",
    // Two things in one share.
    "picker-two",
    "picker-adding",
    "picker-more",
    "sharing",
    "sharing-invite",
    "sharing-change",
    "sharing-profile",
    "sharing-viewer",
    "sharing-watch",
    "sharing-asked",
    "sharing-asked-guest",
    "sharing-only",
    "sharing-friends",
    "sharing-both",
    "sharing-both-invite",
    "sharing-both-private",
    "sharing-full",
    "sharing-many",
    "sharing-two",
    "sharing-two-small",
    "sharing-two-change",
    "sharing-chosen",
    "sharing-took-over",
    "paused",
    // The soundboard.
    "sounds-playing",
    "sounds-waiting",
    "sounds-many",
    "sounds-none",
    "sounds-people",
    "sounds-gifts",
    "sounds-small",
    "sounds-add",
    "sounds-trim",
    "sounds-wrong",
    "sounds-added",
    "sounds-bring",
    "now-settings-sounds",
    "bar-sounds",
    "bar-sounds-paused",
    "controls-sounds",
    "controls-sounds-off",
    "controls-sounds-low",
    "bar",
    "bar-two",
    "bar-two-paused",
    "bar-paused",
    "bar-news",
    "bar-back",
    "pair",
    "pair-code",
    "pair-private",
    "pair-looking",
    "pair-number",
    "pair-name",
    "pair-waiting",
    "pair-done",
    "friend",
    "friend-forget",
    "friend-narrow",
    "friend-reached",
    "friend-tested",
    // The test of the connection.
    "test-asking",
    "test-ping",
    "test-running",
    "test-done",
    "test-done-narrow",
    "test-wifi",
    "test-relay",
    "test-refused",
    "test-unanswered",
    "test-busy",
    "test-broke",
    "friend-all",
    "now-friends-private",
    // Who hears of a private share.
    "crew",
    "crew-choose",
    "crew-many",
    "crew-found",
    "crew-none-found",
    "crew-long",
    "crew-away",
    "crew-nobody",
    "crew-off",
    "crew-missing",
    "crew-shut",
    "crew-shut-choose",
    "crew-friends",
    "crew-unasked",
    "crew-free",
    "crew-small",
    "crew-sharing",
    "crew-watched",
    "pair-hello",
    "pair-hello-some",
    "now-not-sharing",
    "question",
    "question-friend",
    "question-show",
    "question-test",
    "question-runs",
    "question-owner",
    "waiting",
    "watching",
    "watching-plain",
    "watching-names",
    "home-keys",
    "watching-trouble",
    "watching-paused",
    // As far as the app has come, without what is still to be built.
    "now-home",
    "now-offer",
    "now-live",
    "now-picker",
    "now-picker-none",
    "now-tune",
    // What is remembered about sound and quality.
    "now-last",
    "now-new",
    "now-usual",
    "now-door",
    "now-sure",
    "now-unasked",
    "now-free",
    "now-instead",
    "now-getting-ready",
    "now-sharing",
    "now-exposed",
    "now-seen",
    "now-notice",
    // Nobody was at this PC for a while.
    "now-back",
    "now-away-long",
    "now-still-paused",
    "now-settings",
    "now-settings-sharing",
    "now-settings-friends",
    "now-settings-privacy",
    "now-settings-shortcuts",
    "now-settings-advanced",
    "now-settings-reset",
    "now-settings-was-reset",
    "now-settings-about",
    "now-settings-found",
    "now-settings-nothing",
    "now-settings-pause",
    "now-settings-pause-off",
    "now-settings-gif",
    "now-settings-known",
    "now-settings-forgotten",
    "now-settings-forgets",
    // As small as the window gets.
    "now-settings-narrow",
    "now-taken",
    "now-private",
    "now-shut",
    "now-let-in",
    "now-public",
    "now-friends-shut",
    "now-looking",
    "now-waiting",
    "now-no-route",
    "now-apart",
    "now-window-gone",
    "now-other",
    "controls",
    "controls-leaving",
    "controls-small",
    "controls-full",
    "controls-two",
    "controls-two-chosen",
    "controls-two-narrow",
];

const CODE: &str = "copper-otter-lantern-walnut-quill";

fn list<T: Clone + 'static>(items: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from_iter(items))
}

fn friends(many: bool, sharing: &str) -> Vec<Friend> {
    let all = ["Anna", "Ben", "Mika", "Oliver-Alexander-from-climbing", "Jo", "Sana", "Theo", "Lu"];
    all.iter().take(if many { 8 } else { 3 }).map(|name| card(name, *name == sharing, false)).collect()
}

/// Friends who can be asked to share, and what became of it.
fn askable(window: &MainWindow) -> Vec<Friend> {
    let say = window.global::<Say>();
    let notes = [
        ("Anna", Askable::Now, say.invoke_ping(false, 17)),
        ("Ben", Askable::Soon, say.invoke_asked(1, "12:38".into())),
        ("Mika", Askable::No, say.invoke_held("12:53".into())),
        ("Oliver-Alexander-from-climbing", Askable::Now, say.invoke_asked(2, "12:38".into())),
        ("Jo", Askable::No, say.invoke_asked_enough(3, "12:53".into())),
    ];
    let notes = notes.into_iter().map(|(name, askable, note)| Friend { askable, note, ..card(name, false, false) });
    notes.chain([Friend { note: say.invoke_ping(true, 240), ..card("Sana", true, true) }, card("Theo", true, false)]).collect()
}

/// A question, as it stands on a page or in the corner.
fn asks(say: &Say, wants: Wants, name: &str, corner: bool) -> Ask {
    let line = match wants {
        Wants::Show => say.invoke_nothing_yet(if corner { "" } else { "12:38" }.into()),
        Wants::Join => say.invoke_paired(),
        Wants::Guest => say.invoke_from_address("203.0.113.24".into()),
        Wants::Test => say.invoke_test_costs(),
        Wants::Runs => say.invoke_seconds_left(8),
    };
    let guest = wants == Wants::Guest;
    Ask {
        id: format!("{wants:?} {name}").into(),
        wants,
        name: name.into(),
        letter: if guest { "?".into() } else { name.chars().take(1).collect::<String>().into() },
        hue: name.len() as i32 % 6,
        line,
        number: if guest { "442 490" } else { "" }.into(),
    }
}

fn set_viewers(window: &MainWindow, count: usize) {
    window.set_viewers(viewers(count));
    window.set_watching(count as i32);
}

/// Closes the gap first, and then takes them out of the list.
fn remove(window: &MainWindow, row: usize) {
    let all = window.get_viewers();
    let Some(mut viewer) = all.row_data(row).filter(|v| !v.leaving) else { return };
    viewer.leaving = true;
    let name = viewer.name.clone();
    all.set_row_data(row, viewer);
    window.set_watching(window.get_watching() - 1);
    slint::Timer::single_shot(Duration::from_millis(250), move || {
        let all = all.as_any().downcast_ref::<VecModel<Viewer>>().expect("made above");
        if let Some(row) = all.iter().position(|v| v.leaving && v.name == name) {
            all.remove(row);
        }
    });
}

/// A test of the connection to Anna, or what came out of it.
fn test(window: &MainWindow, screen: &str) {
    let trial = window.global::<Trial>();
    trial.set_friend("Anna".into());
    trial.set_letter("A".into());
    trial.set_here(matches!(screen, "friend-reached" | "friend-tested") || screen.starts_with("test"));
    trial.set_ping(17);
    if screen.starts_with("test") {
        window.set_page(Page::Test);
    }
    let pings = |usual: u64, jumps: u64| -> Vec<Duration> {
        (0..51).map(|i| Duration::from_millis(usual + i * 7 % 5 + if i % 13 == 9 { jumps } else { 0 })).collect()
    };
    let result = |pings, relayed, there, back| Outcome { pings, relayed, there, back, used: 71_000_000 };
    let (outcome, wifi) = match screen {
        "test-wifi" => (result(pings(38, 130), false, 14_200_000, 52_000_000), true),
        "test-relay" => (result(pings(236, 90), true, 3_100_000, 4_400_000), false),
        _ => (result(pings(16, 11), false, 63_000_000, 78_000_000), false),
    };
    trial.set_relayed(outcome.relayed);
    let now = match screen {
        "test-asking" => Testing::Asking,
        "test-ping" | "test-running" => {
            let (ran, there) = if screen == "test-ping" { (1.2, 0) } else { (4.4, 57_000_000) };
            trial.set_ran(ran);
            trial.set_usual_ping(17);
            trial.set_worst_ping(31);
            show_test(window, there, 0, &outcome.pings[..(ran * 5.0) as usize], there / 3);
            Testing::Running
        }
        "test-refused" => Testing::Refused,
        "test-unanswered" => Testing::Unanswered,
        "test-busy" => Testing::Busy,
        "test-broke" => Testing::Broke,
        "friend-tested" | "test-done" | "test-done-narrow" | "test-wifi" | "test-relay" => {
            show_outcome(window, &outcome, "12:38", wifi);
            Testing::Done
        }
        _ => Testing::None,
    };
    trial.set_now(now);
    if screen == "test-done-narrow" {
        window.window().set_size(slint::LogicalSize::new(760.0, 560.0));
    }
}

/// Two things, of which the first is on show.
fn two(window: &MainWindow, screen: &str) {
    let (both, say) = (window.global::<Both>(), window.global::<Say>());
    let part = |row: usize| {
        let source = window.get_windows().row_data(row).expect("made above");
        Part { name: source.program, picture: source.picture }
    };
    let more = screen == "picker-more";
    both.set_key("Ctrl+Alt+S".into());
    both.set_name("Glider".into());
    both.set_more(more);
    window.set_instead(more);
    match screen {
        "picker-two" | "picker-adding" => {
            both.set_first(part(0));
            both.set_adding(screen == "picker-adding");
            if screen == "picker-two" {
                both.set_next(part(1));
                both.set_second(1);
            }
        }
        "picker-more" => {
            let mut first = window.get_windows().row_data(0).expect("made above");
            first.taken = 1;
            // A list of its own, because the other one is for all windows.
            window.set_windows(list([first].into_iter().chain(window.get_windows().iter().skip(1))));
            window.set_chosen(1);
        }
        s if s.starts_with("sharing") => {
            both.set_there(screen != "sharing-took-over");
            both.set_other(part(1));
            both.set_who(say.invoke_watch_other(0, "".into()));
            if screen == "sharing-took-over" {
                both.set_note(say.invoke_friends_see("Glider".into()));
            }
            if screen == "sharing-chosen" {
                both.set_choose(true);
                both.set_who(say.invoke_watch_other(1, "Anna".into()));
                both.set_note(say.invoke_calmer("Browser".into()));
                let first = window.get_viewers().row_data(0).expect("made above");
                let about = say.invoke_sees("Browser".into(), "".into());
                window.set_viewers(list([Viewer { about, ..first }, window.get_viewers().row_data(1).expect("made above")]));
            }
            if screen == "sharing-two-small" {
                window.window().set_size(slint::LogicalSize::new(760.0, 560.0));
            }
        }
        _ => {}
    }
    let weak = window.as_weak();
    both.on_begin(move |on| weak.unwrap().global::<Both>().set_adding(on));
}

/// So many sounds, of which the first four come with beam.
fn sounds(board: &Board, count: usize) -> ModelRc<Sound> {
    let more =
        [("🔔", "Door bell"), ("🦆", "Quack"), ("🚨", "Alarm"), ("🐐", "A goat that is not amused"), ("🎻", "Tiny violin")];
    let starters =
        beam::clip::Starter::ALL.into_iter().enumerate().map(|(n, s)| (s.sign().into(), board.invoke_starter(n as i32)));
    let all = starters.chain(more.into_iter().map(|(sign, name)| (sign.into(), name.into()))).take(count).enumerate();
    list(all.map(|(n, (sign, name))| {
        let has = n < 2 || n == 4;
        let keys = if has { format!("Ctrl+Alt+{}", n + 1).into() } else { SharedString::default() };
        Sound {
            id: n as i32,
            sign,
            name,
            keys,
            cap: if has { (n + 1).to_string().into() } else { "".into() },
            ..Default::default()
        }
    }))
}

/// A soundboard in one of its states. The one of a friend, if somebody `watches`.
fn board(board: &Board, screen: &str, watches: bool) {
    let friend = |id, sign: &str, name: &str, by: &str| Sound {
        id,
        sign: sign.into(),
        name: name.into(),
        by: by.into(),
        ..Default::default()
    };
    board.set_on(true);
    board.set_all(sounds(board, 4));
    board.set_act(if watches { "".into() } else { board.invoke_no_keys_yet() });
    match screen {
        "sounds-playing" | "bar-sounds" | "sounds-people" | "controls-sounds" | "sounds-small" => {
            board.set_now(1);
            board.set_ours(!watches);
            board.set_rests(true);
            board.set_along(0.4);
            board.set_sign("👏".into());
            board.set_line(format!("Applause, {}", board.invoke_by("Anna".into())).into());
            board.set_act(board.invoke_stop_them("Anna".into()));
        }
        "sounds-waiting" | "controls-sounds-low" => {
            board.set_waits(true);
            board.set_rests(true);
            board.set_along(0.3);
            board.set_line(board.invoke_again_in(3));
            board.set_act("".into());
        }
        "bar-sounds-paused" => {
            board.set_rests(true);
            board.set_line(board.invoke_wait_for_you());
            board.set_act("".into());
        }
        "sounds-none" => board.set_all(list([])),
        _ => {}
    }
    if matches!(screen, "sounds-many" | "bar-sounds" | "sounds-small") {
        board.set_all(sounds(board, 9));
    }
    if matches!(screen, "sounds-gifts" | "bar-sounds" | "sounds-many") {
        board.set_fresh(2);
        board.set_fresh_line(board.invoke_fresh_from(2, "".into(), "".into()));
    }
    if matches!(screen, "sounds-people" | "sounds-gifts" | "sounds-small") {
        board.set_view(View::People);
        let someone = |id: &str, name: &str, hue, plays| Listener {
            id: id.into(),
            name: name.into(),
            letter: name[..1].into(),
            hue,
            hears: true,
            plays,
        };
        board.set_listeners(list([
            someone("1", "Anna", 3, true),
            someone("2", "Tom", 2, true),
            someone("3", "Viewer 3", 1, false),
        ]));
        board.set_all_play(false);
        let played = |sign: &str, name: &str, who: &str, minutes, id: &str| Played {
            sign: sign.into(),
            name: name.into(),
            about: board.invoke_by(who.into()),
            ago: board.invoke_ago(minutes),
            id: id.into(),
            who: who.into(),
        };
        board.set_played(list([played("👏", "Applause", "Anna", 0, "1"), played("🥁", "Drum roll", "", 1, "")]));
    }
    if screen == "sounds-gifts" {
        let other = Sound { other: true, heard: true, ..friend(11, "🐸", "Ribbit", "Tom") };
        let note = board.invoke_can_play_it("Anna".into(), "Meow".into());
        let done = Sound { note, ..friend(12, "🐱", "Meow", "Anna") };
        board.set_gifts(list([friend(10, "🎻", "Boing", "Anna"), other, done]));
    }
    if watches {
        board.set_host("Sam".into());
        board.set_plays(screen != "controls-sounds-off");
        board.set_brings(true);
        board.set_volume(0.6);
        if screen == "controls-sounds" {
            let waits = Sound { waits: true, ..friend(10, "🔔", "Door bell", "") };
            let mut all = vec![waits];
            all.extend(sounds(board, 4).iter().map(|sound| Sound { cap: "".into(), ..sound }));
            board.set_all(list(all));
            board.set_line(board.invoke_played_by("Applause".into(), "Anna".into()));
        }
        if screen == "controls-sounds-off" {
            board.set_line(board.invoke_switched_off("Sam".into()));
        }
    }
}

/// A sound that is being made.
fn maker(window: &MainWindow, screen: &str) {
    let maker = window.global::<Maker>();
    maker.set_all_signs(list(beam::clip::SIGNS.map(SharedString::from)));
    maker.set_file("door-bell.wav".into());
    maker.set_name("Door bell".into());
    maker.set_length(12.0);
    maker.set_from(1.5);
    maker.set_to(9.0);
    let loud =
        |n: i32| if (20..60).contains(&n) { (1.0 - (n - 20) as f32 / 40.0) * (0.6 + 0.4 * (n as f32).sin().abs()) } else { 0.02 };
    maker.set_peaks(list((0..110).map(loud)));
    maker.set_step(match screen {
        "sounds-trim" | "sounds-bring" => Making::Trim,
        "sounds-added" => Making::Done,
        _ => Making::Drop,
    });
    match screen {
        "sounds-trim" => {
            maker.set_signs(true);
            maker.set_keys("Ctrl+Alt+5".into());
            maker.set_at(4.0);
        }
        "sounds-bring" => maker.set_friend("Sam".into()),
        "sounds-wrong" => {
            maker.set_wrong(maker.invoke_too_long());
            maker.set_why(maker.invoke_too_long_more("whole-song.mp3".into(), 3, 42));
        }
        "sounds-added" => {
            maker.set_said(maker.invoke_is_there("Door bell".into()));
            maker.set_more(maker.invoke_plays_it("Ctrl+Alt+5".into()));
        }
        _ => {}
    }
}

fn is_paused(screen: &str) -> bool {
    matches!(screen, "bar-sounds-paused" | "bar-two-paused" | "paused" | "bar-paused" | "now-away-long" | "now-still-paused")
}

/// The GIF from beam.
fn rest() -> Image {
    // Read once, because the tests open many windows.
    thread_local!(static READ: Image = {
        let gif = Gif::new(gifs::own(), true).expect("it is tested");
        Image::from_rgba8(SharedPixelBuffer::clone_from_slice(&gif.rgba, gif.size.0, gif.size.1))
    });
    READ.with(Clone::clone)
}

fn viewers(count: usize) -> ModelRc<Viewer> {
    let all = [
        ("Anna", "Direct", "14 ms", 3),
        ("Viewer 2", "Direct", "31 ms", 3),
        ("Viewer 3", "Relay", "96 ms", 1),
        ("Ben", "Direct", "22 ms", 3),
        ("Oliver-Alexander from the climbing club", "Direct", "48 ms", 2),
        ("Mika", "Direct", "18 ms", 3),
        ("Viewer 7", "Direct", "40 ms", 2),
        ("Sana", "Direct", "27 ms", 3),
    ];
    list(all.into_iter().take(count).enumerate().map(|(n, (name, route, delay, mark))| Viewer {
        id: n.to_string().into(),
        name: name.into(),
        letter: name.chars().find(|c| c.is_ascii_digit()).or(name.chars().next()).unwrap_or('?').to_string().into(),
        hue: n as i32 % 6,
        route: route.into(),
        delay: delay.into(),
        mark,
        ..Default::default()
    }))
}

/// What was chosen for some programs.
fn known(one_gone: bool) -> Vec<(Thing, Manner, bool)> {
    let tune = Tune { fps: 60, longest: Some(2560), mbps: Some(16) };
    vec![
        (Thing::program("Glider"), Manner { quality: 1, ..Default::default() }, false),
        (Thing::program("Browser"), Manner { sound: false, quality: 2, tune: None }, one_gone),
        (Thing::Monitor(1), Manner { tune: Some(tune), ..Default::default() }, false),
    ]
}

fn sources() -> (ModelRc<Source>, ModelRc<Source>, Image) {
    // Drawn once, because the tests open many windows.
    thread_local!(static DRAWN: (ModelRc<Source>, ModelRc<Source>, Image) = draw_sources());
    DRAWN.with(Clone::clone)
}

fn draw_sources() -> (ModelRc<Source>, ModelRc<Source>, Image) {
    // As large as the picture on the page of a share. The tests look at names and not at pictures.
    let (w, h) = if cfg!(test) { (48, 27) } else { (1440, 810) };
    let game = art::game(w, h);
    let window = |name: &str, program: &str, picture: Image| Source {
        id: name.into(),
        name: name.into(),
        program: program.into(),
        picture,
        ..Default::default()
    };
    let monitor = |name: &str, size: &str, picture: Image| Source {
        id: name.into(),
        name: name.into(),
        size: size.into(),
        picture,
        monitor: true,
        ..Default::default()
    };
    let windows = [
        window("Glider over Lake Aru", "Glider", game.clone()),
        window("Cabins for the weekend, 6 results, sorted by distance", "Browser", art::page(w, h)),
        window("notes.txt", "Editor", art::text(w, h, 0xfdfdfb, 0x2b2b2b, 0xb4552d, false)),
        window("main.rs", "Code", art::text(w, h, 0x1c1f26, 0xe3e6ea, 0x7fb4a2, true)),
    ];
    let monitors = [
        monitor("Main monitor", "3440 x 1440, 144 Hz", art::desktop(w, h, false)),
        monitor("Monitor 2", "1920 x 1080, 60 Hz", art::desktop(w, h, true)),
    ];
    (list(windows), list(monitors), game)
}

/// The addresses of a private share, for everyone or for one friend.
fn ways(window: &MainWindow, friend: &str, doors: [Doorway; 2]) -> ModelRc<Way> {
    let say = window.global::<Say>();
    let way = |name, address: &str, door| Way {
        name: if friend.is_empty() { name } else { say.invoke_way_of(friend.into(), name) },
        address: address.into(),
        door,
        theirs: !friend.is_empty(),
    };
    list([
        way(say.invoke_tailscale(), "100.101.102.103:51234", doors[0]),
        way(say.invoke_network("Wi-Fi".into()), "192.168.1.23:51234", doors[1]),
    ])
}

/// Who can join a private share, in all its ways.
fn crew(window: &MainWindow, screen: &str) {
    let person = |(n, name): (usize, &&str)| Person {
        id: n.to_string(),
        name: name.to_string(),
        mine: *name == "Me",
        pcs: vec![([100, 64, 0, n as u8].into(), *name != "Mika" && screen != "crew-away")],
        picture: Some(name.to_string()),
    };
    let names: &[&str] = match screen {
        "crew-many" | "crew-found" | "crew-none-found" | "crew-small" | "crew-shut-choose" => &[
            "Aya",
            "Iris",
            "Jonas",
            "Lena",
            "Maximiliane Oberhauser-Lindqvist",
            "Mika",
            "Noor",
            "Pavel",
            "Sam",
            "Sam Keller",
            "Tom",
            "Me",
        ],
        "crew-long" => &[
            "Maximiliane-Alexandra Oberhauser-Lindqvist",
            "\u{202e}",
            "🦊 fox",
            "名前 太郎",
            "Sam (sam@example.com)",
            "sam (sam@example.org)",
        ],
        "crew-nobody" | "crew-off" | "crew-missing" => &[],
        _ => &["Sam", "Lena", "Tom", "Mika", "Me"],
    };
    let people: Vec<_> = names.iter().enumerate().map(person).collect();
    let only = |ids: &[usize]| Whom::Only(ids.iter().map(|i| i.to_string()).collect());
    let whom = match screen {
        "crew-choose" | "crew-watched" => only(&[0, 1]),
        "crew-many" | "crew-found" | "crew-none-found" | "crew-small" => only(&[0, 1, 2, 8]),
        "crew-long" => only(&[0]),
        "crew-shut-choose" | "pair-hello-some" => only(&[]),
        _ => Whom::Everyone,
    };
    let crowd = match screen {
        "crew-away" => Crowd::AllAway,
        "crew-nobody" => Crowd::Nobody,
        "crew-off" => Crowd::Off,
        "crew-missing" => Crowd::Missing,
        _ => Crowd::Some,
    };
    let search = if screen == "crew-found" {
        "sam"
    } else if screen == "crew-none-found" {
        "zz"
    } else {
        ""
    };
    let hello = window.global::<Hello>();
    hello.set_search(search.into());
    // The others have none, or it did not come.
    let faces = Faces::from_iter([("Sam".to_string(), Some(art::game(128, 128)))]);
    let show = move |window: &MainWindow, whom: &Whom, search: &str| {
        show_people(window, &Crew { crowd, people: &people, whom, search, faces: &faces });
    };
    show(window, &whom, search);
    hello.set_unknown((screen == "crew-friends") as i32);
    hello.set_near(screen == "crew-off");
    hello.set_door(if screen.starts_with("crew-shut") { Doorway::Shut } else { Doorway::Open });
    let (weak, show) = (window.as_weak(), Rc::new(show));
    let whom = Rc::new(std::cell::RefCell::new(whom));
    let again = move || {
        let w = weak.unwrap();
        show(&w, &whom.borrow(), &w.global::<Hello>().get_search());
    };
    // Enough to try it out.
    hello.on_searched(again);
    window.global::<Wish>().set_private(true);
    window.global::<Wish>().set_free(screen.ends_with("-free"));
    window.set_friends_only(screen == "crew-friends");
    window.set_ask(screen != "crew-unasked");
    window.set_page(match screen {
        s if s.starts_with("pair") => Page::Pair,
        "crew-sharing" | "crew-watched" => Page::Sharing,
        _ => Page::Home,
    });
    if screen.starts_with("crew") {
        let live = window.get_page() == Page::Sharing;
        window.global::<Room>().set_panel(if live { Panel::Invite } else { Panel::Who });
    }
    if matches!(screen, "crew-small" | "crew-shut-choose" | "crew-watched" | "crew-shut") {
        window.window().set_size(slint::LogicalSize::new(760.0, 560.0));
    }
    if window.get_page() == Page::Sharing {
        let say = window.global::<Say>();
        let row = |name: &str, hue, is, about| Viewer {
            name: name.into(),
            letter: name.chars().take(1).collect::<String>().into(),
            hue,
            is,
            about,
            mark: 3,
            ..Default::default()
        };
        window.set_live(true);
        window.set_ways(ways(window, "", [Doorway::Open; 2]));
        let first = if screen == "crew-sharing" {
            [row("Sam", 0, Is::Away, say.invoke_not_here()), row("Lena", 1, Is::Away, say.invoke_not_here())]
        } else {
            [
                row("Sam", 0, Is::Watching, say.invoke_watches("14 ms".into())),
                row("Maximiliane Oberhauser-Lindqvist", 1, Is::Asking, say.invoke_wants()),
            ]
        };
        window.set_viewers(list(first.into_iter().chain([row("Tom", 2, Is::Away, say.invoke_not_here())])));
        window.set_watching((screen == "crew-watched") as i32);
    }
}

/// What the quality comes to, for something that is as large as the first monitor.
fn measure(window: &MainWindow) {
    let longest = Some(window.get_tune_longest() as u32).filter(|longest| *longest > 0);
    let mbps = Some(window.get_tune_mbps() as u32).filter(|mbps| *mbps > 0);
    let tune = window.get_tune().then(|| Tune { fps: window.get_tune_fps() as u32, longest, mbps });
    let (limits, format) = Manner { sound: true, quality: window.get_quality() as usize, tune }.plan((3440, 1440));
    window.set_tune_size(format!("{} x {}", format.width, format.height).into());
    window.set_tune_fps(format.fps as i32);
    window.set_tune_longest(limits.longest.unwrap_or(0) as i32);
    window.set_tune_mbps(tune.and_then(|t| t.mbps).unwrap_or(0) as i32);
    window.set_rate((format.bitrate as f64 / 1e6).round() as i32);
}

fn main_window(screen: &str, motion: Motion) -> Result<MainWindow> {
    let window = MainWindow::new()?;
    let (windows, monitors, game) = sources();
    let sharing = if matches!(screen, "home-sharing" | "sharing") { "Mika" } else { "" };
    // Never the name of whoever takes the pictures.
    let profile = Profile { name: "Robin".into(), ..Default::default() };
    show_settings(&window, &Settings { profile, ..Default::default() });
    find::connect(&window);
    shrink(&window);
    window.set_windows(windows);
    window.set_monitors(monitors);
    window.set_tune_fps(120);
    window.set_preview(if screen == "paused" { rest() } else { game });
    window.set_what("Glider over Lake Aru".into());
    window.set_since("12:41".into());
    window.set_code_lines(list(code::lines(CODE).into_iter().map(SharedString::from)));
    window.set_number("442 490".into());
    show_friends(&window, friends(screen == "home-many", sharing));
    set_viewers(&window, 2);
    window.set_remembers(true);
    window.set_friends_only(!screen.starts_with("now"));
    window.on_types(|text| code::types(&text));
    let pals = window.global::<Pals>();
    let open = |panel| window.global::<Room>().set_panel(panel);
    // As if somebody at the side was clicked, in this place there.
    let beside = |place: i32| window.global::<Room>().set_near(52.0 + 50.0 * place as f32);
    match screen {
        "home-empty" => show_friends(&window, Vec::new()),
        "home-asks" => show_friends(&window, askable(&window)),
        "home-offer" => window.set_offers(true),
        "home-asked" | "home-asked-narrow" => {
            let say = window.global::<Say>();
            window.set_asks(list([asks(&say, Wants::Show, "Ben", false), asks(&say, Wants::Show, "Anna", false)]));
            show_friends(&window, askable(&window));
            if screen == "home-asked-narrow" {
                window.window().set_size(slint::LogicalSize::new(760.0, 560.0));
            }
        }
        "home-friend" => {
            show_friends(&window, askable(&window));
            beside(0);
            open(Panel::Friend);
        }
        "home-profile" | "sharing-profile" => open(Panel::Profile),
        "home-profile-picture" => {
            window.global::<Me>().set_picture(crate::art::game(96, 96));
            open(Panel::Profile);
        }
        "home-profile-narrow" => {
            let name = "Oliver-Alexander from the climbing club".to_string();
            show_profile(&window, &Profile { name, colour: 3, own_picture: false });
            window.window().set_size(slint::LogicalSize::new(760.0, 560.0));
        }
        "home-middle" => window.set_chosen(2),
        "home-narrow" => window.window().set_size(slint::LogicalSize::new(760.0, 560.0)),
        "picker-only" => {
            open(Panel::Who);
            window.set_only("Ben".into());
            window.set_only_them(true);
        }
        "home-code" => window.set_code(CODE.into()),
        "home-wrong" => window.set_code("copper-ottre-lantern".into()),
        "picker-many" | "picker-quality" | "picker-limits" | "picker-who" | "picker-small" => {
            let few: Vec<Source> = window.get_windows().iter().collect();
            let names = ["", " 2", " 3"];
            let more = names.iter().flat_map(|n| few.iter().map(move |s| (n, s)));
            window.set_windows(list(more.map(|(n, s)| Source {
                id: format!("{}{n}", s.id).into(),
                name: format!("{}{n}", s.name).into(),
                ..s.clone()
            })));
            match screen {
                "picker-quality" => open(Panel::Manner),
                "picker-limits" => {
                    window.set_tune(true);
                    window.set_tune_longest(1920);
                    window.set_tune_mbps(24);
                    window.global::<Wish>().set_upload(4);
                    measure(&window);
                    open(Panel::Manner);
                }
                "picker-who" => {
                    window.set_friends_only(false);
                    open(Panel::Who);
                }
                "picker-small" => window.window().set_size(slint::LogicalSize::new(760.0, 560.0)),
                _ => {}
            }
        }
        "picker-monitors" => window.set_chosen(4),
        "picker-nothing" => {
            window.set_windows(list([]));
            window.set_chosen(-1);
        }
        "who" => open(Panel::Who),
        "who-code" => {
            open(Panel::Who);
            window.set_friends_only(false);
        }
        "manner" => open(Panel::Manner),
        "manner-monitor" => {
            open(Panel::Manner);
            window.set_chosen(4);
        }
        "waiting" | "now-waiting" => window.set_page(Page::Waiting),
        "now-looking" => {
            window.set_page(Page::Waiting);
            window.set_number("".into());
        }
        "now-offer" => window.set_offer(true),
        "now-live" => {
            window.set_live(true);
            window.set_page(Page::Sharing);
            window.set_friends_only(false);
            set_viewers(&window, 0);
        }
        s if s.starts_with("now-settings") => {
            window.set_page(Page::Settings);
            let wish = window.global::<Wish>();
            wish.set_open("Ctrl+Alt+B".into());
            wish.set_updates(s == "now-settings-about");
            wish.set_newer("0.9.0".into());
            wish.set_version(if s == "now-settings-about" { Version::Newer } else { Version::Unasked });
            if s == "now-settings-narrow" {
                wish.set_mute("Ctrl+Alt+F12".into());
                window.window().set_size(slint::LogicalSize::new(760.0, 560.0));
            }
            wish.set_private(s == "now-settings-reset");
            wish.set_was_reset(s == "now-settings-was-reset");
            wish.set_gif(rest());
            wish.set_away(s != "now-settings-pause-off");
            if s == "now-settings-gif" {
                wish.set_own_gif(true);
                wish.set_gif_note(window.global::<Say>().invoke_gif_too_heavy());
            }
            if matches!(s, "now-settings-known" | "now-settings-forgotten") {
                show_known(&window, &known(s == "now-settings-forgotten"));
            }
            if s == "now-settings-forgets" {
                show_known(&window, &known(false));
                wish.set_all_gone(true);
            }
            wish.set_tab(match s {
                "now-settings-sounds" => 1,
                "now-settings-sharing" | "now-settings-known" | "now-settings-forgotten" | "now-settings-forgets" => 1,
                s if s.starts_with("now-settings-pause") || s == "now-settings-gif" => 1,
                "now-settings-friends" => 2,
                "now-settings-privacy" => 3,
                "now-settings-shortcuts" | "now-settings-narrow" => 4,
                "now-settings-advanced" => 5,
                "now-settings-about" => 6,
                _ => 0,
            });
            wish.set_search(
                match s {
                    "now-settings-found" => "share",
                    "now-settings-pause" | "now-settings-pause-off" => "pause",
                    "now-settings-gif" => "gif",
                    "now-settings-sounds" => "sounds",
                    "now-settings-nothing" => "submarine",
                    "now-settings-reset" | "now-settings-was-reset" => "reset",
                    // Alone on the page.
                    "now-settings-known" | "now-settings-forgotten" | "now-settings-forgets" => "remember my choices",
                    _ => "",
                }
                .into(),
            );
        }
        "now-last" | "now-new" | "now-usual" => {
            open(Panel::Manner);
            window.set_chosen(1);
            window.set_sound(screen == "now-usual");
            window.set_quality(if screen == "now-usual" { 0 } else { 2 });
            window.set_past(match screen {
                "now-last" => Before::Last,
                "now-new" => Before::New,
                _ => Before::Usual,
            });
        }
        "home-newer" => {
            window.global::<Wish>().set_newer("0.9.0".into());
            window.global::<Wish>().set_version(Version::Newer);
        }
        "home-old" | "update-private" => {
            let wish = window.global::<Wish>();
            wish.set_private(true);
            wish.set_age(75);
            if screen == "update-private" {
                window.set_page(Page::Update);
            }
        }
        "update-needed" => {
            window.set_page(Page::Trouble);
            window.set_trouble(Trouble::TheyAreNewer);
        }
        s if s.starts_with("update") => {
            window.set_page(Page::Update);
            let wish = window.global::<Wish>();
            wish.set_newer("0.9.0".into());
            wish.set_version(Version::Newer);
            wish.set_megabytes(66);
            wish.set_got(40);
            wish.set_busy(s == "update-ready");
            wish.set_broke(Broke::Wrong);
            wish.set_stage(match s {
                "update-getting" => Stage::Getting,
                "update-ready" => Stage::Ready,
                "update-failed" => Stage::Failed,
                "update-done" => Stage::Done,
                _ => Stage::None,
            });
        }
        "welcome" | "welcome-looking" => {
            window.set_page(Page::Welcome);
            if screen == "welcome" {
                window.set_able(window.global::<Say>().invoke_able("NVIDIA GeForce RTX 4080".into(), true, true));
            }
        }
        "now-door" | "now-sure" => {
            open(Panel::Who);
            window.set_ask(false);
            window.set_sure(screen == "now-sure");
            window.set_friends_only(false);
        }
        "now-taken" => {
            window.set_page(Page::Settings);
            let wish = window.global::<Wish>();
            wish.set_tab(4);
            wish.set_keys_noted(Keys::Pause);
            wish.set_keys_note(window.global::<Say>().invoke_keys_taken("Ctrl+Shift+F9".into()));
        }
        "now-picker" => {
            show_friends(&window, Vec::new());
        }
        "now-picker-none" => {
            window.set_windows(list([]));
            window.set_search("solitaire".into());
            window.set_chosen(-1);
        }
        s if s.starts_with("crew") || s.contains("hello") => crew(&window, s),
        "now-tune" => {
            open(Panel::Manner);
            window.set_tune(true);
        }
        "now-instead" => {
            window.set_page(Page::Picker);
            window.set_instead(true);
        }
        "now-not-sharing" => {
            window.set_page(Page::Trouble);
            window.set_trouble(Trouble::NotSharing);
            window.set_trouble_detail("Anna".into());
        }
        s if s.starts_with("friend") => {
            window.set_page(Page::Friend);
            pals.set_friend("Anna".into());
            pals.set_name("Anna".into());
            pals.set_ask(s == "friend-forget");
            pals.set_private(s == "friend-forget");
            pals.set_forgetting(s == "friend-forget");
            window.global::<Wish>().set_join(if s == "friend-all" { 0 } else { 1 });
            window.global::<Wish>().set_asks(s == "friend-narrow");
            if s == "friend-narrow" {
                window.window().set_size(slint::LogicalSize::new(760.0, 560.0));
            }
            test(&window, s);
        }
        s if s.starts_with("test") => test(&window, s),
        s if s.starts_with("pair") => {
            window.set_page(Page::Pair);
            pals.set_lines(list(code::lines(CODE).into_iter().map(SharedString::from)));
            pals.set_number("442 490".into());
            pals.set_step(match s {
                "pair-code" | "pair-private" => Step::Inviting,
                "pair-looking" => Step::Joining,
                "pair-number" => Step::Number,
                "pair-name" => Step::Name,
                "pair-waiting" => Step::Agreeing,
                "pair-done" => Step::Done,
                _ => Step::Start,
            });
            match s {
                "pair-private" => pals.set_ways(ways(&window, "", [Doorway::Open, Doorway::Shut])),
                "pair-name" => pals.set_name_note(window.global::<Say>().invoke_name_taken()),
                "pair-done" => pals.set_name("Anna".into()),
                _ => {}
            }
        }
        "now-apart" => {
            window.set_page(Page::Trouble);
            window.set_trouble(Trouble::TailscaleApart);
        }
        "now-no-route" | "now-window-gone" | "now-other" => {
            window.set_page(Page::Trouble);
            window.set_trouble(match screen {
                "now-no-route" => Trouble::NoRoute,
                "now-window-gone" => Trouble::WindowGone,
                _ => Trouble::Other,
            });
            window.set_trouble_detail("The graphics driver was restarted while beam was using it. (0x887A0005)".into());
        }
        _ => {}
    }
    let shares = [
        "now-getting-ready",
        "now-sharing",
        "now-unasked",
        "now-free",
        "now-exposed",
        "now-seen",
        "now-private",
        "now-shut",
        "now-let-in",
        "now-public",
        "now-friends-private",
        "now-friends-shut",
        "now-notice",
        "now-back",
        "now-away-long",
        "now-still-paused",
    ];
    if shares.contains(&screen) {
        window.set_page(Page::Sharing);
        window.set_live(true);
        window.set_open(screen != "now-getting-ready");
        window.set_unasked(screen == "now-unasked");
        window.global::<Wish>().set_free(screen == "now-free");
        window.set_exposed(screen == "now-exposed");
        window.set_seen(screen == "now-seen");
        window.set_friends_only(screen.starts_with("now-friends"));
        if matches!(screen, "now-private" | "now-shut" | "now-let-in" | "now-public" | "now-friends-shut") {
            open(Panel::Invite);
        }
        match screen {
            "now-private" => window.set_ways(ways(&window, "", [Doorway::Open; 2])),
            "now-shut" => {
                window.window().set_size(slint::LogicalSize::new(760.0, 560.0));
                window.set_ways(ways(&window, "", [Doorway::HalfShut, Doorway::Shut]));
            }
            "now-let-in" => {
                window.global::<Gate>().set_asked(Asked::Done);
                window.set_ways(ways(&window, "", [Doorway::Open; 2]));
            }
            "now-public" => window.set_ways(ways(&window, "", [Doorway::Open, Doorway::Public])),
            "now-friends-private" => window.set_ways(ways(&window, "Anna", [Doorway::Open; 2])),
            "now-friends-shut" => window.set_ways(ways(&window, "Anna", [Doorway::HalfShut, Doorway::Shut])),
            _ => {}
        }
        window.set_notice(if screen == "now-notice" { Notice::SlowRoute } else { Notice::None });
        let (returned, minutes) = match screen {
            "now-back" => (Returned::GoesOn, 4),
            "now-away-long" => (Returned::Waits, 540),
            "now-still-paused" => (Returned::Stays, 4),
            _ => (Returned::None, 0),
        };
        window.set_returned(returned);
        window.set_gone(minutes);
        if is_paused(screen) {
            window.set_preview(rest());
        }
        if screen == "now-still-paused" {
            window.window().set_size(slint::LogicalSize::new(760.0, 560.0));
        }
        set_viewers(&window, if screen == "now-notice" { 3 } else { (returned != Returned::None) as usize });
    }
    if screen.starts_with("sharing") || screen == "paused" {
        window.set_page(Page::Sharing);
        window.set_friends_only(matches!(screen, "sharing-friends" | "sharing-asked" | "sharing-only"));
        match screen {
            "sharing" => set_viewers(&window, 2),
            "sharing-invite" => open(Panel::Invite),
            "sharing-both" | "sharing-both-invite" | "sharing-both-private" => {
                window.set_friends_too(true);
                set_viewers(&window, 0);
                if screen != "sharing-both" {
                    open(Panel::Invite);
                }
                if screen == "sharing-both-private" {
                    let all = ["", "Anna"].map(|friend| ways(&window, friend, [Doorway::Open; 2]));
                    window.set_ways(list(all.iter().flat_map(|some| some.iter())));
                }
            }
            "sharing-change" => open(Panel::Change),
            "sharing-watch" => {
                beside(3);
                open(Panel::Code);
            }
            "sharing-viewer" => {
                window.global::<Room>().set_whom("1".into());
                window.global::<Room>().set_place(1);
                beside(1);
                open(Panel::Friend);
            }
            "sharing-asked" => window.set_asks(list([asks(&window.global::<Say>(), Wants::Join, "Ben", false)])),
            "sharing-asked-guest" => window.set_asks(list([asks(&window.global::<Say>(), Wants::Guest, "", false)])),
            "sharing-only" => {
                window.set_only("Ben".into());
                window.set_only_them(true);
                set_viewers(&window, 1);
            }
            "sharing-full" => {
                window.set_code_hidden(true);
                window.set_notice(Notice::Complete);
                set_viewers(&window, 4);
            }
            "sharing-many" => {
                window.set_code_hidden(true);
                window.set_expected(8);
                set_viewers(&window, 8);
            }
            _ => {}
        }
    }
    if screen.starts_with("sounds") {
        let page = if matches!(screen, "sounds-bring" | "sounds-added") { Page::Sound } else { Page::Sharing };
        window.set_page(page);
        if page == Page::Sharing {
            open(Panel::Sounds);
        }
        window.set_friends_only(false);
        maker(&window, screen);
        if screen == "sounds-small" {
            window.window().set_size(slint::LogicalSize::new(760.0, 560.0));
        }
    }
    let sounds = window.global::<Board>();
    board(&sounds, screen, false);
    if matches!(screen, "sounds-add" | "sounds-trim" | "sounds-wrong") {
        sounds.set_view(View::Add);
    }
    if screen == "now-settings-sounds" {
        let mine = self::sounds(&sounds, 5);
        let gone = Sound { note: sounds.invoke_is_gone("Drum roll".into()), ..mine.row_data(2).expect("made above") };
        mine.set_row_data(2, gone);
        sounds.set_mine(mine);
        let theirs = Sound { id: 20, sign: "🎻".into(), name: "Boing".into(), by: "Anna".into(), ..Default::default() };
        sounds.set_allowed(list([theirs]));
    }
    if screen == "sharing-two-change" {
        open(Panel::Change);
    }
    if matches!(screen, "picker-two" | "picker-adding" | "picker-more" | "sharing-chosen" | "sharing-took-over")
        || screen.starts_with("sharing-two")
    {
        window.set_page(match screen {
            "picker-two" | "picker-adding" => Page::Home,
            "picker-more" => Page::Picker,
            _ => Page::Sharing,
        });
        two(&window, screen);
    }
    window.set_open_windows(if screen == "now-picker-none" { 4 } else { window.get_windows().row_count() as i32 });
    window.set_live(window.get_page() == Page::Sharing);
    explain(&window, &window.get_code(), None, false);

    // Enough behind the buttons to walk through it.
    let on = |act: fn(&MainWindow)| {
        let weak = window.as_weak();
        move || {
            if let Some(window) = weak.upgrade() {
                act(&window)
            }
        }
    };
    window.on_go(on(|w| {
        set_viewers(w, 1);
        // Somebody else comes while one looks at it.
        let weak = w.as_weak();
        slint::Timer::single_shot(Duration::from_secs(2), move || {
            let Some(w) = weak.upgrade().filter(|w| w.get_page() == Page::Sharing && w.get_viewers().row_count() == 1) else {
                return;
            };
            let all = w.get_viewers();
            all.as_any().downcast_ref::<VecModel<Viewer>>().expect("made above").extend(viewers(2).iter().skip(1));
            w.set_watching(w.get_watching() + 1);
        });
        w.set_live(true);
        w.set_page(Page::Sharing);
    }));
    window.on_weigh(on(measure));
    let weak = window.as_weak();
    window.on_aim(move |fps, longest| {
        let window = weak.unwrap();
        window.set_tune(true);
        window.set_tune_fps(fps);
        window.set_tune_longest(longest);
        measure(&window);
    });
    window.on_join(on(|w| w.set_page(Page::Waiting)));
    window.on_cancel(on(|w| w.set_page(Page::Home)));
    window.on_help(|_| ());
    window.on_copy(on(|w| w.set_copied(true)));
    window.on_pause(on(|w| w.global::<Theme>().set_paused(!w.global::<Theme>().get_paused())));
    window.on_stop(on(|w| {
        w.global::<Theme>().set_paused(false);
        w.set_copied(false);
        w.set_live(false);
        w.set_page(Page::Home);
    }));
    let weak = window.as_weak();
    window.on_remove(move |row| remove(&weak.unwrap(), row as usize));
    let weak = window.as_weak();
    window.on_code_edited(move |text| explain(&weak.unwrap(), &text, None, false));
    let open: std::rc::Rc<std::cell::RefCell<Option<WatchWindow>>> = Default::default();
    window.on_watch(move |name| {
        if let Ok(watch) = watch_window("watching") {
            watch.set_who(name);
            watch.set_hides(true);
            motion.allow(&watch, &Rc::new(Some(false).into()), |_| false);
            _ = watch.show();
            *open.borrow_mut() = Some(watch);
        }
    });
    Ok(window)
}

fn route(relayed: bool) -> beam::net::Route {
    beam::net::Route { id: "0".into(), relayed, rtt: Duration::from_millis(14), sent: 0, lost: 0 }
}

fn split_unit(text: &str) -> (SharedString, SharedString) {
    match text.rsplit_once(' ') {
        Some((value, unit)) => (value.into(), unit.into()),
        None => (text.into(), SharedString::new()),
    }
}

fn video_stats(stats: &beam::engine::Stats) -> VideoStats {
    let (size_w, size_h) = match stats.size.split_once(" × ") {
        Some((w, h)) => (w.into(), h.into()),
        None => (stats.size.clone().into(), SharedString::new()),
    };
    let (fps_value, fps_unit) = split_unit(&stats.fps);
    let (delay_value, delay_unit) = split_unit(&stats.delay);
    let (rate_value, rate_unit) = split_unit(&stats.rate);
    let route_state = match stats.relayed {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    let delay_level = match stats.delay_ms {
        Some(ms) if ms > 250 => 2,
        Some(ms) if ms > 100 => 1,
        _ => 0,
    };
    VideoStats {
        size_w,
        size_h,
        fps_value,
        fps_unit,
        before: stats.before.clone().into(),
        route_state,
        route: stats.route.clone().into(),
        delay_value,
        delay_unit,
        delay_level,
        rate_value,
        rate_unit,
    }
}

fn watch_window(screen: &str) -> Result<WatchWindow> {
    let window = WatchWindow::new()?;
    let (w, h) = if cfg!(test) { (86, 36) } else { (1720, 720) };
    window.set_picture(art::game(w, h));
    window.set_who("Anna".into());
    let figures = beam::event::Figures { size: (3440, 1440), mbps: 31.2, route: Some(route(false)), buffer: 29 };
    let stats = crate::live::stats(&window.global::<Say>(), &figures, 120, None);
    window.set_figures(video_stats(&stats));
    match screen {
        "watching-plain" => window.set_controls(false),
        "watching-trouble" => {
            window.set_controls(false);
            window.set_trouble("Anna's upload is slow, so the picture is smaller for now".into());
        }
        "watching-paused" => window.set_paused(true),
        _ => window.set_show_figures(true),
    }
    let weak = window.as_weak();
    window.on_leave(move || _ = weak.unwrap().hide());
    let weak = window.as_weak();
    window.on_fullscreen(move || {
        let window = weak.unwrap();
        window.window().set_fullscreen(!window.window().is_fullscreen());
    });
    Ok(window)
}

fn bar_window(screen: &str) -> Result<BarWindow> {
    let window = BarWindow::new()?;
    let say = window.global::<Say>();
    match screen {
        "bar-back" => window.set_news(say.invoke_returned_short(Returned::GoesOn, 4)),
        "bar-news" => window.set_news(say.invoke_came("Oliver-…".into())),
        "bar-two" | "bar-two-paused" => {
            window.set_wide(true);
            window.global::<Both>().set_there(true);
            window.global::<Both>().set_name("Browser".into());
        }
        _ => {}
    }
    window.set_viewers(3);
    board(&window.global::<Board>(), screen, false);
    window.set_tray(screen.starts_with("bar-sounds"));
    Ok(window)
}

fn controls_window(screen: &str) -> Result<ControlsWindow> {
    let window = ControlsWindow::new()?;
    if screen.starts_with("controls-two") {
        let both = window.global::<Both>();
        both.set_offered(list([window.global::<Say>().invoke_pick_of("Sam".into()), "Glider".into(), "Browser".into()]));
        both.set_other(Part { name: "Browser".into(), ..Default::default() });
        both.set_picked((screen == "controls-two-chosen") as i32 * 2);
    }
    if screen == "controls-two-narrow" {
        window.window().set_size(slint::LogicalSize::new(720.0, 128.0));
    }
    if screen.starts_with("controls-sounds") {
        board(&window.global::<Board>(), screen, true);
        window.set_tray(true);
        window.set_room(if screen == "controls-sounds-low" { 300.0 } else { 720.0 });
    }
    window.set_who(window.global::<Say>().invoke_screen());
    window.set_leaving(screen == "controls-leaving");
    window.set_small(screen == "controls-small");
    window.set_full(screen == "controls-full");
    window.set_shown(true);
    Ok(window)
}

/// Walks through the app by itself and measures how evenly it moves.
pub fn frames() -> Result<()> {
    let window = main_window("home", Motion::Always)?;
    let weak = window.as_weak();
    motion::measure(&window, 48, move |turn| {
        let w = weak.unwrap();
        let wish = w.global::<Wish>();
        match turn % 16 {
            0 => w.set_chosen((w.get_chosen() + 1) % 4),
            1 => w.global::<Room>().set_panel(if turn < 16 { Panel::Manner } else { Panel::Who }),
            2 => {
                w.global::<Room>().set_panel(Panel::None);
                w.invoke_go();
            }
            3 | 4 => w.invoke_pause(),
            5 => set_viewers(&w, 4),
            6 => remove(&w, 1),
            7 => w.invoke_stop(),
            8 => w.set_page(Page::Settings),
            9 | 10 => wish.set_tab((wish.get_tab() + 1) % 7),
            11 => wish.set_search("share".into()),
            12 => w.set_page(Page::Home),
            13 => w.set_chosen((w.get_chosen() + 1) % 4),
            14 => w.global::<Room>().set_panel(Panel::Manner),
            _ => w.global::<Room>().set_panel(Panel::None),
        }
    })
}

pub fn run(language: &str, screen: &str, dark: bool, motion: Motion, picture: Option<PathBuf>) -> Result<()> {
    if !SCREENS.contains(&screen) {
        bail!("no such screen, see --demo list");
    }
    // Slint knows of the languages once there is a window.
    let _first = MainWindow::new()?;
    slint::select_bundled_translation(language)?;
    let taken = show(screen, dark, motion, picture.is_some())?;
    taken.zip(picture).map_or(Ok(()), |(taken, path)| save(&taken, &path))
}

/// Writes pictures of several screens into a folder, or of all. That takes a tenth of the time of one start for each.
pub fn pictures(languages: &[String], screens: &[String], dark: bool, folder: &Path) -> Result<()> {
    let all = screens.is_empty() || screens == ["all"];
    let screens = if all { SCREENS.to_vec() } else { screens.iter().map(|s| &s[..]).collect() };
    if let Some(wrong) = screens.iter().find(|s| !SCREENS.contains(s)) {
        bail!("no such screen: {wrong}, see --demo list");
    }
    std::fs::create_dir_all(folder)?;
    let _first = MainWindow::new()?;
    let mut files = Vec::new();
    for language in languages {
        slint::select_bundled_translation(language)?;
        for screen in &screens {
            let name = [*screen, &language[..], if dark { "" } else { "light" }];
            let name = name.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-");
            let path = folder.join(name + ".png");
            let taken = show(screen, dark, Motion::Always, true)?.context("no picture")?;
            // Packing one takes as long as the next picture.
            files.push(std::thread::spawn(move || save(&taken, &path)));
        }
    }
    files.into_iter().try_for_each(|file| file.join().expect("saving a picture"))
}

type Picture = SharedPixelBuffer<slint::Rgba8Pixel>;

fn show(screen: &str, dark: bool, motion: Motion, picture: bool) -> Result<Option<Picture>> {
    // Each window has a theme of its own.
    macro_rules! show {
        ($window:expr, $calm:expr) => {{
            let window = $window;
            // Pictures show how things look once they have come to rest.
            if !picture {
                motion.allow(&window, &Rc::new(Some(!dark).into()), $calm);
            }
            window.global::<Theme>().set_dark(dark);
            window.global::<Theme>().set_paused(is_paused(screen));
            finish(screen, &window, picture)
        }};
    }
    match screen {
        s if s.starts_with("bar") => show!(bar_window(s)?, |_| true),
        "question" | "question-friend" | "question-show" | "question-owner" | "question-test" | "question-runs" => {
            let window = QuestionWindow::new()?;
            let say = window.global::<Say>();
            window.set_ask(match screen {
                "question-friend" => asks(&say, Wants::Join, "Anna", true),
                "question-show" => asks(&say, Wants::Show, "Ben", true),
                "question-test" => asks(&say, Wants::Test, "Ben", true),
                "question-runs" => asks(&say, Wants::Runs, "Ben", true),
                "question-owner" => {
                    let line = say.invoke_from_owner("Maximiliane Oberhauser-Lindqvist".into());
                    Ask { line, ..asks(&say, Wants::Guest, "", true) }
                }
                _ => asks(&say, Wants::Guest, "", true),
            });
            window.set_left(41);
            show!(window, |_| true)
        }
        s if s.starts_with("controls") => show!(controls_window(s)?, |_| false),
        s if s.starts_with("watching") => {
            let window = watch_window(s)?;
            window.set_hides(!picture && s == "watching");
            show!(window, |_| false)
        }
        s => show!(main_window(s, motion)?, |w| w.get_page() == Page::Sharing),
    }
}

fn finish(screen: &str, window: &(impl ComponentHandle + 'static), picture: bool) -> Result<Option<Picture>> {
    if !picture {
        window.run()?;
        return Ok(None);
    }
    window.show()?;
    let screen = screen.to_owned();
    let result = std::rc::Rc::new(std::cell::RefCell::new(None));
    let done = result.clone();
    let weak = window.as_weak();
    // Nothing moves in a picture, so it is taken as soon as the window is at rest. Some things turn for ever, and
    // for those half a second is enough.
    let (timer, mut turns, mut used) = (slint::Timer::default(), 0, false);
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(10), move || {
        let Some(window) = weak.upgrade() else { return };
        let window = window.window();
        turns += 1;
        if turns % 2 != 0 || (window.has_active_animations() && turns < 50) {
            return;
        }
        // What only shows up while somebody uses it.
        if !std::mem::replace(&mut used, true) && use_it(window, &screen) {
            return;
        }
        *done.borrow_mut() = Some(window.take_snapshot());
        _ = slint::quit_event_loop();
    });
    slint::run_event_loop_until_quit()?;
    window.hide()?;
    Ok(Some(result.take().context("no picture")??))
}

/// Moves the mouse or presses keys, on those screens that are about that.
fn use_it(window: &Window, screen: &str) -> bool {
    let send = |event| _ = window.dispatch_event_with_result(event);
    match screen {
        "watching-names" => send(WindowEvent::PointerMoved { position: LogicalPosition::new(988.0, 406.0) }),
        "home-keys" => {
            for _ in 0..2 {
                send(WindowEvent::KeyPressed { text: Key::Tab.into() });
                send(WindowEvent::KeyReleased { text: Key::Tab.into() });
            }
        }
        _ => return false,
    }
    true
}

fn save(picture: &Picture, path: &Path) -> Result<()> {
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), picture.width(), picture.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header()?.write_image_data(picture.as_bytes())?;
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use i_slint_backend_testing::{AccessibleRole, ElementRoot, init_no_event_loop};
    use slint::platform::PointerEventButton;
    use std::cell::RefCell;

    fn press(window: &Window, key: impl Into<SharedString>) {
        let text = key.into();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }

    pub fn started(window: &Window, width: f32, height: f32) {
        window.dispatch_event(WindowEvent::Resized { size: slint::LogicalSize::new(width, height) });
        window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    }

    /// Moves the mouse there and clicks, as a hand does.
    pub fn click(window: &Window, position: LogicalPosition) {
        let button = PointerEventButton::Left;
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    }

    /// The middle of everything that can be clicked, with its name.
    pub fn targets(root: &impl ElementRoot) -> Vec<(String, LogicalPosition)> {
        use AccessibleRole::*;
        let all = root.root_element().query_descendants().find_all().into_iter();
        all.filter(|e| matches!(e.accessible_role(), Some(Button | Checkbox | RadioButton | Slider | Tab)))
            .map(|e| {
                let (corner, size) = (e.absolute_position(), e.size());
                let middle = LogicalPosition::new(corner.x + size.width / 2.0, corner.y + size.height / 2.0);
                (e.accessible_label().unwrap_or_default().into(), middle)
            })
            .collect()
    }

    /// What `key` does after 0, 1, 2... times Tab. Each time in a new window.
    fn reach(screen: &str, key: Key, tabs: usize) -> Vec<String> {
        outcomes(screen, 660.0, tabs, |window, tab| {
            for _ in 0..tab {
                press(window.window(), Key::Tab);
            }
            press(window.window(), key);
        })
    }

    /// What a click on each thing does. Each time in a new window, high enough for all of it.
    fn clicks(screen: &str) -> Vec<String> {
        let window = main_window(screen, Motion::Never).unwrap();
        started(window.window(), 920.0, 3600.0);
        outcomes(screen, 3600.0, targets(&window).len(), |window, i| click(window.window(), targets(window)[i].1))
    }

    fn outcomes(screen: &str, height: f32, times: usize, act: impl Fn(&MainWindow, usize)) -> Vec<String> {
        let mut done = Vec::new();
        for time in 0..times {
            let window = main_window(screen, Motion::Never).unwrap();
            started(window.window(), 920.0, height);
            let said = Rc::new(RefCell::new(String::new()));
            macro_rules! note {
                ($on:ident, $what:expr) => {{
                    let said = said.clone();
                    window.$on(move || *said.borrow_mut() = $what.into());
                }};
            }
            note!(on_go, "go");
            note!(on_join, "join");
            note!(on_pause, "pause");
            note!(on_stop, "stop");
            note!(on_shrink, "shrink");
            note!(on_mind, "mind");
            let away = said.clone();
            window.on_remove(move |_| *away.borrow_mut() = "send away".into());
            let helped = said.clone();
            window.on_help(move |way| *helped.borrow_mut() = format!("help {way:?}"));
            let chosen = said.clone();
            let weak = window.as_weak();
            window.global::<Wish>().on_chosen(move || {
                let window = weak.unwrap();
                let wish = window.global::<Wish>();
                let on = [
                    ("visible", wish.get_visible()),
                    ("bar", wish.get_bar()),
                    ("private", wish.get_private()),
                    ("no ports", !wish.get_ports()),
                    ("decides for each", wish.get_join() == 1),
                    ("without asking", wish.get_join() == 2),
                    ("tell", wish.get_tell()),
                    ("hear", wish.get_hear()),
                    ("asks", wish.get_asks()),
                    ("no corner", wish.get_popups() == 2),
                    ("corner sound", wish.get_corner_sound()),
                    ("not in games", wish.get_popups() == 1),
                    ("friends choose", wish.get_choose()),
                    ("start", wish.get_start()),
                    ("updates", wish.get_updates()),
                    ("quits", !wish.get_tray()),
                    ("goes on when away", !wish.get_away()),
                    ("forgets everything new", !wish.get_remember()),
                    ("usually silent", !wish.get_usual_sound()),
                    ("no board", wish.get_board_access() == 0),
                    ("friends play nothing", wish.get_board_access() == 1),
                    ("deaf", !wish.get_hear_board()),
                    ("updates off", !wish.get_updates() && wish.get_tab() == 6),
                ];
                let one = [
                    ("upload", wish.get_upload()),
                    ("usual", wish.get_usual_quality()),
                    ("voice", wish.get_voice()),
                    ("theme", wish.get_theme()),
                    ("language", wish.get_language()),
                    ("engine", wish.get_engine()),
                ];
                let one = one.iter().filter(|(_, n)| *n > 0).map(|(name, n)| format!("{name} {n}"));
                let on = on.iter().filter(|(_, on)| *on).map(|(name, _)| name.to_string());
                *chosen.borrow_mut() = on.chain(one).collect::<Vec<_>>().join(", ");
            });
            note_listening(&window, &said);
            note_friends(&window, &said);
            note_two(&window, &said);
            note_sounds(&window, &said);
            // Some answers wait until they can have been meant.
            for _ in 0..8 {
                targets(&window);
                i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100));
            }
            let watched = said.clone();
            window.on_watch(move |name| *watched.borrow_mut() = format!("watch {name}"));
            let before =
                (window.get_page(), window.get_chosen(), window.get_friends_only(), window.get_sound(), window.get_copied());
            let (asks, sure) = (window.get_ask(), window.get_sure());
            let (view, friends) = (window.global::<Board>().get_view(), window.global::<Board>().get_friends_play());
            let (panel, whom) = (window.global::<Room>().get_panel(), window.global::<Room>().get_whom());
            let place = |window: &MainWindow| (window.global::<Wish>().get_tab(), window.global::<Wish>().get_search());
            let was = place(&window);
            act(&window, time);
            if place(&window) != was {
                *said.borrow_mut() = format!("tab {}", place(&window).0);
            }
            let doors = [(sure != window.get_sure(), "sure", !sure), (asks != window.get_ask(), "asks", !asks)];
            let doors: Vec<String> = doors.iter().filter(|d| d.0).map(|d| format!("{} {}", d.1, d.2)).collect();
            if !doors.is_empty() && *said.borrow() != "go" {
                *said.borrow_mut() = doors.join(", ");
            }
            let after =
                (window.get_page(), window.get_chosen(), window.get_friends_only(), window.get_sound(), window.get_copied());
            let of_two = ["second", "adding"].iter().any(|word| said.borrow().starts_with(word));
            if before.0 != after.0 && !of_two {
                *said.borrow_mut() = format!("page {:?}", after.0);
            }
            if before.1 != after.1 {
                *said.borrow_mut() = format!("chosen {}", after.1);
            }
            if before.2 != after.2 {
                *said.borrow_mut() = format!("friends only {}", after.2);
            }
            if before.3 != after.3 {
                *said.borrow_mut() = format!("sound {}", after.3);
            }
            if before.4 != after.4 {
                *said.borrow_mut() = "copied".into();
            }
            let room = window.global::<Room>();
            if (panel, &whom) != (room.get_panel(), &room.get_whom()) && said.borrow().is_empty() {
                *said.borrow_mut() = format!("panel {:?} {}", room.get_panel(), room.get_whom()).trim().into();
            }
            let board = window.global::<Board>();
            if board.get_view() != view {
                *said.borrow_mut() = format!("view {:?}", board.get_view());
            }
            if board.get_friends_play() != friends {
                *said.borrow_mut() = format!("friends play {}", board.get_friends_play());
            }
            done.push(said.take());
        }
        done
    }

    fn note_listening(window: &MainWindow, said: &Rc<RefCell<String>>) {
        let (without, visit) = (said.clone(), said.clone());
        window.global::<Wish>().on_without(move |which| *without.borrow_mut() = format!("without {which:?}"));
        window.global::<Wish>().on_visit(move |site| *visit.borrow_mut() = format!("visit {site:?}"));
        let (update, stop, look) = (said.clone(), said.clone(), said.clone());
        window.global::<Wish>().on_update(move || *update.borrow_mut() = "update".into());
        window.global::<Wish>().on_stop_update(move || *stop.borrow_mut() = "stop update".into());
        window.global::<Wish>().on_look(move || *look.borrow_mut() = "look".into());
        let outside = said.clone();
        window.global::<Wish>().on_look_outside(move || *outside.borrow_mut() = "look outside".into());
        let (one, all, undo) = (said.clone(), said.clone(), said.clone());
        window.global::<Wish>().on_forget(move |row| *one.borrow_mut() = format!("forget {row}"));
        window.global::<Wish>().on_forget_all(move || *all.borrow_mut() = "forget all".into());
        window.global::<Wish>().on_undo_forgetting(move || *undo.borrow_mut() = "undo".into());
        let reset = said.clone();
        window.global::<Wish>().on_reset(move || *reset.borrow_mut() = "reset".into());
        let (choose, back) = (said.clone(), said.clone());
        window.global::<Wish>().on_choose_gif(move || *choose.borrow_mut() = "choose a GIF".into());
        window.global::<Wish>().on_use_gif(move |own| *back.borrow_mut() = format!("own GIF {own}"));
        let usual = said.clone();
        window.on_as_usual(move || *usual.borrow_mut() = "as usual".into());
        let said = said.clone();
        window.global::<Wish>().on_listen(move |which| *said.borrow_mut() = format!("listen {which:?}"));
    }

    fn note_two(window: &MainWindow, said: &Rc<RefCell<String>>) {
        let both = window.global::<Both>();
        let (begin, add, turn) = (said.clone(), said.clone(), said.clone());
        both.on_begin(move |on| *begin.borrow_mut() = format!("adding {on}"));
        both.on_add(move |place| *add.borrow_mut() = format!("second {place}"));
        both.on_turn(move || *turn.borrow_mut() = "turn".into());
        let (swap, take, choose) = (said.clone(), said.clone(), said.clone());
        both.on_swap(move || *swap.borrow_mut() = "swap".into());
        both.on_take_away(move || *take.borrow_mut() = "take away".into());
        let weak = window.as_weak();
        both.on_let_choose(move || {
            *choose.borrow_mut() = format!("choose {}", weak.unwrap().global::<Both>().get_choose());
        });
    }

    fn note_sounds(window: &MainWindow, said: &Rc<RefCell<String>>) {
        let (board, maker) = (window.global::<Board>(), window.global::<Maker>());
        macro_rules! note {
            ($($of:ident.$on:ident($($arg:ident),*) => $what:expr;)*) => {
                $({ let said = said.clone(); $of.$on(move |$($arg),*| *said.borrow_mut() = $what.to_string()); })*
            };
        }
        note! {
            board.on_acted() => "acted";
            board.on_play(id) => format!("play {id}");
            board.on_turn_deaf() => "turn deaf";
            board.on_add() => "add a sound";
            board.on_bring_back() => "bring back";
            board.on_let_hear(id, on) => format!("hears {id}: {on}");
            board.on_let_play(id, on) => format!("plays {id}: {on}");
            board.on_try(id) => format!("try {id}");
            board.on_allow(id, yes) => format!("allow {id}: {yes}");
            board.on_undo(id) => format!("undo {id}");
            board.on_throw_away(id) => format!("throw away {id}");
            board.on_set_keys(id) => format!("set keys {id}");
            board.on_no_keys(id) => format!("no keys {id}");
            maker.on_choose() => "choose a sound";
            maker.on_listen() => "listen to it";
            maker.on_add() => "add it";
            maker.on_again() => "again";
            maker.on_set_keys() => "set its keys";
            maker.on_back() => "back";
        }
    }

    fn note_friends(window: &MainWindow, said: &Rc<RefCell<String>>) {
        let pals = window.global::<Pals>();
        macro_rules! note {
            ($($on:ident($($arg:ident)?) => $what:expr;)*) => {
                $({ let said = said.clone(); pals.$on(move |$($arg)?| *said.borrow_mut() = $what.to_string()); })*
            };
        }
        note! {
            on_invite() => "invite";
            on_join() => "pair";
            on_copy() => "copy";
            on_copy_way(row) => format!("copy way {row}");
            on_same(same) => format!("same {same}");
            on_call_them() => "call";
            on_rename() => "rename";
            on_ask_changed() => "ask";
            on_may_ask_changed() => "may ask";
            on_forget() => "forget";
        }
        let (one, all) = (said.clone(), said.clone());
        let hello = window.global::<Hello>();
        hello.on_turn(move |id| *one.borrow_mut() = format!("turn {id}"));
        hello.on_choose(move |some| *all.borrow_mut() = if some { "choose" } else { "all friends" }.into());
        let (invite, open, get, apart) = (said.clone(), said.clone(), said.clone(), said.clone());
        hello.on_invite(move || *invite.borrow_mut() = "invite".into());
        hello.on_open_tailscale(move || *open.borrow_mut() = "open Tailscale".into());
        hello.on_get_tailscale(move || *get.borrow_mut() = "get Tailscale".into());
        window.on_go_apart(move || *apart.borrow_mut() = "apart".into());
        let (door, check, way) = (said.clone(), said.clone(), said.clone());
        window.global::<Gate>().on_open(move || *door.borrow_mut() = "open door".into());
        window.on_answer(move |id, yes| *check.borrow_mut() = format!("{id}: {yes}"));
        let (ask, offer) = (said.clone(), said.clone());
        window.on_ask_friend(move |name| *ask.borrow_mut() = format!("ask {name}"));
        window.on_offered(move |on| *offer.borrow_mut() = format!("offered {on}"));
        window.on_copy_way(move |row| *way.borrow_mut() = format!("copy way {row}"));
    }

    fn has(all: &[String], wanted: &[&str]) {
        for what in wanted {
            assert!(all.iter().any(|x| x == what), "{what} cannot be reached, only {all:?}");
        }
    }

    /// What Enter does on a screen, or Space, with so many times Tab. For the mouse, both are a click on everything.
    type Does<'a> = &'a dyn Fn(&str, usize) -> Vec<String>;

    // Some screens are asked about several times, and a key or a click does the same each time.
    fn with_the_keyboard(works: fn(Does, Does)) {
        init_no_event_loop();
        let known = RefCell::new(std::collections::HashMap::new());
        let all = |screen: &str, key: Key, tabs| {
            let mut known = known.borrow_mut();
            known.entry((screen.to_string(), SharedString::from(key), tabs)).or_insert_with(|| reach(screen, key, tabs)).clone()
        };
        works(&|screen, tabs| all(screen, Key::Return, tabs), &|screen, tabs| all(screen, Key::Space, tabs));
    }

    fn with_the_mouse(works: fn(Does, Does)) {
        init_no_event_loop();
        let known = RefCell::new(std::collections::HashMap::new());
        let all = |screen: &str, _| known.borrow_mut().entry(screen.to_string()).or_insert_with(|| clicks(screen)).clone();
        works(&all, &all);
    }

    /// Each part is a test of its own, so that they run at the same time.
    macro_rules! everything_works {
        ($($part:ident)*) => {$(
            mod $part {
                #[test]
                fn works_with_the_keyboard() {
                    super::with_the_keyboard(super::$part);
                }

                #[test]
                fn works_with_the_mouse() {
                    super::with_the_mouse(super::$part);
                }
            }
        )*};
    }
    everything_works!(home_and_picker sounds_work crew_and_sharing settings_work questions_and_updates);

    #[test]
    fn the_keyboard_goes_on_behind_small_windows() {
        init_no_event_loop();
        has(&reach("home-code", Key::Space, 20), &["page Settings", "join", "go"]);
        // With the mouse, the first click beside a small window only closes it. The keyboard goes on behind it.
        for (screen, tabs, wanted) in [
            ("crew", 34, "go"),
            ("crew-choose", 40, "go"),
            ("crew-shut", 34, "go"),
            ("crew-away", 34, "go"),
            ("crew-unasked", 34, "sure true"),
            ("now-door", 34, "sure true"),
            ("picker-only", 34, "go"),
            // These are only there after a bit of scrolling.
            ("crew-many", 24, "turn 11"),
            ("sounds-many", 18, "play 8"),
            ("home-asks", 14, "watch Theo"),
        ] {
            has(&reach(screen, Key::Space, tabs), &[wanted]);
        }
    }

    #[test]
    fn enter_never_says_that_numbers_are_the_same() {
        init_no_event_loop();
        let said = reach("pair-number", Key::Return, 8);
        assert!(said.iter().all(|s| !s.starts_with("same")), "{said:?}");
        // Nor does anything that was clicked before the number could be read.
        let window = main_window("pair-number", Motion::Never).unwrap();
        started(window.window(), 920.0, 660.0);
        let said = Rc::new(RefCell::new(String::new()));
        note_friends(&window, &said);
        targets(&window).into_iter().filter(|(name, _)| name.starts_with("It is")).for_each(|(_, at)| click(window.window(), at));
        assert_eq!(said.take(), "");
    }

    fn home_and_picker(enter: Does, space: Does) {
        has(&enter("home", 16), &["page Settings", "panel Friend Anna", "page Pair"]);
        has(&enter("home", 16), &["panel Who", "sound false", "go", "panel Manner", "adding true"]);
        has(&enter("home-code", 12), &["join"]);
        has(&enter("home-friend", 6), &["watch Anna", "ask Anna", "page Friend"]);
        has(&enter("home-empty", 8), &["page Pair"]);
        has(&enter("home-many", 22), &["panel Friend Anna", "page Pair"]);
        has(&enter("pair", 8), &["page Home", "invite"]);
        has(&enter("pair-code", 8), &["page Home", "copy"]);
        has(&enter("pair-private", 8), &["copy way 0", "copy way 1"]);
        has(&space("pair-number", 8), &["page Home", "same false", "same true"]);
        has(&enter("pair-name", 8), &["call"]);
        has(&enter("pair-done", 8), &["page Home"]);
        has(&space("friend", 12), &["page Home", "ask", "may ask"]);
        has(&enter("friend-forget", 12), &["forget"]);
        has(&enter("picker-who", 6), &["friends only true"]);
        has(&enter("picker-monitors", 16), &["go"]);
        has(&space("who", 12), &["friends only false", "asks false", "friends play false"]);
        has(&space("who-code", 12), &["friends only true", "asks false", "friends play false"]);
        // The second one is on show first only with its own button, and with a click it cannot be the first.
        let two = enter("picker-two", 26);
        has(&two, &["turn", "second -1", "go"]);
        assert!(!two.contains(&"chosen 1".into()), "{two:?}");
        let adding = enter("picker-adding", 26);
        has(&adding, &["adding false"]);
        assert!(!adding.iter().any(|s| s == "go" || s == "second 0" || s.starts_with("chosen")), "{adding:?}");
        // What is shared already cannot be added.
        let more = enter("picker-more", 26);
        has(&more, &["page Sharing", "go"]);
        assert!(!more.contains(&"chosen 0".into()));
        has(&enter("sharing-two", 26), &["swap", "pause", "stop"]);
        has(&enter("sharing-two-change", 6), &["take away", "page Picker"]);
        assert!(space("sharing-two-change", 6).iter().any(|s| s.starts_with("choose ")));
        has(&enter("crew", 6), &["all friends", "friends only true"]);
    }

    fn sounds_work(enter: Does, space: Does) {
        has(&enter("sounds-many", 28), &["play 0", "play 7", "view People", "add a sound", "turn deaf"]);
        has(&enter("sounds-none", 24), &["add a sound", "bring back"]);
        // One plays, so nothing but that one can be clicked.
        let playing = enter("sounds-playing", 24);
        has(&playing, &["acted", "play 1"]);
        assert!(!playing.iter().any(|s| s == "play 0" || s == "play 2"), "{playing:?}");
        let gifts = space("sounds-gifts", 40);
        has(&gifts, &["try 10", "allow 10: false", "try 11", "allow 11: true", "allow 11: false", "undo 12", "view Play"]);
        has(&gifts, &["hears : false", "plays : true", "hears 1: false", "plays 2: false", "plays 3: true", "turn deaf"]);
        // Nobody says yes to what they have not heard.
        assert!(!gifts.contains(&"allow 10: true".into()), "{gifts:?}");
        has(&enter("sounds-add", 24), &["back", "choose a sound"]);
        has(&enter("sounds-trim", 70), &["back", "choose a sound", "listen to it", "set its keys", "add it"]);
        has(&enter("sounds-bring", 12), &["back", "choose a sound", "listen to it", "add it"]);
        has(&enter("sounds-added", 6), &["back", "again"]);
        let settings = space("now-settings-sounds", 36);
        has(&settings, &["deaf", "add a sound"]);
        has(&settings, &["set keys 0", "no keys 0", "throw away 0", "undo 2", "throw away 20"]);
    }

    fn crew_and_sharing(enter: Does, space: Does) {
        has(&space("crew-choose", 8), &["turn 0", "turn 1", "turn 2", "turn 4"]);
        // For all friends there are only their faces.
        assert!(!space("crew", 12).iter().any(|s| s.starts_with("turn")));
        // Mika's PC is off.
        assert!(!space("crew-choose", 20).contains(&"turn 3".into()));
        has(&space("crew-many", 6), &["turn 0"]);
        has(&enter("crew-nobody", 20), &["invite", "apart"]);
        has(&enter("crew-off", 20), &["open Tailscale", "apart", "go"]);
        has(&enter("crew-missing", 20), &["get Tailscale", "apart"]);
        has(&enter("crew-shut", 6), &["open door"]);
        // Nobody is chosen there.
        assert!(!enter("crew-shut-choose", 40).contains(&"go".into()));
        has(&space("crew-unasked", 9), &["asks true"]);
        has(&enter("crew-watched", 20), &["copy way 0", "copy way 1"]);
        has(&space("pair-hello", 20), &["invite"]);
        has(&space("pair-hello-some", 20), &["turn 0", "turn 4"]);
        has(&enter("sharing", 14), &["pause", "panel Change", "panel Sounds", "panel Invite", "stop", "watch Mika"]);
        has(&enter("sharing-invite", 4), &["copied"]);
        has(&enter("sharing-change", 4), &["page Picker"]);
        has(&enter("sharing-watch", 6), &["watch Anna", "watch Mika"]);
        // Whoever watches can be sent away.
        has(&enter("sharing-viewer", 4), &["send away"]);
    }

    fn settings_work(enter: Does, space: Does) {
        has(&enter("now-home", 12), &["page Settings"]);
        // Of several that belong together, Tab only gets to one, see below.
        has(&space("now-settings", 9), &["page Home", "start"]);
        has(&space("now-settings-pause", 10), &["goes on when away", "listen Pause"]);
        has(&space("now-settings-gif", 9), &["own GIF true", "choose a GIF"]);
        has(&space("sharing-change", 5), &["mind"]);
        has(&space("now-settings-sharing", 35), &["bar", "goes on when away", "usually silent"]);
        has(&space("now-settings-known", 13), &["forget 0", "forget 2"]);
        has(&space("now-settings-forgets", 9), &["undo"]);
        has(&enter("now-last", 26), &["as usual"]);
        has(&enter("now-usual", 26), &["as usual"]);
        has(&space("now-settings-friends", 13), &["tell", "hear", "asks", "corner sound"]);
        has(&space("now-settings-shortcuts", 11), &["listen Pause", "listen Swap", "listen Open", "without Open", "listen Mute"]);
        has(&space("now-settings-advanced", 14), &["reset"]);
        has(&space("now-settings-privacy", 14), &["visible", "private", "no ports"]);
        has(&space("now-settings-about", 9), &["updates off", "page Update", "visit Beam"]);
        // What was found works right there, and nothing else is on the page.
        has(&space("now-settings-found", 16), &["visible", "tell", "hear"]);
        assert!(!space("now-settings-found", 16).contains(&"start".to_string()));
        has(&space("now-settings-nothing", 9), &["tab 0"]);
    }

    fn questions_and_updates(enter: Does, space: Does) {
        assert!(!enter("home-asks", 22).contains(&"ask Ben".to_string()), "too soon");
        has(&space("home-asked", 26), &["Show Ben: false", "Show Ben: true", "Show Anna: true"]);
        has(&enter("home-offer", 22), &["offered false", "offered true"]);
        has(&space("sharing-asked", 24), &["Join Ben: false", "Join Ben: true"]);
        has(&space("sharing-asked-guest", 24), &["Guest : false", "Guest : true"]);
        has(&space("picker-only", 6), &["friends only false"]);
        has(&enter("home-newer", 8), &["page Update"]);
        has(&enter("home-old", 8), &["page Update"]);
        has(&enter("update-private", 4), &["look outside", "page Home"]);
        has(&enter("update", 4), &["update", "visit Releases", "page Home"]);
        has(&enter("update-getting", 4), &["stop update"]);
        has(&enter("update-failed", 4), &["update", "page Home"]);
        has(&enter("update-needed", 4), &["help Update", "help Home"]);
        // While somebody shares or watches, nothing restarts.
        assert!(!enter("update-ready", 4).contains(&"update".to_string()));
        has(&enter("welcome", 3), &["page Home"]);
        has(&space("now-door", 9), &["asks true"]);
        has(&space("now-sure", 20), &["go", "sure false, asks true"]);
        has(&enter("waiting", 3), &["page Home"]);
    }

    #[test]
    fn the_tabs_and_the_search_work_with_the_mouse() {
        init_no_event_loop();
        let tabs = ["General", "Sharing", "Friends", "Privacy & security", "Shortcuts", "Advanced", "About beam"];
        let window = main_window("now-settings", Motion::Never).unwrap();
        started(window.window(), 920.0, 660.0);
        let wish = window.global::<Wish>();
        for searched in ["", "share"] {
            for (i, tab) in tabs.iter().enumerate() {
                wish.set_search(searched.into());
                let place = targets(&window).into_iter().find(|(name, _)| name == tab).unwrap().1;
                click(window.window(), place);
                assert_eq!((wish.get_tab(), wish.get_search().as_str()), (i as i32, ""));
            }
        }
        // Everything there is can be clicked on its tab, down to the last of several.
        for (screen, wanted) in [
            ("now-settings", vec!["theme 1", "theme 2", "language 4", "start", "quits"]),
            (
                "now-settings-sharing",
                vec![
                    "upload 6",
                    "voice 8",
                    "bar",
                    "usual 2",
                    "usually silent",
                    "forgets everything new",
                    "friends choose",
                    "own GIF true",
                ],
            ),
            ("now-settings-friends", vec!["tell", "hear", "asks", "corner sound", "not in games", "no corner"]),
            ("now-settings-privacy", vec!["decides for each", "without asking", "visible", "private", "no ports"]),
            ("now-settings-advanced", vec!["engine 1", "reset"]),
        ] {
            has(&clicks(screen), &wanted);
        }
    }

    #[test]
    fn the_tabs_and_the_search_work_with_the_keyboard() {
        init_no_event_loop();
        let window = main_window("now-settings", Motion::Never).unwrap();
        started(window.window(), 920.0, 660.0);
        let wish = window.global::<Wish>();
        let at = |tab: i32, search: &str| assert_eq!((wish.get_tab(), wish.get_search().as_str()), (tab, search));
        let settle = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
        let key = |key: Key| {
            press(window.window(), key);
            settle();
        };
        let with_control = |key: Key| {
            let held: SharedString = Key::Control.into();
            window.window().dispatch_event(WindowEvent::KeyPressed { text: held.clone() });
            press(window.window(), key);
            window.window().dispatch_event(WindowEvent::KeyReleased { text: held });
            settle();
        };
        settle();
        // Tab goes past the way back and the search to the tabs, and the arrows from one to the next, all around.
        (0..3).for_each(|_| key(Key::Tab));
        for tab in [1, 2, 3, 4, 5, 6, 0] {
            key(Key::DownArrow);
            at(tab, "");
        }
        key(Key::UpArrow);
        at(6, "");
        with_control(Key::Tab);
        at(0, "");
        // The next stop is the theme, all of which the arrows reach.
        key(Key::Home);
        key(Key::Tab);
        for theme in [1, 2, 0] {
            key(Key::RightArrow);
            assert_eq!(wish.get_theme(), theme);
        }
        // Letters search from anywhere, and Enter goes to what was found.
        press(window.window(), "p");
        press(window.window(), "r");
        press(window.window(), "i");
        at(0, "pri");
        settle();
        key(Key::Return);
        key(Key::Space);
        assert!(wish.get_private());
        // Escape first ends the search, and only then goes back.
        key(Key::Escape);
        at(0, "");
        assert_eq!(window.get_page(), Page::Settings);
        key(Key::Escape);
        assert_eq!(window.get_page(), Page::Home);
        // The tab is still open the next time, and what was searched for is gone.
        wish.set_tab(2);
        window.set_page(Page::Settings);
        settle();
        press(window.window(), "x");
        window.set_page(Page::Home);
        settle();
        at(2, "");
    }

    /// The middle of the first thing with this name, whatever it is.
    fn middle<T: ComponentHandle>(window: &T, name: &str) -> LogicalPosition {
        let mut all = window.root_element().query_descendants().find_all().into_iter();
        let e = all.find(|e| e.accessible_label().is_some_and(|label| label == name)).unwrap();
        LogicalPosition::new(e.absolute_position().x + e.size().width / 2.0, e.absolute_position().y + e.size().height / 2.0)
    }

    #[test]
    fn the_name_of_a_switch_switches_too() {
        init_no_event_loop();
        let window = main_window("now-settings-privacy", Motion::Never).unwrap();
        started(window.window(), 920.0, 660.0);
        let place = middle(&window, "Private network mode");
        assert!(place.x < 600.0);
        click(window.window(), place);
        assert!(window.global::<Wish>().get_private());
    }

    #[test]
    fn everything_is_forgotten_only_with_a_second_click() {
        init_no_event_loop();
        let window = main_window("now-settings-known", Motion::Never).unwrap();
        started(window.window(), 920.0, 900.0);
        let said = Rc::new(RefCell::new(String::new()));
        note_listening(&window, &said);
        let press = |name: &str| {
            let all = targets(&window);
            click(window.window(), all.iter().rfind(|(n, _)| n == name).unwrap_or_else(|| panic!("no {name}")).1);
        };
        press("Forget all");
        assert_eq!(said.take(), "");
        press("Keep them");
        assert!(!targets(&window).iter().any(|(name, _)| name == "Keep them"));
        press("Forget all");
        press("Forget all");
        assert_eq!(said.take(), "forget all");
    }

    #[test]
    fn a_long_tab_can_be_pulled_along() {
        init_no_event_loop();
        let window = main_window("now-settings-sharing", Motion::Never).unwrap();
        started(window.window(), 920.0, 600.0);
        let place = || middle(&window, "Stream quality: Best motion").y;
        let (before, button) = (place(), PointerEventButton::Left);
        let at = |y| LogicalPosition::new(914.0, y);
        window.window().dispatch_event(WindowEvent::PointerMoved { position: at(150.0) });
        window.window().dispatch_event(WindowEvent::PointerPressed { position: at(150.0), button });
        for y in [160.0, 170.0, 185.0] {
            window.window().dispatch_event(WindowEvent::PointerMoved { position: at(y) });
        }
        assert!(place() < before - 60.0, "{before} {}", place());
        window.window().dispatch_event(WindowEvent::PointerMoved { position: at(50.0) });
        assert_eq!(place(), before);
        window.window().dispatch_event(WindowEvent::PointerReleased { position: at(50.0), button });
    }

    #[test]
    fn a_friend_can_be_forgotten_in_the_smallest_window() {
        init_no_event_loop();
        let screens = SCREENS.into_iter().filter(|s| s.starts_with("friend"));
        for (screen, (_, language)) in screens.flat_map(|s| crate::settings::LANGUAGES.map(|l| (s, l))) {
            let window = main_window(screen, Motion::Never).unwrap();
            slint::select_bundled_translation(language).unwrap();
            started(window.window(), 760.0, 560.0);
            let said = Rc::new(RefCell::new(String::new()));
            note_friends(&window, &said);
            let pals = window.global::<Pals>();
            pals.set_forgetting(false);
            let wheel = |delta_y| {
                let position = LogicalPosition::new(380.0, 300.0);
                window.window().dispatch_event(WindowEvent::PointerScrolled { position, delta_x: 0.0, delta_y });
            };
            // The way back stays where it is, whatever is scrolled.
            let first = targets(&window)[0].1;
            wheel(-5000.0);
            assert_eq!(targets(&window)[0].1, first);
            let last = || {
                let (name, place) = targets(&window).pop().unwrap();
                assert!((84.0..=540.0).contains(&place.y), "{name} is at {} on {screen} in {language}", place.y);
                place
            };
            click(window.window(), last());
            assert!(pals.get_forgetting(), "{screen} in {language}");
            click(window.window(), last());
            assert_eq!(said.take(), "forget", "{screen} in {language}");
            // On a new page the keyboard gets there as well, one step back from the beginning, and what is seen goes along.
            pals.set_forgetting(false);
            window.set_page(Page::Home);
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
            window.set_page(Page::Friend);
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
            press(window.window(), Key::Backtab);
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
            last();
            press(window.window(), Key::Return);
            assert!(pals.get_forgetting(), "{screen} in {language}");
        }
    }

    #[test]
    fn who_can_join_works_with_the_keyboard() {
        init_no_event_loop();
        let window = main_window("crew-many", Motion::Never).unwrap();
        started(window.window(), 920.0, 660.0);
        let said = Rc::new(RefCell::new(String::new()));
        let hello = window.global::<Hello>();
        let (chosen, weak) = (said.clone(), window.as_weak());
        hello.on_choose(move |some| {
            chosen.borrow_mut().push(if some { 'c' } else { 'a' });
            // As in the app, it counts only a moment later.
            let weak = weak.clone();
            slint::Timer::single_shot(Duration::from_millis(10), move || {
                weak.unwrap().global::<Hello>().set_everyone(!some);
            });
        });
        let settle = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
        let key = |key: Key| {
            press(window.window(), key);
            settle();
        };
        // The search for friends takes letters, and the one for windows does not get them.
        click(window.window(), middle(&window, "Search friends"));
        press(window.window(), "s");
        press(window.window(), "a");
        settle();
        assert_eq!((hello.get_search().as_str(), window.get_search().as_str()), ("sa", ""));
        assert_eq!(hello.get_people().row_count(), 2);
        // Back from there are the two ways to choose, and the arrows go from one to the other and stay there.
        let shift: SharedString = Key::Shift.into();
        window.window().dispatch_event(WindowEvent::KeyPressed { text: shift.clone() });
        press(window.window(), Key::Backtab);
        window.window().dispatch_event(WindowEvent::KeyReleased { text: shift });
        settle();
        key(Key::LeftArrow);
        key(Key::RightArrow);
        key(Key::UpArrow);
        assert_eq!(said.take(), "aca");
        // The keyboard went along: Tab leads from there past the other one.
        key(Key::Space);
        assert_eq!(said.take(), "a");
        // Escape closes what is open, and the page stays.
        let room = window.global::<Room>();
        assert_eq!(room.get_panel(), Panel::Who);
        key(Key::Escape);
        assert_eq!((room.get_panel(), window.get_page()), (Panel::None, Page::Home));
    }

    #[test]
    fn new_keys_are_not_searched_for() {
        init_no_event_loop();
        let window = main_window("now-settings-shortcuts", Motion::Never).unwrap();
        started(window.window(), 920.0, 660.0);
        window.global::<Wish>().set_listening(Keys::Pause);
        press(window.window(), "k");
        assert_eq!(window.global::<Wish>().get_search(), "");
    }

    #[test]
    fn both_sides_know_the_same_settings() {
        init_no_event_loop();
        let wish = main_window("now-settings", Motion::Never).unwrap();
        let wish = wish.global::<Wish>();
        assert!(wish.get_uploads().iter().eq(crate::settings::UPLOADS.map(|u| u as i32)));
    }

    #[test]
    fn the_corner_covers_nothing_and_nothing_covers_it() {
        init_no_event_loop();
        for (_, language) in crate::settings::LANGUAGES {
            for screen in ["home", "picker-monitors", "sharing", "now-instead", "home-asked", "sharing-asked"] {
                for wide in [760.0, 859.0, 999.0, 1040.0, 1500.0] {
                    let window = main_window(screen, Motion::Never).unwrap();
                    slint::select_bundled_translation(language).unwrap();
                    show_profile(&window, &Profile { name: "W".repeat(40), ..Default::default() });
                    started(window.window(), wide, 560.0);
                    (0..3).for_each(|_| a_moment(&window));
                    use AccessibleRole::*;
                    let all = window.root_element().query_descendants().find_all().into_iter();
                    let all: Vec<_> = all
                        .filter(|e| matches!(e.accessible_role(), Some(Button | Tab | TextInput)))
                        .map(|e| (e.accessible_label().unwrap_or_default(), e.absolute_position(), e.size()))
                        .filter(|(_, at, _)| at.y < 110.0)
                        .collect();
                    let place = format!("{screen} {language} at {wide}");
                    let corner = |name: &str| all.iter().position(|(label, ..)| label.contains(name));
                    let gear = window.root_element().query_descendants().find_all().into_iter().filter(|e| {
                        e.accessible_role() == Some(Button)
                            && e.absolute_position().y < 52.0
                            && e.absolute_position().x > wide - 60.0
                    });
                    assert_eq!(
                        (corner("WWWW").is_some(), gear.count()),
                        (screen != "now-instead", (screen != "now-instead") as usize),
                        "{place}"
                    );
                    for (i, (name, at, size)) in all.iter().enumerate() {
                        assert!(at.x + size.width <= wide, "{name} on {place}");
                        for (other, there, its) in &all[..i] {
                            let apart = at.x >= there.x + its.width
                                || there.x >= at.x + size.width
                                || at.y >= there.y + its.height
                                || there.y >= at.y + size.height;
                            // A question lies over the search, and only over that.
                            let asked = screen.ends_with("asked") && at.y.min(there.y) >= 52.0;
                            assert!(apart || asked, "{name} and {other} on {place}");
                        }
                    }
                }
            }
        }
        slint::select_bundled_translation("").unwrap();
    }

    #[test]
    fn a_code_can_be_typed_after_a_click_on_its_field() {
        init_no_event_loop();
        for screen in ["home", "sharing"] {
            let window = main_window(screen, Motion::Never).unwrap();
            started(window.window(), 920.0, 660.0);
            window.set_code("".into());
            click(window.window(), middle(&window, "Code from your friend"));
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
            press(window.window(), "a");
            assert_eq!(window.get_code(), "a", "{screen}");
            // The keyboard is with the page again, where letters mean something else.
            press(window.window(), Key::Escape);
            press(window.window(), "b");
            assert_eq!(window.get_code(), "a", "{screen}");
        }
    }

    #[test]
    fn one_click_leads_from_one_small_window_to_the_next() {
        init_no_event_loop();
        let window = main_window("sharing-change", Motion::Never).unwrap();
        started(window.window(), 1040.0, 720.0);
        for (button, panel) in [("Soundboard", Panel::Sounds), ("Invite", Panel::Invite), ("Change", Panel::Change)] {
            click_on(&window, button);
            assert_eq!(window.global::<Room>().get_panel(), panel);
        }
    }

    #[test]
    fn a_second_click_on_start_does_not_stop_the_share() {
        init_no_event_loop();
        let window = main_window("now-getting-ready", Motion::Never).unwrap();
        started(window.window(), 1040.0, 720.0);
        let stopped = Rc::new(Cell::new(0));
        let count = stopped.clone();
        window.on_stop(move || count.set(count.get() + 1));
        // The page is made when somebody looks at it for the first time.
        targets(&window);
        window.set_open(true);
        click_on(&window, "Stop sharing");
        assert_eq!(stopped.get(), 0);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1100));
        click_on(&window, "Stop sharing");
        assert_eq!(stopped.get(), 1);
    }

    #[test]
    fn a_click_never_waits_for_a_movement() {
        init_no_event_loop();
        let window = main_window("home", Motion::Always).unwrap();
        started(window.window(), 920.0, 660.0);
        window.global::<Theme>().set_still(false);
        // No time passes in here, so everything has just begun to move.
        window.set_instead(true);
        window.set_page(Page::Picker);
        press(window.window(), Key::Tab);
        press(window.window(), Key::Return);
        assert_eq!(window.get_page(), Page::Sharing);
    }

    #[test]
    fn enter_never_lets_anyone_in() {
        init_no_event_loop();
        let answers = |key: Key, tabs: usize, ready: bool| {
            let window = QuestionWindow::new().unwrap();
            window.set_ready(ready);
            started(window.window(), 356.0, 344.0);
            let said = Rc::new(RefCell::new(Vec::new()));
            let answered = said.clone();
            window.on_answer(move |yes| answered.borrow_mut().push(yes));
            for _ in 0..tabs {
                press(window.window(), Key::Tab);
            }
            press(window.window(), key);
            said.take()
        };
        for tabs in 0..6 {
            assert!(answers(Key::Return, tabs, true).is_empty(), "Enter after {tabs} times Tab");
            assert!(answers(Key::Space, tabs, false).is_empty(), "too early after {tabs} times Tab");
        }
        // Nothing is chosen beforehand either.
        assert!(answers(Key::Space, 0, true).is_empty());
        assert_eq!(answers(Key::Space, 1, true), [false]);
        assert_eq!(answers(Key::Space, 2, true), [true]);
    }

    #[test]
    fn video_stats_stay_visible_while_the_route_changes() {
        init_no_event_loop();
        let window = watch_window("watching").unwrap();
        let direct = window.get_figures();
        assert_eq!(direct.route, "Direct");
        assert_eq!(direct.route_state, 1);
        assert_eq!((direct.delay_value.as_str(), direct.delay_unit.as_str()), ("≈ 36", "ms"));
        assert_eq!(direct.delay_level, 0);
        assert!(direct.before.is_empty());
        for (path, name, delay, delay_ms) in [(None, "Switching…", "—", None), (Some(route(true)), "Relay", "≈ 36 ms", Some(36))]
        {
            let f = beam::event::Figures { size: (1280, 720), mbps: 8.4, route: path, buffer: 29 };
            let s = crate::live::stats(&window.global::<Say>(), &f, 60, Some((1920, 1080)));
            assert_eq!([s.size.as_str(), s.fps.as_str(), s.before.as_str()], ["1280 × 720", "60 fps", "Down from 1920 × 1080"]);
            assert_eq!([s.route.as_str(), s.delay.as_str(), s.rate.as_str()], [name, delay, "8.4 Mbps"]);
            assert_eq!(s.delay_ms, delay_ms);
        }
        // Delay thresholds map cleanly to medium (>100 ms) and high (>250 ms).
        let medium = beam::net::Route { id: "0".into(), relayed: true, rtt: Duration::from_millis(240), sent: 0, lost: 0 };
        let f_med = beam::event::Figures { size: (1280, 720), mbps: 4.6, route: Some(medium), buffer: 28 };
        let s_med = crate::live::stats(&window.global::<Say>(), &f_med, 60, Some((1920, 1080)));
        assert_eq!(video_stats(&s_med).delay_level, 1);
        let high = beam::net::Route { id: "0".into(), relayed: true, rtt: Duration::from_millis(500), sent: 0, lost: 0 };
        let f_high = beam::event::Figures { size: (1280, 720), mbps: 4.6, route: Some(high), buffer: 28 };
        let s_high = crate::live::stats(&window.global::<Say>(), &f_high, 60, None);
        assert_eq!(video_stats(&s_high).delay_level, 2);
    }

    #[test]
    fn letters_work_while_watching() {
        init_no_event_loop();
        let window = watch_window("watching").unwrap();
        started(window.window(), 1075.0, 450.0);
        press(window.window(), "m");
        press(window.window(), "s");
        assert!(window.get_muted() && !window.get_show_figures());
        // Also from one of the buttons.
        press(window.window(), Key::Tab);
        press(window.window(), "m");
        assert!(!window.get_muted());
    }

    #[test]
    fn the_controls_over_the_video_work_with_the_mouse() {
        init_no_event_loop();
        for (screen, width, all) in [
            ("controls", 1360.0, 7),
            ("controls-small", 480.0, 4),
            ("controls-full", 1360.0, 7),
            ("controls-two", 1360.0, 10),
            ("controls-two-narrow", 720.0, 8),
        ] {
            let window = controls_window(screen).unwrap();
            started(window.window(), width, 128.0);
            let said = Rc::new(RefCell::new(Vec::new()));
            let (used, full, left, mini) = (said.clone(), said.clone(), said.clone(), said.clone());
            window.on_used(move || used.borrow_mut().push("used"));
            window.on_fullscreen(move || full.borrow_mut().push("full"));
            window.on_leave(move || left.borrow_mut().push("left"));
            window.on_mini(move || mini.borrow_mut().push("mini"));
            let (picked, other) = (said.clone(), said.clone());
            window.global::<Both>().on_pick(move |n| picked.borrow_mut().push(["follow", "one", "two"][n as usize]));
            window.global::<Both>().on_pick_other(move || other.borrow_mut().push("other"));
            window.set_volume(1.0);
            let state = || (window.get_muted(), window.get_show_figures(), window.get_on_top());
            let mut count = 0;
            for (name, place) in targets(&window) {
                let (muted, figures, on_top) = state();
                said.borrow_mut().clear();
                assert!(place.x < width - 16.0, "{name} is at {}", place.x);
                click(window.window(), place);
                let said = said.borrow();
                match name.split(" (").next().unwrap() {
                    "Mute" | "Unmute" => assert_eq!(state(), (!muted, figures, on_top)),
                    "Volume" => assert!((window.get_volume() - 0.5).abs() < 0.05, "volume {}", window.get_volume()),
                    "Stats" => assert_eq!(state(), (muted, !figures, on_top)),
                    "Always on top" => assert_eq!(state(), (muted, figures, !on_top)),
                    "Mini player" | "Normal window" => assert!(said.contains(&"mini")),
                    "Full screen" => assert!(screen != "controls-full" && said.contains(&"full")),
                    "Exit full screen" => assert!(screen == "controls-full" && said.contains(&"full")),
                    "Stop watching" => assert!(said.contains(&"left")),
                    "Follow Sam" => assert!(said.contains(&"follow")),
                    "Glider" => assert!(said.contains(&"one")),
                    "Browser" => assert!(said.contains(&"two")),
                    "See Browser" => assert!(said.contains(&"other")),
                    other => panic!("{other} is not tried here"),
                }
                count += 1;
            }
            assert_eq!(count, all);
            // Moving over what is empty keeps them there, as moving over the video does.
            said.borrow_mut().clear();
            window.window().dispatch_event(WindowEvent::PointerMoved { position: LogicalPosition::new(width - 100.0, 20.0) });
            assert_eq!(said.take(), ["used"]);
        }
    }

    #[test]
    fn the_question_and_the_small_bar_work_with_the_mouse() {
        init_no_event_loop();
        let said = Rc::new(RefCell::new(Vec::new()));
        let window = QuestionWindow::new().unwrap();
        window.set_ready(true);
        started(window.window(), 356.0, 344.0);
        let answered = said.clone();
        window.on_answer(move |yes| answered.borrow_mut().push(if yes { "in" } else { "out" }));
        targets(&window).into_iter().for_each(|(_, place)| click(window.window(), place));
        let bar = BarWindow::new().unwrap();
        started(bar.window(), 360.0, 56.0);
        let (pause, stop, expand) = (said.clone(), said.clone(), said.clone());
        bar.on_pause(move || pause.borrow_mut().push("pause"));
        bar.on_stop(move || stop.borrow_mut().push("stop"));
        bar.on_expand(move || expand.borrow_mut().push("expand"));
        targets(&bar).into_iter().for_each(|(_, place)| click(bar.window(), place));
        assert_eq!(said.take(), ["out", "in", "pause", "stop", "expand"]);
        let bar = bar_window("bar-two").unwrap();
        started(bar.window(), 404.0, 48.0);
        let swap = said.clone();
        bar.global::<Both>().on_swap(move || swap.borrow_mut().push("swap"));
        let swaps: Vec<_> = targets(&bar).into_iter().filter(|(name, _)| name == "Switch the source shown to viewers").collect();
        assert_eq!(swaps.len(), 1);
        click(bar.window(), swaps[0].1);
        assert_eq!(said.take(), ["swap"]);
    }

    #[test]
    fn two_clicks_on_the_second_thing_do_not_show_it() {
        init_no_event_loop();
        let window = main_window("picker-adding", Motion::Never).unwrap();
        started(window.window(), 920.0, 660.0);
        let said = Rc::new(RefCell::new(Vec::new()));
        let (go, weak, added) = (said.clone(), window.as_weak(), said.clone());
        window.on_go(move || go.borrow_mut().push("go".to_string()));
        window.global::<Both>().on_add(move |place| {
            added.borrow_mut().push(format!("second {place}"));
            let window = weak.unwrap();
            let both = window.global::<Both>();
            both.set_second(place);
            both.set_next(Part { name: "Browser".into(), ..Default::default() });
            both.set_adding(false);
        });
        let place = targets(&window).into_iter().find(|(name, _)| name.starts_with("Cabins")).unwrap().1;
        (0..2).for_each(|_| click(window.window(), place));
        assert_eq!((said.take(), window.get_chosen()), (vec!["second 1".to_string()], 0));
    }

    /// A picker of which all is noted that it starts.
    fn picker(screen: &str) -> (MainWindow, Rc<RefCell<Vec<String>>>) {
        let window = main_window(screen, Motion::Never).unwrap();
        started(window.window(), 1040.0, 720.0);
        let said = Rc::new(RefCell::new(Vec::new()));
        let (go, add, aim) = (said.clone(), said.clone(), said.clone());
        window.on_go(move || go.borrow_mut().push("go".to_string()));
        window.global::<Both>().on_add(move |place| add.borrow_mut().push(format!("second {place}")));
        window.on_aim(move |fps, longest| aim.borrow_mut().push(format!("aim {fps} {longest}")));
        a_moment(&window);
        (window, said)
    }

    /// Lets what waits for a change have its turn.
    fn a_moment(window: &MainWindow) {
        targets(window);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(20));
    }

    fn click_on(window: &MainWindow, name: &str) {
        let all = targets(window);
        let place = all.iter().find(|(n, _)| n.starts_with(name)).unwrap_or_else(|| panic!("no {name} in {all:?}")).1;
        click(window.window(), place);
        a_moment(window);
    }

    #[test]
    fn a_click_chooses_and_two_share_once() {
        init_no_event_loop();
        let (window, said) = picker("home");
        click_on(&window, "Cabins");
        assert_eq!((window.get_chosen(), window.get_page(), said.take()), (1, Page::Home, vec![]));
        i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(2));
        // A late second click is one click.
        click_on(&window, "Cabins");
        assert!(said.take().is_empty());
        i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(2));
        (0..2).for_each(|_| click_on(&window, "notes.txt"));
        assert_eq!((window.get_chosen(), said.take()), (2, vec!["go".to_string()]));
        click_on(&window, "Entire screen");
        i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(2));
        (0..2).for_each(|_| click_on(&window, "Monitor 2"));
        assert_eq!((window.get_chosen(), said.take()), (5, vec!["go".to_string()]));
        // Something else for a share that runs takes the button.
        let (window, said) = picker("now-instead");
        (0..2).for_each(|_| click_on(&window, "Cabins"));
        assert!(said.take().is_empty());
        click_on(&window, "Share this instead");
        assert_eq!((window.get_chosen(), said.take()), (1, vec!["go".to_string()]));
    }

    #[test]
    fn the_second_half_of_two_clicks_shares_nothing() {
        init_no_event_loop();
        let (window, said) = picker("home");
        let place = targets(&window).into_iter().find(|(name, _)| name.starts_with("Glider")).unwrap().1;
        window.set_page(Page::Settings);
        a_moment(&window);
        // The first one leads here, and the second one is on what appears below the mouse.
        let button = PointerEventButton::Left;
        window.window().dispatch_event(WindowEvent::PointerMoved { position: place });
        window.window().dispatch_event(WindowEvent::PointerPressed { position: place, button });
        window.window().dispatch_event(WindowEvent::PointerReleased { position: place, button });
        window.set_page(Page::Home);
        a_moment(&window);
        click(window.window(), place);
        assert!(said.take().is_empty());
    }

    #[test]
    fn the_arrows_and_enter_choose_and_share() {
        init_no_event_loop();
        let (window, said) = picker("picker-many");
        let key = |key: Key| {
            press(window.window(), key);
            a_moment(&window);
        };
        // The first one leads to what is chosen.
        key(Key::DownArrow);
        for (arrow, place) in
            [(Key::RightArrow, 1), (Key::DownArrow, 4), (Key::LeftArrow, 3), (Key::UpArrow, 0), (Key::UpArrow, 0)]
        {
            key(arrow);
            key(Key::Space);
            assert_eq!(window.get_chosen(), place);
        }
        assert!(said.take().is_empty());
        key(Key::RightArrow);
        // Enter is held down.
        window.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Return.into() });
        a_moment(&window);
        (0..5).for_each(|_| window.window().dispatch_event(WindowEvent::KeyPressRepeated { text: Key::Return.into() }));
        window.window().dispatch_event(WindowEvent::KeyReleased { text: Key::Return.into() });
        assert_eq!((window.get_chosen(), said.take()), (1, vec![]));
        key(Key::Return);
        assert_eq!(said.take(), ["go"]);
        // Two things, the second one by the keyboard.
        let (window, said) = picker("picker-adding");
        for key in [Key::DownArrow, Key::RightArrow, Key::Return] {
            press(window.window(), key);
            a_moment(&window);
        }
        assert_eq!((said.take(), window.get_page()), (vec!["second 1".to_string()], Page::Home));
        // What is shared already is passed over.
        let (window, said) = picker("picker-more");
        for key in [Key::DownArrow, Key::LeftArrow, Key::Return, Key::Return] {
            press(window.window(), key);
            a_moment(&window);
        }
        assert_eq!((said.take(), window.get_chosen()), (vec![], 1));
    }

    #[test]
    fn nobody_gets_in_unasked_from_the_picker_either() {
        init_no_event_loop();
        for with_the_mouse in [false, true] {
            let (window, said) = picker("home");
            window.set_friends_only(false);
            window.set_ask(false);
            if with_the_mouse {
                (0..2).for_each(|_| click_on(&window, "Glider"));
            } else {
                click_on(&window, "Start sharing");
            }
            assert!(said.take().is_empty());
            assert_eq!((window.get_sure(), window.global::<Room>().get_panel()), (true, Panel::Who));
            click_on(&window, "Share without asking");
            assert_eq!((said.take(), window.global::<Room>().get_panel()), (vec!["go".to_string()], Panel::None));
        }
        // In private mode with nobody there, it says so first.
        let (window, said) = picker("home");
        window.global::<Hello>().set_crowd(Crowd::Nobody);
        window.global::<Wish>().set_private(true);
        window.set_friends_only(false);
        click_on(&window, "Start sharing");
        assert!(said.take().is_empty());
        assert_eq!(window.global::<Room>().get_panel(), Panel::Who);
    }

    #[test]
    fn escape_goes_back_one_step_at_a_time() {
        init_no_event_loop();
        let (window, _) = picker("picker-monitors");
        let key = |key: SharedString| {
            press(window.window(), key);
            a_moment(&window);
        };
        // A letter searches, and only windows can be searched.
        key("g".into());
        key("l".into());
        assert_eq!(window.get_search(), "gl");
        assert!(targets(&window).iter().any(|(name, _)| name.starts_with("notes.txt")), "the windows are not shown");
        click_on(&window, "Stream quality");
        assert_eq!(window.global::<Room>().get_panel(), Panel::Manner);
        let escape = || key(Key::Escape.into());
        escape();
        assert_eq!((window.global::<Room>().get_panel(), window.get_search()), (Panel::None, "gl".into()));
        escape();
        assert_eq!((window.get_search(), window.get_page()), ("".into(), Page::Home));
    }

    #[test]
    fn the_target_can_be_chosen_with_mouse_and_keyboard() {
        init_no_event_loop();
        let (window, said) = picker("picker-quality");
        let sizes = |own| {
            window.set_own(own);
            let all = targets(&window).into_iter();
            all.filter_map(|(name, _)| Some(name.strip_prefix("Target resolution: ")?.to_string())).collect::<Vec<_>>()
        };
        // Only what is smaller than the source.
        assert_eq!(sizes(3440), ["Source", "1440p", "1080p", "720p"]);
        assert_eq!(sizes(1920), ["Source", "720p"]);
        assert_eq!(sizes(800), ["Source"]);
        assert_eq!(sizes(2560), ["Source", "1080p", "720p"]);
        click_on(&window, "Target resolution: 1080p");
        click_on(&window, "Target frame rate: 60 fps");
        assert_eq!(said.take(), ["aim 120 1920", "aim 60 0"]);
        click_on(&window, "Best motion");
        assert_eq!((window.get_quality(), window.get_tune()), (1, false));
        // Numbers of one's own are one of the choices, and leave open what the picture adapts by.
        let on = |window: &MainWindow| {
            let all = window.root_element().query_descendants().find_all().into_iter();
            let all =
                all.filter(|e| e.accessible_role() == Some(AccessibleRole::RadioButton) && e.accessible_checked() == Some(true));
            let presets = ["Automatic", "Best motion", "Sharpest text", "Custom"];
            let names = all.filter_map(|e| e.accessible_label()).map(|name| name.to_string());
            names.filter(|name| presets.contains(&&name[..])).collect::<Vec<_>>()
        };
        assert_eq!(on(&window), ["Best motion"]);
        let slow = |window: &MainWindow| targets(window).iter().any(|(name, _)| name.starts_with("On slow connections"));
        assert!(!slow(&window), "a preset has its own way");
        let place = middle(&window, "Target resolution: Source");
        click_on(&window, "Custom");
        assert_eq!((window.get_quality(), window.get_tune(), on(&window)), (1, true, vec!["Custom".to_string()]));
        assert_eq!(middle(&window, "Target resolution: Source"), place, "nothing moves away under the mouse");
        // What gives way on a slow connection is a choice of its own there.
        for (name, quality) in [("Sharpest text", 2), ("Balanced", 0), ("Lowest delay", 1)] {
            click_on(&window, &format!("On slow connections: {name}"));
            assert_eq!((window.get_quality(), window.get_tune()), (quality, true), "{name}");
        }
        click_on(&window, "Best motion");
        assert!(!slow(&window));
        // The bitrate can be changed without limits of one's own before.
        let steps = said.clone();
        window.on_step_tune(move |by| steps.borrow_mut().push(format!("step {by}")));
        click_on(&window, "Maximum bitrate per viewer: less");
        assert_eq!(said.take(), ["step -1"]);
        // Only a bitrate that was set by hand can be given back.
        let (reset, given) = ("Reset the maximum bitrate to automatic", said.clone());
        assert!(!targets(&window).iter().any(|(name, _)| name == reset));
        window.on_auto_rate(move || given.borrow_mut().push("automatic".to_string()));
        window.set_tune_mbps(24);
        a_moment(&window);
        click_on(&window, reset);
        assert_eq!(said.take(), ["automatic"]);
        // From the source, the arrow goes to the next smaller one.
        let (window, said) = picker("picker-quality");
        window.set_own(1920);
        for _ in 0..5 {
            press(window.window(), Key::Tab);
        }
        press(window.window(), Key::RightArrow);
        assert_eq!(said.take(), ["aim 120 1280"]);
    }

    #[test]
    fn no_quality_moves_what_is_below_it() {
        init_no_event_loop();
        for (_, language) in crate::settings::LANGUAGES {
            let (window, _) = picker("picker-quality");
            slint::select_bundled_translation(language).unwrap();
            // Its numbers have the same names in every language.
            let place = || {
                a_moment(&window);
                targets(&window).into_iter().find(|(name, _)| name.ends_with(": 1080p")).unwrap().1
            };
            let before = place();
            for (quality, tune) in [(1, false), (2, false), (2, true), (0, true)] {
                window.set_quality(quality);
                window.set_tune(tune);
                assert_eq!(place(), before, "{quality} {tune} {language}");
            }
            window.set_tune_mbps(300);
            assert_eq!(place(), before, "a bitrate, {language}");
        }
        slint::select_bundled_translation("").unwrap();
    }

    /// Where each button of the bar at the bottom begins, and how wide it is.
    fn in_the_bar(window: &MainWindow, high: f32) -> Vec<(f32, f32)> {
        use AccessibleRole::*;
        a_moment(window);
        let all = window.root_element().query_descendants().find_all().into_iter();
        all.filter(|e| matches!(e.accessible_role(), Some(Button | Checkbox)) && e.absolute_position().y >= high - 77.0)
            .map(|e| (e.absolute_position().x, e.size().width))
            .collect()
    }

    #[test]
    fn no_button_of_the_bar_moves_another_one() {
        init_no_event_loop();
        for (_, language) in crate::settings::LANGUAGES {
            for wide in [760.0, 1040.0, 1500.0] {
                let (window, _) = picker("home");
                slint::select_bundled_translation(language).unwrap();
                window.window().dispatch_event(WindowEvent::Resized { size: slint::LogicalSize::new(wide, 720.0) });
                window.set_friends_only(false);
                window.set_sound(true);
                // The size of the bar follows its texts one step later.
                (0..3).for_each(|_| a_moment(&window));
                let before = in_the_bar(&window, 720.0);
                assert!(before.len() >= 3, "{before:?}");
                let same = |what: &str| assert_eq!(in_the_bar(&window, 720.0), before, "{what}, {language} at {wide}");
                if language.is_empty() && wide > 1000.0 {
                    for name in ["Who can watch", "Share audio", "Stream quality", "Start sharing"] {
                        assert!(targets(&window).iter().any(|(n, place)| n == name && place.y > 643.0), "{name} at {wide}");
                    }
                    click_on(&window, "Share audio");
                    assert!(!window.get_sound());
                }
                window.set_sound(false);
                same("no sound");
                window.set_ask(!window.get_ask());
                same("asked or not");
                window.set_friends_only(true);
                same("paired friends");
                window.set_only("Somebody with a very long name indeed".into());
                window.set_only_them(true);
                same("one friend");
                for quality in 0..3 {
                    window.set_quality(quality);
                    same("another quality");
                }
                window.set_tune(true);
                window.set_tune_longest(3440);
                same("limits");
                window.set_tune_mbps(300);
                same("a bitrate");
            }
            for wide in [760.0, 1040.0, 1500.0] {
                let window = main_window("sharing", Motion::Never).unwrap();
                slint::select_bundled_translation(language).unwrap();
                started(window.window(), wide, 720.0);
                (0..3).for_each(|_| a_moment(&window));
                let before = in_the_bar(&window, 720.0);
                assert!(before.len() >= 4, "{before:?}");
                window.global::<Theme>().set_paused(true);
                assert_eq!(in_the_bar(&window, 720.0), before, "paused, {language} at {wide}");
            }
        }
        slint::select_bundled_translation("").unwrap();
    }

    #[test]
    fn the_small_bar_is_only_offered_to_those_who_want_it() {
        init_no_event_loop();
        let window = main_window("sharing", Motion::Never).unwrap();
        started(window.window(), 1040.0, 720.0);
        a_moment(&window);
        let offered = || targets(&window).iter().any(|(name, _)| name == "Minimize to bar");
        assert!(!offered());
        window.global::<Wish>().set_bar(true);
        a_moment(&window);
        assert!(offered());
        let shrunk = Rc::new(RefCell::new(0));
        let count = shrunk.clone();
        window.on_shrink(move || *count.borrow_mut() += 1);
        click_on(&window, "Minimize to bar");
        assert_eq!(*shrunk.borrow(), 1);
    }

    #[test]
    fn a_soundboard_that_is_off_is_nowhere() {
        init_no_event_loop();
        let sounds = |root: &dyn Fn() -> Vec<(String, LogicalPosition)>| {
            root().into_iter().filter(|(name, _)| name.contains("ound") || name.starts_with("Play ")).count()
        };
        let main = main_window("sounds-playing", Motion::Never).unwrap();
        started(main.window(), 920.0, 660.0);
        let bar = bar_window("bar-sounds").unwrap();
        started(bar.window(), 360.0, 400.0);
        let controls = controls_window("controls-sounds").unwrap();
        started(controls.window(), 1360.0, 400.0);
        let all =
            [&|| targets(&main) as Vec<(String, LogicalPosition)>, &|| targets(&bar) as Vec<(String, LogicalPosition)>, &|| {
                targets(&controls) as Vec<(String, LogicalPosition)>
            }] as [&dyn Fn() -> Vec<(String, LogicalPosition)>; 3];
        assert!(all.iter().all(|w| sounds(w) > 1));
        let (high, grown) = (bar.get_high(), controls.get_high());
        for board in [main.global::<Board>(), bar.global::<Board>(), controls.global::<Board>()] {
            board.set_on(false);
        }
        assert_eq!(all.map(sounds), [0; 3]);
        assert!(bar.get_high() < high && controls.get_high() < grown);
    }

    #[test]
    fn the_sounds_work_with_the_mouse_over_a_video_and_below_the_small_bar() {
        init_no_event_loop();
        let bar = bar_window("bar-sounds").unwrap();
        started(bar.window(), 360.0, bar.get_high());
        let controls = controls_window("controls-sounds").unwrap();
        started(controls.window(), 1360.0, 720.0);
        let said = Rc::new(RefCell::new(Vec::new()));
        let note = |board: Board| {
            let (play, deaf) = (said.clone(), said.clone());
            board.on_play(move |id| play.borrow_mut().push(format!("play {id}")));
            board.on_turn_deaf(move || deaf.borrow_mut().push("deaf".into()));
        };
        note(bar.global::<Board>());
        note(controls.global::<Board>());
        let (all, bring) = (said.clone(), said.clone());
        bar.on_sounds(move || all.borrow_mut().push("all".into()));
        controls.on_bring(move || bring.borrow_mut().push("bring".into()));
        // While one plays, that one can be ended, and the others wait.
        let click_all = |window: &Window, all: Vec<(String, LogicalPosition)>| {
            let mine = all.into_iter().filter(|(name, _)| {
                ["Play", "End", "Mute soundboard", "Send", "2 new"].iter().any(|start| name.starts_with(start))
            });
            mine.for_each(|(_, place)| click(window, place));
        };
        click_all(bar.window(), targets(&bar));
        let heard = said.take();
        assert!(heard.starts_with(&["deaf".to_string()]) && heard.ends_with(&["all".to_string()]), "{heard:?}");
        assert!(heard.contains(&"play 1".into()) && !heard.contains(&"play 0".into()), "{heard:?}");
        bar.global::<Board>().set_rests(false);
        click_all(bar.window(), targets(&bar));
        let heard = said.take();
        (0..8).for_each(|id| assert!(heard.contains(&format!("play {id}")), "{heard:?}"));
        controls.global::<Board>().set_rests(false);
        click_all(controls.window(), targets(&controls));
        let heard = said.take();
        // Anna plays number 1, so nobody else ends it.
        assert_eq!(heard, ["deaf", "bring", "play 0", "play 2", "play 3"]);
        // The button in the row opens and closes them.
        for open in [false, true] {
            let place = targets(&controls).into_iter().find(|(name, _)| name == "Open the soundboard").unwrap().1;
            click(controls.window(), place);
            assert_eq!(controls.get_tray(), open);
        }
    }

    fn check_controls(screen: &str, root: &impl ElementRoot) {
        let mut names = Vec::new();
        for element in root.root_element().query_descendants().find_all() {
            use AccessibleRole::*;
            let Some(Button | Checkbox | RadioButton | Slider | Tab | TextInput) = element.accessible_role() else { continue };
            let name = element.accessible_label().unwrap_or_default().to_string();
            assert!(!name.is_empty(), "something without a name on {screen}");
            let height = element.size().height;
            assert!(height >= 32.0 || element.accessible_role() == Some(TextInput), "{name} on {screen} is only {height} high");
            // The same friend can be a face in the row and a line in a panel. The kind is read out too.
            names.push(format!("{name}, {:?}", element.accessible_role().unwrap()));
        }
        let count = names.len();
        assert!(count > 0, "nothing on {screen}");
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count, "two things with the same name on {screen}: {names:?}");
    }

    #[test]
    fn everything_has_a_name_of_its_own_and_is_large_enough() {
        init_no_event_loop();
        for screen in SCREENS {
            match screen {
                s if s.starts_with("bar") => check_controls(s, &bar_window(s).unwrap()),
                "question" | "question-friend" | "question-show" | "question-owner" | "question-test" | "question-runs" => {
                    check_controls(screen, &QuestionWindow::new().unwrap())
                }
                "watching-plain" | "watching-trouble" => continue,
                s if s.starts_with("controls") => check_controls(s, &controls_window(s).unwrap()),
                s if s.starts_with("watching") => check_controls(s, &watch_window(s).unwrap()),
                s => {
                    let window = main_window(s, Motion::Never).unwrap();
                    started(window.window(), 920.0, 660.0);
                    check_controls(s, &window)
                }
            }
        }
    }

    /// Something else was shared before, and then that share was stopped.
    #[test]
    fn the_first_page_always_begins_a_new_share() {
        init_no_event_loop();
        let window = main_window("home", Motion::Never).unwrap();
        started(window.window(), 920.0, 660.0);
        window.set_instead(true);
        let names: Vec<String> = targets(&window).into_iter().map(|(name, _)| name).collect();
        assert!(names.iter().any(|n| n == "Start sharing"), "{names:?}");
        assert!(!names.iter().any(|n| n == "Share this instead"), "{names:?}");
    }

    #[test]
    fn two_shared_things_stay_in_place_and_scale_evenly() {
        init_no_event_loop();
        let window = main_window("sharing-two", Motion::Never).unwrap();
        // Give the two sources distinct aspect ratios: 16:9 on slot 1, 4:3 on slot 2.
        let pic1 = crate::art::game(320, 180);
        let pic2 = crate::art::game(320, 240);
        window.set_preview(pic1.clone());
        let both = window.global::<Both>();
        both.set_shown(1);
        both.set_name("Glider".into());
        both.set_other(Part { name: "Browser".into(), picture: pic2.clone() });
        started(window.window(), 1200.0, 720.0);

        let rect_of = |label: &str| {
            let e = window
                .root_element()
                .query_descendants()
                .find_all()
                .into_iter()
                .find(|e| e.accessible_label().is_some_and(|l| l == label))
                .unwrap_or_else(|| panic!("no element {label:?}"));
            (e.absolute_position(), e.size())
        };

        // Before swap: slot 1 ("Glider") is live on the left, slot 2 ("Browser") is waiting on the right.
        let (glider_cap_before, _) = rect_of("Glider");
        let (browser_cap_before, _) = rect_of("Browser");
        let (swap_pos_before, swap_size_before) = rect_of("Show Browser instead");
        let (live_before, _) = rect_of("Live");
        let sharp_before = window.global::<Room>().get_sharp_wide();
        assert!(glider_cap_before.x < browser_cap_before.x, "slot 1 should be left of slot 2");
        assert!(
            (glider_cap_before.y - browser_cap_before.y).abs() <= 1.0,
            "captions should align horizontally: {} vs {}",
            glider_cap_before.y,
            browser_cap_before.y
        );

        // Swap: slot 2 ("Browser") becomes live, slot 1 ("Glider") waits.
        window.set_preview(pic2);
        both.set_shown(2);
        both.set_name("Browser".into());
        both.set_other(Part { name: "Glider".into(), picture: pic1 });
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);

        let (glider_cap_after, _) = rect_of("Glider");
        let (browser_cap_after, _) = rect_of("Browser");
        let (swap_pos_after, swap_size_after) = rect_of("Show Glider instead");
        let (live_after, _) = rect_of("Live");
        let sharp_after = window.global::<Room>().get_sharp_wide();

        // Each window stays in its exact place and keeps the same height.
        assert!(
            (glider_cap_before.x - glider_cap_after.x).abs() <= 1.0 && (glider_cap_before.y - glider_cap_after.y).abs() <= 1.0,
            "slot 1 moved: {glider_cap_before:?} -> {glider_cap_after:?}"
        );
        assert!(
            (browser_cap_before.x - browser_cap_after.x).abs() <= 1.0
                && (browser_cap_before.y - browser_cap_after.y).abs() <= 1.0,
            "slot 2 moved: {browser_cap_before:?} -> {browser_cap_after:?}"
        );
        assert!(swap_pos_after.x < swap_pos_before.x, "swap target should move from right slot to left slot");
        assert!(
            swap_size_after.width > swap_size_before.width,
            "16:9 slot 1 ({}) should be wider than 4:3 slot 2 ({}) at equal height",
            swap_size_after.width,
            swap_size_before.width
        );
        assert!(live_before.x < live_after.x, "Live badge should move from slot 1 to slot 2");
        assert!(sharp_after < sharp_before, "sharp-wide should track the narrower live slot: {sharp_before} -> {sharp_after}");
        assert!(
            (swap_size_before.height - swap_size_after.height).abs() <= 1.0,
            "both pictures should have equal height: {} vs {}",
            swap_size_before.height,
            swap_size_after.height
        );
        assert!(
            (swap_pos_before.y - swap_pos_after.y).abs() <= 1.0,
            "both pictures should align at the top: {} vs {}",
            swap_pos_before.y,
            swap_pos_after.y
        );

        // With identical aspect ratios, both pictures have the exact same width and height.
        let wide1 = crate::art::game(320, 180);
        let wide2 = crate::art::game(320, 180);
        window.set_preview(wide1.clone());
        both.set_shown(1);
        both.set_name("Glider".into());
        both.set_other(Part { name: "Browser".into(), picture: wide2.clone() });
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        let (_, right_size) = rect_of("Show Browser instead");
        window.set_preview(wide2);
        both.set_shown(2);
        both.set_name("Browser".into());
        both.set_other(Part { name: "Glider".into(), picture: wide1 });
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        let (_, left_size) = rect_of("Show Glider instead");
        assert!(
            (left_size.width - right_size.width).abs() <= 1.0 && (left_size.height - right_size.height).abs() <= 1.0,
            "same-aspect sources should scale identically: {left_size:?} vs {right_size:?}"
        );
    }

    #[test]
    fn soundboard_header_icons_show_unclipped_hints() {
        init_no_event_loop();
        let window = main_window("sounds-playing", Motion::Never).unwrap();
        started(window.window(), 920.0, 660.0);
        for name in ["Add a sound", "Mute soundboard for me", "Soundboard controls"] {
            let place = middle(&window, name);
            window.window().dispatch_event(WindowEvent::PointerMoved { position: place });
            let hint = window.global::<Hint>();
            assert_eq!(hint.get_text().as_str(), name, "hovering {name:?} should show a window-level Hint");
            assert!(hint.get_y() > 40.0, "hint anchor for {name:?} should have room above it");
        }
        // Switching views inside the sheet does not leave the previous icon's Hint behind,
        // and leaving the deeper view clears its Go back Hint.
        window.global::<Board>().set_view(View::People);
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        assert_ne!(window.global::<Hint>().get_text().as_str(), "Soundboard controls");
        window.global::<Board>().set_view(View::Play);
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        assert_eq!(window.global::<Hint>().get_text().as_str(), "");
        // Turning the soundboard off while hovering an icon clears its Hint.
        let add = middle(&window, "Add a sound");
        window.window().dispatch_event(WindowEvent::PointerMoved { position: LogicalPosition::new(1.0, 1.0) });
        window.window().dispatch_event(WindowEvent::PointerMoved { position: add });
        assert_eq!(window.global::<Hint>().get_text().as_str(), "Add a sound");
        window.global::<Board>().set_on(false);
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        assert_eq!(window.global::<Hint>().get_text().as_str(), "");

        // Gift row icons in the People view also route through Hint without clipping.
        let gifts = main_window("sounds-gifts", Motion::Never).unwrap();
        started(gifts.window(), 920.0, 660.0);
        for (label, expected) in [("Listen again to Ribbit", "Listen again"), ("No, thanks: Ribbit", "No, thanks")] {
            let place = middle(&gifts, label);
            gifts.window().dispatch_event(WindowEvent::PointerMoved { position: place });
            let hint = gifts.global::<Hint>();
            assert_eq!(hint.get_text().as_str(), expected, "hovering {label:?} should show Hint {expected:?}");
            assert!(hint.get_y() > 40.0, "hint anchor for {label:?} should have room above it");
        }
        // Transitioning a hovered gift row to its Undo note state clears Hint.
        let model = gifts.global::<Board>().get_gifts();
        let mut ribbit = model.row_data(1).unwrap();
        ribbit.note = "Allowed".into();
        model.set_row_data(1, ribbit);
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        assert_eq!(gifts.global::<Hint>().get_text().as_str(), "");

        // In the viewer's soundboard drawer, Send a sound also uses Hint and clears when hidden or revoked.
        let controls = controls_window("controls-sounds").unwrap();
        let high = controls.get_high();
        started(controls.window(), 1000.0, high);
        let send = middle(&controls, "Send a sound");
        controls.window().dispatch_event(WindowEvent::PointerMoved { position: send });
        assert_eq!(controls.global::<Hint>().get_text().as_str(), "Send a sound");
        assert!(controls.global::<Hint>().get_y() > 40.0, "Send a sound hint should have room above it in ControlsWindow");
        controls.set_shown(false);
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        assert_eq!(controls.global::<Hint>().get_text().as_str(), "");
        controls.set_shown(true);
        controls.window().dispatch_event(WindowEvent::PointerMoved { position: LogicalPosition::new(1.0, 1.0) });
        controls.window().dispatch_event(WindowEvent::PointerMoved { position: send });
        assert_eq!(controls.global::<Hint>().get_text().as_str(), "Send a sound");
        controls.global::<Board>().set_plays(false);
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        assert_eq!(controls.global::<Hint>().get_text().as_str(), "");
        controls.global::<Board>().set_plays(true);
        controls.window().dispatch_event(WindowEvent::PointerMoved { position: LogicalPosition::new(1.0, 1.0) });
        controls.window().dispatch_event(WindowEvent::PointerMoved { position: send });
        assert_eq!(controls.global::<Hint>().get_text().as_str(), "Send a sound");
        controls.set_tray(false);
        i_slint_backend_testing::mock_elapsed_time(Duration::ZERO);
        assert_eq!(controls.global::<Hint>().get_text().as_str(), "");
    }

    #[test]
    fn colours_can_be_told_apart() {
        init_no_event_loop();
        fn light(c: slint::Color) -> f64 {
            let part = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(c.red()) + 0.7152 * part(c.green()) + 0.0722 * part(c.blue())
        }
        let window = MainWindow::new().unwrap();
        let t = window.global::<Theme>();
        for (dark, paused) in [(true, false), (true, true), (false, false), (false, true)] {
            t.set_dark(dark);
            t.set_paused(paused);
            t.set_turned(if paused { 1.0 } else { 0.0 });
            let mut pairs = vec![
                ("white on rose", t.get_on_rose(), t.get_rose()),
                ("white on deep rose", t.get_on_rose(), t.get_rose_deep()),
                ("on amber", t.get_on_amber(), t.get_amber()),
            ];
            for (ground, colour) in
                [("ground", t.get_ground()), ("raised", t.get_raised()), ("high", t.get_high()), ("open", t.get_open())]
            {
                pairs.push((ground, t.get_text(), colour));
                pairs.push((ground, t.get_quiet(), colour));
            }
            for face in t.get_faces().iter() {
                pairs.push(("letter", t.get_on_face(), face));
            }
            // A line that is chosen, also under the mouse.
            pairs.push(("chosen", t.get_ground(), t.get_text()));
            pairs.push(("green", t.get_green(), t.get_raised()));
            pairs.push(("wrong", t.get_wrong(), t.get_raised()));
            // Stop sharing, on its own button.
            pairs.push(("wrong on high", t.get_wrong(), t.get_high()));
            pairs.push(("on deep amber", t.get_on_amber(), t.get_amber_deep()));
            // On a picture, whatever it shows.
            let veil = t.get_veil();
            let part = f32::from(veil.alpha()) / 255.0;
            let over = |c: u8| (f32::from(c) * part + 255.0 * (1.0 - part)).round() as u8;
            let under = slint::Color::from_rgb_u8(over(veil.red()), over(veil.green()), over(veil.blue()));
            pairs.push(("text on a picture", t.get_on_veil(), under));
            pairs.push(("quiet on a picture", t.get_on_veil_quiet(), under));
            for (name, ink, under) in pairs {
                let (a, b) = (light(ink).max(light(under)), light(ink).min(light(under)));
                let ratio = (a + 0.05) / (b + 0.05);
                assert!(ratio >= 4.5, "{name}, dark {dark}, paused {paused}: only {ratio:.2}");
            }
        }
    }
}
