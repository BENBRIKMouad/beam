//! The app at work. What is clicked goes to the engine, and what the engine tells goes to the windows.
//!
//! All of this runs on the one thread that has the windows. The engine shares and watches on threads of its own, which
//! never wait for this one.
use crate::code::{self, Typed};
use crate::find;
use crate::motion::{self, Light, Motion};
use crate::overlay::Overlay;
use crate::picks::{self, Choices, Found, Looker, Picks, Seen};
use crate::settings::{self, LANGUAGES, Settings, UPLOADS, VOICES};
use crate::state::{self, Line, Sharing, Todo, Watching};
use crate::tray::Tray;
use crate::*;
use anyhow::Result;
use beam::engine::{self, Bell, Control, Host, Led, Options, Remote, Share, Watch, Who};
use beam::event::{Act, Event, Place, Tell};
use beam::firewall::Door;
use beam::friends::Book;
use beam::nudge::Hello as Whom;
use beam::pause::Pause;
use beam::peek::Small;
use beam::private;
use beam::release::Release;
use beam::tailscale::Person;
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
mod friends;
mod gate;
mod hello;
mod updating;
pub use around::speak;
pub use friends::show_friends;
pub use hello::{Crew, show_people};

thread_local!(static APP: RefCell<Weak<App>> = RefCell::default());

/// Does something with the app, from any thread, once it has time.
fn later(act: impl FnOnce(&App) + Send + 'static) {
    _ = slint::invoke_from_event_loop(move || {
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
    wish.set_visible(settings.visible);
    wish.set_private(settings.private);
    wish.set_upload(UPLOADS.iter().position(|u| *u == settings.upload).unwrap_or(0) as i32);
    wish.set_voice(settings.voice as i32);
    wish.set_theme(settings.light.map_or(0, |light| 1 + light as i32));
    wish.set_pause(settings.pause.to_string().into());
    let keys = |key: Option<beam::pause::Key>| SharedString::from(key.map(|k| k.to_string()).unwrap_or_default());
    wish.set_open(keys(settings.open_key));
    wish.set_mute(keys(settings.mute_key));
    wish.set_ask_all(settings.ask_all);
    wish.set_tell(settings.tell);
    wish.set_hear(settings.hear);
    wish.set_tray(settings.tray);
    wish.set_start(settings.start);
    let languages = LANGUAGES.iter().map(|l| l.0.into());
    let first = window.global::<Say>().invoke_as_windows();
    match wish.get_languages() {
        all if all.row_count() == LANGUAGES.len() + 1 => all.set_row_data(0, first),
        _ => wish.set_languages(ModelRc::new(VecModel::from_iter([first].into_iter().chain(languages)))),
    }
    wish.set_language(settings.language.map_or(0, |n| n as i32 + 1));
    wish.set_relay(settings.relay.as_str().into());
    wish.set_relay_used(settings.relay.as_str().into());
    wish.set_updates(settings.updates == Some(true));
    wish.set_silent(!native::notifies());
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

/// What can be tried again.
#[derive(Clone)]
enum Goal {
    /// A code, or the name of a friend, and where they are in private mode.
    Code(String, Option<SocketAddr>),
    Friend(String, Option<SocketAddr>),
    Pair,
}

struct App {
    window: MainWindow,
    motion: Motion,
    light: Light,
    picks: RefCell<Picks>,
    looker: RefCell<Option<Looker>>,
    choices: RefCell<Choices>,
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
    /// Looks again while it is chosen who can join, and whether it is at it.
    eyes: Timer,
    looks: Cell<bool>,
    /// How many people were expected because so many were chosen.
    counted: Cell<usize>,
    /// Who was chosen before it was for everyone.
    dropped: RefCell<Vec<String>>,
    /// What was watched last, for another try.
    last: RefCell<Option<Goal>>,
    /// Something in the clipboard that is offered.
    copied: RefCell<Option<String>>,
    /// How loud the last share with a code was. Friends have a volume of their own, which is kept.
    volume: Cell<f32>,
    /// It is said only once that two shares can echo.
    echo_said: Cell<bool>,
    /// Tells apart what is over from what came after it.
    count: Cell<u64>,
    clock: Timer,
    /// Runs while new keys for a pause are waited for.
    ear: Timer,
    ticks: Cell<u32>,
    // What there is besides the window, see around.rs.
    tray: RefCell<Option<Tray>>,
    bar: RefCell<Option<BarWindow>>,
    /// The window is hidden, and the app is only beside the clock or in the small bar.
    away: Cell<bool>,
    /// With the relay that it goes through.
    bell: RefCell<Option<(String, Bell)>>,
    /// Friends who have told us that they share, when we last popped up something about them, and about whom it was.
    sharing: RefCell<HashSet<String>>,
    noted: RefCell<HashMap<String, Instant>>,
    note: RefCell<Option<String>>,
    shortcuts: RefCell<Option<native::Shortcuts>>,
    daily: Timer,
    /// The newer version there is, and a way to stop its download.
    found: RefCell<Option<Release>>,
    getting: RefCell<Option<Arc<AtomicBool>>>,
}

struct Shared {
    id: u64,
    state: Sharing,
    /// Empty if it is for the paired friends.
    code: String,
    sound: bool,
    monitor: bool,
    running: Arc<Running>,
    thread: JoinHandle<()>,
    asking: Option<Asking>,
    /// For whom it is, if there is one invite for all of them.
    whom: Option<Whom>,
    /// When somebody was let in last.
    yes: Option<Instant>,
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

struct Asking {
    id: u64,
    window: QuestionWindow,
    since: Instant,
    patience: Duration,
    /// Since when it can be seen, and the keys that answer it, which work only from then on.
    seen: Option<(Instant, native::Keys)>,
}

impl Drop for Asking {
    fn drop(&mut self) {
        _ = self.window.hide();
    }
}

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
}

/// Runs the app until somebody ends it. With `aside` it starts beside the clock, without its window. `updated` says how an
/// update went that has just been made.
pub fn run(motion: Motion, light: Option<bool>, aside: bool, updated: Option<bool>) -> Result<()> {
    let choices = Choices::load();
    let first = choices.settings.updates.is_none() && !aside && updated.is_none();
    let app = Rc::new(App {
        window: MainWindow::new()?,
        motion,
        light: Rc::new(light.or(choices.settings.light).into()),
        picks: Default::default(),
        looker: Default::default(),
        choices: choices.into(),
        share: Default::default(),
        watch: Default::default(),
        leaving: Default::default(),
        monitors: Default::default(),
        pairing: Default::default(),
        doors: Default::default(),
        people: Default::default(),
        eyes: Default::default(),
        looks: Default::default(),
        counted: Default::default(),
        dropped: Default::default(),
        last: Default::default(),
        copied: Default::default(),
        volume: 1.0.into(),
        echo_said: Default::default(),
        count: Default::default(),
        clock: Default::default(),
        ear: Default::default(),
        ticks: Default::default(),
        tray: Default::default(),
        bar: Default::default(),
        away: aside.into(),
        bell: Default::default(),
        sharing: Default::default(),
        noted: Default::default(),
        note: Default::default(),
        shortcuts: Default::default(),
        daily: Default::default(),
        found: Default::default(),
        getting: Default::default(),
    });
    APP.set(Rc::downgrade(&app));
    // Slint knows of the languages once there is a window.
    speak(app.choices.borrow().settings.language);
    app.connect();
    if first {
        app.welcome();
    }
    app.begin_around();
    motion.allow(&app.window, &app.light, |w| w.get_live());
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

/// Brings the window to the front, because somebody started the app again.
pub fn come_forward() {
    later(App::show_window);
}

impl App {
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
            on_step(which, by) => |app, which: i32, by: i32| app.step(which, by);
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
            on_check() => |app| app.check();
            on_go_apart() => |app| app.go_apart();
            on_copy_way(row) => |app, row: i32| app.copy_way(row as usize);
        }
        w.global::<Gate>().on_open(|| later(App::let_friends_in));
        let wish = w.global::<Wish>();
        wish.on_chosen(|| later(App::settle));
        wish.on_listen(|which| later(move |app| app.listen(which)));
        wish.on_without(|which| later(move |app| app.set_keys(which, None)));
        wish.on_use_relay(|| later(App::use_relay));
        wish.on_visit(native::open);
        wish.on_look(|| later(App::look));
        wish.on_look_outside(|| later(App::look_outside));
        wish.on_update(|| later(App::update));
        wish.on_stop_update(|| later(App::stop_update));
        w.on_types(|text| code::types(&text));
        find::connect(w);
        w.window().on_close_requested(|| {
            later(App::close);
            slint::CloseRequestResponse::KeepWindowShown
        });
        let choices = self.choices.borrow();
        w.set_people(choices.people as i32);
        w.set_expected(choices.people as i32);
        w.set_sound(choices.sound);
        w.set_quality(choices.quality as i32);
        w.set_tune(choices.tune.is_some());
        show_settings(w, &choices.settings);
        wish.set_age(updates::age());
        w.set_windows(ModelRc::new(VecModel::<Source>::default()));
        w.set_monitors(ModelRc::new(VecModel::<Source>::default()));
        w.set_viewers(ModelRc::new(VecModel::<Viewer>::default()));
        drop(choices);
        self.connect_friends();
        self.connect_people();
        self.typed("");
    }

    fn went(&self, page: Page) {
        // Looking around costs something, so it ends with the picker.
        let looker = (page == Page::Picker).then(|| {
            picks::look(|seen| {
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
        let closed = self.looker.replace(looker).is_some() && page != Page::Picker;
        if closed || page == Page::Picker {
            // Nothing old, and nothing chosen from the last time.
            self.picks.take();
            self.window.set_search("".into());
            self.show_picks();
        }
        let listening = self.window.global::<Wish>().get_listening();
        if listening != Keys::None {
            self.listen(listening);
        }
        if page == Page::Picker {
            // Nobody gets in without a question because of something that was chosen for another share.
            self.window.set_ask(true);
            self.window.set_sure(false);
        }
        self.meet(page);
        self.pair_page(page == Page::Pair);
        if page == Page::Update {
            self.update_page();
        } else {
            self.window.global::<Wish>().set_outside(false);
        }
        if page == Page::Home {
            self.list_friends();
            self.typed(&self.window.get_code());
            self.copied.take();
            self.window.set_offer(false);
        }
        self.tick();
    }

    // The code of a friend.

    fn typed(&self, text: &str) {
        explain(&self.window, text, self.share.borrow().as_ref().map(|s| s.code.as_str()), self.is_private());
    }

    fn relay(&self) -> String {
        self.choices.borrow().settings.relay.clone()
    }

    fn is_private(&self) -> bool {
        self.choices.borrow().settings.private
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
            size: format!("{} x {}", f.size.0, f.size.1).into(),
            monitor: true,
            ..Default::default()
        };
        fill(&self.window.get_windows(), windows.into_iter().map(source).collect());
        fill(&self.window.get_monitors(), monitors.into_iter().enumerate().map(whole).collect());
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
    }

    /// Takes over what is chosen in the picker, and shows what that needs.
    fn weigh(&self) {
        let w = &self.window;
        if self.looker.borrow().is_none() {
            return;
        }
        let mut picks = self.picks.borrow_mut();
        if let Ok(place) = usize::try_from(w.get_chosen()) {
            picks.choose(place);
        }
        let size = picks.chosen().map_or((1920, 1080), |f| f.size);
        let mut choices = self.choices.borrow_mut();
        choices.quality = w.get_quality().clamp(0, 3) as usize;
        choices.fine_tune(w.get_tune(), size);
        let format = choices.plan(size).1;
        w.set_tune_size(format!("{} x {}", format.width, format.height).into());
        w.set_tune_fps(format.fps as i32);
        w.set_rate((format.bitrate as f64 / 1e6).round() as i32);
    }

    fn step(&self, which: i32, by: i32) {
        let size = self.picks.borrow().chosen().map_or((1920, 1080), |f| f.size);
        self.choices.borrow_mut().step(which, by > 0, size);
        self.weigh();
    }

    fn go(&self) {
        self.weigh();
        let w = &self.window;
        let Some(found) = self.picks.borrow().chosen().cloned() else { return };
        let monitor = !found.target.is_window();
        let what = if monitor {
            let place =
                self.picks.borrow().shown().filter(|f| !f.target.is_window()).position(|f| f.target.id() == found.target.id());
            w.global::<Say>().invoke_monitor(place.unwrap_or(0) as i32 + 1).to_string()
        } else {
            state::plain(&found.target.name)
        };
        let (crew, expected) = (self.is_crew(), w.get_people().clamp(1, 16) as usize);
        let whom = if crew { self.chosen_now() } else { Whom::Everyone };
        let choices = {
            let mut choices = self.choices.borrow_mut();
            choices.sound = w.get_sound();
            // A private share is for those who were chosen, however many are expected otherwise.
            if !crew {
                choices.people = expected;
            }
            // Without friends there was no choice.
            if !crew && w.get_friends().row_count() > 0 {
                choices.friends = w.get_friends_only();
            }
            _ = choices.save();
            choices.clone()
        };
        let (limits, format) = choices.plan(found.size);
        if w.get_instead()
            && monitor
            && let Some(id) = self.share.borrow().as_ref().map(|s| s.id)
        {
            self.cover_from(id);
        }
        if w.get_instead()
            && let Some(share) = self.share.borrow_mut().as_mut()
        {
            if let Some(control) = share.running.control.get() {
                control.limit(limits);
                control.switch(found.target);
                share.state.switch(what, format.bitrate);
                share.monitor = monitor;
            }
        } else {
            let (code, people, who) = if w.get_friends_only() {
                match Book::open().and_then(|b| b.friends()) {
                    Ok(friends) => (String::new(), friends.len(), Who::Paired(friends)),
                    Err(error) => return self.complain(state::trouble(&error, false)),
                }
            } else {
                let code = beam::code::generate();
                (code.clone(), expected, Who::Code { code, ask: w.get_ask(), recognise: true })
            };
            w.set_unasked(matches!(who, Who::Code { ask: false, .. }));
            let options = Options {
                target: found.target,
                limits,
                fps: format.fps,
                sound: choices.sound,
                people: Some(people),
                who,
                ask_all: choices.settings.ask_all,
                without_key: "Go on in the beam window",
                pause_key: choices.settings.pause,
                leave_out: choices.settings.leave_out(),
                upload: choices.settings.most(),
                tell_friends: choices.settings.tell,
                hello: whom.clone(),
            };
            let whom = (crew && !code.is_empty()).then_some(whom);
            self.share(options, Sharing::new(what, people, format.bitrate), code, monitor, whom);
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
        !self.monitors.borrow().is_empty() && !self.choices.borrow().settings.visible
    }

    /// Viewers of a monitor must not see codes and questions. The rest of the time our windows are like any others, so
    /// that they can be used from afar.
    fn cover(&self) {
        let hide = self.covers();
        let done = |window: &slint::Window| native::handle(window).is_some_and(|h| native::hide_from_capture(h, hide));
        self.window.set_exposed(!done(self.window.window()) && hide);
        self.window.set_seen(!hide && !self.monitors.borrow().is_empty());
        if let Some(asking) = self.share.borrow().as_ref().and_then(|s| s.asking.as_ref()) {
            done(asking.window.window());
        }
        self.bar.borrow().as_ref().inspect(|bar| _ = done(bar.window()));
        // The video too. Someone who shares and watches at once would show it to itself without end.
        if let Some(overlay) = self.watch.borrow().as_ref().and_then(|w| w.overlay.as_ref()) {
            overlay.cover(hide);
        }
    }

    fn share(&self, options: Options, state: Sharing, code: String, monitor: bool, whom: Option<Whom>) {
        self.stop_sharing();
        let id = self.next();
        if monitor {
            self.cover_from(id);
        }
        let before = std::mem::take(&mut *self.leaving.borrow_mut());
        let running = Arc::new(Running::default());
        let sound = options.sound;
        let (private, relay) = (self.is_private() && !self.window.get_apart(), self.relay());
        let tell: Tell = Arc::new(move |event| later(move |app| app.share_told(id, event)));
        let thread = std::thread::spawn({
            let running = running.clone();
            move || {
                // The pause key and the sound can only belong to one share.
                before.into_iter().for_each(|t| _ = t.join());
                let result = catch_unwind(AssertUnwindSafe(|| {
                    if running.stopped.load(SeqCst) {
                        return Ok(());
                    }
                    let net = if private { private::host()? } else { settings::through(&relay) };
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
        self.window.set_preview(Image::default());
        fill::<Viewer>(&self.window.get_viewers(), Vec::new());
        self.share.replace(Some(Shared { id, state, code, sound, monitor, running, thread, asking: None, whom, yes: None }));
        self.start_clock();
        self.echo();
    }

    fn share_told(&self, id: u64, event: Event) {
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
        match share.state.hear(event) {
            Todo::Nothing => {}
            Todo::StopAsking => share.asking = None,
            Todo::Ask => {
                share.asking = share.state.question.clone().and_then(|q| self.ask(q).ok());
                native::ring();
            }
        }
        later(App::tick);
    }

    /// Asks in a window that is on top of everything and never takes the keyboard.
    fn ask(&self, question: beam::event::Question) -> Result<Asking> {
        crate::quiet_window();
        let window = QuestionWindow::new()?;
        let id = question.id;
        window.set_friend(state::plain(&question.friend.unwrap_or_default()).into());
        window.set_all(self.choices.borrow().settings.ask_all);
        window.set_address(question.from.map(|ip| ip.to_string()).unwrap_or_default().into());
        window.set_owner(question.from.and_then(|ip| self.owner(ip)).map(|p| self.called(&p)).unwrap_or_default());
        window.set_number(question.number.into());
        window.set_most(question.patience.as_secs() as i32);
        window.set_left(question.patience.as_secs() as i32);
        window.set_ready(false);
        window.on_answer(move |yes| later(move |app| app.answer(id, yes)));
        // Only an answer takes the question away.
        window.window().on_close_requested(|| slint::CloseRequestResponse::KeepWindowShown);
        self.motion.allow(&window, &self.light, |_| true);
        let weak = window.as_weak();
        slint::spawn_local(async move {
            let Some(window) = weak.upgrade() else { return };
            let Some(handle) = native::made(window.window()).await else { return };
            later(move |app| app.show_question(id, handle, 1));
        })?;
        Ok(Asking { id, window, since: Instant::now(), patience: question.patience, seen: None })
    }

    /// Any window would throw a game out of exclusive full screen. The question waits until the player has left it, and
    /// rings now and then. Nothing can answer it before it was seen.
    fn show_question(&self, id: u64, handle: isize, tries: u32) {
        let mut share = self.share.borrow_mut();
        let Some(asking) = share.as_mut().and_then(|s| s.asking.as_mut()).filter(|a| a.id == id) else { return };
        if native::game_has_the_screen() {
            if tries.is_multiple_of(20) {
                native::ring();
            }
            return Timer::single_shot(Duration::from_millis(500), move || {
                later(move |app| app.show_question(id, handle, tries + 1));
            });
        }
        native::hide_from_capture(handle, self.covers());
        native::move_to(handle, native::corner(400.0, 420.0, false));
        let keys = native::Keys::new(move |yes| later(move |app| app.answer(id, yes)));
        asking.window.set_keys(keys.work);
        if asking.window.show().is_ok() {
            native::never_activate(handle);
        }
        asking.seen = Some((Instant::now(), keys));
        Timer::single_shot(READING + Duration::from_millis(10), || later(App::tick));
    }

    fn answer(&self, id: u64, yes: bool) {
        let mut share = self.share.borrow_mut();
        let Some(share) = share.as_mut().filter(|s| s.asking.as_ref().is_some_and(|a| a.id == id)) else { return };
        let answered = share.running.control.get().map(|c| c.answer(id, yes));
        // Too quick to have been read. The question stays.
        if !matches!(answered, Some(Err(beam::event::NoAnswer::TooQuick))) {
            (share.asking, share.state.question) = (None, None);
            share.yes = yes.then(Instant::now).or(share.yes);
        }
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

    /// The code along with one of the addresses. Friends need only the address.
    fn copy_way(&self, row: usize) {
        let text = self.share.borrow().as_ref().and_then(|s| {
            let address = s.state.places.get(row)?.1.address;
            Some(if s.code.is_empty() { address.to_string() } else { code::with_address(&s.code, address) })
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
            self.control(|c| c.remove(id));
        }
        viewer.leaving = true;
        viewers.set_row_data(row, viewer);
        self.window.set_watching(viewers.iter().filter(|v| !v.leaving && v.is == Is::Watching).count() as i32);
    }

    fn stop_sharing(&self) {
        if let Some(share) = self.share.take() {
            share.running.stop();
            self.leaving.borrow_mut().push(share.thread);
        }
        self.show_share();
    }

    fn share_ended(&self, id: u64, result: Result<()>) {
        // Only now nothing is captured any more.
        self.monitors.borrow_mut().remove(&id);
        self.cover();
        if self.share.borrow().as_ref().is_none_or(|s| s.id != id) {
            return;
        }
        let monitor = self.share.borrow().as_ref().is_some_and(|s| s.monitor);
        self.stop_sharing();
        match result {
            Err(error) => self.complain(state::trouble(&error, monitor)),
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
        let share = self.share.borrow();
        w.set_live(share.is_some());
        w.global::<Theme>().set_paused(share.as_ref().is_some_and(|s| s.state.paused));
        let Some(share) = share.as_ref() else {
            w.set_code_lines(ModelRc::default());
            w.set_preview(Image::default());
            return;
        };
        let state = &share.state;
        w.set_what(state.what.as_str().into());
        w.set_open(state.open);
        w.set_expected(state.people as i32);
        w.set_code_hidden(state.shut);
        w.set_notice(state.notice());
        w.set_pause_key(if state.open && Pause::has_key() { w.global::<Wish>().get_pause() } else { "".into() });
        let lines = if state.open && !state.shut { code::lines(&share.code) } else { Vec::new() };
        if w.get_code_lines().row_count() != lines.len() {
            w.set_code_lines(ModelRc::new(VecModel::from_iter(lines.into_iter().map(SharedString::from))));
        }
        if w.get_ways().row_count() != state.places.len() {
            self.show_ways(state);
            self.look_at_doors(state.places.iter().map(|(_, place)| place));
        }
        if let Some(asking) = &share.asking {
            let spent = asking.since.elapsed();
            asking.window.set_left(asking.patience.saturating_sub(spent).as_secs_f32().ceil() as i32);
            asking.window.set_ready(asking.seen.as_ref().is_some_and(|(since, _)| since.elapsed() > READING));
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
        let part = self.choices.borrow().settings.most().map_or(u64::MAX, |all| all * 8 / 10 / watchers.len().max(1) as u64);
        let most = share.state.most.min(part);
        let row = |w: &beam::event::Watcher| Viewer {
            id: w.viewer.id.to_string().into(),
            name: self.name_of(&w.viewer),
            route: w.route.as_ref().map_or_else(Default::default, |r| say.invoke_route(r.relayed)),
            delay: w.route.as_ref().map_or_else(Default::default, |r| format!("{} ms", r.rtt.as_millis()).into()),
            mark: state::mark(w, most),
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
        self.stop_watching();
        if self.is_private() && address.is_none() {
            return self.window.set_page(Page::Home);
        }
        let id = self.next();
        self.last.replace(Some(goal));
        let remote = Remote::default();
        self.window.set_who(friend.as_deref().map(state::plain).unwrap_or_default().into());
        // Without a name, because the taskbar shows it, and viewers of a monitor can see that.
        let title = self.window.global::<Say>().invoke_screen().to_string();
        let tell: Tell = Arc::new(move |event| later(move |app| app.watch_told(id, event)));
        let relay = self.relay();
        let thread = std::thread::spawn({
            let (remote, friend) = (remote.clone(), friend.clone());
            move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    let host = match friend {
                        Some(name) => Host::friend(&Book::open()?.find(&name)?),
                        None => Host::code(&code),
                    };
                    let net = address.map_or_else(|| Ok(settings::through(&relay)), private::viewer)?;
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
        }));
        self.window.set_number("".into());
        self.window.set_page(Page::Waiting);
        self.start_clock();
    }

    fn watch_told(&self, id: u64, event: Event) {
        let mut watch = self.watch.borrow_mut();
        let Some(watch) = watch.as_mut().filter(|w| w.id == id) else { return };
        watch.state.hear(&event);
        let overlay = watch.overlay.clone();
        match event {
            Event::Announced { number } => self.window.set_number(number.into()),
            Event::Window(Act::Opened(video)) => {
                watch.state.doubt = watch.friend.is_none().then(|| Instant::now() + engine::DOUBT);
                let volume = self.volume_of(watch.tag.as_deref());
                watch.remote.volume((volume * 100.0) as u32);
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
        self.choices.borrow().settings.volumes.get(tag).map_or(1.0, |percent| *percent as f32 / 100.0)
    }

    /// Kept for a friend, and written down when we stop watching.
    fn set_volume(&self, volume: f32) {
        let Some(tag) = self.watch.borrow().as_ref().and_then(|w| w.tag.clone()) else { return self.volume.set(volume) };
        let volumes = &mut self.choices.borrow_mut().settings.volumes;
        match (volume * 100.0).round() as u32 {
            100 => _ = volumes.remove(&tag),
            percent => _ = volumes.insert(tag, percent),
        }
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
        let sound = self.share.borrow().as_ref().is_some_and(|s| s.sound);
        if let Some(watch) = self.watch.borrow_mut().as_mut().filter(|w| sound && w.overlay.is_some())
            && !self.echo_said.replace(true)
        {
            watch.state.echo = Some(Instant::now() + Duration::from_secs(10));
        }
    }

    fn stop_watching(&self) {
        if let Some(watch) = self.watch.take() {
            _ = self.choices.borrow().save();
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
        _ = self.choices.borrow().save();
        match trouble {
            Some(trouble) => self.complain(trouble),
            // They closed the video themselves.
            None if self.window.get_page() == Page::Waiting => self.window.set_page(Page::Home),
            None => {}
        }
    }

    // When something goes wrong.

    fn complain(&self, (trouble, detail): (Trouble, String)) {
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
        let sharing = matches!(
            self.window.get_trouble(),
            Trouble::CannotShare | Trouble::WindowGone | Trouble::MonitorGone | Trouble::AlreadyShared
        );
        match way {
            Help::Tailscale => native::open(Site::Tailscale),
            Help::Home => self.window.set_page(Page::Home),
            Help::Pair => self.window.set_page(Page::Pair),
            Help::Update => self.window.set_page(Page::Update),
            Help::Again if !sharing && self.last.borrow().is_some() => {
                let goal = self.last.borrow().clone().expect("just seen");
                self.watch(goal);
            }
            Help::Again | Help::Other => {
                self.window.set_instead(false);
                self.window.set_page(Page::Picker);
            }
        }
    }

    // Settings.

    /// Takes over what is chosen on their page. It counts at once, but for private mode and what friends hear.
    fn settle(&self) {
        let wish = self.window.global::<Wish>();
        let light = [None, Some(false), Some(true)][wish.get_theme().clamp(0, 2) as usize];
        let before = self.choices.borrow().settings.clone();
        {
            let now = &mut self.choices.borrow_mut().settings;
            (now.visible, now.private, now.light) = (wish.get_visible(), wish.get_private(), light);
            now.upload = UPLOADS.get(wish.get_upload() as usize).copied().unwrap_or(0);
            now.voice = (wish.get_voice() as usize).min(VOICES.len() - 1);
            now.ask_all = wish.get_ask_all();
            (now.tell, now.hear, now.tray) = (wish.get_tell(), wish.get_hear(), wish.get_tray());
            now.updates = Some(wish.get_updates());
            now.language = usize::try_from(wish.get_language() - 1).ok().filter(|n| *n < LANGUAGES.len());
            now.start = wish.get_start();
            if now.start != before.start && !native::start_with_windows(now.start) {
                now.start = before.start;
                wish.set_start(before.start);
            }
        }
        _ = self.choices.borrow().save();
        if self.light.replace(light) != light {
            motion::dress(&self.window, light);
            self.share.borrow().as_ref().and_then(|s| s.asking.as_ref()).inspect(|a| motion::dress(&a.window, light));
            self.bar.borrow().as_ref().inspect(|bar| motion::dress(*bar, light));
        }
        let now = self.choices.borrow().settings.clone();
        if now.language != before.language {
            speak(now.language);
            show_settings(&self.window, &now);
        }
        if (now.updates, now.private) != (before.updates, before.private) {
            self.look_for_versions();
        }
        self.hang_bell();
        self.cover();
        self.steer();
        self.show_free();
        self.show_around();
    }

    /// Tells the share about them. It may not have been open yet the last time.
    fn steer(&self) {
        let settings = &self.choices.borrow().settings;
        self.control(|c| {
            c.upload(settings.most());
            c.leave_out(settings.leave_out());
            c.set_pause_key(settings.pause);
            c.ask_about_all(settings.ask_all);
        });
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
            self.choices.borrow_mut().settings.relay = text;
            _ = self.choices.borrow().save();
            self.hang_bell();
        }
    }

    // What changes all the time.

    fn next(&self) -> u64 {
        self.count.set(self.count.get() + 1);
        self.count.get()
    }

    /// Runs only while there is something to look at.
    fn start_clock(&self) {
        self.clock.start(TimerMode::Repeated, Duration::from_millis(500), || later(App::tick));
    }

    fn tick(&self) {
        let ticks = self.ticks.get().wrapping_add(1);
        self.ticks.set(ticks);
        if self.share.borrow().is_none() && self.watch.borrow().is_none() {
            return self.clock.stop();
        }
        self.steer();
        self.show_viewers();
        self.show_share();
        let w = &self.window;
        let visible = w.get_page() == Page::Sharing && !w.window().is_minimized() && !self.away.get();
        // While they use another program, every few seconds are enough.
        let wanted = visible && (native::in_front() || ticks % 8 < 2);
        let small = self.share.borrow().as_ref().and_then(|s| s.running.control.get()).and_then(|c| c.peek(wanted));
        if let Some(small) = small.filter(|_| visible) {
            w.set_preview(picture(small.size, &small.rgba));
        }
        if let Some(watch) = self.watch.borrow_mut().as_mut() {
            if let Some((figures, _)) = watch.remote.figures() {
                watch.state.note(&figures);
            }
            watch.write(w);
        }
    }
}

impl Watched {
    /// Puts the words over the video.
    fn write(&self, window: &MainWindow) {
        let say = window.global::<Say>();
        let line = self.state.line().map(|line| match line {
            Line::Doubt => say.invoke_doubt(),
            Line::Paused => say.invoke_paused(),
            Line::Lost => say.invoke_lost(),
            Line::Slower => say.invoke_slower(),
            Line::Echo => say.invoke_echo(),
        });
        let figures = self.remote.figures().filter(|_| self.figures).map(|(f, fps)| {
            let (relayed, delay) = f.route.as_ref().map_or((false, 0), |r| (r.relayed, r.rtt.as_millis() as i32));
            let size = format!("{} x {}", f.size.0, f.size.1);
            say.invoke_figures(fps as i32, size.into(), format!("{:.1}", f.mbps).into(), relayed, delay, f.buffer as i32)
        });
        self.remote.write(line.into_iter().chain(figures).collect::<Vec<_>>().join("\n"));
    }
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
