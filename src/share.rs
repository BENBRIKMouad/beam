//! The host's network side: lets viewers in, sends each one every frame, and watches their links.
use crate::code::{self, Secrets};
use crate::codec::{Format, Packet};
use crate::event::{Event, Failure, Viewer, Watcher};
use crate::friends::Friend;
use crate::guest::{Answer, Guests};
use crate::host::Orders;
use crate::net::{self, Bye, Net, Route, WANT_KEY, Welcome, frame_header};
use crate::pace::{Adapt, Flow, Sample, Verdict};
use crate::private;
use crate::sound::Quality;
use crate::strangers::Strangers;
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use iroh::endpoint::{ConnectOptions, Connection, RecvStream, SendStream, VarInt};
use iroh::{Endpoint, PublicKey, SecretKey};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{Relaxed, Release},
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};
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
        let known = Known { name: friend.name.clone(), id: secrets.host.public(), ask: Arc::new(friend.ask.into()) };
        Self { secrets, friend: Some(known) }
    }

    /// Someone who came in here.
    fn someone(&self, identity: PublicKey) -> Guest {
        match &self.friend {
            Some(known) => Guest { id: known.id, name: Some(known.name.clone()) },
            None => Guest { id: identity, name: None },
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
    /// Known for paired friends.
    name: Option<String>,
}

/// A paired friend who may come with the code.
struct Face {
    name: String,
    /// What we know them by, wherever they come from.
    id: PublicKey,
    ask: bool,
    secrets: Secrets,
}

/// From this rate on, sound is so little that it may come on top.
const SPACIOUS: u64 = 3_000_000;

pub struct Room {
    pub orders: Orders,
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
    /// Friends who were removed during this share.
    removed: Mutex<HashSet<PublicKey>>,
    /// The paired friends whom we recognise if they come with the code.
    faces: Mutex<Vec<Face>>,
    /// Who of those who came is one of them, by their network identity: what we know them by, and their name.
    met: Mutex<HashMap<PublicKey, (PublicKey, String)>>,
    /// Asks about every paired friend, whatever is set for them.
    ask_all: AtomicBool,
    /// PCs in our Tailscale of people for whom this share is not, even if they have the code.
    others: Mutex<HashSet<IpAddr>>,
    count: AtomicU64,
    /// Friends, watching or still finding a way in.
    friends: Arc<Semaphore>,
    /// People the host has yet to decide about. They cannot take the places of friends who come back.
    undecided: Arc<Semaphore>,
}

struct Member {
    id: u64,
    /// The identity that the host said yes to.
    guest: PublicKey,
    /// The name of a paired friend.
    friend: Option<String>,
    packets: mpsc::Sender<Packet>,
    connection: Connection,
    flow: Arc<Flow>,
    /// Can decode AV1.
    av1: bool,
    /// The rate for this link. Nothing while its route is not settled yet.
    want: Option<u64>,
    /// When this link last filled up.
    full: Option<Instant>,
    held_back: bool,
}

impl Room {
    pub fn new(format: Format, max_viewers: usize, own_relay: bool, guests: Guests) -> Arc<Self> {
        Arc::new(Self {
            orders: Orders::new(format, false),
            guests,
            max_viewers,
            own_relay,
            upload: u64::MAX.into(),
            members: Mutex::new(Vec::new()),
            callers: Mutex::new(Vec::new()),
            entries: Mutex::new(Vec::new()),
            removed: Mutex::new(HashSet::new()),
            faces: Mutex::new(Vec::new()),
            met: Mutex::new(HashMap::new()),
            ask_all: false.into(),
            others: Mutex::new(HashSet::new()),
            count: AtomicU64::new(0),
            // A friend who comes back takes another place while the old connection times out.
            friends: Arc::new(Semaphore::new(2 * max_viewers + SPARE)),
            undecided: Arc::new(Semaphore::new(2 * max_viewers + SPARE)),
        })
    }

    pub fn limit_upload(&self, most: Option<u64>) {
        self.upload.store(most.unwrap_or(u64::MAX), Relaxed);
    }

    fn format(&self) -> Format {
        *self.orders.format.lock().unwrap()
    }

    /// Hands a frame to every viewer. One that has fallen behind misses it, and notices.
    pub fn send(&self, packet: &Packet) {
        for member in self.members.lock().unwrap().iter().filter(|m| m.want.is_some()) {
            _ = member.packets.try_send(packet.clone());
        }
    }

    /// Sends a piece of sound to every viewer who gets frames. If it gets lost, it is not missed.
    pub fn send_sound(&self, piece: Bytes) {
        if self.orders.is_paused() {
            return;
        }
        for member in self.members.lock().unwrap().iter().filter(|m| m.want.is_some()) {
            _ = member.connection.send_datagram(piece.clone());
        }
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
        let watcher = |m: &Member| Watcher {
            viewer: Viewer { id: m.id, friend: m.friend.clone(), from: Route::origin(&m.connection) },
            route: Route::of(&m.connection),
            rate: m.want,
            held_back: m.held_back,
        };
        members.iter().map(watcher).collect()
    }

    /// Where each paired friend is who watches, by what we know them by.
    pub fn whereabouts(&self) -> Vec<(PublicKey, IpAddr)> {
        let members = self.members.lock().unwrap();
        members.iter().filter(|m| m.friend.is_some()).filter_map(|m| Some((m.guest, Route::origin(&m.connection)?))).collect()
    }

    /// Asks about every paired friend from now on, or only about those for whom it is set.
    pub fn ask_about_all(&self, all: bool) {
        self.ask_all.store(all, Relaxed);
    }

    /// Recognises these friends when they come with the code. Those who are not friends any more have to go.
    pub fn recognise(&self, friends: &[Friend]) {
        let face = |f: &Friend| {
            let secrets = f.known(true);
            Face { name: f.name.clone(), id: secrets.host.public(), ask: f.ask, secrets }
        };
        let faces: Vec<_> = friends.iter().map(face).collect();
        let gone = |(id, _): &(PublicKey, String)| !faces.iter().any(|f| f.id == *id);
        let gone: HashMap<_, _> = self.met.lock().unwrap().values().filter(|m| gone(m)).cloned().collect();
        *self.faces.lock().unwrap() = faces;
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
        self.met.lock().unwrap().insert(connection.remote_id(), (face.id, face.name.clone()));
        Some((face.id, face.name.clone(), face.ask || self.ask_all.load(Relaxed)))
    }

    /// Other network identities with which the same friend has come.
    fn others_of(&self, friend: PublicKey, now: PublicKey) -> Vec<PublicKey> {
        self.met.lock().unwrap().iter().filter(|(who, (id, _))| *id == friend && **who != now).map(|(who, _)| *who).collect()
    }

    /// As many watch as can.
    pub fn is_full(&self) -> bool {
        self.members.lock().unwrap().len() >= self.max_viewers
    }

    /// Turns away everyone who comes from there.
    pub fn keep_out(&self, others: HashSet<IpAddr>) {
        *self.others.lock().unwrap() = others;
    }

    fn is_for(&self, connection: &Connection) -> bool {
        Route::origin(connection).is_none_or(|ip| !self.others.lock().unwrap().contains(&ip))
    }

    pub fn has(&self, guest: PublicKey) -> bool {
        self.members.lock().unwrap().iter().any(|m| m.guest == guest)
    }

    /// Hangs up on a viewer, whose identity cannot come back.
    pub fn remove_viewer(&self, id: u64) {
        let guest = self.members.lock().unwrap().iter().find(|m| m.id == id).map(|m| m.guest);
        guest.inspect(|g| self.remove(*g));
    }

    /// Hangs up on a friend, and never lets them in again.
    pub fn remove(&self, friend: PublicKey) {
        self.removed.lock().unwrap().insert(friend);
        for member in self.members.lock().unwrap().extract_if(.., |m| m.guest == friend) {
            Bye::Refused.say(&member.connection);
        }
    }

    pub fn is_removed(&self, friend: PublicKey) -> bool {
        self.removed.lock().unwrap().contains(&friend)
    }

    fn close(&self) {
        for member in self.members.lock().unwrap().drain(..) {
            Bye::Ended.say(&member.connection);
        }
        self.orders.watched.store(false, Relaxed);
    }

    /// Each guest has one seat, so whoever comes back gives up the old one.
    fn join(
        &self,
        guest: &Guest,
        connection: &Connection,
        flow: &Arc<Flow>,
        av1: bool,
    ) -> Option<(Seat<'_>, mpsc::Receiver<Packet>)> {
        let mut members = self.members.lock().unwrap();
        if self.removed.lock().unwrap().contains(&guest.id) {
            return None;
        }
        for old in members.extract_if(.., |m| m.guest == guest.id) {
            Bye::Again.say(&old.connection);
        }
        if members.len() >= self.max_viewers {
            return None;
        }

        let (packets, receiver) = mpsc::channel(self.format().fps as usize);
        let id = self.count.fetch_add(1, Relaxed) + 1;
        let (connection, flow) = (connection.clone(), flow.clone());
        let friend = guest.name.clone();
        let viewer = Viewer { id, friend: friend.clone(), from: Route::origin(&connection) };
        members.push(Member {
            id,
            guest: guest.id,
            friend,
            packets,
            connection,
            flow,
            av1,
            want: None,
            full: None,
            held_back: false,
        });
        Some((Seat { room: self, viewer }, receiver))
    }

    /// Everyone gets the same stream, so the slowest link sets its rate.
    fn settle(&self) {
        let members = self.members.lock().unwrap();
        let Some(target) = members.iter().filter_map(|m| m.want).min() else { return };
        for member in members.iter() {
            member.flow.set(target, member.full.is_some_and(|t| t.elapsed() < Duration::from_secs(1)));
        }
        // Sound comes first where there is little room, because it is worse to miss.
        let video = target.saturating_sub(Quality::suits(target).cost());
        self.orders.bitrate.store(if target < SPACIOUS { video.max(100_000) } else { target }, Relaxed);
        self.orders.av1.store(members.iter().filter(|m| m.want.is_some()).all(|m| m.av1), Relaxed);
        // Last, because the encoder starts with what it finds then.
        self.orders.watched.store(true, Release);
    }

    /// Lets viewers in until the endpoint closes.
    async fn serve(self: Arc<Self>, net: Net, endpoint: Endpoint, entry: Arc<Entry>) {
        let strangers = Strangers::default();
        // One friend cannot take the places of the others.
        let own = Arc::new(Semaphore::new(TRIES_OF_A_FRIEND));
        while let Some(incoming) = endpoint.accept().await {
            if !private::allows(&net, &incoming.remote_addr().into()) {
                incoming.ignore();
                continue;
            }
            let Some((incoming, place)) = strangers.admit(incoming) else { continue };
            let (room, net, entry, own) = (self.clone(), net.clone(), entry.clone(), own.clone());
            // Each viewer has a link of their own, so a speed of their own.
            let flow = Flow::new(self.orders.bitrate.load(Relaxed));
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
                let known = match &entry.friend {
                    None if !room.is_for(&connection) => Some(Answer::No),
                    None => room.guests.known(connection.remote_id()),
                    Some(friend) if room.removed.lock().unwrap().contains(&friend.id) => Some(Answer::No),
                    // Whoever lost the connection has the same identity as before, and may come back without a question.
                    Some(friend) if friend.ask.load(Relaxed) || room.ask_all.load(Relaxed) => {
                        room.guests.known(connection.remote_id())
                    }
                    Some(_) => Some(Answer::Yes),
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
        let endpoint = net::endpoint(&net, SecretKey::generate()).await?;
        let id = endpoint.id();
        self.callers.lock().unwrap().push(endpoint.clone());
        tokio::spawn(net::refuse(endpoint.clone()));
        let result = async {
            let flow = Flow::new(self.orders.bitrate.load(Relaxed));
            let options = ConnectOptions::new().with_transport_config(net::transport(flow.clone(), true));
            let checked = async {
                say.write_all(id.as_bytes()).await?;
                let address = net::read_address(&mut hear).await?;
                net::ready(&net, &endpoint).await;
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
                let answer = self.introduce(&connection, friend, number).await.unwrap_or(Answer::Silence);
                let met = self.met.lock().unwrap().get(&connection.remote_id()).map(|(id, _)| *id);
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
        let (mine, mut theirs, mut pairs) = (rand::random(), [0; 33], Vec::new());
        let exchange = async {
            say.write_all(&code::commitment(&mine)).await?;
            hear.read_exact(&mut theirs).await?;
            if theirs[0] == net::NUMBER_AND_PAIRS && friend.is_none() {
                let mut blocks = [0];
                hear.read_exact(&mut blocks).await?;
                pairs.resize(code::introduction_size(blocks[0]).context("nobody says that")?, 0);
                hear.read_exact(&mut pairs).await?;
            }
            anyhow::Ok(())
        };
        timeout(PATIENCE, exchange).await??;
        let theirs = theirs[1..].try_into().unwrap();
        let met = self.meet(connection, &pairs);
        if let Some((id, _, ask)) = &met {
            if self.is_removed(*id) {
                return Ok(Answer::No);
            }
            if !ask {
                return Ok(self.guests.welcome(connection.remote_id(), &self.others_of(*id, connection.remote_id())));
            }
        }
        let friend = friend.map(|f| f.name.clone()).or(met.map(|(_, name, _)| name));
        let who = async {
            // Until the way in is direct, only a relay's address is known.
            net::direct(connection, Duration::from_secs(1)).await;
            let number = code::number(connection, &mine, &theirs)?;
            // Only now, so that nobody learns a number without a question on the host's screen. Without waiting,
            // because they could take a part, work out the rest, and leave before the question shows.
            tokio::spawn(async move { say.write_all(&mine).await });
            Ok((Route::origin(connection), number))
        };
        Ok(self.guests.decide(connection.remote_id(), friend.as_deref(), who, async { _ = connection.closed().await }).await)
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
        &self,
        mut guest: Guest,
        connection: &Connection,
        flow: Arc<Flow>,
        (mut say, mut hear): (SendStream, RecvStream),
        av1: bool,
        mut asked: Asked,
    ) {
        if asked.borrow().is_none() {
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
        if let Some((id, name)) = self.met.lock().unwrap().get(&guest.id) {
            guest = Guest { id: *id, name: Some(name.clone()) };
        }
        let Some((seat, packets)) = self.join(&guest, connection, &flow, av1) else {
            let removed = self.removed.lock().unwrap().contains(&guest.id);
            return if removed { Bye::Refused } else { Bye::Full }.say(connection);
        };
        let Format { width, height, fps, .. } = self.format();
        let welcome = [&[net::ENTER][..], &Welcome { width, height, fps }.to_bytes()].concat();
        if say.write_all(&welcome).await.is_ok() {
            // Held open: it ends when the connection does.
            let result = self.stream(connection, &flow, &seat, packets, &mut hear).await;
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

    async fn stream(
        &self,
        connection: &Connection,
        flow: &Flow,
        seat: &Seat<'_>,
        mut packets: mpsc::Receiver<Packet>,
        hear: &mut RecvStream,
    ) -> Result<Verdict> {
        let mut route = self.settled(connection).await?;
        self.announce(&seat.viewer, &route, true);
        // Unless others already watch.
        let start = if self.orders.watched.load(Relaxed) { self.orders.bitrate.load(Relaxed) } else { self.start(&route) };
        let mut adapt = self.adapt(&route, start);
        // What arrived is counted for all routes together, so leave out what went by others.
        let elsewhere = |route: &Route| flow.delivered.load(Relaxed).saturating_sub(route.sent.saturating_sub(route.lost));
        let mut others = elsewhere(&route);
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        let mut line = Line::default();
        let mut asked = [0; 16];
        // Until when to send nothing, and whether a new rate, lower or not, has yet to take effect.
        let mut hold = Some(Instant::now());
        let mut news = Some(false);
        loop {
            tokio::select! {
                packet = packets.recv() => {
                    let packet = packet.context("the share ended")?;
                    if hold.is_some() {
                        continue;
                    }
                    if line.send(connection, packet).await? {
                        self.orders.key.store(true, Relaxed);
                    }
                }
                Some(arrived) = line.arrivals.join_next() => {
                    if let Ok(number) = arrived {
                        line.under_way.retain(|f| f.number != number);
                    }
                }
                read = hear.read(&mut asked) => {
                    let n = read?.context("the viewer left")?;
                    if asked[..n].contains(&WANT_KEY) {
                        self.orders.key.store(true, Relaxed);
                    }
                }
                _ = tick.tick() => {
                    let Some(now) = Route::of(connection) else { continue };
                    if now.id != route.id {
                        let other = now.relayed != route.relayed;
                        adapt = self.adapt(&now, if other { self.start(&now) } else { adapt.want });
                        if other {
                            self.announce(&seat.viewer, &now, false);
                        }
                        news = Some(false);
                        others = elsewhere(&now);
                    }
                    route = now;
                    let before = adapt.want;
                    adapt.limit(self.most(&route).min(self.part()), self.least());
                    // No more can have arrived here than was sent. What was under way at the switch counted wrong.
                    others = others.max(elsewhere(&route));
                    let oldest = line.overdue(adapt.want);
                    let Route { rtt, sent, lost, .. } = route;
                    let sample = Sample { at: Instant::now(), rtt, oldest, sent, lost, arrived: flow.delivered.load(Relaxed).saturating_sub(others), burst: line.bursting(adapt.want, rtt), waiting: line.waiting() };
                    match adapt.update(sample) {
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
                        self.orders.key.store(true, Relaxed);
                    }
                    match news.take() {
                        Some(full) => seat.want(adapt.want, full),
                        None => self.settle(),
                    }
                    seat.held_back(adapt.is_held_back(sample.at) || self.most(&route) < self.format().bitrate);
                }
            }
        }
    }

    /// Waits a moment for a direct connection. The viewer comes in when it sees one, which can be a bit
    /// before this side does, and until then the relay's limit would slow everyone down.
    async fn settled(&self, connection: &Connection) -> Result<Route> {
        let joined = Instant::now();
        loop {
            if let Some(reason) = connection.close_reason() {
                return Err(reason.into());
            }
            match Route::of(connection) {
                Some(route) if self.most(&route) == self.format().bitrate || joined.elapsed() > Duration::from_secs(1) => {
                    return Ok(route);
                }
                _ => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    }

    fn adapt(&self, route: &Route, start: u64) -> Adapt {
        Adapt::new(self.most(route).min(self.part()), start, self.least())
    }

    /// The lowest rate worth sending. A single viewer can go very low. But everyone gets the same stream, so
    /// one bad link may not take the others below about a twelfth of the full rate.
    fn least(&self) -> u64 {
        let company = self.members.lock().unwrap().len() > 1;
        if company { (self.format().bitrate / 12).max(1_000_000) } else { 300_000 }
    }

    /// Low at first, because the link is unknown. A good one has everything after a second.
    fn start(&self, route: &Route) -> u64 {
        if route.relayed && !self.own_relay { 400_000 } else { self.most(route) / 4 }
    }

    /// The highest rate for this route.
    fn most(&self, route: &Route) -> u64 {
        let cap = if route.relayed && !self.own_relay { PUBLIC_RELAY_RATE } else { u64::MAX };
        self.format().bitrate.min(cap)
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
        let (viewer, route, format, most) = (viewer.clone(), route.clone(), self.format(), self.most(route));
        self.tell(if new { Event::Joined { viewer, route, format, most } } else { Event::Moved { viewer, route, format, most } });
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
        if let Some(member) = self.room.members.lock().unwrap().iter_mut().find(|m| m.id == self.viewer.id) {
            member.want = Some(rate);
            if full {
                member.full = Some(Instant::now());
            }
        }
        self.room.settle();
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
        self.room.orders.watched.store(members.iter().any(|m| m.want.is_some()), Relaxed);
        drop(members);
        self.room.settle();
    }
}

/// Frames on their way to one viewer.
#[derive(Default)]
struct Line {
    under_way: VecDeque<UnderWay>,
    arrivals: JoinSet<u32>,
    /// The last frame sent, while the viewer can still build on it.
    last: Option<u32>,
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
    async fn send(&mut self, connection: &Connection, packet: Packet) -> Result<bool> {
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
        self.last = Some(number);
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
    let endpoint = net::endpoint(net, entry.secrets.host.clone()).await?;
    room.entries.lock().unwrap().push(endpoint.clone());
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
    use iroh::EndpointAddr;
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
        rig.room.send_sound(Bytes::from_static(b"sound"));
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
            rig.room.send(&packet(number, number == 0));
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
        assert!(rig.room.orders.bitrate.load(Relaxed) <= each);
        // So little that sound has to fit in as well.
        rig.room.limit_upload(Some(4_000_000));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(rig.room.orders.bitrate.load(Relaxed) < 2_000_000);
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
        assert!(rig.room.orders.av1.load(Relaxed));
        let second = cannot.join().await.unwrap();
        rig.settled().await;
        assert!(!rig.room.orders.av1.load(Relaxed));
        second.connection.close(VarInt::from_u32(0), b"");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(rig.room.orders.av1.load(Relaxed));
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
        rig.room.send(&packet(1, true));
        rig.room.send_sound(Bytes::from_static(b"sound"));
        assert!(rig.room.members.lock().unwrap().is_empty() && !rig.room.orders.watched.load(Relaxed));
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
        assert!(rig.room.orders.sound().is_some());
        rig.room.orders.pause();
        assert!(rig.room.orders.sound().is_none());
        rig.room.send_sound(Bytes::from_static(b"secret"));
        rig.room.orders.pause();
        rig.room.send_sound(Bytes::from_static(b"fine"));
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
        let second = door.called_back(&first).await.unwrap();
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
        let second = door.called_back(&first).await.unwrap();
        let session = door.come_in(second.clone(), door.prove(&second).await.unwrap()).await.unwrap();
        assert_eq!(session.welcome.width, FORMAT.width);
        // Only one of the two takes a seat, and leaving the other does not end the share.
        first.close(VarInt::from_u32(0), b"");
        rig.settled().await;
        assert!(rig.room.orders.av1.load(Relaxed));
        rig.room.send_sound(Bytes::from_static(b"sound"));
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
        let second = door.called_back(&waiting).await.unwrap();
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

    #[tokio::test(flavor = "multi_thread")]
    async fn everybody_is_asked_about_if_that_is_wanted() {
        let anna = friend("anna");
        let rig = Rig::with(2, Guests::ask(2)).await;
        rig.room.recognise(std::slice::from_ref(&anna));
        rig.room.ask_about_all(true);
        let door = with_code(&rig, &[&anna]).await;
        let (session, question) = tokio::join!(door.join(), decide(&rig.room, true));
        assert_eq!((session.is_ok(), question.friend.as_deref()), (true, Some("anna")));
        // The same without a code.
        let room = Room::new(FORMAT, 2, false, Guests::friends());
        room.ask_about_all(true);
        let (host, _) = paired(&anna, &room).await;
        let door = paired_door(&anna, &host).await;
        let (session, question) = tokio::join!(door.join(), decide(&room, false));
        assert_eq!(session.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        assert_eq!(question.friend.as_deref(), Some("anna"));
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
        assert!(timeout(Duration::from_secs(3), inside.called_back(&session.connection)).await.is_ok_and(|c| c.is_none()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn whoever_was_not_chosen_gets_nothing_for_the_code() {
        let rig = Rig::with(4, Guests::ask(4)).await;
        rig.room.keep_out([Ipv4Addr::LOCALHOST.into()].into());
        let refused = timeout(Duration::from_secs(3), rig.door(CODE, false).await.join()).await.unwrap();
        assert_eq!(refused.err().unwrap().downcast_ref(), Some(&Bye::Refused));
        assert!(rig.room.guests.question().is_none());
        // The others are asked about as always.
        rig.room.keep_out([Ipv4Addr::new(100, 64, 0, 9).into()].into());
        let door = rig.door(CODE, false).await;
        let (session, _) = tokio::join!(door.join(), rig.answer(true));
        assert_eq!(session.unwrap().welcome.width, FORMAT.width);
        assert_eq!(rig.room.watchers()[0].viewer.from, Some(Ipv4Addr::LOCALHOST.into()));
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

        rig.room.orders.watched.store(true, Relaxed);
        rig.room.send(&packet(0, true));
        for connection in [&empty, &short, &replay, &silent] {
            timeout(PATIENCE * 2, got_nothing(connection)).await.expect("the host never hung up");
        }
    }
}
