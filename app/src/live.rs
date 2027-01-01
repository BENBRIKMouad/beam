//! The app at work. What is clicked goes to the engine, and what the engine tells goes to the windows.
//!
//! All of this runs on the one thread that has the windows. The engine shares and watches on threads of its own, which
//! never wait for this one.
use crate::code::{self, Typed};
use crate::find;
use crate::jam::Hearing;
use crate::manner::{Drafts, Manner, Past, Thing, past};
use crate::motion::{self, Light, Motion};
use crate::overlay::Overlay;
use crate::picks::{self, Early, Found, Looker, Picks, Seen};
use crate::settings::{self, Access, LANGUAGES, Popups, Settings, Store, Theme as Look, UPLOADS, VOICES};
use crate::state::{self, Line, Sharing, Todo, Watching};
use crate::tray::Tray;
use crate::*;
use anyhow::Result;
use beam::codec::Engine;
use beam::engine::{self, Control, Host, Led, Options, Remote, Share, Signs, Watch, Who};
use beam::event::{Act, Event, Figures, Place, Tell};
use beam::firewall::Door;
use beam::friends::{Asks, Book, Friend as Known};
use beam::gifs::Gif;
use beam::line::Line as Phone;
use beam::net::Net;
use beam::nudge::Hello as Whom;
use beam::pause::Pause;
use beam::peek::{SMALL, Small};
use beam::private;
use beam::release::Release;
use beam::tailscale::Person;
#[cfg(not(test))]
use slint::invoke_from_event_loop;
use slint::winit_030::winit::event::WindowEvent;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod around;
mod asking;
mod faces;
mod friends;
mod gate;
mod hello;
mod memory;
mod profile;
mod rest;
mod sounds;
mod testing;
mod two;
mod updating;
pub use around::speak;
pub use faces::Faces;
pub use friends::{card, show_friends};
pub use hello::{Crew, show_people};
pub use memory::show_known;
use memory::show_manner;
pub use profile::show_profile;
pub use testing::{show_outcome, show_test};
// Tests have no loop, and say themselves when there is time.
#[cfg(test)]
use tests::invoke_from_event_loop;

thread_local!(static APP: RefCell<Weak<App>> = RefCell::default());

/// Does something with the app, from any thread, once it has time.
fn later(act: impl FnOnce(&App) + Send + 'static) {
    _ = invoke_from_event_loop(move || {
        if let Some(app) = APP.with_borrow(Weak::upgrade) {
            act(&app);
        }
    });
}

/// Puts the settings onto their page.
pub fn show_settings(window: &MainWindow, settings: &Settings) {
    let wish = window.global::<Wish>();
    // The lists are made once. A new one would take the keyboard away from whoever is in it.
    if wish.get_voices().row_count() != VOICES.len() {
        wish.set_voices(ModelRc::new(VecModel::from_iter(VOICES.map(|v| v.0.into()))));
    }
    wish.set_all_voices(VOICES.map(|v| v.0).join(" ").into());
    wish.set_all_languages(LANGUAGES.map(|l| l.0).join(" ").into());
    wish.set_visible(settings.privacy.show_beam_in_capture);
    wish.set_private(settings.privacy.private_network);
    wish.set_upload(UPLOADS.iter().position(|u| *u == settings.sharing.upload_limit_mbps).unwrap_or(0) as i32);
    wish.set_voice(settings.sharing.excluded_voice_app as i32);
    wish.set_away(settings.sharing.pause_when_locked);
    wish.set_own_gif(settings.sharing.use_own_pause_gif);
    wish.set_theme(settings.general.theme as i32);
    wish.set_choose(settings.sharing.viewers_choose_source);
    wish.set_board_access(settings.soundboard.access as i32);
    wish.set_hear_board(settings.soundboard.hear_friends);
    wish.set_board_volume(settings.soundboard.friends_volume as f32 / 100.0);
    wish.set_pause(settings.shortcuts.pause.to_string().into());
    wish.set_swap(settings.shortcuts.swap.to_string().into());
    let keys = |key: Option<beam::pause::Key>| SharedString::from(key.map(|k| k.to_string()).unwrap_or_default());
    wish.set_open(keys(settings.shortcuts.open_beam));
    wish.set_mute(keys(settings.shortcuts.mute_watched));
    wish.set_join(settings.privacy.join_approval as i32);
    wish.set_usual_sound(settings.sharing.default_audio);
    wish.set_usual_quality(settings.sharing.default_quality as i32);
    wish.set_remember(settings.sharing.remember_per_program);
    wish.set_tell(settings.friends.send_share_alerts);
    wish.set_hear(settings.friends.receive_share_alerts);
    wish.set_asks(settings.friends.allow_share_requests);
    wish.set_popups(settings.notifications.popups as i32);
    wish.set_corner_sound(settings.notifications.sound);
    wish.set_tray(settings.general.keep_running_on_close);
    wish.set_start(settings.general.start_with_windows);
    wish.set_engine(settings.advanced.video_engine as i32);
    wish.set_bar(settings.sharing.floating_bar);
    let limits: Vec<SharedString> = UPLOADS.iter().map(|mbps| window.global::<Say>().invoke_limit(*mbps as i32)).collect();
    match wish.get_limits() {
        all if all.row_count() == limits.len() => {
            limits.into_iter().enumerate().for_each(|(n, limit)| all.set_row_data(n, limit))
        }
        _ => wish.set_limits(ModelRc::new(VecModel::from(limits))),
    }
    wish.set_uploads(ModelRc::new(VecModel::from_iter(UPLOADS.map(|mbps| mbps as i32))));
    let languages = LANGUAGES.iter().map(|l| l.0.into());
    let first = window.global::<Say>().invoke_as_windows();
    match wish.get_languages() {
        all if all.row_count() == LANGUAGES.len() + 1 => all.set_row_data(0, first),
        _ => wish.set_languages(ModelRc::new(VecModel::from_iter([first].into_iter().chain(languages)))),
    }
    wish.set_language(settings.general.language.map_or(0, |n| n as i32 + 1));
    wish.set_ports(settings.privacy.open_router_port);
    wish.set_relay(settings.advanced.relay_url.as_str().into());
    wish.set_relay_used(settings.advanced.relay_url.as_str().into());
    wish.set_updates(settings.general.check_for_updates == Some(true));
    wish.set_silent(!native::notifies());
    show_profile(window, &settings.profile);
    wish.set_here(updates::HERE.into());
}

/// Says below the field what is there so far. `own` is the code of one's own share. In `private` mode, a code needs an
/// address.
pub fn explain(window: &MainWindow, text: &str, own: Option<&str>, private: bool) {
    let (note, wrong, ready) = judge(window, text, own, private);
    let pairs = ready && code::pairs(text);
    window.set_code_note(if pairs { window.global::<Say>().invoke_for_pairing() } else { note });
    window.set_code_wrong(wrong);
    window.set_code_ready(ready);
    window.set_pairs(pairs);
    if !text.is_empty() {
        window.set_offer(false);
    }
}

/// What to say about a code, whether something is wrong with it, and whether it can be used.
fn judge(window: &MainWindow, text: &str, own: Option<&str>, private: bool) -> (SharedString, bool, bool) {
    let say = window.global::<Say>();
    match code::read(text) {
        Typed::Nothing => (SharedString::default(), false, false),
        Typed::Partly(n, next) => (say.invoke_words_so_far(n as i32, next.unwrap_or_default().into()), false, false),
        Typed::Wrong(word, meant) => {
            let word: String = word.chars().take(20).collect();
            (say.invoke_wrong_word(word.into(), meant.unwrap_or_default().into()), true, false)
        }
        Typed::TooMany => (say.invoke_too_many(), true, false),
        Typed::Whole(code) if Some(&code[..]) == own => (say.invoke_own_code(), true, false),
        Typed::Whole(_) if private && code::address(text).is_none() => (say.invoke_no_address(), true, false),
        Typed::Whole(_) => (say.invoke_looks_right(), false, true),
    }
}

/// What is chosen right now: nothing, what is shared next, or something else for the share that runs.
#[derive(Clone, Copy, PartialEq)]
enum Choosing {
    Nothing,
    Next,
    Instead,
}

/// What can be tried again.
#[derive(Clone, PartialEq)]
enum Goal {
    /// A code, or the name of a friend, and where they are in private mode.
    Code(String, Option<SocketAddr>),
    Friend(String, Option<SocketAddr>),
    Pair,
}

/// The lines to paired friends, and how they were set up.
type Hung = ((bool, bool, String, bool), Phone);

struct App {
    window: MainWindow,
    motion: Motion,
    light: Light,
    picks: RefCell<Picks>,
    looker: RefCell<Option<Looker>>,
    /// Until the first look around takes it.
    early: Cell<Option<Early>>,
    chooses: Cell<Choosing>,
    /// What is chosen there, for each of them.
    drafts: RefCell<Drafts>,
    settings: Store,
    /// How they were before they were reset just now.
    before_reset: RefCell<Option<Settings>>,
    /// The programs on the page of the settings, and which of them have just been forgotten.
    known: RefCell<Vec<(Thing, Manner, bool)>>,
    share: RefCell<Option<Shared>>,
    watch: RefCell<Option<Watched>>,
    /// Threads of shares that are over, but perhaps still say goodbye.
    leaving: RefCell<Vec<JoinHandle<()>>>,
    /// Shares in which a monitor could be seen, until their threads are done. They keep a monitor for good, because the
    /// engine may still have it for a moment after something else was chosen.
    monitors: RefCell<HashSet<u64>>,
    pairing: RefCell<Option<friends::Paired>>,
    /// What the firewall does at the addresses of a private share.
    doors: RefCell<HashMap<IpAddr, Door>>,
    /// Everybody in our Tailscale, in private mode.
    people: RefCell<Vec<Person>>,
    faces: RefCell<Faces>,
    /// Looks again while it is chosen who can join, and whether it is at it.
    eyes: Timer,
    looks: Cell<bool>,
    /// How many people were expected because so many were chosen.
    counted: Cell<usize>,
    /// Who was chosen before it was for everyone.
    dropped: RefCell<Vec<String>>,
    /// What was watched last, for another try.
    last: RefCell<Option<Goal>>,
    /// The last trouble was with a share of our own.
    share_failed: Cell<bool>,
    /// Something in the clipboard that is offered.
    copied: RefCell<Option<String>>,
    /// How loud the last share with a code was. Friends have a volume of their own, which is kept.
    volume: Cell<f32>,
    /// It is said only once that two shares can echo.
    echo_said: Cell<bool>,
    /// Tells apart what is over from what came after it.
    count: Cell<u64>,
    clock: Timer,
    glances: Timer,
    /// Runs while new keys for a pause are waited for.
    ear: Timer,
    ticks: Cell<u32>,
    // What there is besides the window, see around.rs.
    tray: RefCell<Option<Tray>>,
    bar: RefCell<Option<BarWindow>>,
    /// The window is hidden, and the app is only beside the clock or in the small bar.
    away: Cell<bool>,
    /// The lines to paired friends, and how they are set up: private, with ports, the relay, and whether friends may tell that they share.
    line: RefCell<Option<Hung>>,
    /// The number of the newest one.
    hung: Cell<u64>,
    /// All paired friends, with what stands for them in the settings.
    friends: RefCell<Vec<(String, String)>>,
    // Questions, see asking.rs.
    pals: RefCell<HashMap<String, asking::Pal>>,
    wants: RefCell<Vec<asking::Want>>,
    /// The friend for whom something is chosen now, and whether they asked for it.
    only: RefCell<Option<(String, bool)>>,
    /// A test of the connection, the last results, and who was told "Not now" and when, see testing.rs.
    going: RefCell<Option<testing::Going>>,
    results: RefCell<HashMap<String, testing::Tested>>,
    peace: RefCell<Option<(String, Instant)>>,
    corner: RefCell<Option<asking::Corner>>,
    /// When a question made a sound last.
    rang: Cell<Option<Instant>>,
    tending: Timer,
    /// Tries again to get a line, as long as there is no Tailscale.
    again: Timer,
    /// Friends who have told us that they share, when we last popped up something about them, and about whom it was.
    sharing: RefCell<HashSet<String>>,
    noted: RefCell<HashMap<String, Instant>>,
    note: RefCell<Option<String>>,
    shortcuts: RefCell<Option<native::Shortcuts>>,
    daily: Timer,
    /// A GIF of one's own for a pause, and the one that plays in our window, see rest.rs.
    gif: RefCell<Option<Arc<[u8]>>>,
    playing: RefCell<Option<Gif>>,
    player: Timer,
    /// The sounds, see sounds.rs.
    desk: sounds::Desk,
    /// The newer version there is, and a way to stop its download.
    found: RefCell<Option<Release>>,
    getting: RefCell<Option<Arc<AtomicBool>>>,
}

/// How many are expected to watch, until somebody says otherwise. That is asked anew for each share.
const PEOPLE: i32 = 4;
/// Of what nobody has chosen yet.
const SIZE: (u32, u32) = (1920, 1080);

/// How many can get in at most, and who. Paired friends need no code, also when it is for everyone.
fn admitted(friends: Vec<Known>, friends_only: bool, code: &str, ask: bool, most: usize) -> (usize, Who) {
    let code = code.to_string();
    if friends_only {
        (most.min(friends.len()), Who::Paired(friends))
    } else if friends.is_empty() {
        (most, Who::Code { code, ask, recognise: true })
    } else {
        (most, Who::Both { friends, code, ask })
    }
}

struct Shared {
    id: u64,
    state: Sharing,
    /// Empty if it is only for the paired friends.
    code: String,
    manner: Manner,
    /// The newest pictures of the things in both places.
    pictures: [Image; 2],
    /// The place of the one that the page shows large.
    large: usize,
    /// Friends may choose which one to see.
    choose: bool,
    running: Arc<Running>,
    thread: JoinHandle<()>,
    /// The friend who asked for it.
    asker: Option<String>,
    /// It is only for friends, and nobody is asked about, whatever the settings say.
    unasked: bool,
    /// For whom it is, if there is one invite for all of them.
    whom: Option<Whom>,
    /// Pauses while nobody is at this PC.
    minds: bool,
    /// When somebody was let in last.
    yes: Option<Instant>,
    playful: sounds::Playful,
}

/// What both threads know about a share.
#[derive(Default)]
struct Running {
    control: OnceLock<Control>,
    stopped: AtomicBool,
}

impl Running {
    fn stop(&self) {
        self.stopped.store(true, SeqCst);
        self.control.get().inspect(|c| c.stop());
    }
}

/// How long a question is there before it can be answered. The engine takes no answer earlier either.
const READING: Duration = Duration::from_millis(600);

struct Watched {
    id: u64,
    /// The name, if it is a paired friend, and what stands for them in the settings.
    friend: Option<String>,
    tag: Option<String>,
    state: Watching,
    remote: Remote,
    thread: JoinHandle<()>,
    overlay: Option<Rc<Overlay>>,
    figures: bool,
    /// Their soundboard, and whether we hear nothing of it.
    jam: Hearing,
    deaf: bool,
}

/// Runs the app until somebody ends it. With `aside` it starts beside the clock, without its window. `updated` says how an
/// update went that has just been made.
pub fn run(motion: Motion, light: Option<bool>, aside: bool, updated: Option<bool>) -> Result<()> {
    let settings = Settings::load();
    settings.advanced.video_engine.choose();
    let first = settings.general.check_for_updates.is_none() && !aside && updated.is_none();
    // Only if the home page comes right away. Otherwise it would lie around until somebody goes there.
    let early = (!aside && !first && updated.is_none()).then(picks::begin);
    let app = App::open(settings, motion, light, aside)?;
    app.early.set(early);
    if first {
        app.welcome();
    }
    app.begin_around();
    motion.allow_and(&app.window, &app.light, |w| w.get_live(), happened);
    let window = app.window.as_weak();
    let light = app.light.clone();
    slint::spawn_local(async move {
        let Some(window) = window.upgrade() else { return };
        // Its frame has the right colour from the beginning.
        native::made(window.window()).await;
        motion::dress(&window, light.get());
        // Without a place beside the clock, nobody could ever get at it.
        later(move |app| {
            if !aside || app.tray.borrow().is_none() {
                app.show_window();
            }
            if let Some(worked) = updated {
                app.updated(worked);
            }
            updates::tidy();
            Settings::forget_old();
        });
    })?;
    slint::run_event_loop_until_quit()?;
    // Whoever is still connected should hear that it is over. But a thread that hangs must not keep the app.
    let begun = Instant::now();
    while app.leaving.borrow().iter().any(|t| !t.is_finished()) && begun.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Something happened to the window. A page that would go away by itself stays once somebody clicks or types.
fn happened(event: &WindowEvent) {
    sounds::takes(event);
    let pressed = match event {
        WindowEvent::MouseInput { state, .. } => state.is_pressed(),
        WindowEvent::KeyboardInput { event, .. } => event.state.is_pressed(),
        _ => false,
    };
    if pressed && let Some(app) = APP.with_borrow(Weak::upgrade) {
        app.window.invoke_stay();
    }
}

/// Brings the window to the front, because somebody started the app again.
pub fn come_forward() {
    later(App::show_window);
}

impl App {
    /// The window with everything behind it. Nothing of it can be seen yet.
    fn open(settings: Settings, motion: Motion, light: Option<bool>, aside: bool) -> Result<Rc<Self>> {
        let app = Rc::new(Self {
            window: MainWindow::new()?,
            motion,
            light: Rc::new(light.or(settings.general.theme.light()).into()),
            picks: Default::default(),
            looker: Default::default(),
            early: Default::default(),
            chooses: Choosing::Nothing.into(),
            drafts: Default::default(),
            settings: Store::new(settings),
            before_reset: Default::default(),
            known: Default::default(),
            share: Default::default(),
            watch: Default::default(),
            leaving: Default::default(),
            monitors: Default::default(),
            pairing: Default::default(),
            doors: Default::default(),
            people: Default::default(),
            faces: Default::default(),
            eyes: Default::default(),
            looks: Default::default(),
            counted: Default::default(),
            dropped: Default::default(),
            last: Default::default(),
            share_failed: Default::default(),
            copied: Default::default(),
            volume: 1.0.into(),
            echo_said: Default::default(),
            count: Default::default(),
            clock: Default::default(),
            glances: Default::default(),
            ear: Default::default(),
            ticks: Default::default(),
            tray: Default::default(),
            bar: Default::default(),
            away: aside.into(),
            line: Default::default(),
            hung: Default::default(),
            friends: Default::default(),
            pals: Default::default(),
            wants: Default::default(),
            only: Default::default(),
            going: Default::default(),
            results: Default::default(),
            peace: Default::default(),
            corner: Default::default(),
            rang: Default::default(),
            tending: Default::default(),
            again: Default::default(),
            sharing: Default::default(),
            noted: Default::default(),
            note: Default::default(),
            shortcuts: Default::default(),
            daily: Default::default(),
            gif: Default::default(),
            playing: Default::default(),
            player: Default::default(),
            desk: Default::default(),
            found: Default::default(),
            getting: Default::default(),
        });
        APP.set(Rc::downgrade(&app));
        // Slint knows of the languages once there is a window.
        speak(app.settings.borrow().general.language);
        app.connect();
        Ok(app)
    }

    fn connect(&self) {
        let w = &self.window;
        // Everything goes through here, so that nothing keeps the app alive that belongs to it.
        macro_rules! on {
            ($($on:ident($($arg:ident),*) => $act:expr;)*) => {
                $(w.$on(move |$($arg),*| {
                    if let Some(app) = APP.with_borrow(Weak::upgrade) {
                        let act: fn(&App, $(on!(@any $arg)),*) = $act;
                        act(&app, $($arg.into()),*);
                    }
                });)*
            };
            (@any $arg:ident) => { _ };
        }
        on! {
            on_went(page) => |app, page: Page| app.went(page);
            on_preview_changed() => |app| app.play(false);
            on_code_edited(text) => |app, text: SharedString| app.typed(&text);
            on_code_reached() => |app| app.look_at_clipboard();
            on_use_offer() => |app| {
                let text = app.copied.take().unwrap_or_default();
                app.window.set_code(text.as_str().into());
                app.typed(&text);
                app.join();
            };
            on_join() => |app| app.join();
            on_watch(name) => |app, name: SharedString| app.watch_friend(&name);
            on_cancel() => |app| app.stop_watching();
            on_searched(text) => |app, text: SharedString| {
                app.picks.borrow_mut().search(&text);
                app.show_picks();
            };
            on_weigh() => |app| app.weigh();
            on_as_usual() => |app| app.as_usual();
            on_step_tune(by) => |app, by: i32| app.step(by);
            on_auto_rate() => |app| app.auto_rate();
            on_aim(fps, longest) => |app, fps: i32, longest: i32| app.aim(fps, longest);
            on_go() => |app| app.go();
            on_copy() => |app| app.copy();
            on_pause() => |app| app.control(Control::pause);
            on_stop() => |app| {
                app.stop_sharing();
                app.window.set_page(Page::Home);
            };
            on_remove(row) => |app, row: i32| app.remove(row as usize);
            on_tailscale() => |_| native::open(Site::Tailscale);
            on_shrink() => |app| app.shrink();
            on_help(way) => |app, way: Help| app.help(way);
            on_welcomed(look) => |app, look: bool| app.welcomed(look);
            on_mind() => |app| app.mind();
            on_go_apart() => |app| app.go_apart();
            on_copy_way(row) => |app, row: i32| app.copy_way(row as usize);
        }
        w.global::<Gate>().on_open(|| later(App::let_friends_in));
        let wish = w.global::<Wish>();
        wish.on_chosen(|| later(App::settle));
        wish.on_reset(|| later(App::reset));
        wish.on_undo_reset(|| later(App::undo_reset));
        wish.on_listen(|which| later(move |app| app.listen(which)));
        wish.on_without(|which| later(move |app| app.set_keys(which, None)));
        wish.on_use_relay(|| later(App::use_relay));
        wish.on_visit(native::open);
        wish.on_choose_gif(|| later(App::choose_gif));
        wish.on_use_gif(|own| later(move |app| app.use_gif(own)));
        // What stands still sends no new picture by itself, and would stay as small as it was.
        wish.on_look(|| later(App::look));
        wish.on_look_outside(|| later(App::look_outside));
        wish.on_update(|| later(App::update));
        wish.on_stop_update(|| later(App::stop_update));
        w.on_types(|text| code::types(&text));
        find::connect(w);
        shrink(w);
        w.window().on_close_requested(|| {
            later(App::close);
            slint::CloseRequestResponse::KeepWindowShown
        });
        w.set_people(PEOPLE);
        w.set_expected(PEOPLE);
        show_settings(w, &self.settings.borrow());
        wish.set_age(updates::age());
        w.set_windows(ModelRc::new(VecModel::<Source>::default()));
        w.set_monitors(ModelRc::new(VecModel::<Source>::default()));
        w.set_viewers(ModelRc::new(VecModel::<Viewer>::default()));
        w.on_in_sight(|| APP.with_borrow(Weak::upgrade).is_some_and(|a| !a.away.get() && !a.window.window().is_minimized()));
        self.connect_asking();
        self.connect_testing();
        self.connect_friends();
        self.connect_memory();
        self.connect_two();
        self.connect_sounds();
        self.connect_people();
        self.load_gif();
        self.connect_profile();
        self.typed("");
    }

    fn went(&self, page: Page) {
        let (choosing, before) = (self.choosing(page), self.chooses.get());
        self.chooses.set(choosing);
        let begins = choosing != before && choosing != Choosing::Nothing;
        // Looking around costs something, so it ends with the choosing.
        let looker = begins.then(|| {
            picks::look(self.early.take(), |seen| {
                later(|app| match seen {
                    Seen::All(all) => {
                        // First whatever was clicked a moment ago.
                        app.weigh();
                        app.picks.borrow_mut().update(all);
                        app.show_picks();
                    }
                    Seen::Picture(id, small) => app.show_picture(id, small),
                })
            })
        });
        if choosing != before {
            self.looker.replace(looker);
            // Nothing old, and nothing chosen from the last time.
            self.picks.take();
            self.drafts.take();
            self.open_two();
            self.window.set_search("".into());
            self.show_picks();
        } else if page == Page::Home && !self.window.get_search().is_empty() {
            // Back on the first page, where everything is beside each other again.
            self.weigh();
            self.picks.borrow_mut().search("");
            self.window.set_search("".into());
            self.show_picks();
        }
        let listening = self.window.global::<Wish>().get_listening();
        if listening != Keys::None {
            self.listen(listening);
        }
        if begins {
            // Nobody gets in without a question because of something that was chosen for another share.
            self.window.set_ask(true);
            self.window.set_sure(false);
            self.window.global::<Board>().set_friends_play(self.settings.borrow().soundboard.access == Access::Friends);
        }
        if choosing != Choosing::Next {
            self.only.take();
        }
        if page != Page::Test {
            self.left_test();
        }
        if matches!(page, Page::Friend | Page::Test) {
            self.tend();
        }
        if begins || choosing == Choosing::Nothing {
            self.meet(page);
        }
        self.pair_page(page == Page::Pair);
        if page == Page::Settings {
            self.open_memory();
        } else {
            self.keep_reset();
        }
        self.play(true);
        self.left_sounds();
        if page == Page::Update {
            self.update_page();
        } else {
            self.left_update();
        }
        if page == Page::Home {
            self.hang_line();
            self.list_friends();
            self.tend();
            self.typed(&self.window.get_code());
            self.copied.take();
            self.window.set_offer(false);
        }
        self.tick();
    }

    /// What is chosen on this page: what is shared next, or something for this share.
    fn choosing(&self, page: Page) -> Choosing {
        match page {
            Page::Picker if self.window.get_instead() => Choosing::Instead,
            Page::Home if !self.away.get() && self.share.borrow().is_none() => Choosing::Next,
            _ => Choosing::Nothing,
        }
    }

    /// The first page for a new share, perhaps for only this friend. Nothing is shared before somebody clicks there.
    fn begin_choosing(&self, only: Option<(String, bool)>) {
        self.only.replace(only);
        self.window.set_instead(false);
        self.chooses.set(Choosing::Nothing);
        if self.window.get_page() == Page::Home {
            self.went(Page::Home);
        } else {
            self.window.set_page(Page::Home);
        }
    }

    // The code of a friend.

    fn typed(&self, text: &str) {
        explain(&self.window, text, self.share.borrow().as_ref().map(|s| s.code.as_str()), self.is_private());
    }

    fn internet(&self) -> Net {
        self.settings.borrow().internet()
    }

    fn is_private(&self) -> bool {
        self.settings.borrow().privacy.private_network
    }

    /// Only when the field for the code is reached, and only to see whether there is a code.
    fn look_at_clipboard(&self) {
        if !self.window.get_code().is_empty() {
            return;
        }
        let own = self.share.borrow().as_ref().map(|s| s.code.clone());
        let fits = |text: &String| {
            let whole = matches!(code::read(text), Typed::Whole(code) if Some(&code) != own.as_ref());
            whole && (!self.is_private() || code::address(text).is_some())
        };
        let found = native::clipboard().filter(fits);
        self.window.set_offer(found.is_some());
        self.window.set_pairs(found.as_deref().is_some_and(code::pairs));
        let note = if found.is_some() { self.window.global::<Say>().invoke_copied_one() } else { Default::default() };
        self.window.set_code_note(note);
        self.copied.replace(found);
    }

    fn join(&self) {
        let text = self.window.get_code();
        if code::pairs(&text) {
            self.window.set_code("".into());
            return self.pair(Some(text.into()));
        }
        if let Typed::Whole(code) = code::read(&text) {
            self.window.set_code("".into());
            self.typed("");
            self.watch(Goal::Code(code, code::address(&text)));
        }
    }

    // Choosing what to share.

    fn show_picks(&self) {
        let picks = self.picks.borrow();
        let (windows, monitors): (Vec<&Found>, _) = picks.shown().partition(|f| f.target.is_window());
        let say = self.window.global::<Say>();
        let whole = |(n, f): (usize, &Found)| Source {
            id: f.target.id().to_string().into(),
            name: say.invoke_monitor(n as i32 + 1),
            size: match native::rate_of(f.target.id()) {
                Some(rate) => format!("{} x {}, {rate} Hz", f.size.0, f.size.1),
                None => format!("{} x {}", f.size.0, f.size.1),
            }
            .into(),
            monitor: true,
            taken: picks.taken(f).map_or(0, |place| place as i32 + 1),
            ..Default::default()
        };
        let source = |f| Source { taken: picks.taken(f).map_or(0, |place| place as i32 + 1), ..source(f) };
        fill(&self.window.get_windows(), windows.into_iter().map(source).collect());
        fill(&self.window.get_monitors(), monitors.into_iter().enumerate().map(whole).collect());
        self.window.set_open_windows(picks.windows() as i32);
        self.window.set_chosen(picks.place().map_or(-1, |p| p as i32));
        drop(picks);
        self.weigh();
    }

    fn show_picture(&self, id: isize, small: Small) {
        let (id, picture) = (id.to_string(), picture(small.size, &small.rgba));
        for all in [self.window.get_windows(), self.window.get_monitors()] {
            if let Some((row, mut source)) = all.iter().enumerate().find(|(_, s)| s.id == id) {
                source.picture = picture.clone();
                all.set_row_data(row, source);
            }
        }
        self.show_pair();
    }

    /// How large the picture on the page is. A few more pixels than there are make letters easier to read.
    fn sharp_size(&self) -> (u32, u32) {
        let wide = self.window.global::<Room>().get_sharp_wide().max(320) as u32 * 5 / 4;
        (wide, wide)
    }

    /// Takes over what is chosen in the picker, and shows what that needs.
    fn weigh(&self) {
        let w = &self.window;
        if self.looker.borrow().is_none() {
            return;
        }
        let (size, room, thing) = {
            let mut picks = self.picks.borrow_mut();
            // What is on the page belongs to what was chosen until now.
            if let Some(draft) = self.drafts.borrow_mut().now() {
                draft.sound = w.get_sound();
                draft.quality = w.get_quality().clamp(0, 2) as usize;
                draft.fine_tune(w.get_tune(), picks.chosen().map_or(SIZE, |f| f.size));
            }
            if let Ok(place) = usize::try_from(w.get_chosen()) {
                picks.choose(place);
            }
            (picks.chosen().map_or(SIZE, |f| f.size), picks.most().unwrap_or(SIZE), picks.thing())
        };
        let settings = self.settings.borrow();
        let last = settings.last(&thing);
        let manner = match self.running_manner() {
            Some(manner) => manner,
            None => {
                let mut drafts = self.drafts.borrow_mut();
                let other = drafts.go(&thing, last.unwrap_or_else(|| settings.usual()));
                let manner = *drafts.now().expect("just chosen");
                if other {
                    show_manner(w, &manner);
                }
                manner
            }
        };
        let (limits, format) = manner.plan(size);
        // What friends get at most, and which limits there are to choose from.
        let (most_size, own) = (limits.suit(room, format.fps), room.0.max(room.1));
        w.set_own(own as i32);
        w.set_own_size(format!("{} x {}", size.0, size.1).into());
        w.set_tune_longest(limits.longest.filter(|longest| *longest < own).unwrap_or(0) as i32);
        w.set_tune_size(format!("{} x {}", most_size.width, most_size.height).into());
        w.set_tune_fps(format.fps as i32);
        // Of two things, this is about the one that comes first, like the sizes beside it.
        w.set_rate((format.bitrate as f64 / 1e6).round() as i32);
        w.set_tune_mbps(manner.tune.and_then(|t| t.mbps).unwrap_or(0) as i32);
        w.set_remembers(settings.sharing.remember_per_program);
        w.set_past(match past(&manner, last.as_ref(), &settings.usual()) {
            Past::New if thing == Thing::Nameless => Before::Plain,
            Past::Plain => Before::Plain,
            Past::Last => Before::Last,
            Past::New => Before::New,
            Past::Usual => Before::Usual,
        });
        self.show_pair();
    }

    /// Something else in a share goes on in the same manner.
    fn running_manner(&self) -> Option<Manner> {
        let share = self.share.borrow();
        share.as_ref().filter(|_| self.window.get_instead()).map(|s| s.manner)
    }

    /// Back to what is usual, or from there to how it was the last time.
    fn as_usual(&self) {
        self.weigh();
        let usual = self.settings.borrow().usual();
        let last = self.settings.borrow().last(&self.picks.borrow().thing());
        if let Some(draft) = self.drafts.borrow_mut().now() {
            *draft = last.filter(|_| draft.same(&usual)).unwrap_or(usual);
            show_manner(&self.window, draft);
        }
        self.weigh();
    }

    fn step(&self, by: i32) {
        self.weigh();
        let size = self.picks.borrow().chosen().map_or(SIZE, |f| f.size);
        if let Some(draft) = self.drafts.borrow_mut().now() {
            draft.step(by > 0, size);
            show_manner(&self.window, draft);
        }
        self.weigh();
    }

    /// The rate goes along with the size and the pictures per second again.
    fn auto_rate(&self) {
        self.weigh();
        if let Some(draft) = self.drafts.borrow_mut().now() {
            draft.auto_rate();
        }
        self.weigh();
    }

    /// Another number of pictures per second, or another size, in place of the quality.
    fn aim(&self, fps: i32, longest: i32) {
        self.weigh();
        if let Some(draft) = self.drafts.borrow_mut().now() {
            draft.aim(fps.max(0) as u32, longest.max(0) as u32);
            show_manner(&self.window, draft);
        }
        self.weigh();
    }

    fn go(&self) {
        self.weigh();
        let w = &self.window;
        let Some(found) = self.picks.borrow().chosen().cloned() else { return };
        let (crew, expected) = (self.is_crew(), w.get_people().clamp(1, 16) as usize);
        let whom = if crew { self.chosen_now() } else { Whom::Everyone };
        if w.get_instead() && self.share.borrow().is_some() {
            self.go_on_with(found, w.global::<Both>().get_more());
        } else {
            let manner = self.drafts.borrow_mut().now().map_or_else(Manner::default, |m| *m);
            let (limits, format) = manner.plan(found.size);
            self.settings.change(|s| s.note(&self.picks.borrow().thing(), manner));
            let friends_only = w.get_friends_only();
            let only_them = w.get_only_them() && friends_only;
            let only = self.only.borrow().clone();
            let is_only = |name: &str| only.as_ref().is_some_and(|(one, _)| one == name);
            let asker = only.clone().filter(|(_, asked)| *asked).map(|(name, _)| name);
            let mut expects = None;
            let code = if friends_only { String::new() } else { beam::code::generate() };
            let ask = w.get_ask();
            let (people, who) = match Book::open().and_then(|b| b.friends()) {
                Ok(mut friends) => {
                    expects = friends.iter().find(|f| asker.as_ref() == Some(&f.name)).cloned();
                    if only_them {
                        friends.retain(|f| is_only(&f.name));
                    }
                    admitted(friends, friends_only, &code, ask, expected)
                }
                Err(error) if friends_only => return self.complain(state::trouble(&error, false), true),
                // Without the list, everybody can still come with the code.
                Err(_) => admitted(Vec::new(), false, &code, ask, expected),
            };
            w.set_friends_too(matches!(who, Who::Both { .. }));
            w.set_unasked(!friends_only && !ask);
            let unasked = friends_only && !ask;
            let settings = self.settings.borrow().clone();
            let friends_play = w.global::<Board>().get_friends_play();
            let part = self.part(&found, &manner, None);
            let second = self.picks.borrow().second().cloned();
            let second = second.map(|found| (self.part(&found, &manner, Some(&part.name)), found.target));
            let pictures = second.as_ref().map(|(part, _)| self.picture_of(part.id)).unwrap_or_default();
            let options = Options {
                target: found.target,
                name: part.name.clone(),
                second: second.clone().map(|(part, target)| (target, part.name)),
                let_choose: settings.sharing.viewers_choose_source,
                swap_key: settings.shortcuts.swap,
                limits,
                fps: format.fps,
                sound: manner.sound,
                people: Some(people),
                who,
                asks: if unasked { Asks::Nobody } else { settings.privacy.join_approval },
                without_key: "Resume in the beam window",
                pause_key: settings.shortcuts.pause,
                when_away: settings.sharing.pause_when_locked,
                gif: self.gif.borrow().clone(),
                sounds: self.sounds(friends_play, false),
                leave_out: settings.leave_out(),
                upload: settings.most(),
                // Whoever asked hears of it anyway, and there is nobody else.
                tell_friends: settings.friends.send_share_alerts && !(asker.is_some() && only_them),
                hello: whom.clone(),
                expects,
            };
            let whom = (crew && !code.is_empty()).then_some(whom);
            self.share(options, Sharing::new(part, second.map(|s| s.0), people), code, whom, manner);
            if let Some(share) = self.share.borrow_mut().as_mut() {
                share.asker = asker;
                share.unasked = unasked;
                share.pictures[1] = pictures;
            }
        }
        self.show_share();
        w.set_page(Page::Sharing);
    }

    // Sharing.

    /// To be called before a share gets to see a monitor.
    fn cover_from(&self, share: u64) {
        self.monitors.borrow_mut().insert(share);
        self.cover();
        native::drawn_anew();
    }

    /// Whether our windows have to be hidden from everything that captures the screen.
    fn covers(&self) -> bool {
        !self.monitors.borrow().is_empty() && !self.settings.borrow().privacy.show_beam_in_capture
    }

    /// Viewers of a monitor must not see codes and questions. The rest of the time our windows are like any others, so
    /// that they can be used from afar.
    fn cover(&self) {
        let hide = self.covers();
        let done = |window: &slint::Window| native::handle(window).is_some_and(|h| native::hide_from_capture(h, hide));
        self.window.set_exposed(!done(self.window.window()) && hide);
        self.window.set_seen(!hide && !self.monitors.borrow().is_empty());
        self.corner.borrow().as_ref().inspect(|corner| _ = done(corner.window()));
        // The video too. Someone who shares and watches at once would show it to itself without end.
        if let Some(overlay) = self.watch.borrow().as_ref().and_then(|w| w.overlay.as_ref()) {
            overlay.cover(hide);
        }
    }

    fn share(&self, options: Options, state: Sharing, code: String, whom: Option<Whom>, manner: Manner) {
        self.stop_sharing();
        self.stop_test();
        let (id, options_play) = (self.next(), options.sounds.friends_play);
        if state.parts.iter().flatten().any(|p| p.monitor) {
            self.cover_from(id);
        }
        let before = std::mem::take(&mut *self.leaving.borrow_mut());
        let running = Arc::new(Running::default());
        let (private, internet) = (self.is_private() && !self.window.get_apart(), self.internet());
        let diary = std::sync::Mutex::new(crate::diary::Diary::new());
        let tell: Tell = Arc::new(move |event| match event {
            Event::Looks(look) => diary.lock().unwrap().note(&look),
            event => later(move |app| app.share_told(id, event)),
        });
        let thread = std::thread::spawn({
            let running = running.clone();
            move || {
                // The pause key and the sound can only belong to one share.
                before.into_iter().for_each(|t| _ = t.join());
                let result = catch_unwind(AssertUnwindSafe(|| {
                    if running.stopped.load(SeqCst) {
                        return Ok(());
                    }
                    let net = if private { private::host()? } else { internet };
                    let share = Share::open(net, options, tell)?;
                    _ = running.control.set(share.control());
                    if running.stopped.load(SeqCst) {
                        running.stop();
                    }
                    share.run()
                }));
                let result = result.unwrap_or_else(|_| Err(anyhow::anyhow!("beam made a mistake")));
                later(move |app| app.share_ended(id, result));
            }
        });
        self.window.set_since(native::time_of_day().into());
        self.window.set_copied(false);
        // What was chosen stays there until there is a picture of the share itself.
        let shown = state.now().map(|p| self.picture_of(p.id)).unwrap_or_default();
        self.window.set_preview(shown);
        fill::<Viewer>(&self.window.get_viewers(), Vec::new());
        let minds = self.settings.borrow().sharing.pause_when_locked;
        self.window.set_minds(minds);
        self.window.global::<Board>().set_view(View::Play);
        let playful = sounds::Playful::new(options_play);
        let choose = self.settings.borrow().sharing.viewers_choose_source;
        self.window.global::<Both>().set_choose(choose);
        let (pictures, large, asker) = Default::default();
        let shared = Shared {
            id,
            state,
            code,
            manner,
            pictures,
            large,
            choose,
            running,
            thread,
            asker,
            unasked: false,
            whom,
            minds,
            yes: None,
            playful,
        };
        self.share.replace(Some(shared));
        self.set_shortcuts();
        self.start_clock();
        self.echo();
    }

    fn share_told(&self, id: u64, event: Event) {
        let event = match event {
            Event::Brought(new) => return later(move |app| app.brought(new)),
            other => other,
        };
        let mut share = self.share.borrow_mut();
        let Some(share) = share.as_mut().filter(|s| s.id == id) else { return };
        // Whoever got in with a yes just now is no news.
        if let Event::Joined { viewer, .. } = &event
            && share.yes.is_none_or(|yes| yes.elapsed() > Duration::from_secs(10))
        {
            let viewer = viewer.clone();
            later(move |app| app.came(viewer));
        }
        let from = match &event {
            Event::Joined { viewer, .. } => viewer.from,
            Event::Asked(question) => question.from,
            _ => None,
        };
        // Somebody may have a new PC.
        if share.whom.is_some() && from.is_some_and(|ip| self.owner(ip).is_none()) {
            later(App::look_for_people);
        }
        match &event {
            Event::Played(heard) => {
                let heard = heard.clone();
                later(move |app| app.heard_sound(Some(heard)));
            }
            Event::Hushed => later(|app| app.heard_sound(None)),
            // What was changed before that reached nobody.
            Event::Invitation(_) => later(App::deal),
            Event::AsksNow => self.window.set_unasked(false),
            Event::Complete { .. } => self.window.set_friends_too(false),
            _ => {}
        }
        if matches!(event, Event::Returned(..)) {
            later(App::tell_bar);
        }
        if let Event::Closed { now: Some(name), .. } = &event {
            let name = name.clone();
            later(move |app| app.took_over(name));
        }
        if matches!(event, Event::Reachable) {
            later(move |app| app.shows(id));
        }
        if share.state.hear(event) == Todo::Ask && self.settings.borrow().notifications.sound {
            native::ring();
        }
        later(App::tend);
        later(App::tick);
    }

    fn control(&self, act: impl Fn(&Control)) {
        if let Some(control) = self.share.borrow().as_ref().and_then(|s| s.running.control.get()) {
            act(control);
        }
    }

    fn copy(&self) {
        let Some(code) = self.share.borrow().as_ref().map(|s| s.code.clone()) else { return };
        self.window.set_copied(engine::copy(&code).is_ok());
        Timer::single_shot(Duration::from_secs(3), || later(|app| app.window.set_copied(false)));
    }

    /// The code along with one of the addresses. Friends need only theirs.
    fn copy_way(&self, row: usize) {
        let text = self.share.borrow().as_ref().and_then(|s| {
            let address = s.state.places.get(row)?.1.address;
            let theirs = s.code.is_empty() || !s.state.places[row].0.is_empty();
            Some(if theirs { address.to_string() } else { code::with_address(&s.code, address) })
        });
        if text.is_some_and(|t| engine::copy(&t).is_ok()) {
            self.window.set_copied_way(row as i32);
            Timer::single_shot(Duration::from_secs(3), || later(|app| app.window.set_copied_way(-1)));
        }
    }

    fn remove(&self, row: usize) {
        let viewers = self.window.get_viewers();
        let Some(mut viewer) = viewers.row_data(row).filter(|v| !v.leaving && v.is == Is::Watching) else { return };
        if let Ok(id) = viewer.id.parse() {
            let mut friend = None;
            if let Some(control) = self.share.borrow().as_ref().and_then(|s| s.running.control.get()) {
                friend = control.watchers().into_iter().find(|w| w.viewer.id == id).and_then(|w| w.viewer.friend);
                control.remove(id);
            }
            friend.inspect(|name| self.is_removed(name));
        }
        viewer.leaving = true;
        viewers.set_row_data(row, viewer);
        self.window.set_watching(viewers.iter().filter(|v| !v.leaving && v.is == Is::Watching).count() as i32);
    }

    fn stop_sharing(&self) {
        if let Some(share) = self.share.take() {
            self.glances.stop();
            share.running.stop();
            share.asker.as_ref().inspect(|asker| self.shows_no_more(asker));
            // Questions about it are over, and others may come now.
            later(App::tend);
            self.leaving.borrow_mut().push(share.thread);
            self.set_shortcuts();
            self.settings.save();
        }
        self.show_share();
        self.show_board();
    }

    fn share_ended(&self, id: u64, result: Result<()>) {
        // Only now nothing is captured any more.
        self.monitors.borrow_mut().remove(&id);
        self.show_busy();
        self.cover();
        if self.share.borrow().as_ref().is_none_or(|s| s.id != id) {
            return;
        }
        let monitor = self.share.borrow().as_ref().is_some_and(|s| s.state.now().is_some_and(|p| p.monitor));
        self.stop_sharing();
        match result {
            Err(error) => self.complain(state::trouble(&error, monitor), true),
            Ok(()) => self.window.set_page(Page::Home),
        }
    }

    /// Everything about the share that can be seen, except for what changes all the time.
    fn show_share(&self) {
        self.show_share_here();
        self.show_around();
    }

    fn show_share_here(&self) {
        let w = &self.window;
        let swapped = self.share.borrow_mut().as_mut().and_then(|share| {
            let shown = share.state.shown;
            (!share.state.paused && std::mem::replace(&mut share.large, shown) != shown).then(|| share.pictures[shown].clone())
        });
        let share = self.share.borrow();
        w.set_live(share.is_some());
        w.global::<Theme>().set_paused(share.as_ref().is_some_and(|s| s.state.paused));
        if let Some(picture) = swapped {
            w.set_preview(picture);
        }
        let Some(share) = share.as_ref() else {
            w.set_code_lines(ModelRc::default());
            w.set_preview(Image::default());
            let both = w.global::<Both>();
            both.set_there(false);
            both.set_note("".into());
            return;
        };
        let state = &share.state;
        self.show_both(share);
        w.set_what(state.now().map(|p| p.title.as_str()).unwrap_or_default().into());
        w.set_open(state.open);
        w.set_expected(state.people as i32);
        w.set_code_hidden(state.shut);
        w.set_notice(state.notice());
        let (returned, gone) = state.returned();
        w.set_returned(returned);
        w.set_gone(gone);
        w.set_pause_key(if state.open && Pause::has_key() { w.global::<Wish>().get_pause() } else { "".into() });
        let lines = if state.open && !state.shut { code::lines(&share.code) } else { Vec::new() };
        if w.get_code_lines().row_count() != lines.len() {
            w.set_code_lines(ModelRc::new(VecModel::from_iter(lines.into_iter().map(SharedString::from))));
        }
        // The addresses of a share that runs for days change.
        if !w.get_ways().iter().map(|w| w.address).eq(state.places.iter().map(|(_, p)| p.address.to_string())) {
            self.show_ways(state);
            self.look_at_doors(state.places.iter().map(|(_, place)| place));
        }
    }

    fn show_ways(&self, state: &Sharing) {
        self.window.set_ways(self.ways(state.places.iter().map(|(friend, place)| (&friend[..], place))));
    }

    fn show_viewers(&self) {
        let share = self.share.borrow();
        let Some(share) = share.as_ref() else { return };
        let Some(control) = share.running.control.get() else { return };
        let say = self.window.global::<Say>();
        let all = self.window.get_viewers();
        let watchers = control.watchers();
        // Nobody can get more than their part of the upload, so that is good.
        let part = self.settings.borrow().most().map_or(u64::MAX, |all| all * 8 / 10 / watchers.len().max(1) as u64);
        let sees = |w: &beam::event::Watcher| share.state.parts[w.sees].as_ref();
        self.show_who(share, &watchers);
        // Whoever has no name has a number.
        let letter = |w: &beam::event::Watcher| match &w.viewer.friend {
            Some(name) => hello::letter(name).into(),
            None => w.viewer.id.to_string().into(),
        };
        let row = |w: &beam::event::Watcher| Viewer {
            id: w.viewer.id.to_string().into(),
            name: self.name_of(&w.viewer),
            route: w.route.as_ref().map_or_else(Default::default, |r| say.invoke_route(r.relayed)),
            delay: w.route.as_ref().map_or_else(Default::default, |r| format!("{} ms", r.rtt.as_millis()).into()),
            mark: state::mark(w, sees(w).map_or(0, |p| p.most).min(part)),
            // Everybody else sees what is on show.
            about: sees(w)
                .filter(|_| w.picked)
                .map_or_else(Default::default, |p| say.invoke_sees(p.name.as_str().into(), "".into())),
            letter: letter(w),
            hue: hello::hue(&self.name_of(&w.viewer)),
            ..Default::default()
        };
        let mut rows: Vec<Viewer> = watchers.iter().map(row).collect();
        self.window.set_watching(rows.len() as i32);
        self.introduce(share, &watchers, &mut rows);
        // Who has just left closes the gap first, and is gone the next time.
        for (place, old) in all.iter().enumerate() {
            // Whoever only changes what they do has a line all the time.
            if !old.leaving && old.is == Is::Watching && !rows.iter().any(|r| r.id == old.id) {
                rows.insert(place.min(rows.len()), Viewer { leaving: true, ..old });
            }
        }
        fill(&all, rows);
    }

    // Watching.

    /// One click on a friend. In private mode it takes their address as well.
    fn watch_friend(&self, name: &str) {
        // Typed on the page of this friend, and not of another one before.
        let here = self.is_private() && self.window.get_page() == Page::Friend;
        let address = code::address(&self.window.global::<Pals>().get_address()).filter(|_| here);
        if self.is_private() && address.is_none() {
            self.open_friend(name);
            return self.window.set_page(Page::Friend);
        }
        self.watch(Goal::Friend(name.into(), address));
    }

    fn watch(&self, goal: Goal) {
        let (code, friend, address) = match goal.clone() {
            Goal::Pair => return self.window.set_page(Page::Pair),
            Goal::Friend(name, address) => (String::new(), Some(name), address),
            Goal::Code(code, address) => (code, None, address),
        };
        // They are watched already. Another start would take the picture away, and they could be asked about us once more.
        let same = self.watch.borrow().is_some() && self.last.borrow().as_ref() == Some(&goal);
        let overlay = self.watch.borrow().as_ref().and_then(|w| w.overlay.clone());
        if same && (overlay.is_some() || self.window.get_page() == Page::Waiting) {
            _ = overlay.inspect(|o| o.come_forward());
            return;
        }
        self.stop_watching();
        if self.is_private() && address.is_none() {
            return self.window.set_page(Page::Home);
        }
        self.stop_test();
        let id = self.next();
        self.last.replace(Some(goal));
        let remote = Remote::default();
        self.window.set_who(friend.as_deref().map(state::plain).unwrap_or_default().into());
        // Without a name, because the taskbar shows it, and viewers of a monitor can see that.
        let say = self.window.global::<Say>();
        let title = say.invoke_screen().to_string();
        let tell: Tell = Arc::new(move |event| later(move |app| app.watch_told(id, event)));
        let internet = self.internet();
        let thread = std::thread::spawn({
            let (remote, friend) = (remote.clone(), friend.clone());
            move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    let host = match friend {
                        Some(name) => Host::friend(&Book::open()?.find(&name)?),
                        None => Host::code(&code),
                    };
                    let net = address.map_or(Ok(internet), private::viewer)?;
                    // Always locked down: whatever a friend's PC sends is decoded where it can do no harm.
                    Watch::join(net, address, host, true, &remote, tell)?.run(Some(Led { title }))
                }));
                let result = result.unwrap_or_else(|_| Err(anyhow::anyhow!("beam made a mistake")));
                let result = result.map_err(state::look_closer);
                later(move |app| app.watch_ended(id, result));
            }
        });
        self.watch.replace(Some(Watched {
            id,
            tag: friend.as_deref().and_then(Self::tag),
            friend,
            state: Watching::default(),
            remote,
            thread,
            overlay: None,
            figures: false,
            jam: Hearing::default(),
            deaf: !self.settings.borrow().soundboard.hear_friends,
        }));
        self.window.set_number("".into());
        self.window.set_page(Page::Waiting);
        self.start_clock();
    }

    fn watch_told(&self, id: u64, event: Event) {
        let mut watch = self.watch.borrow_mut();
        let Some(watch) = watch.as_mut().filter(|w| w.id == id) else { return };
        watch.state.hear(&event);
        watch.jam.hear(&event);
        if matches!(event, Event::Played(_) | Event::Hushed | Event::Buttons(_)) {
            later(App::beat);
        }
        let overlay = watch.overlay.clone();
        match event {
            Event::Announced { number } => self.window.set_number(number.into()),
            Event::Window(Act::Opened(video)) => {
                watch.state.doubt = watch.friend.is_none().then(|| Instant::now() + engine::DOUBT);
                let volume = self.volume_of(watch.tag.as_deref());
                watch.remote.volume((volume * 100.0) as u32);
                watch.remote.sounds(self.settings.borrow().soundboard.friends_volume, watch.deaf);
                let (say, name) = (self.window.global::<Say>(), self.window.get_who());
                watch.remote.sign(Signs {
                    away: say.invoke_rest_away(name.clone()).into(),
                    wait: say.invoke_rest_wait().into(),
                    paused: say.invoke_rest_paused(name).into(),
                });
                watch.overlay = self.overlay(video, watch.friend.as_deref(), volume).ok();
                if native::in_front() {
                    native::to_front(video);
                }
                self.window.set_page(if self.window.get_live() { Page::Sharing } else { Page::Home });
                later(App::echo);
            }
            Event::Window(act) => {
                let Some(overlay) = overlay else { return };
                match act {
                    Act::Stirred => overlay.stir(),
                    Act::Placed => overlay.follow(),
                    Act::Tab => overlay.take_keyboard(),
                    Act::Figures => overlay.window.set_show_figures(!overlay.window.get_show_figures()),
                    Act::Muted(muted) => overlay.window.set_muted(muted),
                    Act::Choose => later(App::pick_other),
                    Act::Escape => later(App::escape),
                    Act::Opened(_) => {}
                }
            }
            _ => {}
        }
        watch.write(&self.window);
    }

    fn overlay(&self, video: isize, friend: Option<&str>, volume: f32) -> Result<Rc<Overlay>> {
        crate::quiet_window();
        let window = ControlsWindow::new()?;
        let say = window.global::<Say>();
        window.set_who(friend.map_or_else(|| say.invoke_screen(), |name| say.invoke_screen_of(state::plain(name).into())));
        window.set_volume(volume);
        window.on_used(|| later(|app| app.with_overlay(Overlay::stir)));
        window.on_escape(|| later(App::escape));
        window.on_fullscreen(|| later(|app| app.with_overlay(Overlay::full_screen)));
        window.on_mini(|| later(|app| app.with_overlay(Overlay::mini)));
        window.on_grab(|| later(|app| app.with_overlay(Overlay::grab)));
        window.on_pull(|| later(|app| app.with_overlay(Overlay::pull)));
        window.on_leave(|| later(App::stop_watching));
        self.connect_offer(&window);
        self.connect_drawer(&window, friend);
        window.on_grown(|| later(|app| app.with_overlay(Overlay::follow)));
        window.on_changed_on_top(move |on| native::set_on_top(video, on));
        window.on_changed_muted(|on| later(move |app| app.with_remote(|r| r.mute(on))));
        window.on_changed_figures(|on| {
            later(move |app| {
                if let Some(watch) = app.watch.borrow_mut().as_mut() {
                    watch.figures = on;
                    watch.write(&app.window);
                }
            })
        });
        window.on_changed_volume(|volume| {
            later(move |app| {
                app.set_volume(volume);
                app.with_remote(|r| r.volume((volume * 100.0) as u32));
            })
        });
        self.motion.allow(&window, &Rc::new(Some(false).into()), |_| false);
        window.global::<Theme>().set_still(!self.motion.wanted());
        let overlay = Overlay::new(window, video);
        let weak = Rc::downgrade(&overlay);
        slint::spawn_local(async move {
            let Some(overlay) = weak.upgrade() else { return };
            if let Some(handle) = native::made(overlay.window.window()).await {
                let Some(app) = APP.with_borrow(Weak::upgrade) else { return };
                overlay.ready(handle, app.covers());
            }
        })?;
        Ok(overlay)
    }

    fn volume_of(&self, tag: Option<&str>) -> f32 {
        let Some(tag) = tag else { return self.volume.get() };
        self.settings.borrow().remembered.friend_volumes.get(tag).map_or(1.0, |percent| *percent as f32 / 100.0)
    }

    /// Kept for a friend, and written down when we stop watching.
    fn set_volume(&self, volume: f32) {
        let Some(tag) = self.watch.borrow().as_ref().and_then(|w| w.tag.clone()) else { return self.volume.set(volume) };
        self.settings.adjust(|s| match (volume * 100.0).round() as u32 {
            100 => s.remembered.friend_volumes.remove(&tag),
            percent => s.remembered.friend_volumes.insert(tag, percent),
        });
    }

    fn with_overlay(&self, act: impl Fn(&Overlay)) {
        let overlay = self.watch.borrow().as_ref().and_then(|w| w.overlay.clone());
        overlay.inspect(|o| act(o));
    }

    fn with_remote(&self, act: impl Fn(&Remote)) {
        self.watch.borrow().as_ref().inspect(|w| act(&w.remote));
    }

    fn escape(&self) {
        let overlay = self.watch.borrow().as_ref().and_then(|w| w.overlay.clone());
        if overlay.is_some_and(|o| o.escape()) {
            self.stop_watching();
        }
    }

    /// Both share with sound, so each may hear themselves from the other's PC.
    fn echo(&self) {
        let sound = self.share.borrow().as_ref().is_some_and(|s| s.manner.sound);
        if let Some(watch) = self.watch.borrow_mut().as_mut().filter(|w| sound && w.overlay.is_some())
            && !self.echo_said.replace(true)
        {
            watch.state.echo = Some(Instant::now() + Duration::from_secs(10));
        }
    }

    fn stop_watching(&self) {
        if let Some(watch) = self.watch.take() {
            self.settings.save();
            watch.remote.stop();
            self.leaving.borrow_mut().push(watch.thread);
        }
        self.show_busy();
        if self.window.get_page() == Page::Waiting {
            self.window.set_page(Page::Home);
        }
    }

    fn watch_ended(&self, id: u64, result: Result<()>) {
        let Some(watch) = self.watch.borrow_mut().take_if(|w| w.id == id) else { return };
        let trouble = watch.state.over.clone().or_else(|| result.err().map(|e| state::trouble(&e, false)));
        self.leaving.borrow_mut().push(watch.thread);
        drop(watch.overlay);
        self.show_busy();
        self.settings.save();
        match trouble {
            Some(trouble) => self.complain(trouble, false),
            // They closed the video themselves.
            None if self.window.get_page() == Page::Waiting => self.window.set_page(Page::Home),
            None => {}
        }
    }

    // When something goes wrong.

    fn complain(&self, (trouble, detail): (Trouble, String), shared: bool) {
        self.share_failed.set(shared);
        if trouble == Trouble::None {
            return self.window.set_page(Page::Home);
        }
        self.window.set_trouble(trouble);
        self.window.set_trouble_detail(detail.into());
        self.window.set_page(Page::Trouble);
        if self.away.get() {
            let say = self.window.global::<Say>();
            self.pop_up(say.invoke_title(trouble), say.invoke_shares_more("".into()), None);
        }
    }

    fn help(&self, way: Help) {
        match way {
            Help::Tailscale => native::open(Site::Tailscale),
            Help::Home => self.window.set_page(Page::Home),
            Help::Pair => self.window.set_page(Page::Pair),
            Help::Update => self.window.set_page(Page::Update),
            Help::Again if !self.share_failed.get() && self.last.borrow().is_some() => {
                let goal = self.last.borrow().clone().expect("just seen");
                self.watch(goal);
            }
            Help::Again | Help::Other => self.begin_choosing(None),
        }
    }

    // Settings.

    /// Takes over what is chosen on their page. It counts at once, but for private mode and what friends hear.
    fn settle(&self) {
        let (wish, before) = (self.window.global::<Wish>(), self.settings.borrow().clone());
        let one_of = |n: i32, all: usize| (n.max(0) as usize).min(all - 1);
        let mut now = before.clone();
        now.general.theme = Look::ALL[one_of(wish.get_theme(), 3)];
        now.general.language = usize::try_from(wish.get_language() - 1).ok().filter(|n| *n < LANGUAGES.len());
        now.general.start_with_windows = wish.get_start();
        now.general.keep_running_on_close = wish.get_tray();
        now.general.check_for_updates = Some(wish.get_updates());
        now.sharing.default_audio = wish.get_usual_sound();
        now.sharing.default_quality = one_of(wish.get_usual_quality(), 3);
        now.sharing.remember_per_program = wish.get_remember();
        now.sharing.upload_limit_mbps = UPLOADS.get(wish.get_upload() as usize).copied().unwrap_or(0);
        now.sharing.excluded_voice_app = one_of(wish.get_voice(), VOICES.len());
        now.sharing.pause_when_locked = wish.get_away();
        now.sharing.viewers_choose_source = wish.get_choose();
        now.sharing.floating_bar = wish.get_bar();
        now.soundboard.access = Access::ALL[one_of(wish.get_board_access(), 3)];
        now.soundboard.hear_friends = wish.get_hear_board();
        now.soundboard.friends_volume = ((wish.get_board_volume() * 100.0).round() as u32).min(100);
        now.privacy.join_approval = [Asks::Everyone, Asks::Each, Asks::Nobody][one_of(wish.get_join(), 3)];
        now.friends.allow_share_requests = wish.get_asks();
        now.friends.send_share_alerts = wish.get_tell();
        now.friends.receive_share_alerts = wish.get_hear();
        now.notifications.popups = Popups::ALL[one_of(wish.get_popups(), 3)];
        now.notifications.sound = wish.get_corner_sound();
        now.privacy.private_network = wish.get_private();
        now.privacy.open_router_port = wish.get_ports();
        now.advanced.video_engine = Engine::ALL[one_of(wish.get_engine(), 2)];
        now.privacy.show_beam_in_capture = wish.get_visible();
        // Whoever has found it needs no offer.
        now.state.share_requests_offered |= now.friends.allow_share_requests;
        // The page also says so when it was filled anew, and then nothing is different.
        if now != before {
            self.keep_reset();
        }
        self.adopt(now);
    }

    /// Everything as at first, but for friends and what is remembered. It can be undone until something else is chosen.
    fn reset(&self) {
        let before = self.settings.borrow().clone();
        self.replace(Settings::reset(&before));
        self.before_reset.replace(Some(before));
        self.window.global::<Wish>().set_was_reset(true);
    }

    fn undo_reset(&self) {
        let Some(before) = self.before_reset.take() else { return };
        let settings = before.keeping(&self.settings.borrow());
        self.replace(settings);
        self.keep_reset();
    }

    /// It cannot be undone any more.
    fn keep_reset(&self) {
        self.before_reset.take();
        self.window.global::<Wish>().set_was_reset(false);
    }

    /// Other settings that were not chosen on their page.
    fn replace(&self, settings: Settings) {
        let wish = self.window.global::<Wish>();
        if wish.get_listening() != Keys::None {
            self.listen(wish.get_listening());
        }
        wish.set_keys_note("".into());
        wish.set_relay_wrong(false);
        wish.set_relay_saved(false);
        self.adopt(settings);
        show_settings(&self.window, &self.settings.borrow());
        self.set_shortcuts();
    }

    fn adopt(&self, mut now: Settings) {
        let wish = self.window.global::<Wish>();
        let before = self.settings.borrow().clone();
        let start = now.general.start_with_windows;
        if start != before.general.start_with_windows && !native::start_with_windows(start) {
            now.general.start_with_windows = !start;
            wish.set_start(!start);
        }
        self.settings.change(|s| *s = now.clone());
        now.advanced.video_engine.choose();
        let light = now.general.theme.light();
        // What was said at the start counts until something else is chosen here.
        if now.general.theme != before.general.theme {
            self.light.set(light);
            motion::dress(&self.window, light);
            self.corner.borrow().as_ref().inspect(|corner| corner.dress(light));
            self.bar.borrow().as_ref().inspect(|bar| motion::dress(*bar, light));
        }
        if now.general.language != before.general.language {
            speak(now.general.language);
            show_settings(&self.window, &now);
            show_known(&self.window, &self.known.borrow());
        }
        let looks = |s: &Settings| (s.general.check_for_updates, s.privacy.private_network);
        if looks(&now) != looks(&before) {
            self.look_for_versions();
        }
        // Chosen just now, so it is meant for the share that runs as well.
        if now.sharing.pause_when_locked != before.sharing.pause_when_locked {
            self.window.set_minds(now.sharing.pause_when_locked);
            self.mind();
        }
        if now.sharing.viewers_choose_source != before.sharing.viewers_choose_source {
            self.window.global::<Both>().set_choose(now.sharing.viewers_choose_source);
            self.let_choose();
        }
        if now.soundboard.access != before.soundboard.access {
            // The share may have a choice of its own about that.
            let friends_play = now.soundboard.access == Access::Friends;
            let other = friends_play != (before.soundboard.access == Access::Friends);
            if let Some(share) = self.share.borrow_mut().as_mut().filter(|_| other) {
                share.playful.friends_play = friends_play;
            }
            self.changed_shelf();
        }
        let hears = |s: &Settings| (s.soundboard.hear_friends, s.soundboard.friends_volume);
        if hears(&now) != hears(&before) {
            self.hear_theirs(now.soundboard.friends_volume, !now.soundboard.hear_friends);
        }
        if now.soundboard.own_volume != before.soundboard.own_volume {
            self.other_ear();
        }
        if now.sharing.use_own_pause_gif != before.sharing.use_own_pause_gif {
            self.other_gif();
        }
        if now.profile.own_picture != before.profile.own_picture {
            self.load_picture();
        }
        self.hang_line();
        self.allow();
        self.tend();
        self.cover();
        self.steer();
        self.show_free();
        self.show_around();
    }

    /// Tells the share about them. It may not have been open yet the last time.
    fn steer(&self) {
        let settings = &self.settings.borrow();
        let unasked = self.share.borrow().as_ref().is_some_and(|share| share.unasked);
        self.control(|c| {
            c.upload(settings.most());
            c.leave_out(settings.leave_out());
            c.set_pause_key(settings.shortcuts.pause);
            c.set_swap_key(settings.shortcuts.swap);
            c.ask_about(if unasked { Asks::Nobody } else { settings.privacy.join_approval });
        });
        if let Some(share) = self.share.borrow().as_ref() {
            share.running.control.get().inspect(|c| {
                c.mind_away(share.minds);
                c.let_choose(share.choose);
            });
        }
    }

    /// Takes over the relay that was typed, if it is one.
    fn use_relay(&self) {
        let wish = self.window.global::<Wish>();
        let text = wish.get_relay().trim().to_string();
        let fine = text.is_empty() || settings::is_relay(&text);
        wish.set_relay_wrong(!fine);
        if fine {
            wish.set_relay(text.as_str().into());
            wish.set_relay_used(text.as_str().into());
            self.keep_reset();
            self.settings.change(|s| s.advanced.relay_url = text);
            wish.set_relay_saved(self.settings.save());
            self.hang_line();
        }
    }

    // What changes all the time.

    fn next(&self) -> u64 {
        self.count.set(self.count.get() + 1);
        self.count.get()
    }

    /// Runs only while there is something to look at.
    fn start_clock(&self) {
        if !self.clock.running() {
            self.clock.start(TimerMode::Repeated, Duration::from_millis(500), || later(App::tick));
        }
        if self.share.borrow().is_none() || self.glances.running() {
            return;
        }
        // Whoever looks at the page sees what they share as it moves.
        self.glances.start(TimerMode::Repeated, Duration::from_millis(100), || {
            later(|app| {
                // The share may have ended while this was waiting.
                if app.share.borrow().is_some() && native::in_front() {
                    app.glance(false);
                }
            })
        });
    }

    fn tick(&self) {
        let ticks = self.ticks.get().wrapping_add(1);
        self.ticks.set(ticks);
        let sharing = self.share.borrow().is_some();
        if !sharing && self.watch.borrow().is_none() {
            return self.clock.stop();
        }
        self.keep_bar();
        self.steer();
        if sharing {
            self.glance(ticks % 8 < 2);
        }
        let w = &self.window;
        self.show_viewers();
        self.show_share();
        self.show_board();
        self.play(false);
        if let Some(watch) = self.watch.borrow_mut().as_mut() {
            if let Some((figures, _)) = watch.remote.figures() {
                watch.state.note(&figures);
            }
            watch.write(w);
        }
    }

    /// Fetches the newest pictures of what is shared. While they use another program, one every few seconds is enough,
    /// and that is a `small` one.
    fn glance(&self, small: bool) {
        let w = &self.window;
        let visible = w.get_page() == Page::Sharing && !w.window().is_minimized() && !self.away.get();
        let paused = w.global::<Theme>().get_paused();
        let front = native::in_front();
        let mut news = None;
        if let Some(share) = self.share.borrow_mut().as_mut()
            && let Some(control) = share.running.control.get()
        {
            let shown = share.state.shown;
            let room = |place| match () {
                _ if !visible => None,
                _ if front && place == shown => Some(self.sharp_size()),
                _ if front || small => Some(SMALL),
                _ => None,
            };
            let small = control.peek([room(0), room(1)]).map(|s| s.filter(|_| visible).map(|s| picture(s.size, &s.rgba)));
            let other = !share.state.paused && !paused && std::mem::replace(&mut share.large, shown) != shown;
            news = small[shown].clone();
            small.into_iter().enumerate().for_each(|(place, s)| _ = s.map(|s| share.pictures[place] = s));
            if other {
                news = Some(share.pictures[shown].clone());
            }
        }
        if let Some(news) = news.filter(|_| !paused) {
            w.set_preview(news);
        }
    }
}

impl Watched {
    /// Puts the words over the video.
    fn write(&self, window: &MainWindow) {
        let say = window.global::<Say>();
        self.show_offer(window);
        let line = self.state.line().map(|line| match line {
            Line::Two => say.invoke_two_to_see(window.get_who()),
            Line::Shows => say.invoke_shows_now(window.get_who(), self.state.sees().into()),
            Line::Sees => say.invoke_sees_now(self.state.sees().into()),
            Line::Doubt => say.invoke_doubt(),
            Line::Lost => say.invoke_lost(),
            Line::Slower => say.invoke_slower(),
            Line::Echo => say.invoke_echo(),
        });
        let stats =
            self.remote.figures().filter(|_| self.figures).map(|(f, fps)| stats(&say, &f, fps, self.state.larger_before()));
        let notices = line.into_iter().chain(self.sound_lines(window)).collect::<Vec<_>>().join("\n");
        self.remote.write_with_stats(notices, stats);
    }
}

pub fn stats(say: &Say, f: &Figures, fps: u32, before: Option<(u32, u32)>) -> engine::Stats {
    let relayed = f.route.as_ref().map(|r| r.relayed);
    let (route, delay, delay_ms) = match &f.route {
        Some(r) => {
            let ms = state::delay(r, f.buffer);
            (say.invoke_route(r.relayed).to_string(), format!("≈ {ms} ms"), Some(ms))
        }
        None => (say.invoke_switching().to_string(), "—".into(), None),
    };
    let size = |(w, h): (u32, u32)| slint::format!("{w} × {h}");
    let before = before.map(|s| say.invoke_down_from(size(s)).to_string()).unwrap_or_default();
    let fps = say.invoke_frame_rate(fps as i32).to_string();
    let rate = say.invoke_data_rate(slint::format!("{:.1}", f.mbps)).to_string();
    engine::Stats { size: size(f.size).to_string(), fps, before, relayed, route, delay, delay_ms, rate }
}

fn source(found: &Found) -> Source {
    Source {
        id: found.target.id().to_string().into(),
        name: state::plain(&found.target.name).into(),
        program: state::plain(&found.program.name).into(),
        icon: found.program.icon.as_ref().map_or_else(Image::default, |(side, rgba)| picture((*side, *side), rgba)),
        ..Default::default()
    }
}

fn picture((width, height): (u32, u32), rgba: &[u8]) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(rgba, width, height))
}

/// Lets the picker ask for small copies of pictures.
pub fn shrink(window: &MainWindow) {
    window.global::<Shrunk>().on_little(|large| {
        let Some(pixels) = large.to_rgba8() else { return large };
        let (size, rgba) = crate::light::little((pixels.width(), pixels.height()), pixels.as_bytes());
        picture(size, &rgba)
    });
}

/// Something in a list that stays the same while its details change.
trait Row: Clone + PartialEq + 'static {
    fn id(&self) -> &str;
    /// Takes over what the new one does not know.
    fn after(self, _old: &Self) -> Self {
        self
    }
}

impl Row for Source {
    fn id(&self) -> &str {
        &self.id
    }

    fn after(self, old: &Self) -> Self {
        Self { picture: old.picture.clone(), ..self }
    }
}

impl Row for Viewer {
    fn id(&self) -> &str {
        &self.id
    }
}

/// Changes only what is different, so that the rest stays as it is on the screen.
fn fill<T: Row>(list: &ModelRc<T>, rows: Vec<T>) {
    let Some(list) = list.as_any().downcast_ref::<VecModel<T>>() else { return };
    for place in (0..list.row_count()).rev() {
        if list.row_data(place).is_some_and(|old| !rows.iter().any(|new| new.id() == old.id())) {
            list.remove(place);
        }
    }
    for (place, new) in rows.into_iter().enumerate() {
        match list.row_data(place) {
            Some(old) if old.id() == new.id() => {
                let new = new.after(&old);
                if new != old {
                    list.set_row_data(place, new);
                }
            }
            _ => {
                // It may have been further down.
                let below = (place..list.row_count()).find(|p| list.row_data(*p).is_some_and(|old| old.id() == new.id()));
                let new = match below.map(|p| list.remove(p)) {
                    Some(old) => new.after(&old),
                    None => new,
                };
                list.insert(place, new);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::tests::Own;
    use crate::state::Part;
    use std::collections::VecDeque;

    type Act = Box<dyn FnOnce()>;
    thread_local!(static LATER: RefCell<VecDeque<Act>> = RefCell::default());

    /// Whatever comes from another thread is lost, so that nothing depends on when that happens.
    pub fn invoke_from_event_loop(act: impl FnOnce() + 'static) -> Result<()> {
        LATER.with_borrow_mut(|all| all.push_back(Box::new(act)));
        Ok(())
    }

    /// The app without a loop, a network and anything of the user's.
    pub fn app() -> (Rc<App>, Own) {
        app_with_motion(Motion::Never)
    }

    pub fn app_with_motion(motion: Motion) -> (Rc<App>, Own) {
        i_slint_backend_testing::init_no_event_loop();
        let own = Own::new();
        let app = App::open(Settings::default(), motion, None, false).unwrap();
        // A thread puts the first sounds there. Once they are listed, it is done with the folder.
        let (list, begun) = (Settings::place("sounds").unwrap().join("list.txt"), Instant::now());
        while !list.exists() && begun.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(5));
        }
        // The page has to be open for everything that is looked at there.
        app.window.show().unwrap();
        catch_up();
        (app, own)
    }

    #[test]
    fn a_private_share_shows_its_new_address() {
        let (app, _own) = app();
        let id = share(&app, true);
        let shown = || app.window.get_ways().iter().map(|w| w.address.to_string()).collect::<Vec<_>>();
        for address in ["100.64.0.1:5000", "100.64.0.1:6000"] {
            let place = beam::event::Place { address: address.parse().unwrap(), tailscale: true, network: "test".into() };
            app.share_told(id, Event::Invitation(beam::event::Invitation::Friends(vec![("Anna".into(), vec![place])])));
            catch_up();
            app.show_share_here();
            assert_eq!(shown(), [address]);
        }
    }

    #[test]
    fn swapping_updates_preview_immediately_and_survives_unpause() {
        let (app, _own) = app();
        let id = share(&app, false);
        let pic1 = crate::art::game(320, 180);
        let pic2 = crate::art::game(320, 240);
        {
            let mut s = app.share.borrow_mut();
            let s = s.as_mut().unwrap();
            s.state.put(1, Part { title: "Browser".into(), name: "Browser".into(), id: 2, monitor: false, most: 1_000_000 });
            s.pictures = [pic1.clone(), pic2.clone()];
        }
        app.window.set_page(Page::Sharing);
        app.window.set_preview(pic1.clone());
        app.show_share_here();
        assert_eq!(app.window.get_preview().size(), pic1.size());

        // Live swap updates preview immediately without waiting for glance().
        app.share.borrow_mut().as_mut().unwrap().state.shown = 1;
        app.show_share_here();
        assert_eq!(app.window.get_preview().size(), pic2.size());

        // Pause, swap back to slot 0 while paused, then unpause through tick().
        app.share_told(id, Event::Paused(true));
        catch_up();
        app.show_share_here();
        app.play(false);
        assert!(app.window.global::<Theme>().get_paused());
        assert!(app.playing.borrow().is_some());

        app.share.borrow_mut().as_mut().unwrap().state.shown = 0;
        app.show_share_here();
        assert_eq!(app.share.borrow().as_ref().unwrap().large, 1);

        // Unpause: share.state.paused flips before Theme.paused; tick() restores slot 0's cached picture.
        app.share.borrow_mut().as_mut().unwrap().state.paused = false;
        app.tick();
        assert!(!app.window.global::<Theme>().get_paused());
        assert_eq!(app.share.borrow().as_ref().unwrap().large, 0);
        assert_eq!(app.window.get_preview().size(), pic1.size());
    }

    /// Does what was put off until later.
    pub fn catch_up() {
        while let Some(act) = LATER.with_borrow_mut(VecDeque::pop_front) {
            act();
        }
    }

    /// As if this friend were watched.
    pub fn watch(app: &App, friend: &str) {
        app.watch.replace(Some(Watched {
            id: app.next(),
            friend: Some(friend.into()),
            tag: App::tag(friend),
            state: Watching::default(),
            remote: Remote::default(),
            thread: std::thread::spawn(|| ()),
            overlay: None,
            figures: false,
            jam: Hearing::default(),
            deaf: false,
        }));
        app.last.replace(Some(Goal::Friend(friend.into(), None)));
    }

    /// As if a window were shared.
    pub fn share(app: &App, friends_play: bool) -> u64 {
        let part = Part { title: "Mail".into(), name: "Mail".into(), id: 1, monitor: false, most: 1_000_000 };
        let id = app.next();
        app.share.replace(Some(Shared {
            id,
            state: Sharing::new(part, None, 1),
            code: String::new(),
            manner: Manner::default(),
            pictures: Default::default(),
            large: 0,
            choose: false,
            running: Default::default(),
            thread: std::thread::spawn(|| ()),
            asker: None,
            unasked: false,
            whom: None,
            minds: true,
            yes: None,
            playful: sounds::Playful::new(friends_play),
        }));
        id
    }

    #[test]
    fn everyone_includes_the_paired_friends() {
        let own = Own::new();
        own.befriend(&["Anna", "Ben"]);
        let friends = || Book::open().unwrap().friends().unwrap();
        let (most, who) = admitted(friends(), false, "a-b", true, 4);
        assert!(most == 4 && matches!(who, Who::Both { friends, code, ask: true } if friends.len() == 2 && code == "a-b"));
        // Nobody waits for more friends than there are, and fewer can be allowed.
        for (wanted, most) in [(4, 2), (1, 1)] {
            let (people, who) = admitted(friends(), true, "", true, wanted);
            assert!(people == most && matches!(who, Who::Paired(friends) if friends.len() == 2));
        }
        let (most, who) = admitted(Vec::new(), false, "a-b", false, 3);
        assert!(most == 3 && matches!(who, Who::Code { ask: false, recognise: true, .. }));
    }

    #[test]
    fn only_sharing_needs_the_preview_timer() {
        let (app, _own) = app();
        watch(&app, "Anna");
        app.start_clock();
        assert!(app.clock.running() && !app.glances.running());
        assert_eq!(app.clock.interval(), Duration::from_millis(500));

        let id = share(&app, false);
        app.start_clock();
        assert!(app.clock.running() && app.glances.running());
        assert_eq!(app.glances.interval(), Duration::from_millis(100));
        app.share_ended(id, Ok(()));
        assert!(app.clock.running() && !app.glances.running());
        app.tick();
        assert!(app.clock.running());

        app.stop_watching();
        app.tick();
        assert!(!app.clock.running() && !app.glances.running());
    }

    #[test]
    fn leaving_a_watch_keeps_the_share_preview_running() {
        let (app, _own) = app();
        share(&app, false);
        app.start_clock();
        assert!(app.glances.running());
        watch(&app, "Anna");
        app.start_clock();
        app.stop_watching();
        app.tick();
        assert!(app.clock.running() && app.glances.running());

        app.stop_sharing();
        assert!(!app.glances.running());
        app.tick();
        assert!(!app.clock.running());
    }

    #[test]
    fn a_page_about_the_end_goes_away_unless_somebody_wants_to_read_it() {
        let (app, _own) = app();
        let pass = |tenths: u32| (0..tenths).for_each(|_| i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100)));
        let ends = || {
            let id = share(&app, true);
            app.share_ended(id, Err(anyhow::anyhow!("odd")));
            pass(1);
        };
        ends();
        pass(90);
        assert_eq!(app.window.get_page(), Page::Trouble);
        pass(15);
        assert_eq!(app.window.get_page(), Page::Home);
        // The next one has all its time again, and a click keeps it.
        ends();
        pass(90);
        app.window.invoke_stay();
        pass(200);
        assert_eq!(app.window.get_page(), Page::Trouble);
        app.help(Help::Home);
        pass(1);
        // Nobody can see it, so it waits until they can.
        ends();
        app.away.set(true);
        pass(200);
        assert_eq!(app.window.get_page(), Page::Trouble);
        app.away.set(false);
        pass(105);
        assert_eq!(app.window.get_page(), Page::Home);
    }

    #[test]
    fn trying_again_leads_back_to_whatever_failed() {
        let (app, _own) = app();
        watch(&app, "Anna");
        app.stop_watching();
        // Nothing that is known to come only from sharing.
        let id = share(&app, true);
        app.share_ended(id, Err(anyhow::anyhow!("odd")));
        assert_eq!((app.window.get_page(), app.window.get_trouble()), (Page::Trouble, Trouble::Other));
        app.help(Help::Again);
        assert_eq!(app.window.get_page(), Page::Home);
        watch(&app, "Anna");
        let id = app.watch.borrow().as_ref().unwrap().id;
        app.watch_ended(id, Err(anyhow::anyhow!("odd")));
        app.help(Help::Again);
        assert_eq!(app.window.get_page(), Page::Waiting);
    }

    #[test]
    fn a_share_says_so_once_it_asks_about_everyone() {
        let (app, _own) = app();
        let id = share(&app, true);
        app.window.set_unasked(true);
        // An older share, and a friend who was thrown out where that changes nothing.
        app.share_told(id + 1, Event::AsksNow);
        app.share_told(id, Event::Removed { name: "Anna".into() });
        assert!(app.window.get_unasked());
        app.share_told(id, Event::AsksNow);
        assert!(!app.window.get_unasked());
    }

    #[test]
    fn an_update_can_go_on_as_soon_as_everything_is_over() {
        let (app, _own) = app();
        let busy = || app.window.global::<Wish>().get_busy();
        watch(&app, "Anna");
        assert!(app.show_busy() && busy());
        let id = app.watch.borrow().as_ref().unwrap().id;
        app.watch_ended(id, Ok(()));
        assert!(!busy());
        // A share that was stopped before still looked at a monitor.
        app.monitors.borrow_mut().insert(99);
        assert!(app.show_busy() && busy());
        app.share_ended(99, Ok(()));
        assert!(!busy());
    }

    #[test]
    fn the_soundboard_keeps_what_was_chosen_for_a_share() {
        let (app, _own) = app();
        share(&app, false);
        let plays = || app.share.borrow().as_ref().unwrap().playful.friends_play;
        let choose = |access: Access| {
            app.window.global::<Wish>().set_board_access(access as i32);
            app.settle();
            plays()
        };
        // Only for us, and for nobody. Friends could not play before that either.
        app.settings.adjust(|s| s.soundboard.access = Access::Me);
        assert!(!choose(Access::Off) && !choose(Access::Me));
        app.share.borrow_mut().as_mut().unwrap().playful.friends_play = true;
        assert!(choose(Access::Off) && choose(Access::Me), "only this share lets them");
        // But this is about the same thing, and was chosen later.
        assert!(choose(Access::Friends) && !choose(Access::Me));
    }

    #[test]
    fn settings_can_be_reset_and_that_can_be_undone() {
        let (app, _own) = app();
        let wish = app.window.global::<Wish>();
        app.settings.change(|s| {
            s.general.check_for_updates = Some(false);
            s.sharing.upload_limit_mbps = 20;
            s.sharing.default_quality = 1;
            s.soundboard.own_volume = 80;
            s.soundboard.friends_volume = 10;
            s.shortcuts.pause = "Ctrl+Shift+F9".parse().unwrap();
            s.advanced.relay_url = "https://relay.example.org/".into();
            s.sharing.floating_bar = true;
            s.remembered.friend_volumes.insert("0123456789abcdef".into(), 70);
        });
        show_settings(&app.window, &app.settings.borrow());
        wish.set_tab(5);
        app.window.set_page(Page::Settings);
        crate::demo::tests::started(app.window.window(), 920.0, 3600.0);
        catch_up();
        let before = app.settings.borrow().clone();
        let click = |name: &str| {
            let all = crate::demo::tests::targets(&app.window);
            let place = all.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no {name}")).1;
            crate::demo::tests::click(app.window.window(), place);
            catch_up();
        };
        click("Reset to defaults");
        assert_eq!(*app.settings.borrow(), Settings::reset(&before));
        assert_eq!(Settings::load(), Settings::reset(&before), "it is in the file too");
        assert_eq!((wish.get_upload(), wish.get_bar(), wish.get_pause().as_str()), (0, false, "Ctrl+Alt+P"));
        assert_eq!((wish.get_relay().as_str(), wish.get_relay_used().as_str()), ("", ""));
        click("Undo");
        assert_eq!(*app.settings.borrow(), before);
        assert_eq!((wish.get_upload(), wish.get_bar(), wish.get_was_reset()), (4, true, false));
        // Whatever is chosen after it counts, so there is no way back from there.
        click("Reset to defaults");
        wish.set_upload(1);
        app.settle();
        assert!(!wish.get_was_reset());
        app.undo_reset();
        assert_eq!(app.settings.borrow().sharing.upload_limit_mbps, 3);
    }

    #[test]
    fn numbers_of_ones_own_stay_until_they_are_given_back() {
        let (app, _own) = app();
        let w = &app.window;
        app.went(Page::Home);
        let window = |id, size| {
            let target = beam::capture::Target::window(format!("Window {id}"), id);
            Found { target, size, program: Default::default() }
        };
        app.picks.borrow_mut().update(vec![window(1, (1280, 720)), window(2, (3840, 2160))]);
        app.show_picks();
        let draft = || *app.drafts.borrow_mut().now().unwrap();
        let (alone, size) = (w.get_rate(), w.get_tune_size());
        // The numbers are those of the first one, also if the second one would need more.
        app.picks.borrow_mut().add(true);
        app.picks.borrow_mut().choose_second(1);
        app.show_picks();
        assert_eq!((w.get_rate(), w.get_tune_size()), (alone, size));
        app.aim(60, 0);
        assert_eq!((w.get_tune(), w.get_tune_mbps()), (true, 0));
        let automatic = w.get_rate();
        app.step(-1);
        let (tune, pinned) = (draft().tune, w.get_tune_mbps());
        assert!(pinned > 0 && pinned == w.get_rate() && pinned < automatic);
        // Another way to handle a slow connection.
        for quality in [1, 2, 0] {
            w.set_quality(quality);
            app.weigh();
            assert_eq!((draft().quality, draft().tune), (quality as usize, tune));
        }
        app.auto_rate();
        assert_eq!((w.get_tune(), w.get_tune_mbps(), w.get_rate(), w.get_tune_fps()), (true, 0, automatic, 60));
        // A preset has no numbers of one's own.
        app.step(-1);
        w.set_tune(false);
        app.weigh();
        assert_eq!((draft().tune, w.get_tune_mbps()), (None, 0));
    }

    #[test]
    fn what_is_remembered_speaks_the_new_language_too() {
        let (app, _own) = app();
        let wish = app.window.global::<Wish>();
        wish.set_language(1);
        app.settle();
        app.settings.change(|s| s.note(&Thing::Monitor(1), Manner { quality: 2, ..Default::default() }));
        app.open_memory();
        let line = || wish.get_known().row_data(0).unwrap();
        let before = line();
        wish.set_language(2);
        app.settle();
        assert!(line().name != before.name && line().about != before.about, "{before:?}");
    }

    #[test]
    fn lists_change_only_where_they_have_to() {
        let row = |id: &str, name: &str| Source { id: id.into(), name: name.into(), ..Default::default() };
        let list = ModelRc::new(VecModel::<Source>::default());
        let ids = || list.iter().map(|s| format!("{}{}", s.id, s.name)).collect::<Vec<_>>().join(" ");
        fill(&list, vec![row("1", "a"), row("2", "b"), row("3", "c")]);
        assert_eq!(ids(), "1a 2b 3c");
        let mut seen = list.row_data(2).unwrap();
        seen.picture = picture((1, 1), &[1, 2, 3, 4]);
        list.set_row_data(2, seen);
        fill(&list, vec![row("4", "d"), row("3", "x"), row("1", "a")]);
        assert_eq!(ids(), "4d 3x 1a");
        assert_eq!(list.row_data(1).unwrap().picture.size().width, 1, "the picture went along");
        fill(&list, vec![]);
        assert_eq!(ids(), "");
    }
}
