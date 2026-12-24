//! Every screen in every state, with made-up people, programs and pictures.
use crate::code;
use crate::live::{Crew, explain, show_friends, show_people, show_settings};
use crate::motion::{self, Motion};
use crate::settings::Settings;
use crate::*;
use anyhow::{Context, bail};
use beam::nudge::Hello as Whom;
use beam::tailscale::Person;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Image, LogicalPosition, Model, ModelRc, SharedString, VecModel, Window};
use std::path::PathBuf;
use std::rc::Rc;

pub const SCREENS: [&str; 115] = [
    "home",
    "home-empty",
    "home-code",
    "home-wrong",
    "home-many",
    "home-sharing",
    "home-newer",
    "home-old",
    "welcome",
    "welcome-looking",
    "update",
    "update-getting",
    "update-ready",
    "update-failed",
    "update-done",
    "update-needed",
    "update-private",
    "picker",
    "picker-code",
    "picker-monitor",
    "picker-keys",
    "sharing",
    "sharing-friends",
    "sharing-full",
    "sharing-many",
    "paused",
    "bar",
    "bar-paused",
    "bar-news",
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
    "crew-more-free",
    "crew-more",
    "crew-small",
    "crew-sharing",
    "crew-watched",
    "pair-hello",
    "pair-hello-some",
    "now-not-sharing",
    "question",
    "question-friend",
    "question-all",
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
    "now-settings",
    "now-settings-sharing",
    "now-settings-friends",
    "now-settings-shortcuts",
    "now-settings-connection",
    "now-settings-about",
    "now-settings-found",
    "now-settings-nothing",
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
];

const CODE: &str = "copper-otter-lantern-walnut-quill";

fn list<T: Clone + 'static>(items: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from_iter(items))
}

fn friends(many: bool) -> Vec<String> {
    let all = ["Anna", "Ben", "Mika", "Oliver-Alexander-from-climbing", "Jo", "Sana", "Theo", "Lu"];
    all.iter().take(if many { 8 } else { 3 }).map(|name| name.to_string()).collect()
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
    slint::Timer::single_shot(std::time::Duration::from_millis(250), move || {
        let all = all.as_any().downcast_ref::<VecModel<Viewer>>().expect("made above");
        if let Some(row) = all.iter().position(|v| v.leaving && v.name == name) {
            all.remove(row);
        }
    });
}

fn viewers(count: usize) -> ModelRc<Viewer> {
    let all = [
        ("Anna", "Direct", "14 ms", 3),
        ("Viewer 2", "Direct", "31 ms", 3),
        ("Viewer 3", "Detour", "96 ms", 1),
        ("Ben", "Direct", "22 ms", 3),
        ("Oliver-Alexander from the climbing club", "Direct", "48 ms", 2),
        ("Mika", "Direct", "18 ms", 3),
        ("Viewer 7", "Direct", "40 ms", 2),
        ("Sana", "Direct", "27 ms", 3),
    ];
    list(all.into_iter().take(count).map(|(name, route, delay, mark)| Viewer {
        name: name.into(),
        route: route.into(),
        delay: delay.into(),
        mark,
        ..Default::default()
    }))
}

fn sources() -> (ModelRc<Source>, ModelRc<Source>, Image) {
    // Drawn once, because the tests open many windows.
    thread_local!(static DRAWN: (ModelRc<Source>, ModelRc<Source>, Image) = draw_sources());
    DRAWN.with(Clone::clone)
}

fn draw_sources() -> (ModelRc<Source>, ModelRc<Source>, Image) {
    let game = art::game(640, 360);
    let window = |name: &str, program: &str, picture: Image| Source {
        name: name.into(),
        program: program.into(),
        picture,
        ..Default::default()
    };
    let monitor = |name: &str, size: &str, picture: Image| Source {
        name: name.into(),
        size: size.into(),
        picture,
        monitor: true,
        ..Default::default()
    };
    let windows = [
        window("Glider over Lake Aru", "Glider", game.clone()),
        window("Cabins for the weekend, 6 results, sorted by distance", "Browser", art::page(480, 270)),
        window("notes.txt", "Editor", art::text(480, 270, 0xfdfdfb, 0x2b2b2b, 0xb4552d, false)),
        window("main.rs", "Code", art::text(480, 270, 0x1c1f26, 0xe3e6ea, 0x7fb4a2, true)),
    ];
    let monitors = [
        monitor("Main monitor", "3440 x 1440, 144 Hz", art::desktop(480, 270, false)),
        monitor("Monitor 2", "1920 x 1080, 60 Hz", art::desktop(480, 270, true)),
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
    let show = move |window: &MainWindow, whom: &Whom, search: &str| {
        show_people(window, &Crew { crowd, people: &people, whom, search });
    };
    show(window, &whom, search);
    hello.set_unknown((screen == "crew-friends") as i32);
    hello.set_more(screen.starts_with("crew-more"));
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
        _ => Page::Picker,
    });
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

fn main_window(screen: &str, motion: Motion) -> Result<MainWindow> {
    let window = MainWindow::new()?;
    let (windows, monitors, game) = sources();
    let sharing = if screen == "home-sharing" { ["Ben".to_string()].into() } else { std::collections::HashSet::new() };
    show_settings(&window, &Settings::default());
    find::connect(&window);
    window.set_windows(windows);
    window.set_monitors(monitors);
    window.set_preview(game);
    window.set_what("Glider over Lake Aru".into());
    window.set_since("12:41".into());
    window.set_code_lines(list(code::lines(CODE).into_iter().map(SharedString::from)));
    window.set_number("442 490".into());
    show_friends(&window, friends(screen == "home-many"), &sharing);
    set_viewers(&window, 2);
    window.set_friends_only(!screen.starts_with("now"));
    window.on_types(|text| code::types(&text));
    let pals = window.global::<Pals>();
    match screen {
        "home-empty" => show_friends(&window, Vec::new(), &sharing),
        "home-code" => window.set_code(CODE.into()),
        "home-wrong" => window.set_code("copper-ottre-lantern".into()),
        "picker" | "picker-keys" => window.set_page(Page::Picker),
        "picker-code" => {
            window.set_page(Page::Picker);
            window.set_friends_only(false);
        }
        "picker-monitor" => {
            window.set_page(Page::Picker);
            window.set_chosen(4);
        }
        "waiting" | "now-waiting" => window.set_page(Page::Waiting),
        "now-looking" => {
            window.set_page(Page::Waiting);
            window.set_number("".into());
        }
        "now-offer" => window.set_offer(true),
        "now-live" => window.set_live(true),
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
            wish.set_tab(match s {
                "now-settings-sharing" => 1,
                "now-settings-friends" => 2,
                "now-settings-shortcuts" | "now-settings-narrow" => 3,
                "now-settings-connection" => 4,
                "now-settings-about" => 5,
                _ => 0,
            });
            wish.set_search(
                match s {
                    "now-settings-found" => "share",
                    "now-settings-nothing" => "submarine",
                    _ => "",
                }
                .into(),
            );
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
            window.set_page(Page::Picker);
            window.set_ask(false);
            window.set_sure(screen == "now-sure");
            window.set_friends_only(false);
        }
        "now-taken" => {
            window.set_page(Page::Settings);
            let wish = window.global::<Wish>();
            wish.set_tab(3);
            wish.set_keys_noted(Keys::Pause);
            wish.set_keys_note(window.global::<Say>().invoke_keys_taken("Ctrl+Shift+F9".into()));
        }
        "now-picker" => {
            window.set_page(Page::Picker);
            show_friends(&window, Vec::new(), &sharing);
        }
        "now-picker-none" => {
            window.set_page(Page::Picker);
            window.set_windows(list([]));
            window.set_search("solitaire".into());
            window.set_chosen(-1);
        }
        s if s.starts_with("crew") || s.contains("hello") => crew(&window, s),
        "now-tune" => {
            window.set_page(Page::Picker);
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
            window.global::<Wish>().set_ask_all(s == "friend-all");
        }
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
        set_viewers(&window, if screen == "now-notice" { 3 } else { 0 });
    }
    if screen.starts_with("sharing") || screen == "paused" {
        window.set_page(Page::Sharing);
        window.set_friends_only(screen == "sharing-friends");
        match screen {
            "sharing" => set_viewers(&window, 1),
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
        slint::Timer::single_shot(std::time::Duration::from_secs(2), move || {
            let Some(w) = weak.upgrade().filter(|w| w.get_page() == Page::Sharing && w.get_viewers().row_count() == 1) else {
                return;
            };
            let all = w.get_viewers();
            all.as_any().downcast_ref::<VecModel<Viewer>>().expect("made above").extend(viewers(2).iter().skip(1));
            w.set_watching(w.get_watching() + 1);
        });
        w.set_page(Page::Sharing);
    }));
    window.on_join(on(|w| w.set_page(Page::Waiting)));
    window.on_cancel(on(|w| w.set_page(Page::Home)));
    window.on_help(|_| ());
    window.on_copy(on(|w| w.set_copied(true)));
    window.on_pause(on(|w| w.global::<Theme>().set_paused(!w.global::<Theme>().get_paused())));
    window.on_stop(on(|w| {
        w.global::<Theme>().set_paused(false);
        w.set_copied(false);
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

fn watch_window(screen: &str) -> Result<WatchWindow> {
    let window = WatchWindow::new()?;
    window.set_picture(art::game(1720, 720));
    window.set_who("Anna".into());
    window.set_figures("120 fps, 3440x1440, 31.2 Mbps\ndirect, 14 ms, 29 ms buffer".into());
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

fn controls_window(screen: &str) -> Result<ControlsWindow> {
    let window = ControlsWindow::new()?;
    window.set_who(window.global::<Say>().invoke_screen());
    window.set_leaving(screen == "controls-leaving");
    window.set_small(screen == "controls-small");
    window.set_shown(true);
    Ok(window)
}

/// Walks through the app by itself and measures how evenly it moves.
pub fn frames() -> Result<()> {
    let window = main_window("home", Motion::Always)?;
    let weak = window.as_weak();
    motion::measure(&window, 39, move |turn| {
        let w = weak.unwrap();
        let wish = w.global::<Wish>();
        match turn % 13 {
            0 => w.set_page(Page::Picker),
            1 => w.set_chosen((w.get_chosen() + 1) % 4),
            2 => w.invoke_go(),
            3 | 4 => w.invoke_pause(),
            5 => set_viewers(&w, 4),
            6 => remove(&w, 1),
            7 => w.invoke_stop(),
            8 => w.set_page(Page::Settings),
            9 | 10 => wish.set_tab((wish.get_tab() + 1) % 6),
            11 => wish.set_search("share".into()),
            _ => w.set_page(Page::Home),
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
    // Each window has a theme of its own.
    macro_rules! show {
        ($window:expr, $calm:expr) => {{
            let window = $window;
            // Pictures show how things look once they have come to rest.
            if picture.is_none() {
                motion.allow(&window, &Rc::new(Some(!dark).into()), $calm);
            }
            window.global::<Theme>().set_dark(dark);
            window.global::<Theme>().set_paused(screen == "paused" || screen == "bar-paused");
            finish(screen, &window, picture)
        }};
    }
    match screen {
        "bar" | "bar-paused" | "bar-news" => {
            let window = BarWindow::new()?;
            if screen == "bar-news" {
                window.set_news(window.global::<Say>().invoke_came("Oliver-…".into()));
            }
            window.set_viewers(3);
            show!(window, |_| true)
        }
        "question" | "question-friend" | "question-all" | "question-owner" => {
            let window = QuestionWindow::new()?;
            window.set_friend(if matches!(screen, "question-friend" | "question-all") { "Anna" } else { "" }.into());
            window.set_all(screen == "question-all");
            window.set_address("203.0.113.24".into());
            window.set_owner(if screen == "question-owner" { "Maximiliane Oberhauser-Lindqvist" } else { "" }.into());
            window.set_number("442 490".into());
            window.set_left(41);
            show!(window, |_| true)
        }
        s if s.starts_with("controls") => show!(controls_window(s)?, |_| false),
        s if s.starts_with("watching") => {
            let window = watch_window(s)?;
            window.set_hides(picture.is_none() && s == "watching");
            show!(window, |_| false)
        }
        s => show!(main_window(s, motion)?, |w| w.get_page() == Page::Sharing),
    }
}

fn finish(screen: &str, window: &(impl ComponentHandle + 'static), picture: Option<PathBuf>) -> Result<()> {
    let Some(path) = picture else { return Ok(window.run()?) };
    window.show()?;
    let screen = screen.to_owned();
    let result = std::rc::Rc::new(std::cell::RefCell::new(None));
    let done = result.clone();
    let weak = window.as_weak();
    // What only shows up while somebody uses it.
    let weak_too = window.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(100), move || {
        let Some(window) = weak_too.upgrade() else { return };
        let send = |event| _ = window.window().dispatch_event_with_result(event);
        match &screen[..] {
            "watching-names" => send(WindowEvent::PointerMoved { position: LogicalPosition::new(988.0, 406.0) }),
            "home-keys" | "picker-keys" => {
                let times = if screen == "home-keys" { 2 } else { 8 };
                for _ in 0..times {
                    send(WindowEvent::KeyPressed { text: Key::Tab.into() });
                    send(WindowEvent::KeyReleased { text: Key::Tab.into() });
                }
            }
            _ => {}
        }
    });
    slint::Timer::single_shot(std::time::Duration::from_millis(500), move || {
        *done.borrow_mut() = Some(weak.upgrade().context("no window").and_then(|w| save(w.window(), &path)));
        _ = slint::quit_event_loop();
    });
    slint::run_event_loop()?;
    result.take().context("no picture")?
}

fn save(window: &Window, path: &std::path::Path) -> Result<()> {
    let picture = window.take_snapshot()?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), picture.width(), picture.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header()?.write_image_data(picture.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_slint_backend_testing::{AccessibleRole, ElementRoot, init_no_event_loop};
    use slint::platform::PointerEventButton;
    use std::cell::RefCell;

    fn press(window: &Window, key: impl Into<SharedString>) {
        let text = key.into();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }

    fn started(window: &Window, width: f32, height: f32) {
        window.dispatch_event(WindowEvent::Resized { size: slint::LogicalSize::new(width, height) });
        window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    }

    /// Moves the mouse there and clicks, as a hand does.
    fn click(window: &Window, position: LogicalPosition) {
        let button = PointerEventButton::Left;
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    }

    /// The middle of everything that can be clicked, with its name.
    fn targets(root: &impl ElementRoot) -> Vec<(String, LogicalPosition)> {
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
            let helped = said.clone();
            window.on_help(move |way| *helped.borrow_mut() = format!("help {way:?}"));
            let chosen = said.clone();
            let weak = window.as_weak();
            window.global::<Wish>().on_chosen(move || {
                let window = weak.unwrap();
                let wish = window.global::<Wish>();
                let on = [
                    ("visible", wish.get_visible()),
                    ("private", wish.get_private()),
                    ("without asking", !wish.get_ask_all()),
                    ("tell", wish.get_tell()),
                    ("hear", wish.get_hear()),
                    ("start", wish.get_start()),
                    ("updates", wish.get_updates()),
                    ("quits", !wish.get_tray()),
                    ("updates off", !wish.get_updates() && wish.get_tab() == 5),
                ];
                let one = [
                    ("upload", wish.get_upload()),
                    ("voice", wish.get_voice()),
                    ("theme", wish.get_theme()),
                    ("language", wish.get_language()),
                ];
                let one = one.iter().filter(|(_, n)| *n > 0).map(|(name, n)| format!("{name} {n}"));
                let on = on.iter().filter(|(_, on)| *on).map(|(name, _)| name.to_string());
                *chosen.borrow_mut() = on.chain(one).collect::<Vec<_>>().join(", ");
            });
            note_listening(&window, &said);
            note_friends(&window, &said);
            // Some answers wait until they can have been meant.
            for _ in 0..8 {
                targets(&window);
                i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
            }
            let watched = said.clone();
            window.on_watch(move |name| *watched.borrow_mut() = format!("watch {name}"));
            let before =
                (window.get_page(), window.get_chosen(), window.get_friends_only(), window.get_sound(), window.get_copied());
            let (asks, sure) = (window.get_ask(), window.get_sure());
            let place = |window: &MainWindow| (window.global::<Wish>().get_tab(), window.global::<Wish>().get_search());
            let was = place(&window);
            act(&window, time);
            if place(&window) != was {
                *said.borrow_mut() = format!("tab {}", place(&window).0);
            }
            let doors = [(sure != window.get_sure(), "sure", !sure), (asks != window.get_ask(), "asks", !asks)];
            let doors: Vec<String> = doors.iter().filter(|d| d.0).map(|d| format!("{} {}", d.1, d.2)).collect();
            if !doors.is_empty() {
                *said.borrow_mut() = doors.join(", ");
            }
            let after =
                (window.get_page(), window.get_chosen(), window.get_friends_only(), window.get_sound(), window.get_copied());
            if before.0 != after.0 {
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
        let said = said.clone();
        window.global::<Wish>().on_listen(move |which| *said.borrow_mut() = format!("listen {which:?}"));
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
        window.on_check(move || *check.borrow_mut() = "check".into());
        window.on_copy_way(move |row| *way.borrow_mut() = format!("copy way {row}"));
    }

    fn has(all: &[String], wanted: &[&str]) {
        for what in wanted {
            assert!(all.iter().any(|x| x == what), "{what} cannot be reached, only {all:?}");
        }
    }

    #[test]
    fn everything_works_with_the_keyboard() {
        init_no_event_loop();
        works(&|screen, tabs| reach(screen, Key::Return, tabs), &|screen, tabs| reach(screen, Key::Space, tabs));
        has(&reach("home-code", Key::Space, 8), &["page Picker", "join", "watch Anna"]);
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

    #[test]
    fn a_friend_is_neither_there_nor_away_before_a_click() {
        init_no_event_loop();
        let window = main_window("home", Motion::Never).unwrap();
        started(window.window(), 920.0, 660.0);
        let names = window.root_element().query_descendants().find_all().into_iter().filter_map(|e| e.accessible_label());
        for name in names {
            let name = name.to_lowercase();
            assert!(!["sharing now", "online", "offline"].iter().any(|word| name.contains(word)), "{name}");
        }
    }

    #[test]
    fn everything_works_with_the_mouse() {
        init_no_event_loop();
        works(&|screen, _| clicks(screen), &|screen, _| clicks(screen));
    }

    fn works(enter: &dyn Fn(&str, usize) -> Vec<String>, space: &dyn Fn(&str, usize) -> Vec<String>) {
        has(&enter("home-code", 12), &["page Picker", "join", "watch Anna", "watch Mika", "page Friend", "page Pair"]);
        has(&enter("home-empty", 8), &["page Pair"]);
        has(&enter("pair", 8), &["page Home", "invite"]);
        has(&enter("pair-code", 8), &["page Home", "copy"]);
        has(&enter("pair-private", 8), &["copy way 0", "copy way 1"]);
        has(&space("pair-number", 8), &["page Home", "same false", "same true"]);
        has(&enter("pair-name", 8), &["call"]);
        has(&enter("pair-done", 8), &["page Home"]);
        has(&space("friend", 12), &["page Home", "ask"]);
        has(&enter("friend-forget", 12), &["forget"]);
        let picker =
            ["page Home", "chosen 1", "chosen 2", "chosen 3", "chosen 4", "chosen 5", "friends only false", "sound false", "go"];
        has(&enter("picker", 20), &picker);
        has(&enter("crew", 20), &["page Home", "chosen 1", "go"]);
        has(&space("crew-choose", 20), &["turn 0", "turn 1", "turn 2", "turn 4", "go"]);
        // Mika's PC is off.
        assert!(!space("crew-choose", 20).contains(&"turn 3".into()));
        has(&space("crew-many", 30), &["turn 0", "turn 11", "go"]);
        has(&enter("crew-away", 20), &["go"]);
        has(&enter("crew-nobody", 20), &["invite", "apart"]);
        has(&enter("crew-off", 20), &["open Tailscale", "apart", "go"]);
        has(&enter("crew-missing", 20), &["get Tailscale", "apart"]);
        has(&enter("crew-shut", 20), &["open door", "go"]);
        // Nobody is chosen there.
        assert!(!enter("crew-shut-choose", 30).contains(&"go".into()));
        has(&space("crew-unasked", 20), &["sure true"]);
        has(&enter("crew-watched", 20), &["copy way 0", "copy way 1", "check"]);
        has(&space("pair-hello", 20), &["invite"]);
        has(&space("pair-hello-some", 20), &["turn 0", "turn 4"]);
        has(&enter("sharing", 10), &["copied", "shrink", "pause", "page Picker", "stop"]);
        has(&enter("now-home", 6), &["page Settings"]);
        // Of several that belong together, Tab only gets to one, see below.
        has(&space("now-settings", 9), &["page Home", "start", "quits"]);
        has(&space("now-settings-sharing", 9), &["visible"]);
        has(&space("now-settings-friends", 9), &["without asking", "tell", "hear"]);
        has(&space("now-settings-shortcuts", 9), &["listen Pause", "listen Open", "without Open", "listen Mute"]);
        has(&space("now-settings-connection", 9), &["private"]);
        has(&space("now-settings-about", 9), &["updates off", "page Update", "visit Beam"]);
        // What was found works right there, and nothing else is on the page.
        has(&space("now-settings-found", 9), &["visible", "tell", "hear"]);
        assert!(!space("now-settings-found", 9).contains(&"start".to_string()));
        has(&space("now-settings-nothing", 9), &["tab 0"]);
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
        has(&space("now-door", 26), &["asks true", "sure true"]);
        has(&space("now-sure", 20), &["go", "sure false, asks true"]);
        has(&enter("waiting", 3), &["page Home"]);
    }

    #[test]
    fn the_tabs_and_the_search_work_with_the_mouse() {
        init_no_event_loop();
        let tabs = ["General", "Sharing", "Friends", "Shortcuts", "Connection", "About beam"];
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
            ("now-settings-sharing", vec!["upload 6", "voice 8", "visible"]),
            ("now-settings-friends", vec!["without asking", "tell", "hear"]),
            ("now-settings-shortcuts", vec!["listen Pause", "without Open"]),
            ("now-settings-connection", vec!["private"]),
            ("now-settings-about", vec!["updates off", "page Update", "visit Beam"]),
            ("now-settings-nothing", vec!["tab 0"]),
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
        let settle = || i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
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
        for tab in [1, 2, 3, 4, 5, 0] {
            key(Key::DownArrow);
            at(tab, "");
        }
        key(Key::UpArrow);
        at(5, "");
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
    fn middle(window: &MainWindow, name: &str) -> LogicalPosition {
        let mut all = window.root_element().query_descendants().find_all().into_iter();
        let e = all.find(|e| e.accessible_label().is_some_and(|label| label == name)).unwrap();
        LogicalPosition::new(e.absolute_position().x + e.size().width / 2.0, e.absolute_position().y + e.size().height / 2.0)
    }

    #[test]
    fn the_name_of_a_switch_switches_too() {
        init_no_event_loop();
        let window = main_window("now-settings-connection", Motion::Never).unwrap();
        started(window.window(), 920.0, 660.0);
        let place = middle(&window, "Private mode");
        assert!(place.x < 600.0);
        click(window.window(), place);
        assert!(window.global::<Wish>().get_private());
    }

    #[test]
    fn a_long_tab_can_be_pulled_along() {
        init_no_event_loop();
        let window = main_window("now-settings-sharing", Motion::Never).unwrap();
        started(window.window(), 920.0, 600.0);
        let place = || middle(&window, "Upload limit: 80 Mbps").y;
        let (before, button) = (place(), PointerEventButton::Left);
        let at = |y| LogicalPosition::new(914.0, y);
        window.window().dispatch_event(WindowEvent::PointerMoved { position: at(200.0) });
        window.window().dispatch_event(WindowEvent::PointerPressed { position: at(200.0), button });
        for y in [220.0, 240.0, 500.0] {
            window.window().dispatch_event(WindowEvent::PointerMoved { position: at(y) });
        }
        assert!(place() < before - 60.0, "{before} {}", place());
        window.window().dispatch_event(WindowEvent::PointerMoved { position: at(100.0) });
        assert_eq!(place(), before);
        window.window().dispatch_event(WindowEvent::PointerReleased { position: at(100.0), button });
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
            slint::Timer::single_shot(std::time::Duration::from_millis(10), move || {
                weak.unwrap().global::<Hello>().set_everyone(!some);
            });
        });
        let settle = || i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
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
        // Everything else is one step back from there, and Escape leaves that first.
        click(window.window(), middle(&window, "Change sound, quality and more"));
        assert!(hello.get_more());
        key(Key::Escape);
        assert!(!hello.get_more() && window.get_page() == Page::Picker);
        key(Key::Escape);
        assert_eq!(window.get_page(), Page::Home);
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
        assert_eq!(wish.get_voices().row_count(), crate::settings::VOICES.len());
    }

    #[test]
    fn a_click_never_waits_for_a_movement() {
        init_no_event_loop();
        let window = main_window("home", Motion::Always).unwrap();
        started(window.window(), 920.0, 660.0);
        window.global::<Theme>().set_still(false);
        // No time passes in here, so everything has just begun to move.
        window.set_page(Page::Picker);
        press(window.window(), Key::Tab);
        press(window.window(), Key::Return);
        assert_eq!(window.get_page(), Page::Home);
    }

    #[test]
    fn enter_never_lets_anyone_in() {
        init_no_event_loop();
        let answers = |key: Key, tabs: usize, ready: bool| {
            let window = QuestionWindow::new().unwrap();
            window.set_ready(ready);
            started(window.window(), 400.0, 420.0);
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
        for (screen, width, all) in [("controls", 1360.0, 7), ("controls-small", 480.0, 4)] {
            let window = controls_window(screen).unwrap();
            started(window.window(), width, 128.0);
            let said = Rc::new(RefCell::new(Vec::new()));
            let (used, full, left, mini) = (said.clone(), said.clone(), said.clone(), said.clone());
            window.on_used(move || used.borrow_mut().push("used"));
            window.on_fullscreen(move || full.borrow_mut().push("full"));
            window.on_leave(move || left.borrow_mut().push("left"));
            window.on_mini(move || mini.borrow_mut().push("mini"));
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
                    "Mute" | "Sound on" => assert_eq!(state(), (!muted, figures, on_top)),
                    "Volume" => assert!((window.get_volume() - 0.5).abs() < 0.05, "volume {}", window.get_volume()),
                    "Figures" => assert_eq!(state(), (muted, !figures, on_top)),
                    "Always on top" => assert_eq!(state(), (muted, figures, !on_top)),
                    "Mini player" | "Normal window" => assert!(said.contains(&"mini")),
                    "Full screen" => assert!(said.contains(&"full")),
                    "Stop watching" => assert!(said.contains(&"left")),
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
        started(window.window(), 400.0, 420.0);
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
            names.push(name);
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
                "bar" | "bar-paused" | "bar-news" => check_controls(screen, &BarWindow::new().unwrap()),
                "question" | "question-friend" | "question-all" | "question-owner" => {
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
            for (ground, colour) in [("ground", t.get_ground()), ("raised", t.get_raised()), ("high", t.get_high())] {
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
            for (name, ink, under) in pairs {
                let (a, b) = (light(ink).max(light(under)), light(ink).min(light(under)));
                let ratio = (a + 0.05) / (b + 0.05);
                assert!(ratio >= 4.5, "{name}, dark {dark}, paused {paused}: only {ratio:.2}");
            }
        }
    }
}
