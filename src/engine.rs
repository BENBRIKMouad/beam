//! Sharing, watching and pairing from beginning to end, for the command line and the app alike.
pub use crate::audio::{App, DISCORD};
use crate::bell::Ringing;
use crate::cage;
use crate::capture::{Capture, Target};
use crate::care::Aim;
use crate::clip::{Clip, Label};
use crate::code::Secrets;
use crate::codec::{Coding, Encoder, Engine, Format, HIGHEST, can_decode};
use crate::event::{Event, Failure, Figures, Invitation, NoAnswer, Place, Question, Tell, Watcher};
use crate::friends::{self, Asks, Book, Friend};
use crate::gpu::Gpu;
use crate::guest::Guests;
use crate::host::{self, Picture, Source};
use crate::jukebox::{self, Sounds};
use crate::net::{self, Net, Route};
use crate::nudge::{self, Hello};
use crate::pair;
use crate::pause::{self, Key, Pause};
use crate::peek::Small;
use crate::private::{self, Near};
use crate::share::{self, Entry, Room};
use crate::sound::{self, Audience};
use crate::tailscale;
use crate::viewer::{self, Feed};
pub use crate::viewer::{Led, Signs, TOGGLE_MINI};
use crate::watch::{Door, Session, Shared};
use anyhow::{Context, Result, anyhow, bail, ensure};
use iroh::{Endpoint, EndpointAddr, PublicKey, SecretKey, TransportAddr};
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::sync::{Notify, oneshot};
use tokio::task::JoinSet;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};

/// What to share, how, and with whom.
pub struct Options {
    pub target: Target,
    /// What viewers may call it, once there are two things.
    pub name: String,
    /// Something else that is ready to be shown instead.
    pub second: Option<(Target, String)>,
    /// Each viewer may choose which of the two to see.
    pub let_choose: bool,
    /// Swaps the two things in every program.
    pub swap_key: Key,
    pub limits: Limits,
    pub fps: u32,
    pub sound: bool,
    /// How many people are expected. None for four, or for all friends.
    pub people: Option<usize>,
    pub who: Who,
    /// About which paired friends to ask.
    pub asks: Asks,
    /// What the sign says during a pause if the key belongs to another program.
    pub without_key: &'static str,
    pub pause_key: Key,
    /// Pauses while nobody is at this PC.
    pub when_away: bool,
    /// What viewers see during a pause. None for the GIF that everybody has.
    pub gif: Option<Arc<[u8]>>,
    /// The soundboard.
    pub sounds: Sounds,
    /// What not to send along with the sound of a monitor.
    pub leave_out: App,
    /// Bits per second for everyone together. None for as much as the others allow.
    pub upload: Option<u64>,
    /// Paired friends hear of it, if they want to.
    pub tell_friends: bool,
    /// Gets in without a question, whatever is set for them, because this share is the answer to theirs.
    pub expects: Option<Friend>,
    /// Who hears of a private share, so that the firewall lets them in. Only paired friends do if it is for them, as far
    /// as it is known who they are in Tailscale.
    pub hello: Hello,
}

/// These can change during a share.
#[derive(Clone, Copy, Default)]
pub struct Limits {
    /// None for the source's own.
    pub size: Option<(u32, u32)>,
    /// The most for the longer side of the source's own size.
    pub longest: Option<u32>,
    /// Bits per second. None for what suits the size, the frame rate and the aim.
    pub bitrate: Option<u64>,
    /// What counts when there is no room for everything.
    pub aim: Aim,
}

/// Who may watch.
pub enum Who {
    /// Everyone who has the code, and gets a yes if `ask`. Paired friends among them have their names, and may need no
    /// yes, if `recognise`.
    Code { code: String, ask: bool, recognise: bool },
    /// These friends, and nobody else.
    Paired(Vec<Friend>),
    /// These friends without a code, and everyone else who has it, like with `Code`.
    Both { friends: Vec<Friend>, code: String, ask: bool },
}

/// The nearest size that every encoder takes.
fn suitable((width, height): (u32, u32)) -> (u32, u32) {
    let shrink = (8192.0 / width.max(height).max(1) as f64).min(1.0);
    let side = |length: u32, least| ((length as f64 * shrink) as u32).max(least) & !1;
    (side(width, 256), side(height, 144))
}

pub fn format((width, height): (u32, u32), fps: u32, bitrate: Option<u64>) -> Format {
    Format { width, height, fps, bitrate: bitrate.unwrap_or(Format::default_bitrate(width, height, fps)) }
}

impl Limits {
    /// The format for something of this size.
    pub fn suit(&self, size: (u32, u32), fps: u32) -> Format {
        let size = self.size.unwrap_or_else(|| {
            let shrink = self.longest.map_or(1.0, |most| most as f64 / size.0.max(size.1).max(1) as f64).min(1.0);
            ((size.0 as f64 * shrink).round() as u32, (size.1 as f64 * shrink).round() as u32)
        });
        let (width, height) = suitable(size);
        let suits = |fps| Format::default_bitrate(width, height, fps);
        let bitrate = self.bitrate.unwrap_or_else(|| self.aim.care.bitrate(suits(fps), suits(120)));
        Format { width, height, fps, bitrate }
    }
}

/// A share that is open, and runs once `run` is called. It stays on one thread, and its `Control` goes to others.
pub struct Share {
    control: Control,
    gpu: Gpu,
    source: Switchable,
    fps: u32,
    ringing: Option<Ringing>,
    runtime: Runtime,
    _alone: Option<Alone>,
    _curtain: Curtain,
}

/// Steers a share, from any thread.
#[derive(Clone)]
pub struct Control(Arc<Steering>);

struct Steering {
    room: Arc<Room>,
    pause: Pause,
    limits: Mutex<Limits>,
    /// The two places for something to share.
    stages: [Stage; 2],
    /// Works only while there are two things.
    swap_key: Mutex<Key>,
    /// All of it is over. Held while anything else about the places changes.
    over: Mutex<bool>,
    sound: bool,
    leave_out: Mutex<App>,
}

#[derive(Default)]
struct Stage {
    /// What to share here from the next picture on, and what it is called.
    next: Mutex<Option<(Target, String)>>,
    switching: AtomicBool,
    /// Whom to listen to. None while there was nothing yet.
    audience: Mutex<Option<Audience>>,
}

impl Stage {
    fn put(&self, target: Target, name: String) {
        *self.next.lock().unwrap() = Some((target, name));
        self.switching.store(true, Relaxed);
    }

    fn take(&self) -> Option<(Target, String)> {
        self.switching.swap(false, Relaxed).then(|| self.next.lock().unwrap().take()).flatten()
    }
}

impl Steering {
    fn is_over(&self) -> bool {
        *self.over.lock().unwrap()
    }

    fn end(&self) {
        let mut over = self.over.lock().unwrap();
        *over = true;
        self.room.orders.iter().for_each(|o| o.stopped.store(true, Relaxed));
    }

    /// Something stands in this place now.
    fn arrived(&self, place: usize, target: &Target, name: String) {
        *self.stages[place].audience.lock().unwrap() = Some(audience(target, *self.leave_out.lock().unwrap()));
        self.room.put(place, name);
        self.mind_key();
    }

    /// The key belongs to other programs while there is nothing to swap.
    fn mind_key(&self) {
        let two = self.room.names().iter().all(Option::is_some);
        self.pause.set_swap_key(two.then(|| *self.swap_key.lock().unwrap()));
    }
}

/// The two things that a share can have at once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Things {
    pub names: [Option<String>; 2],
    /// The place of the one that everybody sees who did not choose.
    pub shown: usize,
    /// Whether viewers may choose.
    pub choose: bool,
    /// The place of the one with fewer pictures, because this PC is too slow for both.
    pub calmer: Option<usize>,
}

impl Control {
    pub fn question(&self) -> Option<Question> {
        self.0.room.guests.question()
    }

    /// Whether an answer would still be too quick to count.
    pub fn too_quick(&self) -> bool {
        self.0.room.guests.too_quick()
    }

    /// Answers the question with this id, if it is still there.
    pub fn answer(&self, id: u64, yes: bool) -> Result<(), NoAnswer> {
        self.0.room.guests.answer(id, yes)
    }

    /// Starts or ends a pause.
    pub fn pause(&self) {
        self.0.pause.press();
    }

    pub fn is_paused(&self) -> bool {
        self.0.room.pausing.is_paused()
    }

    /// Whether it pauses while nobody is at this PC.
    pub fn mind_away(&self, wanted: bool) {
        self.0.pause.mind_away(wanted);
    }

    /// What viewers see during a pause from now on. None for the GIF that everybody has.
    pub fn show_in_pause(&self, gif: Option<Arc<[u8]>>) {
        self.0.room.set_gif(gif);
    }

    /// Shares something else from now on, without a new code. With two things, it takes the place of the one on show.
    /// Returns that place.
    pub fn switch(&self, target: Target, name: String) -> usize {
        let place = self.0.room.shown();
        self.0.stages[place].put(target, name);
        place
    }

    /// Puts something next to what is on show, or something else, or takes it away. Returns the place of that.
    pub fn second(&self, what: Option<(Target, String)>) -> usize {
        let over = self.0.over.lock().unwrap();
        let place = 1 - self.0.room.shown();
        if *over {
            return place;
        }
        let stopped = &self.0.room.orders[place].stopped;
        match what {
            Some((target, name)) => {
                stopped.store(false, Relaxed);
                self.0.stages[place].put(target, name);
            }
            None => {
                self.0.stages[place].take();
                stopped.store(true, Relaxed);
            }
        }
        place
    }

    /// Changes what is on the soundboard, or switches it off.
    pub fn sounds(&self, sounds: Sounds) {
        self.0.room.sounds(sounds);
    }

    /// Plays one of these sounds for everybody, or ends it. Nothing happens while another one plays, or if the last one
    /// was a moment ago.
    pub fn play_sound(&self, id: u32) {
        self.0.room.play(None, id);
    }

    /// Whether this viewer may play sounds, or everybody, also those who come later. It ends what they play.
    pub fn let_play(&self, viewer: Option<u64>, yes: bool) {
        self.0.room.let_play(viewer, yes);
    }

    /// Whether this viewer hears the soundboard, or everybody.
    pub fn let_hear(&self, viewer: Option<u64>, yes: bool) {
        self.0.room.let_hear(viewer, yes);
    }

    pub fn soundboard(&self) -> jukebox::State {
        self.0.room.soundboard()
    }

    /// Shows the other one of two things to everybody who did not choose.
    pub fn swap(&self) {
        pause::swap_things(&self.0.room);
    }

    /// Whether each viewer may choose which of the two things to see.
    pub fn let_choose(&self, choose: bool) {
        self.0.room.let_choose(choose);
    }

    pub fn things(&self) -> Things {
        let room = &self.0.room;
        let calmer = room.orders.iter().position(|o| o.calm.load(Relaxed));
        Things { names: room.names(), shown: room.shown(), choose: room.may_choose(), calmer }
    }

    pub fn set_swap_key(&self, key: Key) {
        *self.0.swap_key.lock().unwrap() = key;
        self.0.mind_key();
    }

    pub fn limit(&self, limits: Limits) {
        *self.0.limits.lock().unwrap() = limits;
        self.0.room.orders.iter().for_each(|o| *o.aim.lock().unwrap() = limits.aim);
    }

    /// The most that all viewers together may take.
    pub fn upload(&self, most: Option<u64>) {
        self.0.room.limit_upload(most);
    }

    /// Leaves out this program instead, if a monitor is shared with sound.
    pub fn leave_out(&self, app: App) {
        *self.0.leave_out.lock().unwrap() = app;
        for stage in &self.0.stages {
            if let Some(Audience::Monitor(now)) = stage.audience.lock().unwrap().as_mut() {
                *now = app;
            }
        }
    }

    /// About which paired friends to ask from now on.
    pub fn ask_about(&self, asks: Asks) {
        self.0.room.ask_about(asks);
    }

    pub fn set_pause_key(&self, key: Key) {
        self.0.pause.set_key(key);
    }

    pub fn watchers(&self) -> Vec<Watcher> {
        self.0.room.watchers()
    }

    /// Hangs up on a viewer. They cannot come back unless they are asked about anew.
    pub fn remove(&self, viewer: u64) {
        self.0.room.remove_viewer(viewer);
    }

    /// The newest copies of what viewers get of the things in both places. From now on, they fit into `room`, and
    /// without that there are none.
    pub fn peek(&self, room: [Option<(u32, u32)>; 2]) -> [Option<Small>; 2] {
        [0, 1].map(|place| {
            let orders = &self.0.room.orders[place];
            let room = room[place].map_or(0, |(w, h)| w.clamp(1, 0xffff) << 16 | h.clamp(1, 0xffff));
            orders.peek.store(room, Relaxed);
            orders.seen.lock().unwrap().take()
        })
    }

    /// The list of friends has changed. Whoever is not in it any more is thrown out now, and not with the next look.
    pub fn look_at_friends(&self) {
        self.0.room.look.notify_one();
    }

    /// Ends the share. `Share::run` returns soon.
    pub fn stop(&self) {
        self.0.end();
    }
}

/// Can go on with something else to share.
struct Switchable {
    capture: Capture,
    target: Target,
    /// The last picture, and since when a monitor is gone. It may only be asleep.
    last: Option<Picture>,
    gone: Option<Instant>,
    control: Control,
    place: usize,
    fps: u32,
}

impl Source for Switchable {
    fn next(&mut self, gpu: &Gpu, number: u32) -> Result<Option<Picture>> {
        if let Some((target, name)) = self.control.0.stages[self.place].take() {
            match Capture::new(gpu, &target, self.fps) {
                Ok(capture) => {
                    self.control.0.arrived(self.place, &target, name);
                    (self.capture, self.target) = (capture, target);
                    (self.last, self.gone) = (None, None);
                }
                Err(e) if self.place == self.control.0.room.shown() => self.control.0.room.tell(Event::NotSwitched(e)),
                Err(e) => self.control.0.room.tell(Event::NotAdded(e)),
            }
        }
        self.look(gpu, number)
    }
}

impl Switchable {
    /// Monitors go to sleep with the PC, and some are not there at all then. That must not end the share. A window that is
    /// gone does not come back.
    fn look(&mut self, gpu: &Gpu, number: u32) -> Result<Option<Picture>> {
        /// How long a monitor may take to wake up.
        const WAKING: Duration = Duration::from_secs(15);
        let asleep = self.control.0.room.pausing.monitors_sleep();
        if self.gone.is_none() {
            match self.capture.next(gpu, number) {
                Err(e) if !self.target.is_window() && matches!(e.downcast_ref(), Some(Failure::SourceGone)) => {
                    self.gone = Some(Instant::now())
                }
                Ok(picture) => {
                    self.last = picture.clone().or(self.last.take());
                    return Ok(picture);
                }
                error => return error,
            }
        }
        let since = self.gone.get_or_insert_with(Instant::now);
        if asleep {
            *since = Instant::now();
        } else if let Some(capture) = self.target.again().and_then(|t| Capture::new(gpu, &t, self.fps).ok()) {
            (self.capture, self.gone) = (capture, None);
        } else if since.elapsed() > WAKING {
            bail!(Failure::SourceGone);
        }
        std::thread::sleep(Duration::from_millis(if asleep { 50 } else { 200 }));
        Ok(self.last.clone().map(|last| Picture { fresh: false, ..last }))
    }
}

fn audience(target: &Target, leave_out: App) -> Audience {
    target.program().map_or(Audience::Monitor(leave_out), Audience::Program)
}

impl Share {
    pub fn open(net: Net, options: Options, tell: Tell) -> Result<Self> {
        let Options {
            target,
            name,
            second,
            let_choose,
            swap_key,
            limits,
            fps,
            sound,
            people,
            who,
            asks,
            without_key,
            pause_key,
            when_away,
            gif,
            sounds,
            leave_out,
            upload,
            tell_friends,
            expects,
            hello,
        } = options;
        let mut alone = None;
        if let Who::Paired(friends) | Who::Both { friends, .. } = &who {
            ensure!(!friends.is_empty(), Failure::NoFriends);
            alone = Some(Alone::new("paired share").ok_or(Failure::AlreadyShared)?);
        }
        let format = limits.suit(target.size()?, fps);
        // First whatever can fail on this PC, then the network.
        let gpu = Gpu::new()?;
        let capture = Capture::new(&gpu, &target, format.fps)?;
        Encoder::new(Engine::chosen(), &gpu, format, Coding::Hevc)?;

        let runtime = Runtime::new()?;
        let most = match &who {
            Who::Code { .. } | Who::Both { .. } => people.unwrap_or(4),
            Who::Paired(friends) => people.map_or(friends.len(), |most| most.min(friends.len())),
        };
        let own_relay = matches!(net, Net::Internet { relay: Some(_), .. });
        let guests = match who {
            Who::Code { ask: true, .. } | Who::Both { ask: true, .. } => Guests::ask(most),
            Who::Code { ask: false, .. } | Who::Both { ask: false, .. } => Guests::anyone(most),
            // When all of them are in, there is nothing to say.
            Who::Paired(ref friends) if most == friends.len() => Guests::friends(),
            Who::Paired(_) => Guests::friends().up_to(most),
        };
        let room = Room::new(format, most, own_relay, guests.telling(tell));
        room.orders.iter().for_each(|o| *o.aim.lock().unwrap() = limits.aim);
        room.limit_upload(upload);
        room.ask_about(asks);
        room.set_gif(gif);
        room.sounds(sounds);
        room.pausing.minds_away.store(when_away, Relaxed);
        room.let_choose(let_choose);
        // Nobody has to wait for that. Whoever comes earlier tries again until it works.
        let opened = |endpoint: &Endpoint| {
            room.tell(Event::Open);
            let (net, endpoint, room) = (net.clone(), endpoint.clone(), room.clone());
            runtime.spawn(async move {
                if !online(&net, &endpoint).await {
                    room.tell(Event::NoRelay);
                }
                room.tell(Event::Reachable);
            });
        };
        expects.as_ref().inspect(|friend| room.expect(friend.known(true).host.public()));
        let mut ringing = None;
        let (friends, code) = match who {
            Who::Code { code, recognise, .. } => (Vec::new(), Some((code, recognise))),
            Who::Paired(friends) => (friends, None),
            Who::Both { friends, code, .. } => (friends, Some((code, true))),
        };
        // Each friend has a way in of their own. So one who was removed does not even learn that we share.
        let mut entries = Vec::new();
        for friend in friends {
            entries.push(runtime.block_on(Way::open(&net, &room, friend, friends::today()))?);
        }
        let faces = matches!(code, Some((_, true)));
        if let Some((code, _)) = code {
            if faces {
                let book = Book::open()?;
                // Without the list they are asked about, like everybody else.
                room.recognise(&book.friends().unwrap_or_default());
                // Otherwise the one that looks after their ways in does it.
                if entries.is_empty() {
                    runtime.spawn(watch_faces(book, room.clone()));
                }
            }
            let endpoint = runtime.block_on(share::open(&net, &room, Entry::code(Secrets::derive(&code))))?;
            opened(&endpoint);
            let (everybody, inside) = (room.clone(), room.clone());
            let way = nudge::Way {
                endpoint: endpoint.clone(),
                hello: hello.clone(),
                full: Box::new(move || everybody.is_full()),
                others: Box::new(move |pcs| inside.keep_out(pcs)),
            };
            runtime.spawn(nudge::keep_on(net.clone(), vec![way]));
            room.tell(Event::Invitation(Invitation::Code { code, places: places(&net, &endpoint) }));
        } else {
            opened(entries[0].newest());
        }
        if !entries.is_empty() {
            let known: Vec<_> = entries.iter().map(|w| (w.friend.clone(), w.guest.0)).collect();
            let first = entries[0].newest().clone();
            let owners = Book::open()?.owners().unwrap_or_default();
            let nudges = {
                let room = room.clone();
                move |way: &Way| {
                    let hello = owners.get(&way.friend.tag()).map_or(hello.clone(), |id| Hello::Only(vec![id.clone()]));
                    let (room, id) = (room.clone(), way.guest.0);
                    let full = Box::new(move || room.has(id) || room.is_removed(id));
                    nudge::Way { endpoint: way.newest().clone(), hello, full, others: Box::new(|_| ()) }
                }
            };
            runtime.spawn(nudge::keep_on(net.clone(), entries.iter().map(&nudges).collect()));
            room.tell(invited(&net, &entries));
            runtime.spawn(watch_book(net.clone(), Book::open()?, room.clone(), entries, faces, nudges, friends::today));
            // In private mode there is no way to find anybody.
            if tell_friends && matches!(net, Net::Internet { .. }) {
                let (called, room) = (known.iter().map(|(f, _)| f.clone()).collect(), room.clone());
                let names = room.servers.clone();
                let left = move |f: &Friend| known.iter().any(|(k, id)| k.secret == f.secret && room.is_removed(*id));
                ringing = Some(Ringing::begin(&runtime, &net, first, names, called, left));
            }
        }
        let control = Control(Arc::new(Steering {
            pause: Pause::new(room.clone(), without_key, pause_key),
            limits: limits.into(),
            stages: Default::default(),
            swap_key: swap_key.into(),
            over: false.into(),
            sound,
            leave_out: leave_out.into(),
            room,
        }));
        control.0.arrived(0, &target, name);
        if let Some((target, name)) = second {
            control.0.stages[1].put(target, name);
        }
        let source = Switchable { capture, target, last: None, gone: None, control: control.clone(), place: 0, fps };
        Ok(Self { _curtain: Curtain(control.clone()), control, gpu, source, fps, ringing, runtime, _alone: alone })
    }

    pub fn control(&self) -> Control {
        self.control.clone()
    }

    /// Shares until `Control::stop`, or until all that is shared is gone. This thread captures and encodes, and another
    /// one does the same for a second thing.
    pub fn run(self) -> Result<()> {
        let Self { control, gpu, source, fps, ringing, runtime, .. } = self;
        let (room, fps) = (&control.0.room, fps);
        // So that the PC does not fall asleep on those who watch. Lasts as long as this thread.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        let balancing = runtime.spawn({
            let room = room.clone();
            async move { room.balance().await }
        });
        let ended = std::thread::scope(|scope| {
            let second = scope.spawn(|| control.perform(1, None, fps));
            let first = {
                let _ending = Ending(&control);
                control.perform(0, Some((gpu, source)), fps)
            };
            second.join().unwrap_or_else(|_| Err(anyhow!("the second thing crashed"))).and(first)
        });
        balancing.abort();
        runtime.block_on(async {
            tokio::join!(room.end(), async {
                if let Some(ringing) = ringing {
                    ringing.end().await;
                }
            })
        });
        ended
    }
}

/// Ends the share once this thread is done, also if it crashed. The other thread would go on for ever otherwise.
struct Ending<'a>(&'a Control);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Takes the key and the sign away with a share, however it ends.
struct Curtain(Control);

impl Drop for Curtain {
    fn drop(&mut self) {
        self.0.stop();
        self.0.0.pause.end();
    }
}

impl Control {
    /// Shares whatever comes to this place, one after the other, until the share is over. If it was the last thing there
    /// is, the share is over with it, and this says why.
    fn perform(&self, place: usize, mut now: Option<(Gpu, Switchable)>, fps: u32) -> Result<()> {
        let Steering { room, stages, limits, sound, .. } = &*self.0;
        let (orders, stage) = (&room.orders[place], &stages[place]);
        let mut listening = false;
        loop {
            if self.0.is_over() {
                return Ok(());
            }
            let Some((gpu, mut source)) = now.take() else {
                std::thread::sleep(Duration::from_millis(30));
                if let Some((target, name)) = stage.take() {
                    let opened = Gpu::new().and_then(|gpu| Ok((Capture::new(&gpu, &target, fps)?, target.size()?, gpu)));
                    match opened {
                        Ok((capture, size, gpu)) => {
                            *orders.format.lock().unwrap() = limits.lock().unwrap().suit(size, fps);
                            self.0.arrived(place, &target, name);
                            let control = self.clone();
                            now = Some((gpu, Switchable { capture, target, last: None, gone: None, control, place, fps }));
                        }
                        Err(e) => room.tell(Event::NotAdded(e)),
                    }
                }
                continue;
            };
            if *sound && !std::mem::replace(&mut listening, true) {
                let steering = self.0.clone();
                std::thread::spawn(move || {
                    let Steering { room, stages, .. } = &*steering;
                    let what = || stages[place].audience.lock().unwrap().filter(|_| !steering.is_over());
                    let send = |piece| room.send_sound(place, piece);
                    sound::share(place, what, || room.orders[place].sound(), send, room.guests.tell.clone());
                });
            }
            let ended = host::run(
                &gpu,
                &mut source,
                |size| limits.lock().unwrap().suit(size, fps),
                u32::MAX,
                orders,
                |_, _, _| (),
                |packet| {
                    room.send(place, &packet);
                    true
                },
            );
            let over = self.0.over.lock().unwrap();
            if *over {
                return ended;
            }
            orders.stopped.store(false, Relaxed);
            orders.seen.lock().unwrap().take();
            drop(over);
            let left = room.clear(place);
            self.0.mind_key();
            match left {
                Some((name, Some((other, only_now)))) => {
                    // Whoever took it away knows that.
                    if ended.is_err() || only_now {
                        room.tell(Event::Closed { name, now: only_now.then_some(other) });
                    }
                }
                _ => {
                    self.0.end();
                    return ended;
                }
            }
        }
    }
}

/// Waits for a relay, if there can be one. False if none answered.
pub(crate) async fn online(net: &Net, endpoint: &Endpoint) -> bool {
    match net {
        Net::Internet { .. } | Net::Relay => tokio::time::timeout(Duration::from_secs(10), endpoint.online()).await.is_ok(),
        Net::Private(_) | Net::Loopback(_) => true,
    }
}

/// Where a private endpoint can be reached, in each of its networks. None if it is not private.
fn places(net: &Net, endpoint: &Endpoint) -> Option<Vec<Place>> {
    let Net::Private(networks) = net else { return None };
    let sockets = endpoint.bound_sockets();
    let place = |near: &Near| {
        let address = *sockets.iter().find(|s| s.ip() == near.address.addr())?;
        Some(Place { address, tailscale: near.tailscale, network: near.name.clone() })
    };
    Some(networks.iter().filter_map(place).collect())
}

/// How a friend gets into a share that is only for friends.
struct Way {
    friend: Friend,
    /// What they are known by, and whether to ask about them.
    guest: (PublicKey, Arc<AtomicBool>),
    /// The address changes every day, so a share that goes on gets a new one. The newest is the last.
    doors: Vec<Doorway>,
}

struct Doorway {
    day: u64,
    endpoint: Endpoint,
    /// When its friend was last in the share.
    used: Instant,
}

impl Way {
    async fn open(net: &Net, room: &Arc<Room>, friend: Friend, day: u64) -> Result<Self> {
        let entry = Entry::friend(&friend, day);
        let guest = entry.guest().context("a friend is known")?;
        let endpoint = share::open(net, room, entry).await?;
        Ok(Self { friend, guest, doors: vec![Doorway { day, endpoint, used: Instant::now() }] })
    }

    fn newest(&self) -> &Endpoint {
        &self.doors.last().expect("there is always one").endpoint
    }

    /// Opens the door of this day if there is none, and closes those that nobody comes to any more. True if there is a new
    /// one.
    async fn renew(&mut self, net: &Net, room: &Arc<Room>, day: u64) -> bool {
        let new = !self.doors.iter().any(|d| d.day == day);
        if new {
            let entry = Entry::again(&self.friend, day, &self.guest);
            // Without a network it works later.
            let Ok(endpoint) = share::open(net, room, entry).await else { return false };
            self.doors.push(Doorway { day, endpoint, used: Instant::now() });
        }
        if room.has(self.guest.0) {
            self.doors.iter_mut().for_each(|d| d.used = Instant::now());
        }
        // The clocks of friends may be ahead or behind, and whoever lost the connection comes back to the old one.
        for old in self.doors.extract_if(.., |d| d.day.abs_diff(day) > 1 && d.used.elapsed() > UNUSED) {
            tokio::spawn(async move { old.endpoint.close().await });
        }
        new
    }
}

/// How long an address of an earlier day stays open after its friend has left.
const UNUSED: Duration = Duration::from_secs(60 * 60);

/// Where the friends get in now.
fn invited(net: &Net, ways: &[Way]) -> Event {
    let place = |w: &Way| (w.friend.name.clone(), places(net, w.newest()).unwrap_or_default());
    Event::Invitation(Invitation::Friends(ways.iter().map(place).collect()))
}

/// Keeps who a friend is in Tailscale, if that is how they are connected. The next private share says hello only to them.
/// Says when that is done.
pub fn remember(book: Book, friend: Friend, ip: IpAddr) -> oneshot::Receiver<()> {
    let (tell, told) = oneshot::channel();
    let in_tailscale = |ip| private::networks().iter().any(|n| n.tailscale && n.contains(ip));
    std::thread::spawn(move || {
        if let IpAddr::V4(own) = ip.to_canonical()
            && in_tailscale(ip)
            && let Some(owner) = tailscale::owner(own)
        {
            _ = book.met(&friend, &owner);
        }
        _ = tell.send(());
    });
    told
}

/// Between two looks at the list of friends during a share. Somebody may forget one in another program.
const LOOK: Duration = Duration::from_secs(1);

/// Throws out friends who are removed while we share, and asks about others from now on. Each day it opens the way in under
/// which friends look for us then. With `faces` they are recognised if they come with the code, too. `nudges` is for private
/// shares.
async fn watch_book(
    net: Net,
    book: Book,
    room: Arc<Room>,
    mut entries: Vec<Way>,
    faces: bool,
    nudges: impl Fn(&Way) -> nudge::Way,
    today: impl Fn() -> u64,
) {
    let mut met = HashSet::new();
    let mut first = true;
    let mut before = Vec::new();
    while faces || !entries.is_empty() {
        // The first look is at once, because somebody may have been forgotten since the list was read for this share.
        if !std::mem::take(&mut first) {
            _ = tokio::time::timeout(LOOK, room.look.notified()).await;
        }
        for (id, ip) in room.whereabouts() {
            let way = entries.iter().find(|w| w.guest.0 == id);
            if let Some(way) = way.filter(|_| met.insert((id, ip))) {
                _ = remember(book.clone(), way.friend.clone(), ip);
            }
        }
        let Ok(now) = book.friends() else { continue };
        for way in entries.extract_if(.., |w| !now.iter().any(|n| n.secret == w.friend.secret)) {
            room.tell(Event::Removed { name: way.friend.name });
            room.remove(way.guest.0);
            for door in way.doors {
                door.endpoint.close().await;
            }
        }
        // Only now, because whoever is out already is not told of twice.
        if faces && now != before {
            room.recognise(&now);
            before = now.clone();
        }
        for way in &entries {
            if let Some(now) = now.iter().find(|n| n.secret == way.friend.secret) {
                way.guest.1.store(now.ask, Relaxed);
            }
        }
        let (day, mut moved) = (today(), false);
        for way in &mut entries {
            if way.renew(&net, &room, day).await && matches!(net, Net::Private(_)) {
                tokio::spawn(nudge::keep_on(net.clone(), vec![nudges(way)]));
                moved = true;
            }
        }
        // They type in where a private share is, and that is another place now.
        if moved {
            room.tell(invited(&net, &entries));
        }
    }
}

/// The same for a share with a code, where friends are recognised.
async fn watch_faces(book: Book, room: Arc<Room>) {
    let mut before = Vec::new();
    loop {
        _ = tokio::time::timeout(LOOK, room.look.notified()).await;
        if let Ok(now) = book.friends()
            && now != before
        {
            room.recognise(&now);
            before = now;
        }
    }
}

/// Holds a name that only one beam on this PC can have at a time.
struct Alone(HANDLE);
unsafe impl Send for Alone {}

impl Alone {
    fn new(what: &str) -> Option<Self> {
        use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
        use windows::Win32::System::Threading::CreateMutexW;
        use windows::core::HSTRING;
        let made = unsafe { CreateMutexW(None, true, &HSTRING::from(format!("Local\\beam {what}"))) };
        let taken = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        made.ok().map(Self).filter(|_| !taken)
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}

/// Our identity, and the secrets we share with the host.
type Keys = Vec<(SecretKey, Secrets)>;

/// How long to warn of somebody who only claims to be the host, for whoever watches with a code.
pub const DOUBT: Duration = Duration::from_secs(15);

/// One group of keys to try: after how long to join the race, and for how long to keep trying.
struct Attempt {
    keys: Keys,
    after: Duration,
    patience: Duration,
}

/// Whom to watch.
pub struct Host {
    /// Keys to try, with when each group starts and how long it persists.
    tries: Vec<Attempt>,
    friend: Option<Friend>,
    /// Whom we are paired with, for a code. The host may be one of them.
    pairs: Option<Arc<[Secrets]>>,
    _alone: Option<Alone>,
}

impl Host {
    /// With a code that `code::parse` made.
    pub fn code(code: &str) -> Self {
        let secrets = Secrets::derive(code);
        // The same for the same code, so that whoever closes the program can come back. A second viewer on this PC
        // needs another one, because the network knows only one place for each.
        let own = Book::open().and_then(|b| b.this_pc()).ok().map(|pc| secrets.viewer(&pc));
        let alone = own.as_ref().and_then(|i| Alone::new(&i.public().to_string()));
        let identity = own.filter(|_| alone.is_some()).unwrap_or_else(SecretKey::generate);
        let friends = Book::open().and_then(|b| b.friends()).unwrap_or_default();
        let pairs = Some(friends.iter().map(|f| f.known(false)).collect());
        let tries = vec![Attempt { keys: vec![(identity, secrets)], after: Duration::ZERO, patience: Duration::from_secs(20) }];
        Self { tries, friend: None, pairs, _alone: alone }
    }

    pub fn friend(friend: &Friend) -> Self {
        // Clocks differ, and before 0.4.2 a share kept the keys of the day it began on. Today keeps trying alongside
        // yesterday and tomorrow once those join, so a share that appears late on today does not wait them out.
        let today = friends::today();
        let keys = |days: &[u64]| days.iter().map(|d| (SecretKey::generate(), friend.secrets(false, *d))).collect();
        let tries = vec![
            Attempt { keys: keys(&[today]), after: Duration::ZERO, patience: Duration::from_secs(20) },
            Attempt { keys: keys(&[today - 1, today + 1]), after: Duration::from_secs(6), patience: Duration::from_secs(14) },
        ];
        Self { tries, friend: Some(friend.clone()), pairs: None, _alone: None }
    }
}

/// Steers watching, from any thread, also before anything has arrived.
#[derive(Clone, Default)]
pub struct Remote(Arc<Reach>);

#[derive(Default)]
struct Reach {
    stop: Notify,
    stopped: AtomicBool,
    begun: OnceLock<Shared>,
}

impl Remote {
    /// Gives up, or closes the window. `Watch::join` or `Watch::run` returns soon.
    pub fn stop(&self) {
        self.0.stopped.store(true, SeqCst);
        self.0.stop.notify_one();
        self.0.begun.get().inspect(|shared| shared.board.close.store(true, SeqCst));
    }

    pub fn mute(&self, muted: bool) {
        self.0.begun.get().inspect(|shared| shared.muted.store(muted, Relaxed));
    }

    /// From 0 to 100.
    pub fn volume(&self, volume: u32) {
        self.0.begun.get().inspect(|shared| shared.volume.store(volume, Relaxed));
    }

    /// Whether it is muted now. The M key does that too.
    pub fn is_muted(&self) -> bool {
        self.0.begun.get().is_some_and(|shared| shared.muted.load(Relaxed))
    }

    /// Puts these words over the picture, if the window is `Led`.
    pub fn write(&self, words: String) {
        self.0.begun.get().inspect(|shared| *shared.board.written.lock().unwrap() = words);
    }

    /// What to say to the GIF during a pause, if the window is `Led`.
    pub fn sign(&self, signs: Signs) {
        self.0.begun.get().inspect(|shared| *shared.board.signs.lock().unwrap() = signs);
    }

    /// Asks to see the thing in this place, or again whatever the host shows. `Event::Offered` says what became of it.
    pub fn choose(&self, pick: Option<usize>) {
        self.0.begun.get().inspect(|shared| shared.choose(pick));
    }

    /// How loud the soundboard is here, from 0 to 100.
    pub fn sounds(&self, volume: u32, muted: bool) {
        self.0.begun.get().inspect(|shared| {
            shared.clips.volume.store(volume, Relaxed);
            shared.clips.muted.store(muted, Relaxed);
        });
    }

    /// Asks to play a sound of the host, or to end it if it is ours. `Event::Played` says that it plays.
    pub fn play_sound(&self, id: u32) {
        self.0.begun.get().inspect(|shared| shared.play(id));
    }

    /// Sends a sound that the host may allow. `Event::Buttons` says that it waits for that.
    pub fn bring(&self, label: &Label, clip: &Clip) {
        self.0.begun.get().inspect(|shared| shared.bring(label, clip));
    }

    /// How it goes, and how many pictures were shown in the last second.
    pub fn figures(&self) -> Option<(Figures, u32)> {
        let shared = self.0.begun.get()?;
        let figures = shared.board.figures.lock().unwrap().clone()?;
        Some((figures, shared.board.fps.load(Relaxed)))
    }
}

/// Watching, from the moment the host lets us in.
pub struct Watch {
    gpu: Gpu,
    door: Arc<Door>,
    session: Session,
    shared: Shared,
    caged: bool,
    runtime: Runtime,
    host: Host,
    _ready: Option<cage::Ready>,
}

impl Watch {
    /// `address` is where a private share is. `caged` decodes in a locked-down process.
    pub fn join(net: Net, address: Option<SocketAddr>, mut host: Host, caged: bool, remote: &Remote, tell: Tell) -> Result<Self> {
        let gpu = Gpu::new()?;
        let cannot = |size| Ok::<_, anyhow::Error>(Failure::CannotDecode { gpu: gpu.maker()?.1, size });
        // Everyone needs this, whatever the host will send.
        if !can_decode(&gpu, Coding::Hevc, (1920, 1080)) {
            bail!(cannot(None)?);
        }
        let runtime = Runtime::new()?;
        // Before anybody is asked to let us in, because without them it ends here.
        let ready = caged.then(cage::Ready::start).transpose()?;
        tell(Event::Connecting);
        let av1 = can_decode(&gpu, Coding::Av1, (8192, 4320));
        let tries = std::mem::take(&mut host.tries);
        let doors = Arc::new(Mutex::new(Vec::new()));
        let (door, session) = runtime.block_on(async {
            tokio::select! {
                joined = knock(&net, address, tries, host.pairs.clone(), av1, &tell, &doors) => match joined {
                    Err(e) if e.is::<net::Bye>() => Err(e),
                    Err(_) if host.friend.is_some() && address.is_none() => {
                        bail!(Failure::FriendUnreachable(host.friend.as_ref().map(|f| f.name.clone()).unwrap_or_default()))
                    }
                    joined => joined,
                },
                _ = remote.0.stop.notified() => {
                    // So that the host is not asked about someone who has left.
                    let doors = std::mem::take(&mut *doors.lock().unwrap());
                    let mut closing = JoinSet::new();
                    for door in doors {
                        closing.spawn(async move { door.close().await });
                    }
                    _ = tokio::time::timeout(Duration::from_secs(2), closing.join_all()).await;
                    bail!(Failure::Stopped)
                }
            }
        })?;
        if let (Some(friend), Some(ip), Ok(book)) = (&host.friend, Route::origin(&session.connection), Book::open()) {
            _ = remember(book, friend.clone(), ip);
        }
        let size = (session.welcome.width, session.welcome.height);
        if !can_decode(&gpu, Coding::Hevc, size) {
            bail!(cannot(Some(size))?);
        }
        tell(Event::Watching(session.welcome));
        let full = can_decode(&gpu, Coding::Hevc, (4096, HIGHEST));
        let mut shared = Shared::new(caged, tell);
        shared.full = full;
        _ = remote.0.begun.set(shared.clone());
        // It may have come after the last look and before there was a window to close.
        shared.board.close.store(remote.0.stopped.load(SeqCst), SeqCst);
        Ok(Self { gpu, door, session, shared, caged, runtime, host, _ready: ready })
    }

    /// Shows the share in a window of its own on this thread, until either side ends it. The command line leaves the
    /// window to itself, without `led`.
    pub fn run(self, led: Option<Led>) -> Result<()> {
        let Self { gpu, door, session, shared, caged, runtime, host, .. } = self;
        if led.is_none() && host.friend.is_none() {
            *shared.board.doubt.lock().unwrap() = Some(Instant::now() + DOUBT);
        }
        let size = (session.welcome.width, session.welcome.height);
        let (frames, packets) = std::sync::mpsc::channel();
        let receiving = runtime.spawn({
            let (door, shared) = (door.clone(), shared.clone());
            async move { door.stay(session, frames, &shared).await }
        });
        let tell = shared.tell.clone();
        let watched = viewer::run(&gpu, Feed { packets, shared: Some(shared), caged, led }, size, None);
        if receiving.is_finished()
            && let Ok(Some(reason)) = runtime.block_on(receiving)
        {
            tell(Event::Over(reason));
        }
        runtime.block_on(door.close());
        watched
    }
}

/// Tries the keys, letting delayed backup groups join without stopping earlier ones. `all` holds every door for as long
/// as it may be open.
async fn knock(
    net: &Net,
    address: Option<SocketAddr>,
    tries: Vec<Attempt>,
    pairs: Option<Arc<[Secrets]>>,
    av1: bool,
    tell: &Tell,
    all: &Arc<Mutex<Vec<Arc<Door>>>>,
) -> Result<(Arc<Door>, Session)> {
    let names = net::names();
    let reached = Arc::new(tokio::sync::watch::channel(0usize).0);
    let mut joining = JoinSet::new();
    for Attempt { keys, after, patience } in tries {
        for (identity, secrets) in keys {
            let (net, pairs, tell, all) = (net.clone(), pairs.clone(), tell.clone(), all.clone());
            let (names, reached) = (names.clone(), reached.clone());
            joining.spawn(async move {
                if !after.is_zero() {
                    tokio::time::sleep(after).await;
                    // Another door is already connected and waiting on the host; do not disturb other days meanwhile.
                    let mut watching = reached.subscribe();
                    let _ = watching.wait_for(|n| *n == 0).await;
                }
                let mut host = EndpointAddr::new(secrets.host.public());
                host.addrs.extend(address.map(TransportAddr::Ip));
                let door = Door::new_with(net, host, secrets, av1, identity, Some(names)).await?;
                let door = Arc::new(door.paired(pairs).telling(tell).reaching(reached));
                all.lock().unwrap().push(door.clone());
                let session = door.persist(patience).await;
                anyhow::Ok((door, session))
            });
        }
    }
    let mut failed = None;
    let mut result = None;
    while let Some(joined) = joining.join_next().await {
        match joined? {
            Ok((door, Ok(session))) => {
                result = Some(Ok((door, session)));
                break;
            }
            Ok((_, Err(e))) if e.is::<net::Bye>() => {
                result = Some(Err(e));
                break;
            }
            Ok((_, Err(e))) | Err(e) => failed = Some(e),
        }
    }
    joining.abort_all();
    // Those that did not fit should not stay on the network.
    for door in std::mem::take(&mut *all.lock().unwrap()) {
        if !matches!(&result, Some(Ok((best, _))) if Arc::ptr_eq(best, &door)) {
            tokio::spawn(async move { door.close().await });
        }
    }
    result.unwrap_or_else(|| Err(failed.expect("there is at least one key")))
}

/// Answers for a pairing that runs on another thread, also before it has begun.
#[derive(Clone, Default)]
pub struct Partner(Arc<Talk>);

#[derive(Default)]
struct Talk {
    name: Mutex<Option<String>>,
    said: Notify,
    stop: Notify,
}

impl Partner {
    /// The numbers are the same, and this is what to call the friend. None if they differ.
    pub fn answer(&self, name: Option<String>) {
        *self.0.name.lock().unwrap() = name;
        self.0.said.notify_one();
    }

    /// Gives up. Nobody is paired then.
    pub fn stop(&self) {
        self.0.stop.notify_one();
    }
}

/// Pairing with a friend's PC, once it is ready for them.
pub struct Pairing {
    net: Net,
    secrets: Secrets,
    endpoint: Endpoint,
    /// The other side, if that one showed the code.
    host: Option<EndpointAddr>,
    book: Book,
    runtime: Runtime,
    tell: Tell,
}

impl Pairing {
    /// `visiting` if the friend made the code. `address` is where they are, in private mode.
    pub fn open(net: Net, code: &str, visiting: bool, address: Option<SocketAddr>, hello: Hello, tell: Tell) -> Result<Self> {
        let (book, runtime) = (Book::open()?, Runtime::new()?);
        // Before anybody is asked anything.
        book.check()?;
        let secrets = Secrets::derive(code);
        let (endpoint, host) = if visiting {
            tell(Event::Connecting);
            let mut host = EndpointAddr::new(secrets.host.public());
            host.addrs.extend(address.map(TransportAddr::Ip));
            (runtime.block_on(pair::visitor(&net))?, Some(host))
        } else {
            let endpoint = runtime.block_on(pair::open(&net, &secrets))?;
            let way = nudge::Way { endpoint: endpoint.clone(), hello, full: Box::new(|| false), others: Box::new(|_| ()) };
            runtime.spawn(nudge::keep_on(net.clone(), vec![way]));
            tell(Event::Invitation(Invitation::Code { code: code.into(), places: places(&net, &endpoint) }));
            (endpoint, None)
        };
        Ok(Self { net, secrets, endpoint, host, book, runtime, tell })
    }

    /// Whether a friend could be called this.
    pub fn check_name(name: &str) -> Result<()> {
        friends::check_name(name)?;
        ensure!(Book::open()?.is_free(name)?, Failure::NameTaken(name.into()));
        Ok(())
    }

    /// `ask` shows the user the number, and returns what to call the friend, or None if the numbers differ.
    pub fn run<A: Future<Output = Result<Option<String>>>>(self, ask: impl FnOnce(String) -> A) -> Result<String> {
        self.until(std::future::pending(), ask)
    }

    /// The same for a window, where the answers come from another thread. `show` gets the number.
    pub fn follow(self, partner: &Partner, show: impl FnOnce(String)) -> Result<String> {
        let ask = |number| {
            show(number);
            async {
                partner.0.said.notified().await;
                Ok(partner.0.name.lock().unwrap().take())
            }
        };
        self.until(partner.0.stop.notified(), ask)
    }

    fn until<A: Future<Output = Result<Option<String>>>>(
        self,
        stop: impl Future<Output = ()>,
        ask: impl FnOnce(String) -> A,
    ) -> Result<String> {
        let Self { net, secrets, endpoint, host, book, runtime, tell } = self;
        let open = endpoint.clone();
        let result = runtime.block_on(async {
            tokio::select! {
                biased;
                paired = pair::run(&net, secrets, endpoint, host, &book, &tell, ask) => paired,
                _ = stop => {
                    // So that the other side does not wait for us.
                    _ = tokio::time::timeout(Duration::from_secs(2), open.close()).await;
                    bail!(Failure::Stopped)
                }
            }
        });
        // A question that nobody waits for any more may still wait for the keyboard.
        runtime.shutdown_background();
        result
    }
}

/// What this PC's graphics card can do for beam.
pub struct Able {
    pub gpu: String,
    pub share: bool,
    pub watch: bool,
}

/// Tries it for an ordinary size, which takes a moment.
pub fn able() -> Result<Able> {
    let gpu = Gpu::new()?;
    let share = Encoder::new(Engine::chosen(), &gpu, format((1920, 1080), 60, None), Coding::Hevc).is_ok();
    Ok(Able { gpu: gpu.maker()?.1, share, watch: can_decode(&gpu, Coding::Hevc, (1920, 1080)) })
}

/// Copies a share code. It is a key, so Windows should neither remember it nor send it to other devices.
pub fn copy(text: &str) -> Result<()> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    use windows::core::w;
    const CF_UNICODETEXT: u32 = 13;
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // Windows owns the memory from here on.
    let put = |format: u32, data: &[u16]| unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(memory) as *mut u16, data.len());
        _ = GlobalUnlock(memory);
        SetClipboardData(format, Some(HANDLE(memory.0))).map(|_| ())
    };
    unsafe {
        OpenClipboard(None)?;
        // Each of these holds a 32-bit zero, for "no".
        let done = EmptyClipboard()
            .and_then(|_| put(RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")), &[0; 2]))
            .and_then(|_| put(RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")), &[0; 2]))
            .and_then(|_| put(CF_UNICODETEXT, &text));
        CloseClipboard()?;
        done?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture;
    use crate::codec::Packet;
    use crate::event::{Back, Rest, Unasked, Unpaired, silent};
    use crate::friends::tests::{Scratch, friend};
    use std::net::Ipv4Addr;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Instant;
    use windows::Win32::Foundation::{COLORREF, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, w};

    const CODE: &str = "abacus-abdomen-zoom-yam-zen";

    /// An empty window beyond the edge of the screen.
    struct Window(Target, u32);

    impl Window {
        fn new(name: &'static str, (width, height): (i32, i32)) -> Self {
            let (tell, ready) = channel();
            std::thread::spawn(move || unsafe {
                // SS_WHITERECT, so that it differs from a pause. Only a layered window is painted out there.
                let style = WS_POPUP | WS_VISIBLE | WINDOW_STYLE(6);
                let kind = WS_EX_NOACTIVATE | WS_EX_LAYERED;
                let title = HSTRING::from(name);
                let hwnd =
                    CreateWindowExW(kind, w!("STATIC"), &title, style, -9000, 0, width, height, None, None, None, None).unwrap();
                SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA).unwrap();
                tell.send(windows::Win32::System::Threading::GetCurrentThreadId()).unwrap();
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    DispatchMessageW(&msg);
                }
            });
            let thread = ready.recv().unwrap();
            Self(capture::find_window(name).unwrap(), thread)
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            unsafe { _ = PostThreadMessageW(self.1, WM_QUIT, WPARAM(0), LPARAM(0)) };
        }
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(15), "waited in vain: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Waits for an event of some kind, and leaves out those before it.
    fn hear<T>(events: &Receiver<Event>, what: &str, wanted: impl Fn(Event) -> Option<T>) -> T {
        let mut heard = None;
        until(what, || {
            heard = events.try_iter().find_map(&wanted);
            heard.is_some()
        });
        heard.unwrap()
    }

    fn heard_by() -> (Tell, Receiver<Event>) {
        let (tell, events) = channel();
        let tell = Mutex::new(tell);
        (Arc::new(move |event| _ = tell.lock().unwrap().send(event)), events)
    }

    /// Forgetting has to work during a share, wherever it is done.
    #[test]
    fn a_forgotten_friend_is_out_at_once_and_the_others_stay() {
        let scratch = Scratch::new();
        let (anna, ben) = (friend("anna"), friend("ben"));
        let (runtime, room) = (Runtime::new().unwrap(), Room::new(format((1280, 720), 60, None), 2, false, Guests::friends()));
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let mut entries = Vec::new();
        for one in [&anna, &ben] {
            scratch.book().add(one.clone()).unwrap();
            entries.push(runtime.block_on(Way::open(&net, &room, one.clone(), friends::today())).unwrap());
        }
        let asked = entries[1].guest.1.clone();
        let at = |n: usize| at(entries[n].newest());
        let door = |one: &Friend, host: EndpointAddr| {
            let theirs = Friend { first: !one.first, ..one.clone() };
            let secrets = theirs.secrets(false, friends::today());
            runtime.block_on(Door::new(net.clone(), host, secrets, false, SecretKey::generate())).unwrap()
        };
        let (at_anna, at_ben) = (door(&anna, at(0)), door(&ben, at(1)));
        let watching = runtime.block_on(at_anna.join()).unwrap();
        let staying = runtime.block_on(at_ben.join()).unwrap();
        runtime.spawn(watch_book(net.clone(), scratch.book(), room.clone(), entries, false, no_nudges, friends::today));
        // After its first look, so that the next one would come much later by itself.
        std::thread::sleep(Duration::from_millis(100));

        scratch.book().forget("anna").unwrap();
        scratch.book().ask_about("ben", true).unwrap();
        room.look.notify_one();
        let begun = Instant::now();
        runtime.block_on(watching.connection.closed());
        assert!(begun.elapsed() < Duration::from_millis(500), "it took {:?}", begun.elapsed());
        assert_eq!(net::Bye::from(&watching.connection), Some(net::Bye::Refused));
        // Not even whether we share can be found out any more.
        let again = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(2), at_anna.join()).await });
        assert!(!matches!(again, Ok(Ok(_))));
        until("the other change", || asked.load(Relaxed));
        assert!(staying.connection.close_reason().is_none());
        assert_eq!(room.watchers().len(), 1);
    }

    /// Where friends come with the code as well as without it, both end together, and it is told once.
    #[test]
    fn a_forgotten_friend_loses_the_way_in_and_the_name_at_the_code() {
        let (scratch, anna) = (Scratch::new(), friend("anna"));
        scratch.book().add(anna.clone()).unwrap();
        let (tell, events) = heard_by();
        let guests = Guests::ask(1).telling(tell);
        let (runtime, room) = (Runtime::new().unwrap(), Room::new(format((1280, 720), 60, None), 2, false, guests));
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        room.recognise(std::slice::from_ref(&anna));
        let way = runtime.block_on(Way::open(&net, &room, anna.clone(), friends::today())).unwrap();
        let host = runtime.block_on(share::open(&net, &room, Entry::code(Secrets::derive(CODE)))).unwrap();
        let theirs = Friend { first: !anna.first, ..anna.clone() };
        // She came with the code.
        let secrets = Secrets::derive(CODE);
        let door = Door::new(net.clone(), at(&host), secrets, false, SecretKey::generate());
        let door = runtime.block_on(door).unwrap().paired(Some([theirs.known(false)].into()));
        let watching = runtime.block_on(door.join()).unwrap();
        assert_eq!(room.watchers()[0].viewer.friend.as_deref(), Some("anna"));
        runtime.spawn(watch_book(net.clone(), scratch.book(), room.clone(), vec![way], true, no_nudges, friends::today));
        std::thread::sleep(Duration::from_millis(100));
        scratch.book().forget("anna").unwrap();
        room.look.notify_one();
        runtime.block_on(watching.connection.closed());
        assert_eq!(net::Bye::from(&watching.connection), Some(net::Bye::Refused));
        std::thread::sleep(LOOK + Duration::from_millis(300));
        let told = events.try_iter().filter(|e| matches!(e, Event::Removed { .. })).count();
        assert_eq!(told, 1);
        // Friends who are paired later are recognised, also when no way in is left.
        scratch.book().add(friend("ben")).unwrap();
        room.look.notify_one();
        std::thread::sleep(Duration::from_millis(200));
        assert!(room.recognises("ben") && !room.recognises("anna"));
    }

    fn at(endpoint: &Endpoint) -> EndpointAddr {
        EndpointAddr::new(endpoint.id()).with_ip_addr(endpoint.bound_sockets()[0])
    }

    /// Only private shares have them.
    fn no_nudges(_: &Way) -> nudge::Way {
        unreachable!()
    }

    /// The address of a friend is another one each day. Before, nobody could join a share that ran since the day before
    /// yesterday.
    #[test]
    fn a_share_that_runs_for_days_can_still_be_found() {
        let (scratch, anna, begun) = (Scratch::new(), friend("anna"), friends::today());
        scratch.book().add(anna.clone()).unwrap();
        let (runtime, room) = (Runtime::new().unwrap(), Room::new(format((1280, 720), 60, None), 1, false, Guests::friends()));
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let way = runtime.block_on(Way::open(&net, &room, anna.clone(), begun)).unwrap();
        let (first, id) = (way.newest().clone(), way.guest.0);
        let theirs = Friend { first: !anna.first, ..anna.clone() };
        let door = |host: &Endpoint, day: u64| {
            let secrets = theirs.secrets(false, day);
            runtime.block_on(Door::new(net.clone(), at(host), secrets, false, SecretKey::generate())).unwrap()
        };
        let yesterday = door(&first, begun);
        let watching = runtime.block_on(yesterday.join()).unwrap();
        let day = Arc::new(std::sync::atomic::AtomicU64::new(begun));
        let clock = day.clone();
        runtime.spawn(watch_book(net.clone(), scratch.book(), room.clone(), vec![way], false, no_nudges, move || {
            clock.load(Relaxed)
        }));

        day.store(begun + 3, Relaxed);
        room.look.notify_one();
        let wanted = theirs.secrets(false, begun + 3).host.public();
        let find = || room.ways_in().into_iter().find(|e| e.id() == wanted);
        until("a way in for this day", || find().is_some());
        // Whoever watches already does not notice.
        assert!(watching.connection.close_reason().is_none() && !first.is_closed());
        // It is the same friend, with one seat.
        let now = find().unwrap();
        let again = runtime.block_on(door(&now, begun + 3).join()).unwrap();
        runtime.block_on(watching.connection.closed());
        assert_eq!(net::Bye::from(&watching.connection), Some(net::Bye::Again));
        assert!(room.has(id) && room.watchers().len() == 1);
        // Forgetting them closes every way in.
        scratch.book().forget("anna").unwrap();
        room.look.notify_one();
        runtime.block_on(again.connection.closed());
        assert_eq!(net::Bye::from(&again.connection), Some(net::Bye::Refused));
        until("both are closed", || first.is_closed() && now.is_closed());
    }

    /// A share on today's key that appears after the first seconds must not have to wait out yesterday and tomorrow.
    #[test]
    fn a_late_today_share_does_not_wait_for_other_days() {
        let (runtime, anna, day) = (Runtime::new().unwrap(), friend("anna"), friends::today());
        let room = Room::new(format((1280, 720), 60, None), 1, false, Guests::friends());
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        // A quiet port that refuses the wrong identity right away, so failed tries do not hang on QUIC's idle timeout.
        let decoy = runtime.block_on(net::endpoint(&net, SecretKey::generate())).unwrap();
        let addr = decoy.bound_sockets()[0];
        let decoy_net = Net::Loopback(addr);

        let theirs = Friend { first: !anna.first, ..anna.clone() };
        let key = |d: u64| vec![(SecretKey::generate(), theirs.secrets(false, d))];
        let other = vec![
            (SecretKey::generate(), theirs.secrets(false, day - 1)),
            (SecretKey::generate(), theirs.secrets(false, day + 1)),
        ];
        // Mirrors Host::friend (today runs throughout, yesterday/tomorrow join after a short delay).
        let tries = vec![
            Attempt { keys: key(day), after: Duration::ZERO, patience: Duration::from_secs(8) },
            Attempt { keys: other, after: Duration::from_secs(1), patience: Duration::from_secs(7) },
        ];
        let doors = Arc::new(Mutex::new(Vec::new()));
        let opened = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let opened_now = opened.clone();
        let host_room = room.clone();
        let host_anna = anna.clone();
        let refusing = runtime.spawn(net::refuse(decoy.clone()));
        let opener = runtime.spawn(async move {
            // After the first today window has passed, close the decoy and open today's real share on the same port.
            tokio::time::sleep(Duration::from_millis(2200)).await;
            refusing.abort();
            decoy.close().await;
            drop(decoy);
            let mut way = None;
            for _ in 0..40 {
                if let Ok(w) = Way::open(&decoy_net, &host_room, host_anna.clone(), day).await {
                    way = Some(w);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            let _way = way.expect("rebind loopback port");
            opened_now.store(true, Relaxed);
            std::future::pending::<()>().await;
        });

        let begun = Instant::now();
        runtime.block_on(async {
            let (door, _session) = knock(&net, Some(addr), tries, None, false, &silent(), &doors).await.unwrap();
            door.close().await;
        });
        opener.abort();
        assert!(opened.load(Relaxed));
        // Before the fix, knock abandoned today for the full 5s yesterday/tomorrow window (~7-8s total).
        assert!(begun.elapsed() < Duration::from_secs(5), "late today waited {:?}", begun.elapsed());
    }

    /// Backup days still join when the host is on yesterday's key, and stay closed while today is waiting to be let in.
    #[test]
    fn backup_days_join_when_needed_and_stay_quiet_while_today_waits() {
        let (runtime, anna, day) = (Runtime::new().unwrap(), friend("anna"), friends::today());
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let theirs = Friend { first: !anna.first, ..anna.clone() };
        let key = |d: u64| vec![(SecretKey::generate(), theirs.secrets(false, d))];
        let other = || {
            vec![(SecretKey::generate(), theirs.secrets(false, day - 1)), (SecretKey::generate(), theirs.secrets(false, day + 1))]
        };

        // 1. Host runs on yesterday's key: backup day connects once its delay elapses.
        let room = Room::new(format((1280, 720), 60, None), 1, false, Guests::friends());
        let way = runtime.block_on(Way::open(&net, &room, anna.clone(), day - 1)).unwrap();
        let addr = way.newest().bound_sockets()[0];
        let tries = vec![
            Attempt { keys: key(day), after: Duration::ZERO, patience: Duration::from_secs(6) },
            Attempt { keys: other(), after: Duration::from_millis(400), patience: Duration::from_secs(5) },
        ];
        let doors = Arc::new(Mutex::new(Vec::new()));
        let (door, _session) = runtime.block_on(knock(&net, Some(addr), tries, None, false, &silent(), &doors)).unwrap();
        runtime.block_on(door.close());
        drop(way);

        // 2. Host runs on today's key and waits 900 ms before letting the friend in (past the 300 ms backup delay).
        let (tell, events) = heard_by();
        let room = Room::new(format((1280, 720), 60, None), 1, false, Guests::ask(1).telling(tell));
        room.ask_about(Asks::Everyone);
        let way = runtime.block_on(Way::open(&net, &room, anna.clone(), day)).unwrap();
        let addr = way.newest().bound_sockets()[0];
        let tries = vec![
            Attempt { keys: key(day), after: Duration::ZERO, patience: Duration::from_secs(6) },
            Attempt { keys: other(), after: Duration::from_millis(300), patience: Duration::from_secs(5) },
        ];
        let doors = Arc::new(Mutex::new(Vec::new()));
        let doors_seen = doors.clone();
        let admit = runtime.spawn(async move {
            let id = loop {
                if let Ok(Event::Asked(q)) = events.try_recv() {
                    break q.id;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            };
            tokio::time::sleep(Duration::from_millis(800)).await;
            let opened = doors_seen.lock().unwrap().len();
            while room.guests.answer(id, true).is_err() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            opened
        });
        let (door, _session) = runtime.block_on(knock(&net, Some(addr), tries, None, false, &silent(), &doors)).unwrap();
        let opened = runtime.block_on(admit).unwrap();
        runtime.block_on(door.close());
        assert_eq!(opened, 1, "backup days opened while today was already waiting on the host");
        drop(way);
    }

    #[test]
    fn an_address_of_an_earlier_day_is_closed_once_nobody_needs_it() {
        let (runtime, room) = (Runtime::new().unwrap(), Room::new(format((1280, 720), 60, None), 1, false, Guests::friends()));
        let (net, day) = (Net::Loopback((Ipv4Addr::LOCALHOST, 0).into()), friends::today());
        let mut way = runtime.block_on(Way::open(&net, &room, friend("anna"), day)).unwrap();
        let first = way.newest().clone();
        let long_ago =
            |way: &mut Way| way.doors.iter_mut().for_each(|d| d.used = d.used.checked_sub(UNUSED * 2).unwrap_or(d.used));
        long_ago(&mut way);
        assert!(!runtime.block_on(way.renew(&net, &room, day)), "nothing is new on the same day");
        // The clock of the friend may still say yesterday.
        assert!(runtime.block_on(way.renew(&net, &room, day + 1)));
        assert_eq!(way.doors.len(), 2);
        assert!(runtime.block_on(way.renew(&net, &room, day + 2)));
        assert_eq!(way.doors.iter().map(|d| d.day - day).collect::<Vec<_>>(), [1, 2]);
        until("the first is closed", || first.is_closed());
    }

    /// Two PCs in one: the one with the code and the one that gets it. Each has a list of its own.
    fn pairs(books: [Book; 2]) -> [Pairing; 2] {
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let runtimes = [0; 2].map(|_| Runtime::new().unwrap());
        let first = runtimes[0].block_on(pair::open(&net, &Secrets::derive(CODE))).unwrap();
        let second = runtimes[1].block_on(pair::visitor(&net)).unwrap();
        let host = EndpointAddr::new(first.id()).with_ip_addr(first.bound_sockets()[0]);
        let (mut endpoints, mut hosts) = ([first, second].into_iter(), [None, Some(host)].into_iter());
        let (mut runtimes, mut books) = (runtimes.into_iter(), books.into_iter());
        [0; 2].map(|_| Pairing {
            net: net.clone(),
            secrets: Secrets::derive(CODE),
            endpoint: endpoints.next().unwrap(),
            host: hosts.next().unwrap(),
            book: books.next().unwrap(),
            runtime: runtimes.next().unwrap(),
            tell: silent(),
        })
    }

    #[test]
    fn a_window_can_pair_and_give_up() {
        type Paired = std::thread::JoinHandle<Result<String>>;
        let begin = |scratch: &[Scratch; 2]| {
            pairs([scratch[0].book(), scratch[1].book()]).map(|pairing| {
                let (partner, (show, shown)) = (Partner::default(), channel());
                let following = partner.clone();
                let thread: Paired = std::thread::spawn(move || pairing.follow(&following, |number| _ = show.send(number)));
                (partner, shown, thread)
            })
        };
        let left = |thread: Paired| {
            let error = thread.join().unwrap().err().unwrap();
            match error.downcast_ref::<Failure>() {
                Some(Failure::Stopped) => None,
                Some(Failure::NotPaired(why)) => Some(*why),
                _ => panic!("{error:#}"),
            }
        };
        let friends = |scratch: &Scratch| scratch.book().friends().unwrap();
        let scratch = [0; 2].map(|_| Scratch::new());

        // One gives up while the other thinks about a name.
        let [one, two] = begin(&scratch);
        assert_eq!(one.1.recv().unwrap(), two.1.recv().unwrap());
        two.0.answer(Some("ben".into()));
        one.0.stop();
        assert_eq!((left(one.2), left(two.2)), (None, Some(Unpaired::TheyStopped)));
        // The numbers differ, so one says no.
        let [one, two] = begin(&scratch);
        _ = (one.1.recv().unwrap(), two.1.recv().unwrap());
        one.0.answer(Some("ben".into()));
        two.0.answer(None);
        assert_eq!((left(one.2), left(two.2)), (Some(Unpaired::TheyStopped), Some(Unpaired::Refused)));
        assert!(scratch.iter().all(|s| friends(s).is_empty()));

        let [one, two] = begin(&scratch);
        _ = (one.1.recv().unwrap(), two.1.recv().unwrap());
        one.0.answer(Some("ben".into()));
        two.0.answer(Some("anna".into()));
        assert_eq!((one.2.join().unwrap().unwrap(), two.2.join().unwrap().unwrap()), ("ben".into(), "anna".into()));
        assert_eq!(friends(&scratch[0])[0].secret, friends(&scratch[1])[0].secret);

        // Stopped before it began, as when the window is closed at once.
        let [one, _two] = pairs([scratch[0].book(), scratch[1].book()]);
        let partner = Partner::default();
        partner.stop();
        assert!(matches!(one.follow(&partner, |_| ()).err().unwrap().downcast_ref(), Some(Failure::Stopped)));
    }

    /// There is only one pause key, and who has it is known to all of this program.
    static ONE_SHARE: Mutex<()> = Mutex::new(());

    fn stranger() -> Host {
        let keys = vec![(SecretKey::generate(), Secrets::derive(CODE))];
        let tries = vec![Attempt { keys, after: Duration::ZERO, patience: Duration::from_secs(20) }];
        Host { tries, friend: None, pairs: None, _alone: None }
    }

    /// Shares only this window, with everybody who has the code.
    fn options(one: &Window) -> Options {
        Options {
            target: one.0.clone(),
            name: "One".into(),
            second: None,
            let_choose: false,
            // Two that hardly any program has.
            swap_key: "Ctrl+Alt+Shift+F23".parse().unwrap(),
            limits: Limits::default(),
            fps: 60,
            sound: false,
            people: None,
            who: Who::Code { code: CODE.into(), ask: false, recognise: false },
            asks: Asks::Each,
            without_key: "",
            pause_key: "Ctrl+Alt+Shift+F24".parse().unwrap(),
            when_away: false,
            gif: None,
            sounds: Sounds::default(),
            leave_out: &[],
            upload: None,
            tell_friends: false,
            expects: None,
            hello: Hello::Everyone,
        }
    }

    #[test]
    fn a_share_can_be_steered() {
        let _alone = ONE_SHARE.lock().unwrap_or_else(|e| e.into_inner());
        let one = Window::new("beam test one", (640, 360));
        let two = Window::new("beam test two", (800, 450));
        let gone = Window::new("beam test three", (320, 200)).0.clone();
        let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let (tell, events) = heard_by();
        let own: Arc<[u8]> = crate::gifs::own().repeat(3).into();
        let options = Options {
            swap_key: Key::SWAP,
            who: Who::Code { code: CODE.into(), ask: true, recognise: false },
            pause_key: Key::USUAL,
            when_away: true,
            gif: Some(own.clone()),
            ..options(&one)
        };
        let (hand, over) = channel();
        let sharing = std::thread::spawn(move || {
            let share = Share::open(Net::Loopback(free), options, tell)?;
            hand.send(share.control())?;
            share.run()
        });
        let control: Control = over.recv().unwrap();

        let join = |remote: &Remote| {
            let (remote, (tell, events)) = (remote.clone(), heard_by());
            let nowhere = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
            (std::thread::spawn(move || Watch::join(nowhere, Some(free), stranger(), false, &remote, tell)), events)
        };
        // Who gives up is not asked about any more.
        let remote = Remote::default();
        let (joining, _) = join(&remote);
        until("a question", || control.question().is_some());
        remote.stop();
        let failed = joining.join().unwrap().err().unwrap();
        assert!(matches!(failed.downcast_ref(), Some(Failure::Stopped)), "{failed}");
        hear(&events, "leaving", |e| matches!(e, Event::Unasked(Unasked::Left)).then_some(()));
        assert!(control.question().is_none() && control.watchers().is_empty());

        let remote = Remote::default();
        let (joining, seen) = join(&remote);
        let question = hear(&events, "a question", |e| if let Event::Asked(q) = e { Some(q) } else { None });
        assert_eq!(control.question().as_ref(), Some(&question));
        let number = hear(&seen, "a number", |e| if let Event::Announced { number } = e { Some(number) } else { None });
        assert_eq!(number, question.number);
        assert_eq!(control.answer(question.id, true), Err(NoAnswer::TooQuick));
        until("time to read", || !control.too_quick());
        control.answer(question.id, true).unwrap();
        let watch = joining.join().unwrap().unwrap();
        let Watch { door, session, shared, runtime, .. } = watch;
        let (frames, packets) = channel::<Packet>();
        let board = shared.board.clone();
        let staying = runtime.spawn(async move { door.stay(session, frames, &shared).await });

        let size = |wanted: (u32, u32)| until(&format!("{wanted:?}"), || packets.try_iter().any(|p| p.size == wanted));
        size((640, 360));
        // Peeks at what viewers get.
        let mut dark = None;
        let mut peek = |wanted: bool, what: &str| {
            until(what, || {
                let [seen, _] = control.peek([Some(crate::peek::SMALL); 2]);
                dark = seen.map(|s| (s.size, s.rgba.as_chunks::<4>().0.iter().all(|p| p[..3] == [0; 3]))).or(dark);
                dark == Some(((480, 270), wanted))
            })
        };
        peek(false, "a picture");
        control.pause();
        peek(true, "black");
        control.pause();
        peek(false, "a picture again");
        control.peek([None; 2]);
        control.limit(Limits { longest: Some(512), ..Default::default() });
        size((512, 288));
        control.limit(Limits::default());
        control.switch(two.0.clone(), "Two".into());
        size((800, 450));
        control.switch(gone, "Three".into());
        hear(&events, "a refusal", |e| matches!(e, Event::NotSwitched(_)).then_some(()));
        control.limit(Limits { size: Some((400, 226)), longest: None, bitrate: Some(1_500_000), ..Default::default() });
        size((400, 226));
        until("a lower rate", || control.0.room.orders[0].bitrate.load(Relaxed) <= 1_500_000);
        seen.try_iter().for_each(drop);
        control.pause();
        hear(&seen, "a pause", |e| matches!(e, Event::HostPaused(Rest::ByHand)).then_some(()));
        assert!(control.is_paused());
        control.pause();
        hear(&seen, "the end of it", |e| matches!(e, Event::HostPaused(Rest::None)).then_some(()));

        // The GIF is there before it is needed.
        until("our GIF", || board.gif().is_some_and(|g| g == own));
        control.show_in_pause(None);
        until("the GIF that everybody has", || board.gif().is_none());
        // The PC is locked, and unlocked again.
        const SESSION: u32 = 0x2b1;
        control.0.pause.windows_says(SESSION, 7);
        hear(&seen, "that nobody is there", |e| matches!(e, Event::HostPaused(Rest::Away)).then_some(()));
        hear(&events, "that everybody left", |e| matches!(e, Event::Away).then_some(()));
        control.0.pause.windows_says(SESSION, 8);
        hear(&seen, "that somebody is back", |e| matches!(e, Event::HostPaused(Rest::None)).then_some(()));
        let back =
            hear(&events, "the same here", |e| if let Event::Returned(after, back) = e { Some((after, back)) } else { None });
        assert!(back.0 < Duration::from_secs(5) && back.1 == Back::GoesOn);
        // Not if that is off.
        control.mind_away(false);
        control.0.pause.windows_says(SESSION, 7);
        assert!(!control.is_paused());
        control.0.pause.windows_says(SESSION, 8);
        until("figures", || remote.figures().is_some_and(|(f, _)| f.size == (400, 226) && f.route.is_some()));

        let watchers = control.watchers();
        assert_eq!(watchers.len(), 1);
        control.remove(watchers[0].viewer.id);
        let why = runtime.block_on(staying).unwrap().unwrap();
        assert!(matches!(why.downcast_ref(), Some(net::Bye::Refused)), "{why}");
        assert!(control.watchers().is_empty());

        let had_key = Pause::has_key();
        control.stop();
        sharing.join().unwrap().unwrap();
        // Although the control is still there, the next share can have the key.
        let next = Pause::new(control.0.room.clone(), "", Key::USUAL);
        assert_eq!(Pause::has_key(), had_key);
        next.end();
    }

    /// Closing a window has to be noticed whether somebody sees it or not.
    #[test]
    fn two_things_can_be_shared_at_once() {
        let _alone = ONE_SHARE.lock().unwrap_or_else(|e| e.into_inner());
        let one = Window::new("beam test four", (640, 360));
        let two = Window::new("beam test five", (800, 450));
        let three = Window::new("beam test six", (960, 540));
        let gone = Window::new("beam test seven", (320, 200)).0.clone();
        let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let (tell, events) = heard_by();
        let options = Options { second: Some((two.0.clone(), "Two".into())), ..options(&one) };
        let (hand, over) = channel();
        let sharing = std::thread::spawn(move || {
            let share = Share::open(Net::Loopback(free), options, tell)?;
            hand.send(share.control())?;
            share.run()
        });
        let control: Control = over.recv().unwrap();
        let remote = Remote::default();
        let nowhere = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let Watch { door, session, shared, runtime, .. } =
            Watch::join(nowhere, Some(free), stranger(), false, &remote, silent()).unwrap();
        let (frames, packets) = channel::<Packet>();
        let staying = runtime.spawn(async move { door.stay(session, frames, &shared).await });
        let size = |wanted: (u32, u32)| until(&format!("{wanted:?}"), || packets.try_iter().any(|p| p.size == wanted));
        let named = |one: &str, two: &str| [one, two].map(|n| Some(n.to_string()).filter(|n| !n.is_empty()));
        size((640, 360));
        until("both", || control.things().names == named("One", "Two"));
        // Both are ready to be looked at here, although nobody else sees the second one.
        until("a small copy", || control.peek([Some(crate::peek::SMALL); 2])[1].is_some());
        control.peek([None; 2]);
        assert!(!control.0.room.orders[1].watched.load(Relaxed));

        control.swap();
        size((800, 450));
        hear(&events, "the swap", |e| matches!(e, Event::Swapped { to } if to == "Two").then_some(()));
        control.let_choose(true);
        remote.choose(Some(0));
        size((640, 360));
        until("a choice", || control.watchers().iter().all(|w| w.sees == 0 && w.picked));
        control.let_choose(false);
        size((800, 450));

        // What nobody sees can be another thing, or nothing, and what cannot be shared changes nothing.
        control.second(Some((gone, "Four".into())));
        hear(&events, "a refusal", |e| matches!(e, Event::NotAdded(_)).then_some(()));
        control.second(Some((three.0.clone(), "Three".into())));
        until("another one", || control.things().names == named("Three", "Two"));
        control.second(None);
        until("only one", || control.things().names == named("", "Two"));
        control.swap();
        assert_eq!(control.things().shown, 1);
        control.second(Some((three.0.clone(), "Three".into())));
        until("two again", || control.things().names == named("Three", "Two"));

        // The one on show is closed, then the other one too.
        drop(two);
        size((960, 540));
        let closed = |e| if let Event::Closed { name, now } = e { Some((name, now)) } else { None };
        assert_eq!(hear(&events, "that it closed", closed), ("Two".into(), Some("Three".into())));
        control.second(Some((one.0.clone(), "One".into())));
        until("two once more", || control.things().names == named("Three", "One"));
        drop(one);
        assert_eq!(hear(&events, "that the hidden one closed", closed), ("One".into(), None));
        drop(three);
        let ended = sharing.join().unwrap().unwrap_err();
        assert!(matches!(ended.downcast_ref(), Some(Failure::SourceGone)), "{ended:#}");
        runtime.block_on(staying).unwrap().unwrap();
    }

    /// Something that is captured although nobody shares it, with a pause that does not mind if somebody is here.
    fn switchable(gpu: &Gpu, target: Target) -> Switchable {
        let room = Room::new(format((1280, 720), 60, None), 1, false, Guests::anyone(1));
        let control = Control(Arc::new(Steering {
            pause: Pause::new(room.clone(), "", "Ctrl+Alt+Shift+F24".parse().unwrap()),
            limits: Default::default(),
            stages: Default::default(),
            swap_key: Key::SWAP.into(),
            over: false.into(),
            sound: false,
            leave_out: (&[] as App).into(),
            room,
        }));
        let capture = Capture::new(gpu, &target, 60).unwrap();
        Switchable { capture, target, last: None, gone: None, control, place: 0, fps: 60 }
    }

    #[test]
    fn a_monitor_may_be_gone_while_it_sleeps_and_a_window_may_not() {
        let _alone = ONE_SHARE.lock().unwrap_or_else(|e| e.into_inner());
        const SESSION: u32 = 0x2b1;
        let long_ago = || Some(Instant::now() - Duration::from_secs(16));
        let is_gone = |e: anyhow::Error| matches!(e.downcast_ref(), Some(Failure::SourceGone));
        let gpu = Gpu::new().unwrap();
        let mut source = switchable(&gpu, capture::monitors().remove(0));
        let control = source.control.clone();
        let sleep = || control.0.room.pausing.monitors_sleep();
        until("a picture", || source.look(&gpu, 0).unwrap().is_some());

        // Nobody has locked anything, so it may have been unplugged. It gets some time all the same.
        source.capture.lose();
        assert!(source.look(&gpu, 0).unwrap().is_some_and(|p| !p.fresh));
        // The monitor is still there, so it comes back at once.
        assert!(source.gone.is_none());
        until("a picture again", || source.look(&gpu, 0).unwrap().is_some_and(|p| p.fresh));

        // As long as the PC is locked, or its monitors are off, although neither is a pause here.
        for (off, on) in [((SESSION, 7), (SESSION, 8)), ((0, 0), (0, 1))] {
            let say = |(message, what)| match message {
                0 => control.0.pause.display_is(what == 1),
                _ => control.0.pause.windows_says(message, what),
            };
            say(off);
            assert!(sleep() && !control.is_paused());
            source.capture.lose();
            for _ in 0..3 {
                source.gone = long_ago();
                assert!(source.look(&gpu, 0).unwrap().is_some());
                assert!(source.gone.is_some_and(|t| t.elapsed() < Duration::from_secs(5)));
            }
            say(on);
            until("somebody here", || !sleep());
            until("the monitor", || source.look(&gpu, 0).unwrap().is_some_and(|p| p.fresh));
            assert!(source.gone.is_none());
        }

        // Another one is never shown instead.
        source.target = source.target.replaced();
        source.capture.lose();
        assert!(source.look(&gpu, 0).unwrap().is_some());
        assert!(source.look(&gpu, 0).unwrap().is_some_and(|p| !p.fresh));
        source.gone = long_ago();
        assert!(is_gone(source.look(&gpu, 0).err().unwrap()));
        control.0.pause.end();

        // A closed window is over at once, also while the PC is locked.
        let window = Window::new("beam test eight", (640, 360));
        let mut source = switchable(&gpu, window.0.clone());
        source.control.0.pause.windows_says(SESSION, 7);
        until("the window", || source.look(&gpu, 0).unwrap().is_some());
        source.capture.lose();
        assert!(is_gone(source.look(&gpu, 0).err().unwrap()));
        source.control.0.pause.end();
    }

    #[test]
    fn a_share_ends_when_its_first_thread_crashes() {
        let _alone = ONE_SHARE.lock().unwrap_or_else(|e| e.into_inner());
        let one = Window::new("beam test nine", (640, 360));
        let options = options(&one);
        let (hand, over) = channel();
        let sharing = std::thread::spawn(move || {
            let share = Share::open(Net::Loopback((Ipv4Addr::LOCALHOST, 0).into()), options, silent()).unwrap();
            hand.send(share.control()).unwrap();
            share.run()
        });
        let control: Control = over.recv().unwrap();
        // Whoever looks for something else to share finds this lock broken, and crashes.
        let stage = control.clone();
        _ = std::thread::spawn(move || {
            let _next = stage.0.stages[0].next.lock().unwrap();
            panic!("on purpose");
        })
        .join();
        control.0.stages[0].switching.store(true, Relaxed);
        until("the end", || sharing.is_finished());
        assert!(sharing.join().is_err() && control.0.is_over());
    }
}
