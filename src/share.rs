//! The host's network side: lets viewers in, sends each one every frame, and watches their links.
use crate::care::Care;
use crate::clip::{self, Clip};
use crate::code::{self, Secrets};
use crate::codec::{Format, Packet};
use crate::event::{Brought, Buttons, By, Event, Failure, Offer, Played, Rest, Viewer, Watcher};
use crate::friends::{Asks, Friend};
use crate::guest::{Answer, Guests};
use crate::host::Orders;
use crate::jukebox::{Begun, Jukebox, Sounds, State};
use crate::net::{self, Bye, Net, Route, WANT_KEY, Welcome, frame_header};
use crate::nudge::Pcs;
use crate::pace::{Adapt, Flow, Punctual, Sample, Verdict};
use crate::pause::Pausing;
use crate::private;
use crate::router;
use crate::sound::{self, Quality};
use crate::strangers::Strangers;
use crate::talk::{self, Ear, Mouth, Pieces};
use crate::telemetry::{micros, now};
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use iroh::dns::DnsResolver;
use iroh::endpoint::{ConnectOptions, Connection, RecvStream, SendStream, VarInt};
use iroh::{Endpoint, PublicKey, TransportAddr};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{
    AtomicBool, AtomicU64, AtomicUsize,
    Ordering::{Relaxed, Release},
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::timeout;

/// n0's public relays are shared and rate limited. At best: one that was measured carried 0.4 Mbps.
const PUBLIC_RELAY_RATE: u64 = 8_000_000;
/// Time for a stranger to prove they know the code.
const PATIENCE: Duration = Duration::from_secs(5);
/// Time for a friend to find the best way in.
const FINDING: Duration = Duration::from_secs(30);
/// Places on top of two for each viewer, for those who have the code and are not in yet.
const SPARE: usize = 16;
/// Connections of one paired friend at once. Coming in takes up to two, and a dropped one may still be there.
const TRIES_OF_A_FRIEND: usize = 8;
/// Whoever needs no question is in by then, and does not have to read that they wait.
const SOON: Duration = Duration::from_millis(300);

/// What the host says about someone, once that is known.
type Asked = watch::Receiver<Option<Answer>>;

/// One way in, for everyone with a code or for one friend.
pub struct Entry {
    secrets: Secrets,
    friend: Option<Known>,
}

/// The one friend that a way in is for.
struct Known {
    name: String,
    /// See `Friend::tag`.
    tag: String,
    /// What we know them by. They come with a new network identity each time, so that the public servers cannot
    /// recognise them. Knowing the secret proves who they are.
    id: PublicKey,
    /// Whether they get in only after a yes. It can change during the share.
    ask: Arc<AtomicBool>,
}

impl Entry {
    pub fn code(secrets: Secrets) -> Self {
        Self { secrets, friend: None }
    }

    pub fn friend(friend: &Friend, day: u64) -> Self {
        let secrets = friend.secrets(true, day);
        // The same as in `recognise`, so that a friend who comes with the code as well is one guest.
        let id = friend.known(true).host.public();
        let known = Known { name: friend.name.clone(), tag: friend.tag(), id, ask: Arc::new(friend.ask.into()) };
        Self { secrets, friend: Some(known) }
    }

    /// Another way in for a friend who has one already. To the share they are the same guest.
    pub fn again(friend: &Friend, day: u64, guest: &(PublicKey, Arc<AtomicBool>)) -> Self {
        let mut entry = Self::friend(friend, day);
        if let Some(known) = &mut entry.friend {
            (known.id, known.ask) = guest.clone();
        }
        entry
    }

    /// Someone who came in here.
    fn someone(&self, identity: PublicKey) -> Guest {
        match &self.friend {
            Some(known) => Guest { id: known.id, friend: Some((known.name.clone(), known.tag.clone())) },
            None => Guest { id: identity, friend: None },
        }
    }

    /// What we know a paired friend by, and whether to ask about them.
    pub fn guest(&self) -> Option<(PublicKey, Arc<AtomicBool>)> {
        self.friend.as_ref().map(|known| (known.id, known.ask.clone()))
    }
}

/// Who a yes is about. They may come in through another connection than the one that asked.
struct Guest {
    id: PublicKey,
    /// The name and the tag of a paired friend.
    friend: Option<(String, String)>,
}

/// A paired friend who may come with the code.
struct Face {
    name: String,
    tag: String,
    /// What we know them by, wherever they come from.
    id: PublicKey,
    ask: bool,
    secrets: Secrets,
}

/// From this rate on, sound is so little that it may come on top.
const SPACIOUS: u64 = 3_000_000;

/// Two things can be shared at once, so there are two places. What stands in both is made only while somebody watches
/// each of them.
pub struct Room {
    pub orders: [Orders; 2],
    pub pausing: Arc<Pausing>,
    /// What the things are called. None if there is nothing in that place.
    names: Mutex<[Option<String>; 2]>,
    /// The place of what everybody sees who did not choose. It changes only while `members` is locked.
    shown: AtomicUsize,
    /// Whether viewers may choose. The same goes for it.
    choose: AtomicBool,
    /// Who may come in.
    pub guests: Guests,
    max_viewers: usize,
    /// The user runs their own relay, so it may carry the full rate.
    own_relay: bool,
    /// Bits per second for all viewers together.
    upload: AtomicU64,
    members: Mutex<Vec<Member>>,
    /// The endpoints that called friends back.
    callers: Mutex<Vec<Endpoint>>,
    /// The endpoints where people come in.
    entries: Mutex<Vec<Endpoint>>,
    /// What all of them know about the names of the servers. Each asking by itself is so much at once that some name
    /// servers, such as that of Tailscale, leave most of it unanswered, and then nobody finds this share.
    pub servers: DnsResolver,
    /// The ports that the router holds open for those. Each closes with its endpoint.
    ports: Mutex<JoinSet<()>>,
    /// Friends who were removed during this share, and that there is a new one.
    removed: Mutex<HashSet<PublicKey>>,
    removes: Notify,
    /// The list of friends may be another one now.
    pub look: Notify,
    /// The paired friends whom we recognise if they come with the code.
    faces: Mutex<Vec<Face>>,
    /// Who of those who came is one of them, by their network identity: what we know them by, their name and their tag.
    met: Mutex<HashMap<PublicKey, (PublicKey, String, String)>>,
    /// About which paired friends to ask.
    asks: Mutex<Asks>,
    /// Friends for whom this share is, so that nobody has to be asked about them.
    expected: Mutex<HashSet<PublicKey>>,
    /// PCs in our Tailscale for which this share is, if it is private. The code alone does not help the others.
    invited: Mutex<Pcs>,
    /// Who needs a question and came while too many others waited for theirs.
    crowded: Mutex<HashSet<PublicKey>>,
    count: AtomicU64,
    /// What viewers see during a pause. None for the GIF that everybody has.
    gif: Mutex<Option<Arc<[u8]>>>,
    /// The tags of friends whose sounds are being opened, once for each sound.
    unwrapping: Mutex<Vec<String>>,
    /// Locked last of all.
    jukebox: Mutex<Jukebox>,
    /// Friends, watching or still finding a way in.
    friends: Arc<Semaphore>,
    /// People the host has yet to decide about. They cannot take the places of friends who come back.
    undecided: Arc<Semaphore>,
}

struct Member {
    id: u64,
    /// The identity that the host said yes to.
    guest: PublicKey,
    /// The name and the tag of a paired friend.
    friend: Option<(String, String)>,
    /// With the place that they come from.
    packets: mpsc::Sender<(usize, Packet)>,
    connection: Connection,
    /// What they have chosen to see.
    pick: Option<usize>,
    /// Tells them more than pictures and sound, if they understand it.
    mouth: Option<Mouth>,
    /// What they know about the things to see.
    told: Option<Offer>,
    /// The same about the soundboard.
    buttons: Buttons,
    flow: Arc<Flow>,
    /// Can decode AV1.
    av1: bool,
    /// Can show pictures with full colours.
    colours: bool,
    /// Has minimised the window, so gets no pictures but the first one of a pause and the first one after it.
    hidden: bool,
    /// Whether the last picture they got was one of a pause, and of which kind.
    rest: Option<(bool, bool)>,
    /// The rate for this link. Nothing while its route is not settled yet.
    want: Option<u64>,
    /// When this link last filled up.
    full: Option<Instant>,
    held_back: bool,
}

impl Member {
    fn name(&self) -> Option<String> {
        self.friend.as_ref().map(|(name, _)| name.clone())
    }

    fn tag(&self) -> Option<&str> {
        self.friend.as_ref().map(|(_, tag)| tag.as_str())
    }
}

impl Room {
    pub fn new(format: Format, max_viewers: usize, own_relay: bool, guests: Guests) -> Arc<Self> {
        let pausing = Arc::new(Pausing::default());
        let tell = guests.tell.clone();
        Arc::new(Self {
            orders: [0; 2].map(|_| Orders { tell: tell.clone(), ..Orders::new(format, false, pausing.clone()) }),
            pausing,
            names: Mutex::new([None, None]),
            shown: 0.into(),
            choose: false.into(),
            guests,
            max_viewers,
            own_relay,
            upload: u64::MAX.into(),
            members: Mutex::new(Vec::new()),
            callers: Mutex::new(Vec::new()),
            entries: Mutex::new(Vec::new()),
            servers: net::names(),
            ports: Mutex::default(),
            removed: Mutex::new(HashSet::new()),
            removes: Notify::new(),
            look: Notify::new(),
            faces: Mutex::new(Vec::new()),
            met: Mutex::new(HashMap::new()),
            asks: Mutex::new(Asks::Each),
            expected: Default::default(),
            invited: Default::default(),
            crowded: Default::default(),
            count: AtomicU64::new(0),
            gif: Mutex::new(None),
            unwrapping: Default::default(),
            jukebox: Default::default(),
            // A friend who comes back takes another place while the old connection times out.
            friends: Arc::new(Semaphore::new(2 * max_viewers + SPARE)),
            undecided: Arc::new(Semaphore::new(2 * max_viewers + SPARE)),
        })
    }

    pub fn limit_upload(&self, most: Option<u64>) {
        self.upload.store(most.unwrap_or(u64::MAX), Relaxed);
    }

    fn format(&self, place: usize) -> Format {
        *self.orders[place].format.lock().unwrap()
    }

    /// The place of what this viewer sees.
    fn seen(&self, member: &Member) -> usize {
        member.pick.filter(|_| self.choose.load(Relaxed)).unwrap_or(self.shown.load(Relaxed))
    }

    fn seen_by(&self, viewer: u64) -> usize {
        let members = self.members.lock().unwrap();
        members.iter().find(|m| m.id == viewer).map_or(self.shown.load(Relaxed), |m| self.seen(m))
    }

    /// Hands a frame to everyone who sees what is in this place. One that has fallen behind misses it, and notices.
    pub fn send(&self, place: usize, packet: &Packet) {
        let rest = Some((packet.paused, packet.away));
        for member in self.members.lock().unwrap().iter_mut().filter(|m| m.want.is_some() && self.seen(m) == place) {
            if member.hidden && member.rest == rest {
                continue;
            }
            if member.hidden && !packet.key {
                self.orders[place].key.store(true, Relaxed);
                continue;
            }
            if member.packets.try_send((place, packet.clone())).is_ok() {
                member.rest = rest;
            }
        }
    }

    /// Sends a piece of sound to everyone who gets the frames that belong to it. If it gets lost, it is not missed.
    pub fn send_sound(&self, place: usize, piece: Bytes) {
        if self.pausing.is_paused() {
            return;
        }
        for member in self.members.lock().unwrap().iter().filter(|m| m.want.is_some() && self.seen(m) == place) {
            _ = member.connection.send_datagram(piece.clone());
        }
    }

    pub fn names(&self) -> [Option<String>; 2] {
        self.names.lock().unwrap().clone()
    }

    pub fn shown(&self) -> usize {
        self.shown.load(Relaxed)
    }

    /// Something stands in this place from now on, or something else.
    pub fn put(&self, place: usize, name: String) {
        let mut members = self.members.lock().unwrap();
        let mut names = self.names.lock().unwrap();
        names[place] = Some(name);
        if names[1 - place].is_none() {
            self.shown.store(place, Relaxed);
        }
        self.offer(&mut members, &names, false);
    }

    /// Nothing stands in this place any more. Whoever saw it sees the other thing at once. Returns its name, and that of
    /// the other one if there is one, with whether everybody sees that only now.
    pub fn clear(&self, place: usize) -> Option<(String, Option<(String, bool)>)> {
        let mut members = self.members.lock().unwrap();
        let mut names = self.names.lock().unwrap();
        let gone = names[place].take()?;
        let left = names[1 - place].clone().map(|name| {
            members.iter_mut().filter(|m| m.pick == Some(place)).for_each(|m| m.pick = None);
            (name, self.shown.swap(1 - place, Relaxed) == place)
        });
        if left.is_some() {
            self.moved(&members, 1 - place);
            self.offer(&mut members, &names, true);
        }
        Some((gone, left))
    }

    /// Shows the other thing to everybody who did not choose. Returns its name, or None if there is only one.
    pub fn swap(&self) -> Option<String> {
        let mut members = self.members.lock().unwrap();
        let names = self.names.lock().unwrap();
        let other = 1 - self.shown.load(Relaxed);
        let name = names[other].clone().filter(|_| names[1 - other].is_some())?;
        self.shown.store(other, Relaxed);
        self.moved(&members, other);
        self.offer(&mut members, &names, true);
        Some(name)
    }

    /// Whether each viewer may choose what to see. As soon as they may not, all see the same.
    pub fn let_choose(&self, choose: bool) {
        let mut members = self.members.lock().unwrap();
        if self.choose.swap(choose, Relaxed) == choose {
            return;
        }
        if !choose {
            members.iter_mut().for_each(|m| m.pick = None);
        }
        self.moved(&members, self.shown.load(Relaxed));
        self.offer(&mut members, &self.names.lock().unwrap(), false);
    }

    pub fn may_choose(&self) -> bool {
        self.choose.load(Relaxed)
    }

    /// A viewer wants to see what is in this place, or whatever everybody sees. They are told what became of it.
    fn pick(&self, viewer: u64, pick: Option<usize>) {
        let mut members = self.members.lock().unwrap();
        let names = self.names.lock().unwrap();
        let there = names.iter().all(Option::is_some) && self.choose.load(Relaxed);
        if let Some(member) = members.iter_mut().find(|m| m.id == viewer) {
            let before = self.seen(member);
            member.pick = pick.filter(|_| there);
            let now = self.seen(member);
            if now != before {
                self.moved(&members, now);
            }
        }
        self.offer(&mut members, &names, false);
    }

    /// Somebody sees what is in this place from now on.
    fn moved(&self, members: &[Member], place: usize) {
        // They cannot build on what they do not have.
        self.orders[place].key.store(true, Relaxed);
        self.settle(members);
    }

    /// Tells everybody what there is to see. Of what they cannot choose, they do not even learn that it is there, so
    /// whoever never had a choice only hears of it if what they see `changed`.
    fn offer(&self, members: &mut [Member], names: &[Option<String>; 2], changed: bool) {
        let (shown, choose) = (self.shown.load(Relaxed), self.choose.load(Relaxed));
        let two = names.iter().all(Option::is_some);
        let known = |place: usize| names[place].clone().filter(|_| place == shown || choose);
        for member in members {
            let offer = Offer { names: [known(0), known(1)], shown, pick: member.pick, choose };
            if let Some(mouth) = member.mouth.as_ref().filter(|_| changed || two && choose || member.told.is_some())
                && member.told.as_ref() != Some(&offer)
            {
                mouth.say(talk::OFFER, &talk::write_offer(&offer));
                member.told = Some(offer);
            }
        }
    }

    /// Whether this PC keeps up with two pictures. If not, there are fewer of the one that fewer friends watch. Goes on
    /// for as long as the share.
    pub async fn balance(&self) {
        /// How long to look, and how often in a row it has to go wrong. Whatever changes makes it stumble once.
        const LOOK: Duration = Duration::from_secs(2);
        const OFTEN: u32 = 2;
        let mut bad = 0;
        loop {
            tokio::time::sleep(LOOK).await;
            let two = self.orders.iter().all(|o| o.watched.load(Relaxed) && !o.unseen.load(Relaxed));
            let slow = self.orders.iter().any(Orders::was_slow);
            bad = if two && slow { bad + 1 } else { 0 };
            self.weigh(two, bad >= OFTEN);
        }
    }

    /// `two` pictures are made at once, and that is `too_much` or not.
    fn weigh(&self, two: bool, too_much: bool) {
        let calm = self.orders.iter().position(|o| o.calm.load(Relaxed));
        let next = match calm {
            Some(_) if !two => None,
            None if two && too_much => Some(self.least_watched()),
            same => same,
        };
        if next != calm {
            self.orders.iter().enumerate().for_each(|(place, o)| o.calm.store(next == Some(place), Relaxed));
            let name = next.and_then(|place| self.names()[place].clone());
            self.tell(Event::Calmer(name));
        }
    }

    /// The place of what fewer viewers see, or of what is not on show if it is the same.
    fn least_watched(&self) -> usize {
        let members = self.members.lock().unwrap();
        let shown = self.shown.load(Relaxed);
        let see = |place| members.iter().filter(|m| m.want.is_some() && !m.hidden && self.seen(m) == place).count();
        if see(shown) < see(1 - shown) { shown } else { 1 - shown }
    }

    /// What viewers see during a pause from now on. Those who watch get it at once, because it may be too late when it
    /// is needed.
    pub fn set_gif(&self, gif: Option<Arc<[u8]>>) {
        *self.gif.lock().unwrap() = gif.clone();
        let gif = gif.unwrap_or_default();
        self.members.lock().unwrap().iter().filter_map(|m| m.mouth.as_ref()).for_each(|m| m.give(talk::GIF, gif.clone()));
    }

    /// A viewer who understands more is told more.
    fn converse(&self, viewer: u64, say: SendStream, flow: Arc<Flow>) {
        // A tenth of what their link takes, so that the picture does not suffer.
        let mouth = Mouth::new(say, talk::PART, move || flow.rate() / 10);
        // The lock is held, so that nobody gets the old one after the new one.
        let gif = self.gif.lock().unwrap();
        if let Some(member) = self.members.lock().unwrap().iter_mut().find(|m| m.id == viewer) {
            mouth.give(talk::GIF, gif.clone().unwrap_or_default());
            member.mouth = Some(mouth);
            self.offer(std::slice::from_mut(member), &self.names.lock().unwrap(), false);
            Self::deal(std::slice::from_mut(member), &self.jukebox.lock().unwrap());
        }
    }

    /// Tells everybody what they can do with the soundboard, if that is something new.
    fn deal(members: &mut [Member], jukebox: &Jukebox) {
        for member in members {
            let Some(mouth) = &member.mouth else { continue };
            let buttons = jukebox.buttons(member.guest, member.tag());
            if buttons != member.buttons {
                mouth.say(talk::BUTTONS, &talk::write_buttons(&buttons));
                member.buttons = buttons;
            }
        }
    }

    /// Changes something about the soundboard. `change` says whether what plays now has to end.
    fn tune(&self, change: impl FnOnce(&mut Jukebox, &[Member]) -> bool) {
        let mut members = self.members.lock().unwrap();
        let mut jukebox = self.jukebox.lock().unwrap();
        let end = change(&mut jukebox, &members);
        Self::deal(&mut members, &jukebox);
        drop((members, jukebox));
        if end {
            self.hush();
        }
    }

    pub fn sounds(&self, sounds: Sounds) {
        self.tune(|jukebox, _| jukebox.set(sounds));
    }

    /// Whether a viewer may play sounds, or everybody. It counts at once, and until the end of this share.
    pub fn let_play(&self, viewer: Option<u64>, yes: bool) {
        self.tune(|jukebox, members| match (viewer, viewer.and_then(|id| members.iter().find(|m| m.id == id))) {
            (Some(_), None) => false,
            (_, member) => jukebox.let_play(member.map(|m| m.guest), yes),
        });
    }

    /// Whether a viewer hears the sounds, or everybody.
    pub fn let_hear(&self, viewer: Option<u64>, yes: bool) {
        self.tune(|jukebox, members| {
            match (viewer, viewer.and_then(|id| members.iter().find(|m| m.id == id))) {
                (Some(_), None) => {}
                (_, member) => jukebox.let_hear(member.map(|m| m.guest), yes),
            }
            false
        });
    }

    pub fn soundboard(&self) -> State {
        self.jukebox.lock().unwrap().state()
    }

    /// Plays a sound for everybody who hears them, if this viewer may. None is the person who shares. If it is what they
    /// play already, it ends.
    pub fn play(self: &Arc<Self>, viewer: Option<u64>, id: u32) {
        let begun = {
            let members = self.members.lock().unwrap();
            let member = members.iter().find(|m| Some(m.id) == viewer);
            if viewer.is_some() && member.is_none() || self.pausing.is_paused() {
                return;
            }
            let (who, tag) = (member.map(|m| m.guest), member.and_then(Member::tag));
            let by = match member {
                None => By::You,
                Some(member) => member.friend.as_ref().map_or(By::Someone, |(name, _)| By::Friend(name.clone())),
            };
            let mut jukebox = self.jukebox.lock().unwrap();
            if jukebox.is_theirs(who, id) {
                None
            } else {
                let Some(begun) = jukebox.begin(who, tag, viewer, by, id) else { return };
                Some(begun)
            }
        };
        let Some(Begun { number, now, clip }) = begun else { return self.hush() };
        let played = Played { id, label: now.label, by: now.by, length: now.length };
        self.tell(Event::Played(played.clone()));
        let room = self.clone();
        std::thread::spawn(move || room.perform(number, viewer, played, &clip));
    }

    /// Sends a sound, piece by piece, for as long as it may go on.
    fn perform(&self, turn: u32, viewer: Option<u64>, played: Played, clip: &Clip) {
        /// How much earlier than it is due each piece is sent, so that it is there in time.
        const AHEAD: Duration = Duration::from_millis(60);
        /// Below this rate, each piece is sent only once.
        const NARROW: u64 = 1_000_000;
        let hearing = |member: &&Member| {
            member.mouth.is_some() && member.want.is_some() && self.jukebox.lock().unwrap().hears(member.guest)
        };
        for member in self.members.lock().unwrap().iter().filter(hearing) {
            let by = match (&played.by, viewer == Some(member.id)) {
                (_, true) => By::You,
                (By::You, false) => By::Host,
                (by, false) => by.clone(),
            };
            let played = Played { by, ..played.clone() };
            member.mouth.iter().for_each(|m| m.say(talk::PLAYED, &talk::write_played(turn, &played)));
        }
        if let Ok(samples) = clip.samples() {
            self.jukebox.lock().unwrap().hear_here(turn, samples);
        }
        let (begun, first) = (Instant::now(), micros(now()) + AHEAD.as_micros() as i64);
        for at in 0..clip.pieces().len() {
            let due = Duration::from_millis(10) * at as u32;
            std::thread::sleep(due.saturating_sub(begun.elapsed()));
            // Nothing is heard during a pause.
            if self.pausing.is_paused() {
                return self.hush();
            }
            if !self.jukebox.lock().unwrap().goes_on(turn) {
                return;
            }
            let [with_before, alone] = sound::write_clip(turn, at, first + due.as_micros() as i64, clip.pieces());
            for member in self.members.lock().unwrap().iter().filter(hearing) {
                let piece = if member.want.is_some_and(|w| w < NARROW) { &alone } else { &with_before };
                _ = member.connection.send_datagram(piece.clone());
            }
        }
        std::thread::sleep(AHEAD);
        if self.jukebox.lock().unwrap().goes_on(turn) {
            self.jukebox.lock().unwrap().end();
            self.tell(Event::Hushed);
        }
    }

    /// Cuts off what plays now, for everybody.
    pub fn hush(&self) {
        let Some(turn) = self.jukebox.lock().unwrap().end() else { return };
        for mouth in self.members.lock().unwrap().iter().filter_map(|m| m.mouth.as_ref()) {
            mouth.say(talk::HUSHED, &turn.to_be_bytes());
        }
        self.tell(Event::Hushed);
    }

    /// A viewer sent a sound of their own. Only paired friends can, so that a yes counts for somebody.
    fn unwrap_gift(self: &Arc<Self>, viewer: u64, sent: Vec<u8>) {
        /// Of each friend: the one that is opened and the one after it. More at once come from no beam.
        const MOST: usize = 2;
        let (friend, tag) = {
            let members = self.members.lock().unwrap();
            let Some(member) = members.iter().find(|m| m.id == viewer) else { return };
            let Some((friend, tag)) = member.friend.clone() else { return };
            if !self.jukebox.lock().unwrap().buttons(member.guest, Some(&tag)).brings {
                return;
            }
            (friend, tag)
        };
        {
            let mut all = self.unwrapping.lock().unwrap();
            if all.iter().filter(|t| **t == tag).count() >= MOST {
                return;
            }
            all.push(tag.clone());
        }
        let work = Unwrapping { room: self.clone(), tag };
        // If this PC has no thread left, the sound is lost.
        _ = std::thread::Builder::new().spawn(move || {
            // One after the other, because each takes a process of its own.
            static ONE: Mutex<()> = Mutex::new(());
            let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            let Ok((label, bytes)) = talk::read_gift(&sent) else { return };
            let Ok(clip) = Clip::from_stranger(bytes) else { return };
            let brought = Brought { tag: work.tag.clone(), friend, label, print: clip::print(bytes), clip };
            work.room.tell(Event::Brought(brought));
        });
    }

    /// Ends the share for everyone, and waits until they know.
    pub async fn end(&self) {
        self.close();
        let (callers, entries) = (self.callers.lock().unwrap().clone(), self.entries.lock().unwrap().clone());
        let mut closing = JoinSet::new();
        for endpoint in callers.into_iter().chain(entries) {
            closing.spawn(async move { endpoint.close().await });
        }
        closing.join_all().await;
        let mut ports = std::mem::take(&mut *self.ports.lock().unwrap());
        _ = timeout(Duration::from_secs(3), async { while ports.join_next().await.is_some() {} }).await;
        // Whoever called a friend back may have begun to close first, and is not waited for above.
        let gone = async {
            while !self.callers.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        _ = timeout(Duration::from_secs(3), gone).await;
    }

    pub fn tell(&self, event: Event) {
        (self.guests.tell)(event);
    }

    /// Who is watching right now, and how it goes.
    pub fn watchers(&self) -> Vec<Watcher> {
        let members = self.members.lock().unwrap();
        let jukebox = self.jukebox.lock().unwrap();
        let watcher = |m: &Member| Watcher {
            viewer: Viewer { id: m.id, friend: m.name(), from: Route::origin(&m.connection) },
            route: Route::of(&m.connection),
            rate: m.want,
            held_back: m.held_back,
            sees: self.seen(m),
            picked: m.pick.is_some(),
            hears: jukebox.hears(m.guest),
            plays: jukebox.plays(m.guest, m.tag()),
        };
        members.iter().map(watcher).collect()
    }

    /// Where each paired friend is who watches, by what we know them by.
    pub fn whereabouts(&self) -> Vec<(PublicKey, IpAddr)> {
        let members = self.members.lock().unwrap();
        members.iter().filter(|m| m.friend.is_some()).filter_map(|m| Some((m.guest, Route::origin(&m.connection)?))).collect()
    }

    /// About which paired friends to ask from now on.
    pub fn ask_about(&self, asks: Asks) {
        *self.asks.lock().unwrap() = asks;
    }

    /// Lets a friend in without a question, whatever is set for them.
    pub fn expect(&self, friend: PublicKey) {
        self.expected.lock().unwrap().insert(friend);
    }

    fn asks_about(&self, friend: PublicKey, ask: bool) -> bool {
        let asks = match *self.asks.lock().unwrap() {
            Asks::Everyone => true,
            Asks::Each => ask,
            Asks::Nobody => false,
        };
        asks && !self.expected.lock().unwrap().contains(&friend)
    }

    /// Recognises these friends when they come with the code. Those who are not friends any more have to go.
    pub fn recognise(&self, friends: &[Friend]) {
        let face = |f: &Friend| {
            let secrets = f.known(true);
            Face { name: f.name.clone(), tag: f.tag(), id: secrets.host.public(), ask: f.ask, secrets }
        };
        let faces: Vec<_> = friends.iter().map(face).collect();
        let ids: HashSet<_> = faces.iter().map(|f| f.id).collect();
        // First of all, because from here on nobody else is recognised. Whoever was in this moment is among them below.
        *self.faces.lock().unwrap() = faces;
        let gone: HashMap<_, _> =
            self.met.lock().unwrap().values().filter(|m| !ids.contains(&m.0)).map(|(id, name, _)| (*id, name.clone())).collect();
        for (id, name) in gone {
            if !self.is_removed(id) {
                self.remove(id);
                self.tell(Event::Removed { name });
            }
        }
    }

    /// Whether this is a paired friend, by what they said about whom they are paired with: what we know them by, their
    /// name, and whether to ask about them.
    fn meet(&self, connection: &Connection, pairs: &[u8]) -> Option<(PublicKey, String, bool)> {
        let faces = self.faces.lock().unwrap();
        let face = faces.iter().find(|f| f.secrets.accepts_one(connection, pairs))?;
        self.met.lock().unwrap().insert(connection.remote_id(), (face.id, face.name.clone(), face.tag.clone()));
        Some((face.id, face.name.clone(), self.asks_about(face.id, face.ask)))
    }

    /// Other network identities with which the same friend has come.
    fn others_of(&self, friend: PublicKey, now: PublicKey) -> Vec<PublicKey> {
        self.met.lock().unwrap().iter().filter(|(who, (id, ..))| *id == friend && **who != now).map(|(who, _)| *who).collect()
    }

    /// As many watch as can.
    pub fn is_full(&self) -> bool {
        self.members.lock().unwrap().len() >= self.max_viewers
    }

    /// Turns away everyone in our Tailscale but these, if the share is private.
    pub fn keep_out(&self, all_but: Pcs) {
        *self.invited.lock().unwrap() = all_but;
    }

    /// What to say to somebody from there for whom this share is not. A private one has no other addresses of Tailscale
    /// than those that it gives to PCs in IPv4.
    fn keeps_out(&self, net: &Net, from: &TransportAddr) -> Option<Answer> {
        let (Net::Private(networks), TransportAddr::Ip(from)) = (net, from) else { return None };
        let from = from.ip().to_canonical();
        if !networks.iter().any(|n| n.tailscale && n.contains(from)) {
            return None;
        }
        match &*self.invited.lock().unwrap() {
            // They come again by themselves, and by then it is known.
            Pcs::Unknown => Some(Answer::Busy),
            Pcs::Only(pcs) if !pcs.contains(&from) => Some(Answer::No),
            _ => None,
        }
    }

    /// What is decided about someone who has the code. None if they have to say who they are first. That is so for new
    /// ones also where everybody gets in, because a paired friend may be among them.
    fn known(&self, id: PublicKey) -> Option<Answer> {
        if self.guests.is_open() && !self.guests.knows(id) && !self.faces.lock().unwrap().is_empty() {
            return None;
        }
        self.guests.known(id)
    }

    #[cfg(test)]
    pub fn recognises(&self, name: &str) -> bool {
        self.faces.lock().unwrap().iter().any(|f| f.name == name)
    }

    #[cfg(test)]
    pub fn ways_in(&self) -> Vec<Endpoint> {
        self.entries.lock().unwrap().clone()
    }

    pub fn has(&self, guest: PublicKey) -> bool {
        self.members.lock().unwrap().iter().any(|m| m.guest == guest)
    }

    /// Hangs up on a viewer, whose identity cannot come back. With a new one they need a yes.
    pub fn remove_viewer(&self, id: u64) {
        let guest = self.members.lock().unwrap().iter().find(|m| m.id == id).map(|m| m.guest);
        guest.inspect(|g| self.remove(*g));
    }

    /// Hangs up on a friend, and never lets them in again.
    pub fn remove(&self, friend: PublicKey) {
        self.removed.lock().unwrap().insert(friend);
        self.removes.notify_waiters();
        self.guests.ask_from_now_on();
        for member in self.members.lock().unwrap().extract_if(.., |m| m.guest == friend) {
            Bye::Refused.say(&member.connection);
        }
        let theirs = self.jukebox.lock().unwrap().is_by(friend);
        if theirs {
            self.hush();
        }
    }

    /// Ends once this friend is removed.
    async fn until_removed(&self, friend: PublicKey) {
        loop {
            // Before the look, so that nothing is missed in between.
            let removes = self.removes.notified();
            if self.is_removed(friend) {
                return;
            }
            removes.await;
        }
    }

    pub fn is_removed(&self, friend: PublicKey) -> bool {
        self.removed.lock().unwrap().contains(&friend)
    }

    fn close(&self) {
        for member in self.members.lock().unwrap().drain(..) {
            Bye::Ended.say(&member.connection);
        }
        // This PC would go on hearing what plays.
        self.hush();
        self.orders.iter().for_each(|o| o.watched.store(false, Relaxed));
    }

    /// Each guest has one seat, so whoever comes back gives up the old one.
    fn join(
        &self,
        guest: &Guest,
        connection: &Connection,
        flow: &Arc<Flow>,
        av1: bool,
    ) -> Option<(Seat<'_>, mpsc::Receiver<(usize, Packet)>)> {
        let mut members = self.members.lock().unwrap();
        if self.removed.lock().unwrap().contains(&guest.id) {
            return None;
        }
        let mut pick = None;
        for old in members.extract_if(.., |m| m.guest == guest.id) {
            Bye::Again.say(&old.connection);
            pick = old.pick;
        }
        if members.len() >= self.max_viewers {
            return None;
        }

        let (packets, receiver) = mpsc::channel(self.format(self.shown()).fps as usize);
        let id = self.count.fetch_add(1, Relaxed) + 1;
        let (connection, flow) = (connection.clone(), flow.clone());
        let friend = guest.friend.clone();
        let viewer = Viewer { id, friend: friend.as_ref().map(|(name, _)| name.clone()), from: Route::origin(&connection) };
        members.push(Member {
            id,
            guest: guest.id,
            friend,
            packets,
            connection,
            pick,
            told: None,
            buttons: Buttons::default(),
            mouth: None,
            flow,
            av1,
            colours: false,
            hidden: false,
            rest: None,
            want: None,
            full: None,
            held_back: false,
        });
        Some((Seat { room: self, viewer }, receiver))
    }

    /// Everyone who sees the same gets the same stream, so the slowest link sets its rate.
    fn settle(&self, members: &[Member]) {
        for (place, orders) in self.orders.iter().enumerate() {
            let here = || members.iter().filter(|m| self.seen(m) == place);
            // A link that carries no pictures cannot show that it takes more by now, so it must not hold back the others.
            let looking = here().filter(|m| !m.hidden).filter_map(|m| m.want).min();
            let Some(target) = looking.or_else(|| here().filter_map(|m| m.want).min()) else {
                orders.watched.store(false, Relaxed);
                continue;
            };
            for member in here() {
                member.flow.even.store(orders.aim.lock().unwrap().care == Care::Sharp, Relaxed);
                member.flow.set(
                    member.want.map_or(target, |w| w.min(target)),
                    member.full.is_some_and(|t| t.elapsed() < Duration::from_secs(1)),
                );
            }
            // Sound comes first where there is little room, because it is worse to miss.
            let video = target.saturating_sub(Quality::suits(target).cost());
            orders.bitrate.store(if target < SPACIOUS { video.max(100_000) } else { target }, Relaxed);
            orders.full.store(here().filter(|m| m.want.is_some()).all(|m| m.colours), Relaxed);
            orders.av1.store(here().filter(|m| m.want.is_some()).all(|m| m.av1), Relaxed);
            let rest = self.pausing.rest();
            let rest = Some((rest != Rest::None, rest == Rest::Away));
            orders.unseen.store(here().filter(|m| m.want.is_some()).all(|m| m.hidden && m.rest == rest), Relaxed);
            // Last, because the encoder starts with what it finds then.
            orders.watched.store(true, Release);
        }
    }

    /// Lets viewers in until the endpoint closes.
    async fn serve(self: Arc<Self>, net: Net, endpoint: Endpoint, entry: Arc<Entry>) {
        let strangers = Strangers::default();
        // One friend cannot take the places of the others.
        let own = Arc::new(Semaphore::new(TRIES_OF_A_FRIEND));
        while let Some(incoming) = endpoint.accept().await {
            let from: TransportAddr = incoming.remote_addr().into();
            if !private::allows(&net, &from) {
                incoming.ignore();
                continue;
            }
            let Some((incoming, place)) = strangers.admit(incoming) else { continue };
            let (room, net, entry, own) = (self.clone(), net.clone(), entry.clone(), own.clone());
            // Each viewer has a link of their own, so a speed of their own.
            let flow = Flow::new(self.orders[self.shown()].bitrate.load(Relaxed));
            let config = endpoint.create_server_config_builder(vec![net::ALPN.to_vec()]);
            let config = Arc::new(config.set_transport_config(net::transport(flow.clone(), true)).build());
            tokio::spawn(async move {
                let Ok(accepting) = incoming.accept_with(config) else { return };
                let checked = async {
                    let (connection, talk) = room.check(accepting.await?, &entry.secrets).await?;
                    // The second stream is always for the number, and the third to be called back.
                    let number = connection.accept_bi().await;
                    anyhow::Ok((connection, talk, number?))
                };
                let Ok(Ok((connection, mut talk, number))) = timeout(PATIENCE, checked).await else { return };
                place.passed();
                let _hang_up = Close(&connection);
                tokio::spawn(private::guard(net.clone(), connection.clone()));
                if let Some(friend) = &entry.friend {
                    room.guests.befriend(connection.remote_id(), friend.id);
                }
                let known = match &entry.friend {
                    None => room.keeps_out(&net, &from).or_else(|| room.known(connection.remote_id())),
                    Some(friend) if room.removed.lock().unwrap().contains(&friend.id) => Some(Answer::No),
                    // Whoever lost the connection has the same identity as before, and may come back without a question.
                    Some(friend) if room.asks_about(friend.id, friend.ask.load(Relaxed)) => {
                        room.guests.known(connection.remote_id())
                    }
                    Some(_) => Some(room.guests.take_in(connection.remote_id())),
                };
                let places = match known {
                    Some(Answer::Yes) | None if entry.friend.is_some() => &own,
                    Some(Answer::Yes) => &room.friends,
                    None => &room.undecided,
                    Some(answer) => return Self::turn_away(answer, &connection),
                };
                let Ok(friend) = places.clone().try_acquire_owned() else {
                    return if known.is_some() { Bye::Full } else { Bye::Busy }.say(&connection);
                };
                let asked = room.clone().ask(known, entry.clone(), connection.clone(), number);
                let back = tokio::spawn(room.clone().call_back(net, entry.clone(), connection.clone(), friend, asked.clone()));
                if let Ok(Ok(av1)) = timeout(FINDING, Self::come_in(&mut talk.1)).await {
                    room.attend(entry.someone(connection.remote_id()), &connection, flow, talk, av1, asked).await;
                } else {
                    // They may still wait at the other connection for an answer that belongs to this one.
                    _ = back.await;
                }
            });
        }
    }

    /// Connects to a friend who asks for it, instead of the other way round. Some routers only let a friend's
    /// packets in on a port that sent them something before they tried it. So this uses a new port, and the
    /// side that connects is the one that sends first.
    async fn call_back(
        self: Arc<Self>,
        net: Net,
        entry: Arc<Entry>,
        asking: Connection,
        _friend: OwnedSemaphorePermit,
        asked: Asked,
    ) -> Result<()> {
        let request = async {
            let (say, mut hear) = asking.accept_bi().await?;
            let mut said = [0];
            hear.read_exact(&mut said).await?;
            ensure!(said == [net::CALL_BACK], "they said something else");
            Ok((say, hear))
        };
        let (mut say, mut hear) = timeout(FINDING, request).await??;
        // There is only one way there, and it already works.
        ensure!(!matches!(net, Net::Private(_)), "not in a private share");
        // Its identity is as new as its port, because a relay knows only one place for each identity.
        let endpoint = net::reachable(&net, &asking, Some(self.servers.clone())).await?;
        // They say where they are, and it is not to be looked up. See `net::read_address`.
        endpoint.address_lookup()?.clear();
        let own_relay = if let Net::Internet { relay, .. } = &net { relay.as_ref() } else { None };
        let id = endpoint.id();
        self.callers.lock().unwrap().push(endpoint.clone());
        tokio::spawn(net::refuse(endpoint.clone()));
        let result = async {
            let flow = Flow::new(self.orders[self.shown()].bitrate.load(Relaxed));
            let options = ConnectOptions::new().with_transport_config(net::transport(flow.clone(), true));
            let checked = async {
                say.write_all(id.as_bytes()).await?;
                let address = net::read_address(&mut hear, own_relay).await?;
                let connection = endpoint.connect_with_opts(address, net::ALPN, options).await?.await?;
                let (connection, mut talk) = self.check(connection, &entry.secrets).await?;
                let av1 = Self::come_in(&mut talk.1).await?;
                anyhow::Ok((connection, talk, av1))
            };
            let (connection, talk, av1) = timeout(FINDING, checked).await??;
            self.attend(entry.someone(asking.remote_id()), &connection, flow, talk, av1, asked).await;
            Ok(())
        };
        let result = result.await;
        endpoint.close().await;
        self.callers.lock().unwrap().retain(|e| e.id() != id);
        result
    }

    /// Waits until a friend comes in. Returns whether they can decode AV1.
    async fn come_in(hear: &mut RecvStream) -> Result<bool> {
        let mut said = [0];
        hear.read_exact(&mut said).await?;
        ensure!(net::COME_IN.contains(&said[0]), "they said something else");
        Ok(said == [1])
    }

    /// Nothing is sent to someone who has not proven they know the code.
    async fn check(&self, connection: Connection, secrets: &Secrets) -> Result<(Connection, (SendStream, RecvStream))> {
        let close = Close(&connection);
        let (send, mut receive) = connection.accept_bi().await?;
        let mut proof = [0; net::PROOF];
        let read = receive.read_exact(&mut proof).await;
        if read.is_err() || !secrets.accepts(&connection, &proof) {
            Bye::WrongCode.say(&connection);
            read?;
            bail!("wrong code");
        }
        std::mem::forget(close);
        Ok((connection, (send, receive)))
    }

    /// Asks the host about someone who proved they know the code. Whoever was let in before may just come back.
    fn ask(
        self: Arc<Self>,
        known: Option<Answer>,
        entry: Arc<Entry>,
        connection: Connection,
        number: (SendStream, RecvStream),
    ) -> Asked {
        let (tell, asked) = watch::channel(known);
        if known.is_none() {
            tokio::spawn(async move {
                let friend = entry.friend.as_ref();
                // Where everybody gets in, they also do if they do not say who they are.
                let nothing = |_| self.guests.known(connection.remote_id()).unwrap_or(Answer::Silence);
                let answer = self.introduce(&connection, friend, number).await.unwrap_or_else(nothing);
                let met = self.met.lock().unwrap().get(&connection.remote_id()).map(|(id, ..)| *id);
                // With a new identity they could go on asking.
                if let (Answer::No, Some(friend)) = (answer, friend.map(|f| f.id).or(met)) {
                    self.remove(friend);
                }
                tell.send_replace(Some(answer));
                if answer != Answer::Yes {
                    Self::turn_away(answer, &connection);
                }
            });
        }
        asked
    }

    /// Agrees on a number with someone and asks the host about them. See `code::commitment`.
    async fn introduce(
        &self,
        connection: &Connection,
        friend: Option<&Known>,
        (mut say, mut hear): (SendStream, RecvStream),
    ) -> Result<Answer> {
        let id = connection.remote_id();
        let place = self.guests.place();
        let (mine, mut theirs, mut pairs) = (rand::random(), [0; 32], Vec::new());
        let exchange = async {
            let mut kind = [0];
            hear.read_exact(&mut kind).await?;
            let paired = kind == [net::NUMBER_AND_PAIRS] && friend.is_none();
            // To them, half of a number without a question looks as if somebody sat in between. So without a place for the
            // question it does not begin. Only a friend may need none, which shows later, so each can say that once.
            let could_be_friend = paired && !self.faces.lock().unwrap().is_empty() && !self.crowded.lock().unwrap().contains(&id);
            if place.is_none() && !could_be_friend && !self.guests.is_open() {
                return Ok(false);
            }
            say.write_all(&code::commitment(&mine)).await?;
            hear.read_exact(&mut theirs).await?;
            if paired {
                let mut blocks = [0];
                hear.read_exact(&mut blocks).await?;
                pairs.resize(code::introduction_size(blocks[0]).context("nobody says that")?, 0);
                hear.read_exact(&mut pairs).await?;
            }
            anyhow::Ok(true)
        };
        if !timeout(PATIENCE, exchange).await?? {
            return Ok(Answer::Busy);
        }
        let met = self.meet(connection, &pairs);
        if let Some((friend, _, ask)) = &met {
            if self.is_removed(*friend) {
                return Ok(Answer::No);
            }
            self.guests.befriend(id, *friend);
            if !ask || self.guests.is_open() {
                return Ok(self.guests.welcome(id, &self.others_of(*friend, id)));
            }
        }
        if let Some(answer) = self.guests.known(id) {
            return Ok(answer);
        }
        let Some(place) = place else {
            self.crowded.lock().unwrap().insert(id);
            return Ok(Answer::Busy);
        };
        let (known, friend) = friend.map(|f| (f.id, f.name.clone())).or(met.map(|(id, name, _)| (id, name))).unzip();
        let who = async {
            // Until the way in is direct, only a relay's address is known.
            net::direct(connection, Duration::from_secs(1)).await;
            let number = code::number(connection, &mine, &theirs)?;
            // Only now, so that nobody learns a number without a question on the host's screen. Without waiting,
            // because they could take a part, work out the rest, and leave before the question shows.
            tokio::spawn(async move { say.write_all(&mine).await });
            Ok((Route::origin(connection), number))
        };
        let removed = async {
            match known {
                Some(friend) => self.until_removed(friend).await,
                None => std::future::pending().await,
            }
        };
        let gone = async {
            tokio::select! {
                _ = connection.closed() => {}
                _ = removed => {}
            }
        };
        let answer = self.guests.decide(place, id, friend.as_deref(), who, gone).await;
        Ok(if known.is_some_and(|friend| self.is_removed(friend)) { Answer::No } else { answer })
    }

    fn turn_away(answer: Answer, connection: &Connection) {
        match answer {
            Answer::No => Bye::Refused,
            Answer::Used => Bye::Used,
            Answer::Busy => Bye::Busy,
            Answer::Silence | Answer::Yes => Bye::Unanswered,
        }
        .say(connection);
    }

    async fn attend(
        self: &Arc<Self>,
        mut guest: Guest,
        connection: &Connection,
        flow: Arc<Flow>,
        (mut say, mut hear): (SendStream, RecvStream),
        av1: bool,
        mut asked: Asked,
    ) {
        if timeout(SOON, asked.wait_for(Option::is_some)).await.is_err() {
            _ = say.write_all(&[net::WAIT]).await;
        }
        // Until the answer is yes, they get nothing, and take no seat.
        let answer = tokio::select! {
            answer = asked.wait_for(Option::is_some) => answer.ok().and_then(|a| *a).unwrap_or(Answer::Silence),
            _ = connection.closed() => return,
        };
        if answer != Answer::Yes {
            return Self::turn_away(answer, connection);
        }
        // Only now it is known whether a code has brought a friend.
        if let Some((id, name, tag)) = self.met.lock().unwrap().get(&guest.id) {
            guest = Guest { id: *id, friend: Some((name.clone(), tag.clone())) };
        }
        let Some((seat, packets)) = self.join(&guest, connection, &flow, av1) else {
            let removed = self.removed.lock().unwrap().contains(&guest.id);
            return if removed { Bye::Refused } else { Bye::Full }.say(connection);
        };
        let Format { width, height, fps, .. } = self.format(self.seen_by(seat.viewer.id));
        let welcome = [&[net::ENTER][..], &Welcome { width, height, fps }.to_bytes()].concat();
        if say.write_all(&welcome).await.is_ok()
            && let Ok(route) = self.settled(connection, self.seen_by(seat.viewer.id)).await
        {
            self.announce(&seat.viewer, &route, true);
            let result = self.stream(connection, route, &flow, &seat, packets, say, &mut hear).await;
            let too_slow = match (result, Bye::from(connection)) {
                (Ok(Verdict::TooSlow), _) => {
                    let relayed = Route::of(connection).is_some_and(|r| r.relayed);
                    let bye = if relayed && !self.own_relay { Bye::NoRoute } else { Bye::TooSlow };
                    bye.say(connection);
                    true
                }
                _ => false,
            };
            self.tell(Event::Left { viewer: seat.viewer.clone(), too_slow });
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream(
        self: &Arc<Self>,
        connection: &Connection,
        mut route: Route,
        flow: &Arc<Flow>,
        seat: &Seat<'_>,
        mut packets: mpsc::Receiver<(usize, Packet)>,
        say: SendStream,
        hear: &mut RecvStream,
    ) -> Result<Verdict> {
        let _punctual = Punctual::new();
        // The place of what they see.
        let mut seen = self.seen_by(seat.viewer.id);
        // Unless others already watch, and get pictures.
        let orders = &self.orders[seen];
        let watched = orders.watched.load(Relaxed) && !orders.unseen.load(Relaxed);
        let start = if watched { orders.bitrate.load(Relaxed) } else { self.start(&route, seen) };
        let mut adapt = self.adapt(&route, start, seen);
        // What arrived is counted for all routes together, so leave out what went by others.
        let elsewhere = |route: &Route| flow.delivered.load(Relaxed).saturating_sub(route.sent.saturating_sub(route.lost));
        let mut others = elsewhere(&route);
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        let mut line = Line::default();
        let mut asked = [0; 1 << 10];
        // Held open: it ends when the connection does. Whoever does not understand more is told nothing with it.
        let mut say = Some(say);
        let (mut ear, mut gift) = (Ear::default(), Pieces::default());
        // Until when to send nothing, and whether a new rate, lower or not, has yet to take effect.
        let mut hold = Some(Instant::now());
        let mut news = Some(false);
        // When confirmations last came another way, and until when the round trip changes because of that. The first ones
        // may still come that way after a switch.
        let (mut came_around, mut around, mut unsettled) = (0, Instant::now(), Instant::now());
        // They need no pictures.
        let mut hidden = false;
        loop {
            tokio::select! {
                packet = packets.recv() => {
                    let (place, packet) = packet.context("the share ended")?;
                    if place != seen {
                        // What is still under way shows something that they should not see any more.
                        line.clear();
                        seen = place;
                    }
                    if hold.is_some() {
                        continue;
                    }
                    if line.send(connection, packet).await? {
                        self.orders[seen].key.store(true, Relaxed);
                    }
                }
                Some(arrived) = line.arrivals.join_next() => {
                    if let Ok(number) = arrived {
                        line.under_way.retain(|f| f.number != number);
                    }
                }
                read = hear.read(&mut asked) => {
                    let mut said = &asked[..read?.context("the viewer left")?];
                    if let (Some(&talk::UNDERSTAND), Some(say)) = (said.first(), say.take_if(|_| said[0] == talk::UNDERSTAND)) {
                        said = &said[1..];
                        self.converse(seat.viewer.id, say, flow.clone());
                    }
                    if say.is_some() {
                        if said.contains(&WANT_KEY) {
                            self.orders[seen].key.store(true, Relaxed);
                        }
                        continue;
                    }
                    ear.hear(said);
                    while let Some((kind, what)) = ear.next()? {
                        match kind {
                            WANT_KEY => self.orders[seen].key.store(true, Relaxed),
                            talk::PICK => self.pick(seat.viewer.id, talk::read_pick(&what)?),
                            talk::HIDDEN => {
                                if std::mem::replace(&mut hidden, what.first() == Some(&1)) && !hidden {
                                    adapt.go_on(route.rtt);
                                }
                                self.hide(seat.viewer.id, hidden);
                            }
                            talk::FULL => self.can_show_all(seat.viewer.id),
                            talk::PLAY => self.play(Some(seat.viewer.id), talk::read_number(&what)?),
                            talk::GIFT => {
                                if let Some(whole) = gift.take(&what, talk::HEAVIEST_GIFT)? {
                                    self.unwrap_gift(seat.viewer.id, whole);
                                }
                            }
                            // Others may come from a newer version.
                            _ => {}
                        }
                    }
                }
                _ = tick.tick() => {
                    flow.knock(connection);
                    let Some(now) = Route::of(connection) else { continue };
                    if now.id != route.id {
                        let other = now.relayed != route.relayed;
                        adapt = self.adapt(&now, if other { self.start(&now, seen) } else { adapt.want }, seen);
                        if other {
                            self.announce(&seat.viewer, &now, false);
                        }
                        news = Some(false);
                        others = elsewhere(&now);
                        around = Instant::now();
                    }
                    let before = std::mem::replace(&mut came_around, net::came_around(connection));
                    if came_around > before {
                        if around.elapsed() > Duration::from_secs(1) {
                            unsettled = Instant::now() + Duration::from_millis(700);
                        }
                        around = Instant::now();
                    }
                    if Instant::now() < unsettled {
                        adapt.new_round_trip(now.rtt);
                    }
                    route = now;
                    let before = adapt.want;
                    adapt.wait = self.care(seen).policy().wait;
                    adapt.limit(self.most(&route, seen).min(self.part()), self.least(seen));
                    // No more can have arrived here than was sent. What was under way at the switch counted wrong.
                    others = others.max(elsewhere(&route));
                    let oldest = line.overdue(adapt.want);
                    let Route { rtt, sent, lost, .. } = route;
                    let sample = Sample { at: Instant::now(), rtt, oldest, sent, lost, arrived: flow.delivered.load(Relaxed).saturating_sub(others), burst: line.bursting(adapt.want, rtt), waiting: line.waiting() };
                    // Without pictures, there is nothing to learn about the link.
                    let idle = hidden && hold.is_none();
                    match if idle { Verdict::Fine } else { adapt.update(sample) } {
                        Verdict::TooSlow => return Ok(Verdict::TooSlow),
                        Verdict::Late(wait) => {
                            line.clear();
                            hold = Some(Instant::now() + wait);
                        }
                        Verdict::Silent => {
                            line.clear();
                            hold = Some(Instant::now() + Duration::from_millis(60));
                        }
                        Verdict::Fine => {}
                    }
                    if adapt.want != before {
                        news = Some(adapt.want < before);
                    }
                    if hold.is_some_and(|t| Instant::now() < t) && !adapt.drained(sample) {
                        continue;
                    }
                    if hold.take().is_some() {
                        self.orders[seen].key.store(true, Relaxed);
                        self.forget_rest(seat.viewer.id);
                    }
                    match news.take() {
                        Some(full) => seat.want(adapt.want, full),
                        None => self.settle(&self.members.lock().unwrap()),
                    }
                    seat.held_back(adapt.is_held_back(sample.at) || self.most(&route, seen) < self.format(seen).bitrate);
                }
            }
        }
    }

    /// Waits a moment for a direct connection. The viewer comes in when it sees one, which can be a bit
    /// before this side does, and until then the relay's limit would slow everyone down.
    async fn settled(&self, connection: &Connection, seen: usize) -> Result<Route> {
        let joined = Instant::now();
        loop {
            if let Some(reason) = connection.close_reason() {
                return Err(reason.into());
            }
            match Route::of(connection) {
                Some(route)
                    if self.most(&route, seen) == self.format(seen).bitrate || joined.elapsed() > Duration::from_secs(1) =>
                {
                    return Ok(route);
                }
                _ => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    }

    fn care(&self, seen: usize) -> Care {
        self.orders[seen].aim.lock().unwrap().care
    }

    /// Someone needs no pictures from now on, or needs them again.
    fn hide(&self, viewer: u64, hidden: bool) {
        let mut members = self.members.lock().unwrap();
        let Some(member) = members.iter_mut().find(|m| m.id == viewer) else { return };
        member.hidden = hidden;
        let place = self.seen(member);
        if hidden { self.settle(&members) } else { self.moved(&members, place) }
    }

    /// Pictures for them were dropped. If the first one of a pause was among them, they need another.
    fn forget_rest(&self, viewer: u64) {
        self.members.lock().unwrap().iter_mut().filter(|m| m.id == viewer).for_each(|m| m.rest = None);
    }

    fn can_show_all(&self, viewer: u64) {
        self.members.lock().unwrap().iter_mut().filter(|m| m.id == viewer).for_each(|m| m.colours = true);
    }

    /// The highest rate, or what suits quick motion if that is less. Slow links are measured by it.
    fn usual(&self, seen: usize) -> u64 {
        let Format { width, height, fps, bitrate } = self.format(seen);
        bitrate.min(Format::default_bitrate(width, height, fps))
    }

    fn adapt(&self, route: &Route, start: u64, seen: usize) -> Adapt {
        Adapt::new(self.most(route, seen).min(self.part()), start, self.least(seen))
    }

    /// The lowest rate worth sending. A single viewer can go very low. But everyone who sees the same gets the same
    /// stream, so one bad link may not take the others below about a twelfth of the full rate.
    fn least(&self, seen: usize) -> u64 {
        let company = self.members.lock().unwrap().iter().filter(|m| self.seen(m) == seen).count() > 1;
        if company { (self.usual(seen) / 12).max(1_000_000) } else { 300_000 }
    }

    /// Low at first, because the link is unknown. A good one has everything after a second.
    fn start(&self, route: &Route, seen: usize) -> u64 {
        if route.relayed && !self.own_relay { 400_000 } else { self.most(route, seen).min(self.usual(seen)) / 4 }
    }

    /// The highest rate for this route.
    fn most(&self, route: &Route, seen: usize) -> u64 {
        let cap = if route.relayed && !self.own_relay { PUBLIC_RELAY_RATE } else { u64::MAX };
        self.format(seen).bitrate.min(cap)
    }

    /// What each viewer may get of the upload, if that is limited. Everyone has a copy of their own.
    fn part(&self) -> u64 {
        let all = self.upload.load(Relaxed);
        if all == u64::MAX {
            return all;
        }
        // The network adds a little to everything.
        let each = all / self.members.lock().unwrap().len().max(1) as u64 * 19 / 20;
        // Sound comes on top of a larger rate, see `settle`.
        match each.saturating_sub(Quality::suits(each).cost()) {
            video @ SPACIOUS.. => video,
            _ => each.min(SPACIOUS - 1),
        }
    }

    fn announce(&self, viewer: &Viewer, route: &Route, new: bool) {
        let seen = self.seen_by(viewer.id);
        let (viewer, route, format, most) = (viewer.clone(), route.clone(), self.format(seen), self.most(route, seen));
        self.tell(if new { Event::Joined { viewer, route, format, most } } else { Event::Moved { viewer, route, format, most } });
    }
}

/// A friend's sound that is being opened.
struct Unwrapping {
    room: Arc<Room>,
    tag: String,
}

impl Drop for Unwrapping {
    fn drop(&mut self) {
        let mut all = self.room.unwrapping.lock().unwrap();
        if let Some(at) = all.iter().position(|t| *t == self.tag) {
            all.swap_remove(at);
        }
    }
}

/// Closes a stranger's connection if checking them is cut short. It gives no reason, because a slow
/// friend should try again.
struct Close<'a>(&'a Connection);

impl Drop for Close<'_> {
    fn drop(&mut self) {
        self.0.close(VarInt::from_u32(0), b"");
    }
}

/// A viewer's place in the room, given up on drop.
struct Seat<'a> {
    room: &'a Room,
    viewer: Viewer,
}

impl Seat<'_> {
    fn want(&self, rate: u64, full: bool) {
        let mut members = self.room.members.lock().unwrap();
        if let Some(member) = members.iter_mut().find(|m| m.id == self.viewer.id) {
            member.want = Some(rate);
            if full {
                member.full = Some(Instant::now());
            }
        }
        self.room.settle(&members);
    }

    fn held_back(&self, by_the_link: bool) {
        if let Some(member) = self.room.members.lock().unwrap().iter_mut().find(|m| m.id == self.viewer.id) {
            member.held_back = by_the_link;
        }
    }
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        let mut members = self.room.members.lock().unwrap();
        members.retain(|m| m.id != self.viewer.id);
        self.room.settle(&members);
    }
}

/// Frames on their way to one viewer.
#[derive(Default)]
struct Line {
    under_way: VecDeque<UnderWay>,
    arrivals: JoinSet<u32>,
    /// The last frame sent, while the viewer can still build on it.
    last: Option<u32>,
    /// The highest number that a viewer has seen, and what to add to those of the frames. Each thing counts its own, and
    /// viewers take only what comes later.
    highest: Option<u32>,
    ahead: u32,
    /// The last keyframe's size, and when it was sent.
    key: Option<(usize, Instant)>,
}

struct UnderWay {
    size: usize,
    number: u32,
    since: Instant,
    stream: SendStream,
}

impl Line {
    /// Sends a frame if the viewer can use it. True when only a keyframe can help them.
    async fn send(&mut self, connection: &Connection, mut packet: Packet) -> Result<bool> {
        if packet.key {
            self.ahead = self.highest.map_or(0, |h| (h + 1).saturating_sub(packet.number));
        }
        (packet.number, packet.after) = (packet.number + self.ahead, packet.after + self.ahead);
        if !packet.key && self.last != Some(packet.after) {
            return Ok(true);
        }
        let (number, size) = (packet.number, packet.data.len());
        if packet.key {
            self.key = Some((size, Instant::now()));
        }
        let writing = async {
            let mut stream = connection.open_uni().await?;
            // Older frames go out first, instead of all at once.
            stream.set_incremental(false)?;
            stream.write_all_chunks(&mut [frame_header(&packet), packet.data]).await?;
            stream.finish()?;
            anyhow::Ok(stream)
        };
        // Only a viewer that stopped reading makes this wait.
        let stream = timeout(Duration::from_secs(2), writing).await.context("the viewer stopped reading")??;
        let arrived = stream.stopped();
        self.arrivals.spawn(async move {
            _ = arrived.await;
            number
        });
        self.under_way.push_back(UnderWay { size, number, since: Instant::now(), stream });
        (self.last, self.highest) = (Some(number), Some(number));
        Ok(false)
    }

    /// Age of the oldest frame, less the time that its size takes at this rate.
    fn overdue(&self, rate: u64) -> Duration {
        let Some(frame) = self.under_way.front() else { return Duration::ZERO };
        frame.since.elapsed().saturating_sub(Duration::from_secs_f64(frame.size as f64 * 8.0 / rate as f64))
    }

    /// How many bytes of frames have yet to arrive, sent or not.
    fn waiting(&self) -> u64 {
        self.under_way.iter().map(|f| f.size as u64).sum()
    }

    /// Whether a keyframe is still within the time that it may take at this rate.
    fn bursting(&self, rate: u64, rtt: Duration) -> bool {
        let Some((size, sent)) = self.key else { return false };
        let time = rtt + Duration::from_secs_f64(size as f64 * 8.0 * 1.5 / rate as f64);
        sent.elapsed() < time.min(Duration::from_secs(2))
    }

    /// Gives up on everything not yet delivered. The next frame has to be a keyframe.
    fn clear(&mut self) {
        for mut frame in self.under_way.drain(..) {
            _ = frame.stream.reset(VarInt::from_u32(0));
        }
        self.last = None;
    }
}

/// Opens a share on the network, under the identity that the code gives.
pub async fn open(net: &net::Net, room: &Arc<Room>, entry: Entry) -> Result<Endpoint> {
    ensure!(room.max_viewers > 0, Failure::NobodyExpected);
    let endpoint = net::endpoint_with(net, entry.secrets.host.clone(), 0, Some(room.servers.clone())).await?;
    let mut entries = room.entries.lock().unwrap();
    entries.retain(|e| !e.is_closed());
    entries.push(endpoint.clone());
    drop(entries);
    if matches!(net, net::Net::Internet { ports: true, .. }) {
        room.ports.lock().unwrap().spawn(router::keep_open(endpoint.clone()));
    }
    tokio::spawn(room.clone().serve(net.clone(), endpoint.clone(), entry.into()));
    Ok(endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::Coding;
    use crate::event::silent;
    use crate::friends::{tests::friend, today};
    use crate::watch::{self, Door, End, Shared};
    use iroh::{EndpointAddr, SecretKey};
    use std::net::Ipv4Addr;

    const CODE: &str = "abacus-abdomen-zoom-yam-zen";
    const FORMAT: Format = Format { width: 1280, height: 720, fps: 120, bitrate: 20_000_000 };

    struct Rig {
        room: Arc<Room>,
        host: Endpoint,
        viewer: Endpoint,
        secrets: Secrets,
    }

    impl Rig {
        async fn new(max_viewers: usize) -> Self {
            Self::with(max_viewers, Guests::anyone(100)).await
        }

        async fn with(max_viewers: usize, guests: Guests) -> Self {
            let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
            let room = Room::new(FORMAT, max_viewers, false, guests);
            let host = open(&net, &room, Entry::code(Secrets::derive(CODE))).await.unwrap();
            let viewer = net::endpoint(&net, SecretKey::generate()).await.unwrap();
            Self { room, host, viewer, secrets: Secrets::derive(CODE) }
        }

        fn address(&self) -> EndpointAddr {
            EndpointAddr::new(self.host.id()).with_ip_addr(self.host.bound_sockets()[0])
        }

        async fn door(&self, code: &str, av1: bool) -> Door {
            let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
            Door::new(net, self.address(), Secrets::derive(code), av1, SecretKey::generate()).await.unwrap()
        }

        /// Waits for the question, and answers it once it could have been read.
        async fn answer(&self, yes: bool) {
            let question = loop {
                if let Some(question) = self.room.guests.question() {
                    break question;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            };
            tokio::time::sleep(Duration::from_millis(600)).await;
            _ = self.room.guests.answer(question.id, yes);
        }

        /// Frames are for viewers whose route has settled.
        async fn settled(&self) {
            while self.room.members.lock().unwrap().iter().any(|m| m.want.is_none()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        /// Dials the real host without going through `join`.
        async fn stranger(&self) -> Connection {
            self.viewer.connect(self.address(), net::ALPN).await.unwrap()
        }
    }

    fn packet(number: u32, key: bool) -> Packet {
        let data = vec![number as u8; 5_000].into();
        Packet {
            number,
            after: number.saturating_sub(1),
            key,
            coding: Coding::Hevc,
            paused: false,
            away: false,
            full: false,
            size: (1280, 720),
            made: 0,
            arrived: 0,
            data,
        }
    }

    /// Fails if the host sent a single stream or datagram before hanging up.
    async fn got_nothing(connection: &Connection) {
        tokio::select! {
            r = connection.accept_uni() => assert!(r.is_err(), "the host sent video"),
            r = connection.accept_bi() => assert!(r.is_err(), "the host opened a stream"),
            r = connection.read_datagram() => assert!(r.is_err(), "the host sent a datagram"),
        }
        assert!(connection.close_reason().is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn viewers_get_every_frame_in_order() {
        let rig = Rig::new(2).await;
        let (mut doors, mut sessions) = (Vec::new(), Vec::new());
        for _ in 0..2 {
            let door = rig.door(CODE, false).await;
            sessions.push(door.join().await.unwrap());
            doors.push(door);
        }
        let extra = rig.door(CODE, false).await.join().await.map(|_| ()).unwrap_err();
        assert_eq!(extra.downcast_ref(), Some(&Bye::Full));

        rig.settled().await;
        rig.room.send_sound(0, Bytes::from_static(b"sound"));
        for session in &sessions {
            assert_eq!(session.connection.read_datagram().await.unwrap(), &b"sound"[..]);
        }
        let mut watching = Vec::new();
        for mut session in sessions {
            let (frames, received) = std::sync::mpsc::channel();
            watching.push((
                tokio::spawn(async move { watch::receive(&mut session, &frames, &Shared::new(false, silent())).await }),
                received,
            ));
        }
        for number in 0..60 {
            rig.room.send(0, &packet(number, number == 0));
            tokio::time::sleep(Duration::from_millis(8)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        rig.room.close();
        for (end, received) in watching {
            assert_eq!(end.await.unwrap(), End::Told(Bye::Ended));
            let got: Vec<Packet> = received.iter().collect();
            assert_eq!(got.iter().map(|p| p.number).collect::<Vec<_>>(), (0..60).collect::<Vec<_>>());
            assert!(got.iter().all(|p| p.data == packet(p.number, false).data));
        }
    }

    /// Someone who watches, with what they got.
    struct Seer {
        shared: Shared,
        offers: std::sync::mpsc::Receiver<Offer>,
        frames: std::sync::mpsc::Receiver<Packet>,
        offer: Offer,
    }

    impl Seer {
        async fn new(rig: &Rig) -> Self {
            let mut session = rig.door(CODE, false).await.join().await.unwrap();
            let ((tell, offers), (give, frames)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
            let tell = Mutex::new(tell);
            let tell = Arc::new(move |event| {
                if let Event::Offered(offer) = event {
                    _ = tell.lock().unwrap().send(offer);
                }
            });
            let shared = Shared::new(false, tell);
            tokio::spawn({
                let shared = shared.clone();
                async move { watch::receive(&mut session, &give, &shared).await }
            });
            rig.settled().await;
            Self { shared, offers, frames, offer: Offer::default() }
        }

        /// What they know once it has got through.
        fn told(&mut self) -> &Offer {
            self.offer = self.offers.try_iter().last().unwrap_or(std::mem::take(&mut self.offer));
            &self.offer
        }

        /// From which place the frames came since the last time. Their sizes tell.
        fn saw(&self) -> Vec<u32> {
            let mut seen: Vec<_> = self.frames.try_iter().map(|p| p.size.0).collect();
            seen.dedup();
            seen
        }
    }

    impl Rig {
        /// Sends some frames from both places, and with a keyframe wherever one is wanted.
        async fn play(&self) {
            tokio::time::sleep(Duration::from_millis(100)).await;
            for step in 0..12 {
                for place in 0..2 {
                    // Each one counts from somewhere else.
                    let number = self.room.count.fetch_add(1, Relaxed) as u32 + [5000, 0][place];
                    let key = self.room.orders[place].key.swap(false, Relaxed) || step == 0;
                    let size = (place as u32, 720);
                    self.room.send(place, &Packet { size, after: number.saturating_sub(2), ..packet(number, key) });
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }

        fn sees(&self) -> Vec<(usize, bool)> {
            self.room.watchers().iter().map(|w| (w.sees, w.picked)).collect()
        }

        fn watched(&self) -> [bool; 2] {
            self.room.orders.each_ref().map(|o| o.watched.load(Relaxed))
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn whoever_minimises_gets_no_pictures_and_others_all() {
        let rig = Rig::new(2).await;
        rig.room.put(0, "Glider".into());
        let (tom, anna) = (Seer::new(&rig).await, Seer::new(&rig).await);
        let unseen = || rig.room.orders[0].unseen.load(Relaxed);
        rig.play().await;
        assert_eq!((tom.frames.try_iter().count(), anna.frames.try_iter().count()), (12, 12));
        tom.shared.hide(true);
        rig.play().await;
        assert_eq!((tom.frames.try_iter().count(), anna.frames.try_iter().count(), unseen()), (0, 12, false));
        anna.shared.hide(true);
        rig.play().await;
        assert_eq!((tom.frames.try_iter().count(), anna.frames.try_iter().count(), unseen()), (0, 0, true));
        // Of a pause they get the first picture, or they would not know why nothing comes.
        rig.room.pausing.pause();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!unseen());
        rig.room.send(0, &Packet { paused: true, ..packet(9000, true) });
        rig.room.send(0, &Packet { paused: true, ..packet(9001, false) });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!((tom.frames.try_iter().count(), anna.frames.try_iter().count(), unseen()), (1, 1, true));
        assert_eq!(tom.shared.board.rest(), Rest::ByHand);
        rig.room.pausing.pause();
        rig.room.send(0, &packet(9002, true));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!((tom.frames.try_iter().count(), anna.frames.try_iter().count(), unseen()), (1, 1, true));
        assert_eq!(tom.shared.board.rest(), Rest::None);
        // It begins with a keyframe.
        rig.room.count.fetch_add(10_000, Relaxed);
        tom.shared.hide(false);
        rig.play().await;
        let got: Vec<_> = tom.frames.try_iter().collect();
        assert_eq!((got.len(), got[0].key, anna.frames.try_iter().count(), unseen()), (12, true, 0, false));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_minimised_viewer_holds_nobody_back() {
        let rig = Rig::new(2).await;
        rig.room.put(0, "Glider".into());
        let _both = (Seer::new(&rig).await, Seer::new(&rig).await);
        let rate = || rig.room.orders[0].bitrate.load(Relaxed);
        let (toms, annas) = {
            let members = rig.room.members.lock().unwrap();
            (members[0].id, members[1].id)
        };
        let want = |id, want| {
            rig.room.members.lock().unwrap().iter_mut().find(|m| m.id == id).unwrap().want = Some(want);
        };
        // Tom's link takes less than Anna's.
        want(toms, 4_000_000);
        want(annas, 20_000_000);
        rig.room.hide(toms, true);
        assert_eq!(rate(), 20_000_000);
        rig.room.hide(annas, true);
        assert_eq!(rate(), 4_000_000);
        rig.room.hide(annas, false);
        assert_eq!(rate(), 20_000_000);
        rig.room.hide(toms, false);
        assert_eq!(rate(), 4_000_000);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn whoever_comes_back_minimised_gets_one_picture_and_the_sound() {
        let rig = Rig::new(1).await;
        rig.room.put(0, "Glider".into());
        let mut session = rig.door(CODE, false).await.join().await.unwrap();
        let (give, frames) = std::sync::mpsc::channel();
        let shared = Shared::new(false, silent());
        shared.hide(true);
        tokio::spawn({
            let shared = shared.clone();
            async move { watch::receive(&mut session, &give, &shared).await }
        });
        rig.settled().await;
        assert!(!rig.room.orders[0].unseen.load(Relaxed));
        rig.play().await;
        // The first one says whether it is paused.
        assert_eq!((frames.try_iter().count(), rig.room.orders[0].unseen.load(Relaxed)), (1, true));
        assert!(rig.room.orders[0].sound().is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn everyone_sees_what_is_shown_and_only_what_they_picked_otherwise() {
        let rig = Rig::new(4).await;
        rig.room.put(0, "Glider".into());
        let (mut tom, mut anna) = (Seer::new(&rig).await, Seer::new(&rig).await);
        rig.play().await;
        assert_eq!((tom.saw(), anna.saw()), (vec![0], vec![0]));
        // With one thing there is nothing to say, and nothing to swap.
        assert!(rig.room.swap().is_none() && *tom.told() == Offer::default());

        // The other one is not made while nobody sees it, and they do not learn that it is there.
        rig.room.put(1, "Browser".into());
        rig.play().await;
        assert_eq!((tom.saw(), rig.watched()), (vec![0], [true, false]));
        assert_eq!(*tom.told(), Offer::default());
        // Choosing is off, so nothing comes of it.
        tom.shared.choose(Some(1));
        rig.play().await;
        assert_eq!((tom.saw(), rig.sees()), (vec![0], vec![(0, false); 2]));

        assert_eq!(anna.saw(), [0]);
        assert_eq!(rig.room.swap().unwrap(), "Browser");
        rig.play().await;
        assert_eq!((tom.saw(), anna.saw(), rig.watched()), (vec![1], vec![1], [false, true]));
        assert_eq!((tom.told().names.clone(), tom.offer.shown), ([None, Some("Browser".into())], 1));

        // Now they may. The sound goes with the picture.
        rig.room.let_choose(true);
        rig.play().await;
        assert!(tom.told().is_open());
        anna.shared.choose(Some(0));
        rig.play().await;
        anna.saw();
        rig.play().await;
        assert_eq!((tom.saw(), anna.saw(), rig.watched()), (vec![1], vec![0], [true, true]));
        assert_eq!((anna.told().pick, rig.sees()), (Some(0), vec![(1, false), (0, true)]));
        // Swapping does not move whoever picked.
        rig.room.swap().unwrap();
        rig.room.swap().unwrap();
        rig.play().await;
        assert_eq!((tom.saw(), anna.saw()), (vec![1], vec![0]));
        // They can go back to following.
        anna.shared.choose(None);
        rig.play().await;
        anna.saw();
        rig.play().await;
        assert_eq!((anna.saw(), rig.watched()), (vec![1], [false, true]));

        // Switched off, everybody sees the same at once.
        anna.shared.choose(Some(0));
        rig.play().await;
        assert_eq!(rig.sees(), [(1, false), (0, true)]);
        rig.room.let_choose(false);
        assert_eq!((rig.sees(), rig.watched()), (vec![(1, false); 2], [false, true]));
        rig.play().await;
        assert!(!anna.told().is_open());
        assert_eq!(anna.offer.names[0], None);

        // What is on show closes, and the other one takes over. It goes on even if it is the last one.
        rig.room.let_choose(true);
        anna.shared.choose(Some(1));
        rig.play().await;
        tom.saw();
        assert_eq!(rig.room.clear(1).unwrap(), ("Browser".into(), Some(("Glider".into(), true))));
        rig.play().await;
        assert_eq!((tom.saw(), rig.sees()), (vec![0], vec![(0, false); 2]));
        assert_eq!(rig.room.clear(0).unwrap(), ("Glider".into(), None));
        assert!(rig.room.clear(0).is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sound_goes_only_to_those_who_see_what_it_belongs_to() {
        let rig = Rig::new(2).await;
        rig.room.put(0, "Glider".into());
        rig.room.put(1, "Browser".into());
        let session = rig.door(CODE, false).await.join().await.unwrap();
        rig.settled().await;
        rig.room.send_sound(1, Bytes::from_static(b"secret"));
        rig.room.send_sound(0, Bytes::from_static(b"glider"));
        assert_eq!(session.connection.read_datagram().await.unwrap(), &b"glider"[..]);
        rig.room.swap().unwrap();
        rig.room.send_sound(0, Bytes::from_static(b"old"));
        rig.room.send_sound(1, Bytes::from_static(b"browser"));
        assert_eq!(session.connection.read_datagram().await.unwrap(), &b"browser"[..]);
        assert!(rig.room.orders[0].sound().is_none() && rig.room.orders[1].sound().is_some());
    }

    /// A soundboard, with what each viewer is told about it.
    struct Listener {
        shared: Shared,
        heard: std::sync::mpsc::Receiver<Event>,
        viewer: u64,
        _frames: std::sync::mpsc::Receiver<Packet>,
    }

    impl Listener {
        /// Comes with the code, or as this friend.
        async fn new(rig: &Rig, friend: Option<&Friend>) -> Self {
            let pairs = friend.map(|f| [f.known(false)].into());
            let mut session = rig.door(CODE, false).await.paired(pairs).join().await.unwrap();
            let ((tell, heard), (give, frames)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
            let tell = Mutex::new(tell);
            let shared = Shared::new(false, Arc::new(move |event| _ = tell.lock().unwrap().send(event)));
            tokio::spawn({
                let shared = shared.clone();
                async move { watch::receive(&mut session, &give, &shared).await }
            });
            rig.settled().await;
            let viewer = rig.room.members.lock().unwrap().last().unwrap().id;
            Self { shared, heard, viewer, _frames: frames }
        }

        /// Waits until exactly this has come about sounds since the last time.
        async fn hears(&self, expected: &[&str]) {
            let mut news = Vec::new();
            let all = async {
                while news.len() < expected.len() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    news.extend(self.news());
                }
            };
            _ = timeout(Duration::from_secs(9), all).await;
            if expected.is_empty() {
                tokio::time::sleep(Duration::from_millis(250)).await;
                news.extend(self.news());
            }
            assert_eq!(news, expected);
        }

        fn news(&self) -> Vec<String> {
            let words = |event| match event {
                Event::Buttons(b) => {
                    let all = b.all.iter().map(|b| format!("{}{}", b.label.name, if b.waits { "?" } else { "" }));
                    let can = [b.on, b.hears, b.plays, b.brings].map(|yes| if yes { "1" } else { "0" }).concat();
                    Some(format!("{can} {:?}", all.collect::<Vec<_>>()))
                }
                Event::Played(p) => Some(format!("{} by {:?}", p.label.name, p.by)),
                Event::Hushed => Some("hushed".into()),
                _ => None,
            };
            self.heard.try_iter().filter_map(words).collect()
        }
    }

    fn some_sounds() -> Sounds {
        let tone = |seconds: usize| Clip::new(&vec![[0.5; 2]; 48_000 * seconds]).unwrap();
        let own =
            |id, name: &str, seconds| crate::jukebox::Own { id, label: clip::Label::new(name, "📢"), clip: tone(seconds) };
        Sounds { on: true, friends_play: true, own: vec![own(1, "Long", 5), own(2, "Short", 1)], gifts: vec![], volume: 0 }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn everybody_hears_a_sound_and_who_played_it_until_it_is_cut_off() {
        let (tell, events) = std::sync::mpsc::channel();
        let tell = Mutex::new(tell);
        let rig = Rig::with(4, Guests::ask(4).telling(Arc::new(move |event| _ = tell.lock().unwrap().send(event)))).await;
        let friend = friend("anna");
        rig.room.recognise(std::slice::from_ref(&Friend { ask: false, ..friend.clone() }));
        rig.room.sounds(some_sounds());
        let theirs = Friend { first: !friend.first, ..friend.clone() };
        let anna = Listener::new(&rig, Some(&theirs)).await;
        let (ben, ()) = tokio::join!(Listener::new(&rig, None), rig.answer(true));
        anna.hears(&[r#"1111 ["Long", "Short"]"#]).await;
        // Ben has the code and nothing else.
        ben.hears(&["1100 []"]).await;
        ben.shared.play(1);
        ben.hears(&[]).await;

        anna.shared.play(1);
        anna.hears(&["Long by You"]).await;
        ben.hears(&["Long by Friend(\"anna\")"]).await;
        assert_eq!(rig.room.soundboard().now.unwrap().viewer, Some(anna.viewer));
        // Nothing else plays meanwhile, and Ben cannot end it.
        rig.room.play(None, 2);
        ben.shared.play(1);
        ben.hears(&[]).await;
        rig.room.let_play(Some(anna.viewer), false);
        anna.hears(&["1100 []", "hushed"]).await;
        ben.hears(&["hushed"]).await;
        assert!(rig.room.soundboard().now.is_none());

        // Only one of them hears the next one. It ends by itself.
        rig.room.let_hear(Some(anna.viewer), false);
        rig.room.play(None, 2);
        anna.hears(&["1000 []"]).await;
        ben.hears(&["Short by Host"]).await;
        let over = async {
            while rig.room.soundboard().now.is_some() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(Duration::from_secs(9), over).await.expect("it never ends");
        assert!(!rig.room.soundboard().wait.is_zero());
        anna.hears(&[]).await;

        // Off is off, at once.
        rig.room.let_play(Some(ben.viewer), true);
        ben.hears(&[r#"1110 ["Long", "Short"]"#]).await;
        ben.shared.play(1);
        ben.hears(&["Long by You"]).await;
        rig.room.sounds(Sounds { on: false, ..some_sounds() });
        ben.hears(&["0000 []", "hushed"]).await;
        ben.shared.play(1);
        rig.room.play(None, 1);
        ben.hears(&[]).await;
        assert!(rig.room.soundboard().now.is_none());
        // Whoever shares is told each time.
        let told = events.try_iter().filter(|e| matches!(e, Event::Played(_) | Event::Hushed)).count();
        assert_eq!(told, 6);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pause_ends_a_sound_and_none_begins_during_one() {
        let rig = Rig::new(1).await;
        rig.room.sounds(some_sounds());
        let ben = Listener::new(&rig, None).await;
        ben.hears(&["1100 []"]).await;
        rig.room.play(None, 1);
        ben.hears(&["Long by Host"]).await;
        rig.room.pausing.pause();
        ben.hears(&["hushed"]).await;
        rig.room.let_play(None, true);
        ben.hears(&[r#"1110 ["Long", "Short"]"#]).await;
        ben.shared.play(2);
        ben.hears(&[]).await;
        rig.room.pausing.pause();
        ben.shared.play(2);
        ben.hears(&["Short by You"]).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_paired_friends_can_bring_a_sound_and_somebody_has_to_allow_it() {
        let (tell, events) = std::sync::mpsc::channel();
        let tell = Mutex::new(tell);
        let tell = Arc::new(move |event| {
            if let Event::Brought(gift) = event {
                _ = tell.lock().unwrap().send(gift);
            }
        });
        let rig = Rig::with(4, Guests::anyone(100).telling(tell)).await;
        rig.room.sounds(some_sounds());
        let (label, clip) = (clip::Label::new("Door bell", "🔔"), some_sounds().own[1].clip.clone());
        let ben = Listener::new(&rig, None).await;
        rig.room.let_play(Some(ben.viewer), true);
        ben.shared.bring(&label, &clip);
        tokio::time::sleep(Duration::from_millis(250)).await;
        ben.news();
        assert!(events.try_recv().is_err());

        // Whoever is recognised as a friend later in the share is one from the next time they come.
        rig.room.members.lock().unwrap()[0].friend = Some(("ben".into(), "tag of ben".into()));
        rig.room.let_play(None, true);
        ben.hears(&[r#"1111 ["Long", "Short"]"#]).await;
        ben.shared.bring(&label, &clip);
        let gift = events.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!((gift.tag.as_str(), &gift.label, gift.clip.length()), ("tag of ben", &label, clip.length()));
        assert_eq!(gift.print, clip::print(&clip.to_bytes()));
        let with = |allowed| {
            let (friend, label, clip) = (gift.tag.clone(), gift.label.clone(), gift.clip.clone());
            Sounds { gifts: vec![crate::jukebox::Gift { id: 9, friend, label, clip, allowed }], ..some_sounds() }
        };
        rig.room.sounds(with(false));
        ben.hears(&[r#"1111 ["Door bell?", "Long", "Short"]"#]).await;
        ben.shared.play(9);
        ben.hears(&[]).await;
        rig.room.sounds(with(true));
        ben.hears(&[r#"1111 ["Door bell", "Long", "Short"]"#]).await;
        ben.shared.play(9);
        ben.hears(&["Door bell by You"]).await;
        rig.room.sounds(some_sounds());
        ben.hears(&[r#"1111 ["Long", "Short"]"#, "hushed"]).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_friend_cannot_keep_this_pc_busy_with_sounds() {
        let (tell, events) = std::sync::mpsc::channel();
        let tell = Mutex::new(tell);
        let tell = Arc::new(move |event| {
            if let Event::Brought(gift) = event {
                _ = tell.lock().unwrap().send(gift.label.name);
            }
        });
        let rig = Rig::with(4, Guests::anyone(100).telling(tell)).await;
        rig.room.sounds(some_sounds());
        let ben = Listener::new(&rig, None).await;
        rig.room.members.lock().unwrap()[0].friend = Some(("ben".into(), "tag of ben".into()));
        let clip = some_sounds().own[1].clip.clone();
        let gift = |name: &str| talk::write_gift(&clip::Label::new(name, "🔔"), &clip);
        // Two in a row arrive, and of a flood nothing else is even begun.
        (0..100).for_each(|n| rig.room.unwrap_gift(ben.viewer, gift(&n.to_string())));
        assert_eq!(rig.room.unwrapping.lock().unwrap().len(), 2);
        let mut names = [0; 2].map(|_| events.recv_timeout(Duration::from_secs(20)).unwrap());
        names.sort();
        assert_eq!(names, ["0", "1"]);
        while !rig.room.unwrapping.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(events.try_recv().is_err());
        rig.room.unwrap_gift(ben.viewer, gift("later"));
        assert_eq!(events.recv_timeout(Duration::from_secs(20)).unwrap(), "later");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_host_that_says_too_much_is_not_listened_to() {
        let rig = Rig::new(1).await;
        let mut session = rig.door(CODE, false).await.join().await.unwrap();
        let ((give, frames), told) = (std::sync::mpsc::channel(), Arc::new(AtomicUsize::new(0)));
        let shared = Shared::new(false, {
            let told = told.clone();
            Arc::new(move |event| _ = matches!(event, Event::Played(_)).then(|| told.fetch_add(1, Relaxed)))
        });
        tokio::spawn({
            let shared = shared.clone();
            async move { watch::receive(&mut session, &give, &shared).await }
        });
        rig.settled().await;
        let mouth = rig.room.members.lock().unwrap()[0].mouth.clone().unwrap();
        let said = talk::write_played(1, &Played { id: 1, label: Default::default(), by: By::Host, length: Duration::ZERO });
        let say = async |times: usize| {
            for _ in 0..times {
                (0..50).for_each(|_| mouth.say(talk::PLAYED, &said));
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        // Far more than an honest one says.
        say(6).await;
        assert_eq!(told.load(Relaxed), 300);
        say(40).await;
        let heard = told.load(Relaxed);
        assert!((500..=600).contains(&heard), "{heard}");
        // The picture goes on.
        rig.play().await;
        assert!(frames.try_iter().count() > 5);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_sound_ends_with_the_share() {
        let rig = Rig::new(1).await;
        rig.room.sounds(some_sounds());
        rig.room.play(None, 1);
        assert!(rig.room.soundboard().now.is_some());
        rig.room.end().await;
        assert!(rig.room.soundboard().now.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_pc_makes_fewer_pictures_of_what_fewer_friends_watch() {
        let (tell, events) = std::sync::mpsc::channel();
        let tell = Mutex::new(tell);
        let tell = Arc::new(move |event| {
            if let Event::Calmer(what) = event {
                _ = tell.lock().unwrap().send(what);
            }
        });
        let rig = Rig::with(4, Guests::anyone(100).telling(tell)).await;
        rig.room.put(0, "Glider".into());
        rig.room.put(1, "Browser".into());
        rig.room.let_choose(true);
        let watching = [Seer::new(&rig).await, Seer::new(&rig).await, Seer::new(&rig).await];
        let calm = || rig.room.orders.each_ref().map(|o| o.calm.load(Relaxed));
        watching[0].shared.choose(Some(1));
        rig.play().await;
        rig.room.weigh(true, false);
        assert_eq!((calm(), events.try_recv().ok()), ([false, false], None));
        rig.room.weigh(true, true);
        assert_eq!((calm(), events.recv().unwrap()), ([false, true], Some("Browser".into())));
        // It stays like that, also when more friends want it. Going back and forth would be worse.
        watching[1].shared.choose(Some(1));
        rig.play().await;
        rig.room.weigh(true, true);
        assert_eq!((calm(), events.try_recv().ok()), ([false, true], None));
        rig.room.weigh(false, false);
        assert_eq!((calm(), events.recv().unwrap()), ([false, false], None));
        rig.room.weigh(true, true);
        assert_eq!((calm(), events.recv().unwrap()), ([true, false], Some("Glider".into())));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn everyone_together_stays_below_the_upload_limit() {
        let rig = Rig::new(4).await;
        rig.room.limit_upload(Some(12_000_000));
        let (one, two) = (rig.door(CODE, false).await, rig.door(CODE, false).await);
        let _first = one.join().await.unwrap();
        rig.settled().await;
        assert_eq!(rig.room.part(), 12_000_000 * 19 / 20 - Quality::suits(12_000_000).cost());
        let second = two.join().await.unwrap();
        rig.settled().await;
        let each = rig.room.part();
        assert!(2 * (each + Quality::suits(each).cost()) < 12_000_000);
        assert!(rig.room.orders[0].bitrate.load(Relaxed) <= each);
        // So little that sound has to fit in as well.
        rig.room.limit_upload(Some(4_000_000));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(rig.room.orders[0].bitrate.load(Relaxed) < 2_000_000);
        assert!(rig.room.members.lock().unwrap().iter().all(|m| m.want.unwrap() < 2_000_000));
        second.connection.close(VarInt::from_u32(0), b"");
        rig.room.limit_upload(None);
        assert_eq!(rig.room.part(), u64::MAX);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn av1_only_while_everyone_can_decode_it() {
        let rig = Rig::new(4).await;
        let (can, cannot) = (rig.door(CODE, true).await, rig.door(CODE, false).await);
        let _first = can.join().await.unwrap();
        rig.settled().await;
        assert!(rig.room.orders[0].av1.load(Relaxed));
        let second = cannot.join().await.unwrap();
        rig.settled().await;
        assert!(!rig.room.orders[0].av1.load(Relaxed));
        second.connection.close(VarInt::from_u32(0), b"");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(rig.room.orders[0].av1.load(Relaxed));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn strangers_cannot_keep_friends_out() {
        let rig = Rig::new(1).await;
        // They go on coming, and never say anything.
        let flood = tokio::spawn({
            let (viewer, address) = (rig.viewer.clone(), rig.address());
            async move {
                let mut all = JoinSet::new();
                loop {
                    let (viewer, address) = (viewer.clone(), address.clone());
                    all.spawn(async move {
                        let connection = viewer.connect(address, net::ALPN).await;
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        drop(connection);
                    });
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        });
        tokio::time::sleep(Duration::from_secs(2)).await;
        // From elsewhere, and in one try. By now the host wants to see that they are really there.
        let elsewhere = Net::Loopback((Ipv4Addr::new(127, 0, 0, 2), 0).into());
        let door = Door::new(elsewhere, rig.address(), Secrets::derive(CODE), false, SecretKey::generate()).await.unwrap();
        let joined = timeout(Duration::from_secs(3), door.join()).await;
        flood.abort();
        joined.expect("they waited in vain").unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn friends_who_never_come_in_cannot_pile_up() {
        let rig = Rig::new(1).await;
        let door = rig.door(CODE, true).await;
        let mut held = Vec::new();
        for _ in 0..2 + SPARE {
            let connection = door.endpoint.connect(rig.address(), net::ALPN).await.unwrap();
            let talk = door.knock(&connection).await.unwrap();
            held.push((connection, talk));
        }
        while rig.room.friends.available_permits() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let one_more = door.endpoint.connect(rig.address(), net::ALPN).await.unwrap();
        let _talk = door.knock(&one_more).await.unwrap();
        one_more.closed().await;
        assert_eq!(Bye::from(&one_more), Some(Bye::Full));
        // Their places are free again once they leave.
        held.clear();
        while rig.room.friends.available_permits() < 2 + SPARE {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nothing_is_sent_before_the_host_says_yes() {
        let rig = Rig::with(4, Guests::ask(4)).await;
        let door = rig.door(CODE, false).await;
        let connection = door.endpoint.connect(rig.address(), net::ALPN).await.unwrap();
        let (mut say, mut hear) = door.knock(&connection).await.unwrap();
        say.write_all(&[net::COME_IN[0]]).await.unwrap();
        let mut word = [0];
        hear.read_exact(&mut word).await.unwrap();
        assert_eq!(word, [net::WAIT]);
        while rig.room.guests.question().is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        rig.room.send(0, &packet(1, true));
        rig.room.send_sound(0, Bytes::from_static(b"sound"));
        assert!(rig.room.members.lock().unwrap().is_empty() && !rig.room.orders[0].watched.load(Relaxed));
        tokio::select! {
            _ = connection.accept_uni() => panic!("got a picture"),
            _ = connection.read_datagram() => panic!("got sound"),
            _ = hear.read_exact(&mut word) => panic!("got details"),
            _ = tokio::time::sleep(Duration::from_millis(300)) => {}
        }
        rig.answer(true).await;
        hear.read_exact(&mut word).await.unwrap();
        assert_eq!(word, [net::ENTER]);
        let mut welcome = [0; Welcome::SIZE];
        hear.read_exact(&mut welcome).await.unwrap();
        assert_eq!(Welcome::from_bytes(welcome).unwrap().width, FORMAT.width);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn whoever_was_let_in_comes_back_without_a_question() {
        let rig = Rig::with(1, Guests::ask(4)).await;
        let door = rig.door(CODE, false).await;
        let (first, _) = tokio::join!(door.join(), rig.answer(true));
        first.unwrap().connection.close(VarInt::from_u32(0), b"");
        let again = timeout(Duration::from_secs(5), door.persist(Duration::from_secs(5))).await.unwrap().unwrap();
        assert_eq!(again.welcome.width, FORMAT.width);
        // Without waiting for the old connection to time out, and without taking a second seat.
        let more = timeout(Duration::from_secs(5), door.join()).await.unwrap().unwrap();
        again.connection.closed().await;
        assert_eq!(Bye::from(&again.connection), Some(Bye::Again));
        rig.settled().await;
        assert_eq!(rig.room.members.lock().unwrap().len(), 1);
        assert!(more.connection.close_reason().is_none());
    }

    /// Opens a connection that the host has to be asked about, up to the number.
    async fn unknown(rig: &Rig, door: &Door) -> (Connection, (SendStream, RecvStream), (SendStream, RecvStream)) {
        let connection = door.endpoint.connect(rig.address(), net::ALPN).await.unwrap();
        let talk = door.prove(&connection).await.unwrap();
        let number = connection.open_bi().await.unwrap();
        (connection, talk, number)
    }

    async fn asked(rig: &Rig) -> String {
        loop {
            if let Some(question) = rig.room.guests.question() {
                return question.number;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn both_sides_show_the_same_number() {
        let rig = Rig::with(4, Guests::ask(4)).await;
        let mut numbers = Vec::new();
        for _ in 0..2 {
            let door = rig.door(CODE, false).await;
            let (connection, _talk, number) = unknown(&rig, &door).await;
            let nobody = silent();
            let (theirs, ours) = tokio::join!(asked(&rig), watch::introduce(&connection, number, &[], || (), &nobody));
            let ours = ours.unwrap();
            assert_eq!(theirs, ours);
            rig.answer(false).await;
            connection.closed().await;
            numbers.push(ours);
        }
        assert_ne!(numbers[0], numbers[1]);
    }

    /// Otherwise someone in between could look for a connection that happens to give the right number.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_number_costs_a_question_and_cannot_be_chosen() {
        let rig = Rig::with(4, Guests::ask(4)).await;
        let (one, two) = (rig.door(CODE, false).await, rig.door(CODE, false).await);
        let (_first, _talk, number) = unknown(&rig, &one).await;
        let first = one.endpoint.clone();
        let shown = tokio::spawn(async move { watch::introduce(&_first, number, &[], || (), &silent()).await });
        asked(&rig).await;
        shown.await.unwrap().unwrap();

        let (second, _talk, (mut say, mut hear)) = unknown(&rig, &two).await;
        say.write_all(&[net::NUMBER]).await.unwrap();
        let (mut promise, mut part) = ([0; 32], [0; 32]);
        hear.read_exact(&mut promise).await.unwrap();
        say.write_all(&[7; 32]).await.unwrap();
        // While the host is busy with someone else, the second part stays away.
        assert!(timeout(Duration::from_millis(1500), hear.read_exact(&mut part)).await.is_err());
        rig.answer(false).await;
        let who = asked(&rig).await;
        hear.read_exact(&mut part).await.unwrap();
        assert_eq!(code::commitment(&part), promise);
        assert!(who.ends_with(&code::number(&second, &part, &[7; 32]).unwrap()));
        drop(first);
    }

    /// Someone who takes only a part of what the host reveals could work out the rest.
    #[tokio::test(flavor = "multi_thread")]
    async fn nobody_can_hold_back_the_question() {
        let rig = Rig::with(4, Guests::ask(4)).await;
        // Room for the promise and one byte less than the host's part.
        let window = iroh::endpoint::QuicTransportConfig::builder().stream_receive_window(VarInt::from_u32(63)).build();
        let options = ConnectOptions::new().with_transport_config(window);
        let endpoint = net::endpoint(&loopback(), SecretKey::generate()).await.unwrap();
        let connection = endpoint.connect_with_opts(rig.address(), net::ALPN, options).await.unwrap().await.unwrap();
        let (mut talk, _hear) = connection.open_bi().await.unwrap();
        talk.write_all(&rig.secrets.proof(&connection).unwrap()).await.unwrap();
        let (mut say, _hear) = connection.open_bi().await.unwrap();
        say.write_all(&[net::NUMBER]).await.unwrap();
        say.write_all(&[7; 32]).await.unwrap();
        timeout(Duration::from_secs(3), asked(&rig)).await.expect("the question has to show");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_host_that_changes_its_part_of_the_number_is_left() {
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let fake = net::endpoint(&net, SecretKey::generate()).await.unwrap();
        let viewer = net::endpoint(&net, SecretKey::generate()).await.unwrap();
        let address = EndpointAddr::new(fake.id()).with_ip_addr(fake.bound_sockets()[0]);
        let mut config = fake.create_server_config_builder(vec![net::ALPN.to_vec()]);
        config = config.set_transport_config(net::transport(Flow::new(1_000_000), true));
        let host = async {
            let connection = fake.accept().await.unwrap().accept_with(Arc::new(config.build())).unwrap().await.unwrap();
            let (mut say, mut hear) = connection.accept_bi().await.unwrap();
            say.write_all(&code::commitment(&[1; 32])).await.unwrap();
            hear.read_exact(&mut [0; 33]).await.unwrap();
            say.write_all(&[2; 32]).await.unwrap();
            connection.closed().await;
        };
        let friend = async {
            let connection = viewer.connect(address, net::ALPN).await.unwrap();
            let number = connection.open_bi().await.unwrap();
            assert!(watch::introduce(&connection, number, &[], || (), &silent()).await.is_err());
            assert!(connection.close_reason().is_some());
        };
        timeout(Duration::from_secs(10), async { tokio::join!(host, friend) }).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn refused_people_take_no_places() {
        let rig = Rig::with(1, Guests::ask(1)).await;
        let bad = rig.door(CODE, false).await;
        let (refused, _) = tokio::join!(bad.join(), rig.answer(false));
        assert_eq!(refused.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        for _ in 0..3 {
            // They prove the code, and then only stay.
            let (connection, _talk, (mut say, _hear)) = unknown(&rig, &bad).await;
            say.write_all(&[net::NUMBER]).await.unwrap();
            timeout(Duration::from_secs(2), connection.closed()).await.unwrap();
            assert_eq!(Bye::from(&connection), Some(Bye::Refused));
        }
        // Someone undecided cannot take the places of friends either.
        let (_connection, _talk, (mut say, mut hear)) = unknown(&rig, &rig.door(CODE, false).await).await;
        say.write_all(&[net::NUMBER]).await.unwrap();
        hear.read_exact(&mut [0; 32]).await.unwrap();
        assert_eq!(rig.room.friends.available_permits(), 2 + SPARE);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_used_up_code_still_lets_friends_come_back() {
        let rig = Rig::with(1, Guests::ask(1)).await;
        let net = || Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        // As when the friend closes the program and starts it again.
        let door = || Door::new(net(), rig.address(), Secrets::derive(CODE), false, rig.secrets.viewer(b"their PC"));
        let first = door().await.unwrap();
        let (session, _) = tokio::join!(first.join(), rig.answer(true));
        drop(session.unwrap());
        first.close().await;
        let second = door().await.unwrap();
        let session = timeout(Duration::from_secs(10), second.persist(Duration::from_secs(10))).await.unwrap().unwrap();
        drop(session);
        // Even with a free seat, nobody else gets in, and the host is not asked.
        let other = rig.door(CODE, false).await;
        assert_eq!(other.persist(Duration::from_secs(5)).await.err().unwrap().downcast_ref(), Some(&Bye::Used));
        assert!(rig.room.guests.question().is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_sound_during_a_pause() {
        let rig = Rig::new(1).await;
        let session = rig.door(CODE, false).await.join().await.unwrap();
        rig.settled().await;
        assert!(rig.room.orders[0].sound().is_some());
        rig.room.pausing.pause();
        assert!(rig.room.orders[0].sound().is_none());
        rig.room.send_sound(0, Bytes::from_static(b"secret"));
        rig.room.pausing.pause();
        rig.room.send_sound(0, Bytes::from_static(b"fine"));
        assert_eq!(session.connection.read_datagram().await.unwrap(), &b"fine"[..]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_no_is_final_and_silence_is_not_a_yes() {
        let rig = Rig::with(4, Guests::ask_first(4, Duration::from_secs(2))).await;
        let door = rig.door(CODE, false).await;
        let (refused, _) = tokio::join!(door.persist(Duration::from_secs(20)), rig.answer(false));
        assert_eq!(refused.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        let again = timeout(Duration::from_secs(1), door.persist(Duration::from_secs(20))).await.unwrap();
        assert_eq!(again.err().unwrap().downcast_ref(), Some(&Bye::Refused));

        let other = rig.door(CODE, false).await;
        let ignored = timeout(Duration::from_secs(5), other.persist(Duration::from_secs(20))).await.unwrap();
        assert_eq!(ignored.err().unwrap().downcast_ref(), Some(&Bye::Unanswered));
        assert!(rig.room.members.lock().unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_yes_also_counts_when_the_host_calls_back() {
        let rig = Rig::with(1, Guests::ask(4)).await;
        let door = rig.door(CODE, false).await;
        let first = door.endpoint.connect(rig.address(), net::ALPN).await.unwrap();
        let _talk = door.knock(&first).await.unwrap();
        let second = door.called_back(&first, Instant::now()).await.unwrap();
        let talk = door.prove(&second).await.unwrap();
        let (session, _) = tokio::join!(door.come_in(second, talk), rig.answer(true));
        assert_eq!(session.unwrap().welcome.width, FORMAT.width);
        assert_eq!(rig.room.members.lock().unwrap().len(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_host_calls_back() {
        let rig = Rig::new(1).await;
        let door = rig.door(CODE, true).await;
        let first = door.endpoint.connect(rig.address(), net::ALPN).await.unwrap();
        let _talk = door.knock(&first).await.unwrap();
        let second = door.called_back(&first, Instant::now()).await.unwrap();
        let session = door.come_in(second.clone(), door.prove(&second).await.unwrap()).await.unwrap();
        assert_eq!(session.welcome.width, FORMAT.width);
        // Only one of the two takes a seat, and leaving the other does not end the share.
        first.close(VarInt::from_u32(0), b"");
        rig.settled().await;
        assert!(rig.room.orders[0].av1.load(Relaxed));
        rig.room.send_sound(0, Bytes::from_static(b"sound"));
        assert_eq!(session.connection.read_datagram().await.unwrap(), &b"sound"[..]);
    }

    /// A share for one paired friend.
    async fn paired(friend: &Friend, room: &Arc<Room>) -> (EndpointAddr, PublicKey) {
        let entry = Entry::friend(friend, today());
        let (guest, _) = entry.guest().unwrap();
        let host = open(&loopback(), room, entry).await.unwrap();
        (EndpointAddr::new(host.id()).with_ip_addr(host.bound_sockets()[0]), guest)
    }

    fn loopback() -> Net {
        Net::Loopback((Ipv4Addr::LOCALHOST, 0).into())
    }

    /// As the PC of that friend.
    async fn paired_door(ours: &Friend, host: &EndpointAddr) -> Door {
        let theirs = Friend { first: !ours.first, ..ours.clone() };
        let secrets = theirs.secrets(false, today());
        Door::new(loopback(), host.clone(), secrets, false, SecretKey::generate()).await.unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_paired_friends_get_in_without_a_code() {
        let (anna, ben) = (friend("anna"), friend("ben"));
        // Nobody could answer a question here.
        let room = Room::new(FORMAT, 2, false, Guests::ask(2));
        let (at_anna, _) = paired(&anna, &room).await;
        let (at_ben, _) = paired(&ben, &room).await;
        let session = paired_door(&anna, &at_anna).await.join().await.unwrap();
        assert_eq!(session.welcome.width, FORMAT.width);
        let ben_door = paired_door(&ben, &at_ben).await;
        let _ben = ben_door.join().await.unwrap();
        // Ben cannot come in as Anna, and Anna cannot use what she had yesterday.
        assert!(paired_door(&ben, &at_anna).await.join().await.is_err());
        let old = anna.secrets(true, today() - 1);
        let old = Door::new(loopback(), at_anna.clone(), old, false, SecretKey::generate()).await.unwrap();
        assert_eq!(old.join().await.err().unwrap().downcast_ref(), Some(&Bye::WrongCode));
        // Anna again, with a new identity, still has only one seat.
        let again = paired_door(&anna, &at_anna).await;
        let _again = again.join().await.unwrap();
        session.connection.closed().await;
        assert_eq!(Bye::from(&session.connection), Some(Bye::Again));
        assert_eq!(room.members.lock().unwrap().len(), 2);
        assert!(room.guests.question().is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn whoever_the_share_is_for_gets_in_without_a_question_and_nobody_else_does() {
        let (anna, ben) = (friend("anna"), friend("ben"));
        let room = Room::new(FORMAT, 2, false, Guests::ask(2));
        room.ask_about(Asks::Everyone);
        let (at_anna, id) = paired(&anna, &room).await;
        let (at_ben, _) = paired(&ben, &room).await;
        room.expect(id);
        let session = paired_door(&anna, &at_anna).await.join().await.unwrap();
        assert!(room.guests.question().is_none());
        let door = paired_door(&ben, &at_ben).await;
        let waits = tokio::spawn(async move { door.join().await.is_ok() });
        let asked = async {
            while room.guests.question().is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(Duration::from_secs(5), asked).await.expect("a question about Ben");
        waits.abort();
        // Removed is removed, also for them.
        room.remove(id);
        session.connection.closed().await;
        assert!(paired_door(&anna, &at_anna).await.join().await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_friend_cannot_take_the_places_of_the_others() {
        let (anna, ben) = (friend("anna"), friend("ben"));
        let room = Room::new(FORMAT, 2, false, Guests::ask(2));
        let (at_anna, _) = paired(&anna, &room).await;
        let (at_ben, _) = paired(&ben, &room).await;
        let door = paired_door(&anna, &at_anna).await;
        let mut held = Vec::new();
        let refused = loop {
            let connection = door.endpoint.connect(at_anna.clone(), net::ALPN).await.unwrap();
            let talk = door.knock(&connection).await.unwrap();
            if timeout(Duration::from_millis(100), connection.closed()).await.is_ok() {
                break Bye::from(&connection);
            }
            held.push((connection, talk));
        };
        assert_eq!((refused, held.len()), (Some(Bye::Full), TRIES_OF_A_FRIEND));
        let _ben = paired_door(&ben, &at_ben).await.join().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_removed_friend_is_thrown_out_and_stays_out() {
        let anna = friend("anna");
        let room = Room::new(FORMAT, 2, false, Guests::ask(2));
        let (host, guest) = paired(&anna, &room).await;
        let door = paired_door(&anna, &host).await;
        let session = door.join().await.unwrap();
        // They already asked to be called back, too.
        let waiting = door.endpoint.connect(host.clone(), net::ALPN).await.unwrap();
        let _talk = door.knock(&waiting).await.unwrap();
        let second = door.called_back(&waiting, Instant::now()).await.unwrap();
        let talk = door.prove(&second).await.unwrap();

        room.remove(guest);
        session.connection.closed().await;
        assert_eq!(Bye::from(&session.connection), Some(Bye::Refused));
        assert_eq!(door.come_in(second, talk).await.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        assert_eq!(door.join().await.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        assert!(room.members.lock().unwrap().is_empty());
    }

    /// The PC of that friend, or of anybody who is paired with these, with the code of a share.
    async fn with_code(rig: &Rig, ours: &[&Friend]) -> Door {
        let theirs = ours.iter().map(|f| Friend { first: !f.first, ..(*f).clone() }.known(false)).collect();
        rig.door(CODE, false).await.paired(Some(theirs))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_paired_friend_is_recognised_with_the_code_of_everybody() {
        let rig = Rig::with(2, Guests::ask(2)).await;
        let (anna, ben) = (friend("anna"), Friend { ask: true, ..friend("ben") });
        rig.room.recognise(&[ben.clone(), anna.clone()]);
        // Anna has other friends, whom we do not know.
        let others: Vec<_> = (0..20).map(|n| friend(&format!("other{n}"))).collect();
        let hers: Vec<_> = others.iter().chain([&anna]).collect();
        let first = with_code(&rig, &hers).await;
        let session = timeout(Duration::from_secs(5), first.join()).await.expect("nobody was to be asked").unwrap();
        let name = |n: usize| rig.room.watchers()[n].viewer.friend.clone();
        assert_eq!(name(0).as_deref(), Some("anna"));
        // Coming back takes no second place, also after everything on her PC was new.
        let again = with_code(&rig, &[&anna]).await;
        let _again = timeout(Duration::from_secs(5), again.join()).await.unwrap().unwrap();
        session.connection.closed().await;
        assert_eq!(rig.room.watchers().len(), 1);

        // Ben is asked about, but by his name.
        let bens = with_code(&rig, &[&ben]).await;
        let (session, question) = tokio::join!(bens.join(), decide(&rig.room, true));
        assert_eq!(question.friend.as_deref(), Some("ben"));
        assert_eq!((session.unwrap().welcome.width, name(1).as_deref()), (FORMAT.width, Some("ben")));
        // Both places are taken, whoever comes.
        let late = rig.door(CODE, false).await.join().await.err().unwrap();
        assert_eq!(late.downcast_ref(), Some(&Bye::Used));
    }

    /// With a name server that drops what is too much at once, a share for friends and a code was not found by anybody.
    #[tokio::test(flavor = "multi_thread")]
    async fn all_ways_in_ask_for_names_in_one_place() {
        let (names, asked) = crate::net::tests::nobody_knows();
        let mut room = Room::new(FORMAT, 2, false, Guests::ask(2));
        Arc::get_mut(&mut room).unwrap().servers = names;
        let net = Net::Internet { relay: None, ports: false };
        let ways = [Entry::friend(&friend("anna"), today()), Entry::code(Secrets::derive(CODE))];
        for (i, entry) in ways.into_iter().enumerate() {
            let endpoint = open(&net, &room, entry).await.unwrap();
            let name = format!("way-{i}.test");
            _ = endpoint.dns_resolver().unwrap().lookup_ipv4(name.clone(), Duration::from_secs(1)).await;
            assert!(asked.lock().unwrap().contains(&name), "{name} was asked for somewhere else");
            endpoint.close().await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn friends_need_no_code_while_others_come_with_it() {
        let (anna, ben, carl) = (friend("anna"), friend("ben"), friend("carl"));
        let rig = Rig::with(3, Guests::ask(3)).await;
        rig.room.recognise(&[anna.clone(), ben.clone()]);
        let (at_anna, id) = paired(&anna, &rig.room).await;
        let (at_ben, _) = paired(&ben, &rig.room).await;
        let session = paired_door(&anna, &at_anna).await.join().await.unwrap();
        // With the code as well, she is still one guest.
        let with_it = with_code(&rig, &[&anna]).await;
        let again = timeout(Duration::from_secs(5), with_it.join()).await.expect("nobody was to be asked").unwrap();
        session.connection.closed().await;
        assert_eq!((Bye::from(&session.connection), rig.room.watchers().len()), (Some(Bye::Again), 1));
        // Somebody else is asked about.
        let door = rig.door(CODE, false).await;
        let (guest, question) = tokio::join!(door.join(), decide(&rig.room, true));
        assert_eq!((guest.is_ok(), question.friend), (true, None));
        // Ben is the last one, and then it is over for everybody else, with the code or without.
        let _ben = paired_door(&ben, &at_ben).await.join().await.unwrap();
        assert_eq!(rig.room.watchers().len(), 3);
        let late = rig.door(CODE, false).await.join().await.err().unwrap();
        assert_eq!(late.downcast_ref(), Some(&Bye::Used));
        let (at_carl, _) = paired(&carl, &rig.room).await;
        let late = paired_door(&carl, &at_carl).await.join().await.err().unwrap();
        assert_eq!(late.downcast_ref(), Some(&Bye::Used));
        // Whoever is removed is removed from both ways in.
        rig.room.remove(id);
        again.connection.closed().await;
        assert!(paired_door(&anna, &at_anna).await.join().await.is_err());
        assert!(with_code(&rig, &[&anna]).await.join().await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn everybody_is_asked_about_if_that_is_wanted() {
        let anna = friend("anna");
        let rig = Rig::with(2, Guests::ask(2)).await;
        rig.room.recognise(std::slice::from_ref(&anna));
        rig.room.ask_about(Asks::Everyone);
        let door = with_code(&rig, &[&anna]).await;
        let (session, question) = tokio::join!(door.join(), decide(&rig.room, true));
        assert_eq!((session.is_ok(), question.friend.as_deref()), (true, Some("anna")));
        // The same without a code.
        let room = Room::new(FORMAT, 2, false, Guests::friends());
        room.ask_about(Asks::Everyone);
        let (host, _) = paired(&anna, &room).await;
        let door = paired_door(&anna, &host).await;
        let (session, question) = tokio::join!(door.join(), decide(&room, false));
        assert_eq!(session.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        assert_eq!(question.friend.as_deref(), Some("anna"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_paired_friend_is_asked_about_if_that_is_wanted_but_everybody_else_is() {
        let anna = Friend { ask: true, ..friend("anna") };
        let rig = Rig::with(2, Guests::ask(2)).await;
        rig.room.recognise(std::slice::from_ref(&anna));
        rig.room.ask_about(Asks::Nobody);
        let door = with_code(&rig, &[&anna]).await;
        let _anna = timeout(Duration::from_secs(5), door.join()).await.expect("nobody was to be asked").unwrap();
        let door = rig.door(CODE, false).await;
        let (session, question) = tokio::join!(door.join(), decide(&rig.room, true));
        assert_eq!((session.is_ok(), question.friend), (true, None));
        // The same without a code.
        let room = Room::new(FORMAT, 2, false, Guests::friends());
        room.ask_about(Asks::Nobody);
        let (host, _) = paired(&anna, &room).await;
        let door = paired_door(&anna, &host).await;
        timeout(Duration::from_secs(5), door.join()).await.expect("nobody was to be asked").unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nobody_else_passes_for_a_friend() {
        let anna = friend("anna");
        let rig = Rig::with(4, Guests::ask(4)).await;
        rig.room.recognise(std::slice::from_ref(&anna));
        let hers = [Friend { first: !anna.first, ..anna.clone() }.known(false)];
        // What she says somewhere else, where the one with the leaked code sits in between.
        let elsewhere = rig.stranger().await;
        let heard = code::introduction(&hers, &elsewhere).unwrap();
        let ours = [anna.known(false)];
        let door = rig.door(CODE, false).await;
        for what in 0..5 {
            let (connection, _talk, (mut say, _hear)) = unknown(&rig, &door).await;
            let pairs = match what {
                0 => heard.clone(),
                // Her proof for the other direction, as when she would hear what is said to her.
                1 => code::introduction(&ours, &connection).unwrap(),
                2 => code::introduction(&[friend("anna").known(false)], &connection).unwrap(),
                // More than anybody would say, and nothing.
                3 => vec![255; 9000],
                _ => vec![0],
            };
            // The host may hang up in the middle of it.
            _ = say.write_all(&[&[net::NUMBER_AND_PAIRS][..], &[7; 32], &pairs].concat()).await;
            if what < 3 {
                assert_eq!(decide(&rig.room, false).await.friend, None, "{what}");
            }
            timeout(Duration::from_secs(3), connection.closed()).await.expect("they are turned away");
            assert!(rig.room.watchers().is_empty(), "{what}");
            // The no was for that identity, and the next one is somebody else.
            rig.room.guests.forget_answers();
        }
        // On the connection it was made for, it is worth something.
        let door = with_code(&rig, &[&anna]).await;
        timeout(Duration::from_secs(5), door.join()).await.unwrap().unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_friend_who_was_removed_does_not_come_back_with_the_code() {
        let (anna, ben) = (friend("anna"), friend("ben"));
        let rig = Rig::with(4, Guests::ask(4)).await;
        rig.room.recognise(&[anna.clone(), ben.clone()]);
        let (hers, his) = (with_code(&rig, &[&anna]).await, with_code(&rig, &[&ben]).await);
        let (first, second) = (hers.join().await.unwrap(), his.join().await.unwrap());
        // For this share.
        let id = rig.room.watchers().iter().find(|w| w.viewer.friend.as_deref() == Some("anna")).unwrap().viewer.id;
        rig.room.remove_viewer(id);
        first.connection.closed().await;
        assert_eq!(hers.join().await.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        let anew = with_code(&rig, &[&anna]).await;
        assert_eq!(anew.join().await.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        assert!(second.connection.close_reason().is_none());
        // As a friend at all.
        rig.room.recognise(std::slice::from_ref(&anna));
        second.connection.closed().await;
        assert_eq!(Bye::from(&second.connection), Some(Bye::Refused));
        assert!(rig.room.watchers().is_empty() && rig.room.guests.question().is_none());
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        let waiting = async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(Duration::from_secs(5), waiting).await.unwrap_or_else(|_| panic!("waited in vain: {what}"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nobody_is_asked_about_somebody_who_was_just_forgotten() {
        let anna = Friend { ask: true, ..friend("anna") };
        let rig = Rig::with(4, Guests::ask(4)).await;
        rig.room.recognise(std::slice::from_ref(&anna));
        let door = with_code(&rig, &[&anna]).await;
        let joining = tokio::spawn(async move { door.join().await.is_ok() });
        until("the question", || rig.room.guests.question().is_some()).await;
        rig.room.recognise(&[]);
        until("the end of the question", || rig.room.guests.question().is_none()).await;
        assert!(!timeout(Duration::from_secs(5), joining).await.unwrap().unwrap() && rig.room.watchers().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn whoever_comes_in_the_moment_they_are_forgotten_has_to_go() {
        let anna = friend("anna");
        let rig = Rig::with(4, Guests::ask(4)).await;
        let connection = rig.stranger().await;
        let theirs = [Friend { first: !anna.first, ..anna.clone() }.known(false)];
        // Both ends of a connection prove the same. The number of blocks comes first.
        let pairs = code::introduction(&theirs, &connection).unwrap().split_off(1);
        let mut met = 0;
        for turn in 0..3_000 {
            let room = Room::new(FORMAT, 4, false, Guests::ask(4));
            room.recognise(std::slice::from_ref(&anna));
            let start = std::sync::Barrier::new(2);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    start.wait();
                    // Not always at the same moment.
                    (0..turn % 200).for_each(|_| std::hint::spin_loop());
                    room.meet(&connection, &pairs);
                });
                start.wait();
                room.recognise(&[]);
            });
            let known = room.met.lock().unwrap().values().next().map(|(id, ..)| *id);
            assert!(known.is_none_or(|id| room.is_removed(id)), "turn {turn}");
            met += known.is_some() as u32;
        }
        assert!(met > 0, "they never came in time");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_share_that_ends_while_somebody_joins_lets_nobody_in() {
        let anna = friend("anna");
        let room = Room::new(FORMAT, 2, false, Guests::friends());
        room.ask_about(Asks::Everyone);
        let (host, _) = paired(&anna, &room).await;
        let door = paired_door(&anna, &host).await;
        let joining = tokio::spawn(async move { door.join().await.is_ok() });
        until("the question", || room.guests.question().is_some() && !room.guests.too_quick()).await;
        let id = room.guests.question().unwrap().id;
        // The yes and the end come at the same time.
        _ = room.guests.answer(id, true);
        room.end().await;
        timeout(Duration::from_secs(5), joining).await.expect("they do not wait for ever").unwrap();
        until("the empty room", || room.watchers().is_empty() && room.guests.question().is_none()).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn whoever_gives_up_while_they_join_takes_the_question_along() {
        let anna = friend("anna");
        let room = Room::new(FORMAT, 2, false, Guests::friends());
        room.ask_about(Asks::Everyone);
        let (host, _) = paired(&anna, &room).await;
        let door = Arc::new(paired_door(&anna, &host).await);
        let joining = tokio::spawn({
            let door = door.clone();
            async move { door.join().await.is_ok() }
        });
        until("the question", || room.guests.question().is_some()).await;
        joining.abort();
        door.close().await;
        until("the end of the question", || room.guests.question().is_none()).await;
        assert!(room.watchers().is_empty());
    }

    /// Answers the question on the screen, once it can have been read.
    async fn decide(room: &Room, yes: bool) -> crate::event::Question {
        let question = loop {
            match room.guests.question().filter(|_| !room.guests.too_quick()) {
                Some(question) => break question,
                None => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        };
        room.guests.answer(question.id, yes).unwrap();
        question
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_friend_is_asked_about_each_time_if_that_is_wanted() {
        let (anna, ben) = (Friend { ask: true, ..friend("anna") }, friend("ben"));
        let room = Room::new(FORMAT, 2, false, Guests::friends());
        let (at_anna, _) = paired(&anna, &room).await;
        let (at_ben, _) = paired(&ben, &room).await;
        // More often than there are friends, because there is no code that could be used up.
        for _ in 0..3 {
            let door = paired_door(&anna, &at_anna).await;
            let (session, question) = tokio::join!(door.join(), decide(&room, true));
            let session = session.unwrap();
            assert_eq!(question.friend.as_deref(), Some("anna"));
            // Lost and back again: no second question.
            session.connection.close(VarInt::from_u32(0), b"");
            timeout(Duration::from_secs(3), door.join()).await.unwrap().unwrap();
            assert!(room.guests.question().is_none());
        }
        let _ben = paired_door(&ben, &at_ben).await.join().await.unwrap();
        // A no holds for the rest of the share, whatever they come as.
        let door = paired_door(&anna, &at_anna).await;
        let (refused, _) = tokio::join!(door.join(), decide(&room, false));
        assert_eq!(refused.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        let again = paired_door(&anna, &at_anna).await.join().await;
        assert_eq!(again.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        assert!(room.guests.question().is_none());
        assert_eq!(room.watchers().iter().map(|w| w.viewer.friend.as_deref()).collect::<Vec<_>>(), [Some("ben")]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_private_share_only_answers_its_own_network() {
        let near = private::Near { address: "127.0.0.1/32".parse().unwrap(), name: "test".into(), tailscale: false };
        let private = Net::Private([near].into());
        let room = Room::new(FORMAT, 4, false, Guests::anyone(4));
        let host = open(&private, &room, Entry::code(Secrets::derive(CODE))).await.unwrap();
        let address = EndpointAddr::new(host.id()).with_ip_addr(host.bound_sockets()[0]);
        let door =
            async |net| Door::new(net, address.clone(), Secrets::derive(CODE), false, SecretKey::generate()).await.unwrap();
        // The right code, but from another network.
        let outside = door(Net::Loopback((Ipv4Addr::new(127, 0, 0, 2), 0).into())).await;
        assert!(timeout(Duration::from_secs(3), outside.join()).await.is_err());
        let inside = door(private.clone()).await;
        let session = timeout(Duration::from_secs(3), inside.join()).await.unwrap().unwrap();
        assert_eq!(session.welcome.width, FORMAT.width);
        // It does not call back, wherever it is asked to.
        assert!(
            timeout(Duration::from_secs(3), inside.called_back(&session.connection, Instant::now()))
                .await
                .is_ok_and(|c| c.is_none())
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_private_share_over_tailscale_is_only_for_those_who_are_chosen() {
        /// A share in this network, and doors to it from two PCs there.
        async fn share(tailscale: bool) -> (Arc<Room>, [Door; 2]) {
            let near = private::Near { address: "127.0.0.1/8".parse().unwrap(), name: "test".into(), tailscale };
            let room = Room::new(FORMAT, 4, false, Guests::ask(4));
            let host = open(&Net::Private([near].into()), &room, Entry::code(Secrets::derive(CODE))).await.unwrap();
            let address = EndpointAddr::new(host.id()).with_ip_addr(host.bound_sockets()[0]);
            let door = async |last| {
                let net = Net::Loopback((Ipv4Addr::new(127, 0, 0, last), 0).into());
                Door::new(net, address.clone(), Secrets::derive(CODE), false, SecretKey::generate()).await.unwrap()
            };
            (room, [door(2).await, door(3).await])
        }
        let refused = |joined: Result<watch::Session>| joined.err().unwrap().downcast_ref().copied();
        let patience = Duration::from_secs(9);
        let (room, [anna, other]) = share(true).await;
        // Nobody gets in before Tailscale has answered. Whoever is early comes again by themselves.
        assert_eq!(refused(anna.join().await), Some(Bye::Busy));
        let chosen = async {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            assert!(room.guests.question().is_none());
            room.keep_out(Pcs::Only([Ipv4Addr::new(127, 0, 0, 2).into()].into()));
            decide(&room, true).await
        };
        let (session, _) = tokio::join!(anna.persist(patience), chosen);
        let session = session.unwrap();
        assert_eq!(room.watchers()[0].viewer.from, Some(Ipv4Addr::new(127, 0, 0, 2).into()));
        // Somebody there of whom we know nothing has no use for the code.
        assert_eq!(refused(timeout(Duration::from_secs(3), other.persist(patience)).await.unwrap()), Some(Bye::Refused));
        assert!(room.guests.question().is_none() && session.connection.close_reason().is_none());
        // For everyone means for them too.
        let (room, [_, other]) = share(true).await;
        room.keep_out(Pcs::All);
        let (session, _) = tokio::join!(other.join(), decide(&room, true));
        session.unwrap();
        // The choice is one of people in Tailscale, and not of those in the same house.
        let (room, [_, other]) = share(false).await;
        room.keep_out(Pcs::Only(Default::default()));
        let (session, _) = tokio::join!(other.join(), decide(&room, true));
        session.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn whoever_was_thrown_out_does_not_come_back_as_somebody_else() {
        let rig = Rig::with(4, Guests::anyone(9)).await;
        let (bad, good) = (rig.door(CODE, false).await, rig.door(CODE, false).await);
        let gone = bad.join().await.unwrap();
        let stays = good.join().await.unwrap();
        rig.settled().await;
        let id = rig.room.watchers()[0].viewer.id;
        rig.room.remove_viewer(id);
        gone.connection.closed().await;
        assert_eq!(bad.join().await.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        // Now the host decides about new ones.
        let anew = rig.door(CODE, false).await;
        let refused = timeout(Duration::from_secs(5), async { tokio::join!(anew.join(), decide(&rig.room, false)) }).await;
        assert_eq!(refused.expect("there is no question").0.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        let friend = rig.door(CODE, false).await;
        let (session, _) = tokio::join!(friend.join(), decide(&rig.room, true));
        session.unwrap();
        // Whoever was in before is not affected, also when their connection drops.
        assert!(stays.connection.close_reason().is_none());
        stays.connection.close(VarInt::from_u32(0), b"");
        timeout(Duration::from_secs(3), good.join()).await.unwrap().unwrap();
        assert!(rig.room.guests.question().is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_friend_is_recognised_also_where_everybody_gets_in() {
        let (anna, ben) = (friend("anna"), Friend { ask: true, ..friend("ben") });
        let rig = Rig::with(4, Guests::anyone(4)).await;
        rig.room.recognise(&[anna.clone(), ben.clone()]);
        let mut sessions = Vec::new();
        for ours in [&[&anna][..], &[&ben], &[&friend("cleo")], &[]] {
            // Nobody reads that they have to wait.
            let door = with_code(&rig, ours)
                .await
                .telling(Arc::new(|e| assert!(!matches!(e, Event::Waiting | Event::Announced { .. }))));
            sessions.push(timeout(Duration::from_secs(3), door.join()).await.unwrap().unwrap());
        }
        let names = rig.room.watchers().into_iter().map(|w| w.viewer.friend).collect::<Vec<_>>();
        assert_eq!(names, [Some("anna".into()), Some("ben".into()), None, None]);
        assert!(rig.room.guests.question().is_none());
        // Whoever is not a friend any more has to go.
        rig.room.recognise(std::slice::from_ref(&anna));
        timeout(Duration::from_secs(3), sessions[1].connection.closed()).await.unwrap();
        assert_eq!(Bye::from(&sessions[1].connection), Some(Bye::Refused));
        assert_eq!(rig.room.watchers().len(), 3);
        // Somebody with another version may say nothing at all, and still gets in.
        let rig = Rig::with(4, Guests::anyone(4)).await;
        rig.room.recognise(std::slice::from_ref(&anna));
        let door = rig.door(CODE, false).await;
        let (connection, talk, (mut say, _hear)) = unknown(&rig, &door).await;
        say.write_all(b"?").await.unwrap();
        timeout(2 * PATIENCE, door.come_in(connection, talk)).await.unwrap().unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_fifth_who_waits_is_not_warned_of_somebody_in_between() {
        let anna = friend("anna");
        let rig = Rig::with(9, Guests::ask(9)).await;
        rig.room.recognise(std::slice::from_ref(&anna));
        let mut waiting = JoinSet::new();
        for _ in 0..4 {
            let door = rig.door(CODE, false).await;
            waiting.spawn(async move { door.join().await.map(|_| ()) });
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        // With friends of their own or without.
        let (alone, paired) = (rig.door(CODE, false).await, with_code(&rig, &[&friend("cleo")]).await);
        let patience = Duration::from_secs(2);
        let (alone, paired) = tokio::join!(alone.persist(patience), paired.persist(patience));
        for busy in [alone, paired] {
            assert_eq!(busy.err().unwrap().downcast_ref(), Some(&Bye::Busy));
        }
        // A friend who needs no question does not wait behind them.
        let door = with_code(&rig, &[&anna]).await;
        timeout(Duration::from_secs(3), door.join()).await.unwrap().unwrap();
        assert!(waiting.try_join_next().is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_wrong_code_is_turned_away() {
        let rig = Rig::new(4).await;
        let mut wrong = rig.door("abacus-abdomen-zoom-zen-yam", false).await;
        // Someone who learned the host's public identity, but not the code.
        let error = wrong.join().await.map(|_| ()).unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&Bye::WrongCode));
        assert!(rig.room.members.lock().unwrap().is_empty());
        // With only the wrong code, there is not even anyone to talk to.
        wrong.host = EndpointAddr::new(wrong.secrets.host.public()).with_ip_addr(rig.host.bound_sockets()[0]);
        assert!(wrong.join().await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_or_replayed_proof_gets_nothing() {
        let rig = Rig::new(4).await;
        let silent = rig.stranger().await;
        let empty = rig.stranger().await;
        let (mut say, _hear) = empty.open_bi().await.unwrap();
        say.finish().unwrap();
        let short = rig.stranger().await;
        let (mut say, _hear) = short.open_bi().await.unwrap();
        say.write_all(&[1, 2, 3]).await.unwrap();
        say.finish().unwrap();
        let replay = rig.stranger().await;
        let (mut say, _hear) = replay.open_bi().await.unwrap();
        // Right key, but made for another connection.
        say.write_all(&rig.secrets.proof(&silent).unwrap()).await.unwrap();
        say.write_all(&[1]).await.unwrap();

        rig.room.orders[0].watched.store(true, Relaxed);
        rig.room.send(0, &packet(0, true));
        for connection in [&empty, &short, &replay, &silent] {
            timeout(PATIENCE * 2, got_nothing(connection)).await.expect("the host never hung up");
        }
    }
}
