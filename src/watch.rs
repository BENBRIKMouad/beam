//! The viewer's network side: gets in, puts frames in order, and decides when each is due.
use crate::clip::{Clip, Label};
use crate::code::{self, Secrets};
use crate::codec::Packet;
use crate::detour::{self, Detour};
use crate::event::{Buttons, Event, Failure, Figures, Offer, Rest, Tell, silent};
use crate::gifs;
use crate::net::{self, Bye, MOST_ARRIVING, Net, Route, WANT_KEY, Welcome, read_frame};
use crate::pause::LONG;
use crate::private;
use crate::sound;
use crate::talk::{self, Count, Ear, Mouth, Pieces};
use crate::telemetry::{micros, now};
use crate::viewer::{Board, Notice};
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, SecretKey};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Sender, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinSet;
use tokio::time::timeout;

/// How often a connection may break off between the two halves of a number.
pub const TRIES: u32 = 3;
/// How long to look for a host who was there a moment ago.
const MINUTE: Duration = Duration::from_secs(60);
/// How much a host may tell us in ten seconds, apart from its GIF. Most of it are answers to what we pick, and a key that
/// is held down picks about 30 times a second.
const MOST_TOLD: usize = 600;
/// How often the app hears in ten seconds that a pause begins or ends. No hand is that quick.
const MOST_RESTS: usize = 20;

pub struct Session {
    pub connection: Connection,
    pub welcome: Welcome,
    /// Until `receive` takes them.
    talk: Option<(SendStream, RecvStream)>,
}

/// The way to a host.
pub struct Door {
    pub endpoint: Endpoint,
    pub host: EndpointAddr,
    pub secrets: Secrets,
    /// This GPU can decode AV1.
    pub av1: bool,
    net: Net,
    /// Whom we are paired with, if we come with a code. One of them may be the host.
    pairs: Option<Arc<[Secrets]>>,
    /// How often in a row we gave away our part of the number and got no answer.
    cheated: Arc<AtomicU32>,
    /// Where the host can call back.
    back: Mutex<Option<Endpoint>>,
    /// Who hears what happens.
    pub tell: Tell,
}

impl Door {
    /// `identity` is how the host recognises someone who was let in before.
    pub async fn new(net: Net, host: EndpointAddr, secrets: Secrets, av1: bool, identity: SecretKey) -> Result<Self> {
        let endpoint = net::visitor(&net, identity).await?;
        tokio::spawn(net::refuse(endpoint.clone()));
        let (cheated, back) = (Default::default(), Mutex::new(None));
        Ok(Self { endpoint, host, secrets, av1, net, pairs: None, cheated, back, tell: silent() })
    }

    pub fn telling(self, tell: Tell) -> Self {
        Self { tell, ..self }
    }

    /// Lets the host recognise us, if it is one of these.
    pub fn paired(self, pairs: Option<Arc<[Secrets]>>) -> Self {
        Self { pairs, ..self }
    }

    pub async fn close(&self) {
        let back = self.back.lock().unwrap().take();
        tokio::join!(self.endpoint.close(), async {
            if let Some(back) = back {
                back.close().await;
            }
        });
    }

    /// Connects, by whichever way turns out to be direct.
    pub async fn join(&self) -> Result<Session> {
        let connection = match self.endpoint.connect(self.host.clone(), net::ALPN).await {
            Err(e) if net::another_version(&e) => {
                let older = net::older(&self.endpoint, &self.host).await;
                bail!(Failure::OtherVersion { older })
            }
            connection => connection?,
        };
        let result = async {
            let talk = soon(self.knock(&connection)).await?;
            tokio::spawn(private::guard(self.net.clone(), connection.clone()));
            // Most find a direct way within a second. The other way takes a while to prepare, so that begins before.
            let patient = Instant::now() + Duration::from_secs(1);
            if !matches!(self.net, Net::Private(_)) && !net::direct(&connection, Duration::from_millis(200)).await {
                tokio::select! {
                    _ = net::direct(&connection, Duration::from_secs(13)) => {}
                    Some(other) = self.called_back(&connection, patient) => {
                        let talk = soon(self.prove(&other)).await?;
                        return self.come_in(other, talk).await;
                    }
                }
            }
            // Nobody needs to call back any more.
            if let Some(back) = self.back.lock().unwrap().take() {
                tokio::spawn(async move { back.close().await });
            }
            self.come_in(connection.clone(), talk).await
        };
        result.await.map_err(|e| Bye::from(&connection).map_or(e, Into::into))
    }

    /// The start of the first connection to a host, which may have to ask its user about us.
    pub async fn knock(&self, connection: &Connection) -> Result<(SendStream, RecvStream)> {
        let talk = self.prove(connection).await?;
        let (connection, number) = (connection.clone(), connection.open_bi().await?);
        let (cheated, tell) = (self.cheated.clone(), self.tell.clone());
        let pairs = self.pairs.as_ref().map(|p| code::introduction(p, &connection)).transpose()?.unwrap_or_default();
        tokio::spawn(async move {
            // None comes if the host knows us already.
            let sent = || _ = cheated.fetch_add(1, Relaxed);
            if let Ok(number) = introduce(&connection, number, &pairs, sent, &tell).await {
                tell(Event::Announced { number });
            }
        });
        Ok(talk)
    }

    pub async fn prove(&self, connection: &Connection) -> Result<(SendStream, RecvStream)> {
        let (mut say, hear) = connection.open_bi().await?;
        say.write_all(&self.secrets.proof(connection)?).await?;
        Ok((say, hear))
    }

    pub async fn come_in(&self, connection: Connection, (mut say, mut hear): (SendStream, RecvStream)) -> Result<Session> {
        let mut word = [0];
        let first = async {
            say.write_all(&[net::COME_IN[self.av1 as usize]]).await?;
            anyhow::Ok(hear.read_exact(&mut word).await?)
        };
        let told = |e| Bye::from(&connection).map_or(e, Into::into);
        soon(first).await.map_err(told)?;
        let talk = async {
            if word == [net::WAIT] {
                (self.tell)(Event::Waiting);
                hear.read_exact(&mut word).await?;
            }
            ensure!(word == [net::ENTER], "the host said something else");
            let mut welcome = [0; Welcome::SIZE];
            hear.read_exact(&mut welcome).await?;
            Welcome::from_bytes(welcome)
        };
        // Others may be asked about first, for up to a minute each.
        let result = timeout(Duration::from_secs(300), talk).await.context("the host did not answer")?;
        let welcome = result.map_err(told)?;
        Ok(Session { connection, welcome, talk: Some((say, hear)) })
    }

    /// Asks the host to connect to us instead, not before `earliest`, and waits until that is direct.
    pub async fn called_back(&self, asking: &Connection, earliest: Instant) -> Option<Connection> {
        let (mut say, mut hear) = asking.open_bi().await.ok()?;
        say.write_all(&[net::CALL_BACK]).await.ok()?;
        // The host can only send first if it knows our public address from the start.
        let back = net::reachable(&self.net, asking).await.ok()?;
        let old = self.back.lock().unwrap().replace(back.clone());
        if let Some(old) = old {
            old.close().await;
        }
        let mut caller = [0; 32];
        hear.read_exact(&mut caller).await.ok()?;
        tokio::time::sleep_until(earliest.into()).await;
        say.write_all(&net::address_bytes(&back.addr())).await.ok()?;
        // Side by side, so that a stranger who finds the port cannot keep the host waiting.
        let mut arriving = JoinSet::new();
        loop {
            tokio::select! {
                Some(incoming) = back.accept(), if arriving.len() < 16 => {
                    arriving.spawn(async move { incoming.await });
                }
                Some(arrived) = arriving.join_next() => {
                    let Ok(Ok(connection)) = arrived else { continue };
                    if *connection.remote_id().as_bytes() == caller {
                        tokio::spawn(net::refuse(back));
                        return net::direct(&connection, Duration::from_secs(9)).await.then_some(connection);
                    }
                }
                else => return None,
            }
        }
    }

    fn unreachable(&self) -> Failure {
        let Net::Private(networks) = &self.net else { return Failure::Unreachable };
        let near = &networks[0];
        let address = self.host.ip_addrs().next().map(|a| a.to_string()).unwrap_or_default();
        Failure::NothingAt { address, tailscale: near.tailscale, network: near.name.clone() }
    }

    /// Keeps trying to join for a while. The host may still be appearing on the network, or coming back.
    pub async fn persist(&self, patience: Duration) -> Result<Session> {
        let begun = Instant::now();
        loop {
            match self.join().await {
                Ok(session) => {
                    self.cheated.store(0, Relaxed);
                    return Ok(session);
                }
                Err(e) if e.is::<Bye>() && !matches!(e.downcast_ref(), Some(Bye::Full | Bye::Busy)) => return Err(e),
                // Someone in between could use each try to look for a number that fits.
                Err(_) if self.cheated.load(Relaxed) >= TRIES => bail!(Failure::Suspicious),
                Err(e) if matches!(e.downcast_ref(), Some(Failure::OtherVersion { .. })) => return Err(e),
                Err(e) if begun.elapsed() > patience => {
                    return Err(if e.is::<Bye>() { e } else { self.unreachable().into() });
                }
                // Nobody has to ask every second for an hour.
                Err(_) => tokio::time::sleep(Duration::from_secs(if begun.elapsed() > MINUTE { 5 } else { 1 })).await,
            }
        }
    }

    /// Watches, and comes back after a dropped connection. Returns why it ended, if not by our choice.
    pub async fn stay(&self, mut session: Session, frames: Sender<Packet>, shared: &Shared) -> Option<anyhow::Error> {
        loop {
            match receive(&mut session, &frames, shared).await {
                End::Told(bye) => return Some(bye.into()),
                End::Closed => return None,
                // They would look as if all was well, even for the hour in which a PC sleeps.
                End::Lost => *shared.board.figures.lock().unwrap() = None,
            }
            // A PC that nobody is at may sleep. That is no news, and it may take a while.
            if shared.board.rest() == Rest::Away {
                match self.persist(LONG).await {
                    Ok(again) => session = again,
                    Err(e) if e.is::<Bye>() => return Some(Failure::LostFor(e).into()),
                    Err(_) => return Some(Failure::NotBack.into()),
                }
                continue;
            }
            shared.board.say(Notice::Lost);
            (shared.tell)(Event::Lost);
            match self.persist(MINUTE).await {
                Ok(again) => session = again,
                Err(e) => return Some(Failure::LostFor(e).into()),
            }
            shared.board.say(Notice::None);
            (shared.tell)(Event::Back);
        }
    }
}

/// A host could connect and then neither say anything nor let us.
async fn soon<T>(answer: impl Future<Output = Result<T>>) -> Result<T> {
    timeout(Duration::from_secs(if cfg!(test) { 3 } else { 10 }), answer).await.context("the host did not answer")?
}

/// Agrees on a number with the host, if someone there has to say yes. It is ready when they are asked.
/// See `code::commitment`.
///
/// `pairs` says whom we are paired with, or is empty. `sent` is called once our part is on its way.
pub async fn introduce(
    connection: &Connection,
    (mut say, mut hear): (SendStream, RecvStream),
    pairs: &[u8],
    sent: impl FnOnce(),
    tell: &Tell,
) -> Result<String> {
    let (mine, mut promised, mut theirs): ([u8; 32], _, _) = (rand::random(), [0; 32], [0; 32]);
    say.write_all(&[if pairs.is_empty() { net::NUMBER } else { net::NUMBER_AND_PAIRS }]).await?;
    hear.read_exact(&mut promised).await?;
    sent();
    say.write_all(&[&mine[..], pairs].concat()).await?;
    hear.read_exact(&mut theirs).await?;
    if code::commitment(&theirs) != promised {
        tell(Event::Tampered);
        connection.close(0u32.into(), b"");
        bail!("the host changed its part of the number");
    }
    code::number(connection, &theirs, &mine)
}

/// How the window and the network talk while watching.
#[derive(Clone)]
pub struct Shared {
    pub board: Arc<Board>,
    pub playout: Arc<Mutex<Playout>>,
    /// Sound as it arrives. Two seconds at most can wait, whatever a host sends.
    pub sound: SyncSender<Bytes>,
    pub muted: Arc<AtomicBool>,
    /// This PC can show pictures with full colours. The host hears that when we get in.
    pub full: bool,
    /// How loud, from 0 to 100.
    pub volume: Arc<AtomicU32>,
    /// The decoder cannot continue without a keyframe.
    pub want_key: Arc<Notify>,
    /// Which of two things we want to see, and that this is new. None for what the host shows.
    pick: Arc<(Mutex<Option<usize>>, Notify)>,
    /// How the soundboard is heard here, what we can do with it, and what we want from it.
    pub clips: Arc<sound::Ear>,
    buttons: Arc<Mutex<Buttons>>,
    wishes: Arc<(Mutex<Vec<Wish>>, Notify)>,
    /// Bytes of video that wait to be decoded.
    pub waiting: Arc<AtomicUsize>,
    /// The window is minimised, and that this is new.
    hidden: Arc<(AtomicBool, Notify)>,
    /// What we have said about a pause of the host, and how often.
    rest: Arc<Mutex<(Rest, Count)>>,
    /// Who hears what happens.
    pub tell: Tell,
}

/// What somebody wants from the soundboard of the host.
enum Wish {
    Play(u32),
    Bring(Vec<u8>),
}

/// Several seconds of the highest rate.
const MOST_WAITING: usize = 256 << 20;

/// Why receiving stopped.
#[derive(Debug, PartialEq)]
pub enum End {
    /// The host said so.
    Told(Bye),
    /// The connection broke.
    Lost,
    /// Nobody wants the frames any more.
    Closed,
}

impl Shared {
    /// Starts playing sound as well.
    pub fn new(caged: bool, tell: Tell) -> Self {
        let (sound, pieces) = sync_channel(200);
        let (playout, muted) = (Arc::new(Mutex::new(Playout::new())), Arc::new(AtomicBool::new(false)));
        let volume = Arc::new(AtomicU32::new(100));
        let clips = Arc::new(sound::Ear::default());
        std::thread::spawn({
            let (playout, muted, volume, clips) = (playout.clone(), muted.clone(), volume.clone(), clips.clone());
            move || sound::play(pieces, playout, muted, volume, clips, caged)
        });
        Self {
            board: Default::default(),
            playout,
            sound,
            muted,
            full: false,
            volume,
            want_key: Default::default(),
            pick: Default::default(),
            clips,
            buttons: Default::default(),
            wishes: Default::default(),
            waiting: Default::default(),
            hidden: Default::default(),
            rest: Arc::new(Mutex::new((Rest::None, Count::new()))),
            tell,
        }
    }

    pub fn choose(&self, pick: Option<usize>) {
        *self.pick.0.lock().unwrap() = pick;
        self.pick.1.notify_one();
    }

    /// Tells the host whether pictures are of any use. An older one takes no notice, and sends them all.
    pub fn hide(&self, hidden: bool) {
        if self.hidden.0.swap(hidden, Relaxed) != hidden {
            self.hidden.1.notify_one();
        }
    }

    /// Asks the host to play one of its sounds, or to end it if it is ours.
    pub fn play(&self, id: u32) {
        self.wish(Wish::Play(id));
    }

    /// Sends a sound of our own, which the host may allow.
    pub fn bring(&self, label: &Label, clip: &Clip) {
        self.wish(Wish::Bring(talk::write_gift(label, clip)));
    }

    fn wish(&self, wish: Wish) {
        self.wishes.0.lock().unwrap().push(wish);
        self.wishes.1.notify_one();
    }

    fn dealt(&self, buttons: Buttons) {
        if std::mem::replace(&mut *self.buttons.lock().unwrap(), buttons.clone()) != buttons {
            (self.tell)(Event::Buttons(buttons));
        }
    }

    /// Says whether the host pauses, if that is new. If it changes too often, that has to wait for the next time.
    fn rested(&self) {
        let rest = self.board.rest();
        let mut told = self.rest.lock().unwrap();
        if told.0 != rest && told.1.stays_below(MOST_RESTS) {
            told.0 = rest;
            drop(told);
            (self.tell)(Event::HostPaused(rest));
        }
    }

    fn offered(&self, offer: Offer) {
        if self.board.set_offer(offer.clone()) {
            (self.tell)(Event::Offered(offer));
        }
    }
}

/// Receives until the connection ends.
pub async fn receive(session: &mut Session, frames: &Sender<Packet>, shared: &Shared) -> End {
    let connection = session.connection.clone();
    let mut order = Order::default();
    let mut reading = JoinSet::new();
    let room = Arc::new(Semaphore::new(MOST_ARRIVING));
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let (mut detour, mut look) = (Detour::default(), tokio::time::interval(detour::EVERY));
    let mut newest = None;
    let Some((mut say, mut hear)) = session.talk.take() else { return End::Lost };
    // Versions that do not understand it take no notice.
    if say.write_all(&[talk::UNDERSTAND]).await.is_err() {
        return Bye::from(&connection).map_or(End::Lost, End::Told);
    }
    let mouth = Mouth::new(say, talk::SMALL_PART, || 1_000_000);
    if shared.full {
        mouth.say(talk::FULL, &[]);
    }
    if shared.hidden.0.load(Relaxed) {
        mouth.say(talk::HIDDEN, &[1]);
    }
    // This host does not know yet what we chose, and we do not know what there is now.
    shared.offered(Offer::default());
    shared.dealt(Buttons::default());
    shared.wishes.0.lock().unwrap().clear();
    let mut chosen = *shared.pick.0.lock().unwrap();
    if chosen.is_some() {
        mouth.say(talk::PICK, &talk::write_pick(chosen));
    }
    let (mut ear, mut gif, mut heard, mut listens) = (Ear::default(), Pieces::default(), vec![0; 1 << 13], true);
    let mut told = Count::new();
    let (mut bytes, mut since, mut size) = (0, Instant::now(), (0, 0));
    shared.playout.lock().unwrap().restart();
    loop {
        tokio::select! {
            stream = connection.accept_uni() => match stream {
                Ok(stream) => { reading.spawn(read_frame(stream, room.clone())); }
                Err(_) => return Bye::from(&connection).map_or(End::Lost, End::Told),
            },
            Some(read) = reading.join_next() => {
                // The host takes back frames that would come too late, which shows up here as an error.
                let Ok(Ok(packet)) = read else { continue };
                bytes += packet.data.len();
                size = packet.shown();
                // They can overtake each other.
                if newest.is_none_or(|n| packet.number > n) {
                    newest = Some(packet.number);
                    let rest = match (packet.paused, packet.away) {
                        (false, _) => Rest::None,
                        (true, false) => Rest::ByHand,
                        (true, true) => Rest::Away,
                    };
                    if shared.board.set_rest(rest) {
                        shared.rested();
                    }
                }
                let (ready, jumped) = order.add(packet);
                if order.overflowing() {
                    return End::Closed;
                }
                let mut playout = shared.playout.lock().unwrap();
                if jumped {
                    playout.restart();
                }
                for packet in ready {
                    playout.ready(packet.made, micros(now()));
                    let size = packet.data.len();
                    // Late frames are not decoded, so only a decoder that is stuck lets this many wait.
                    if shared.waiting.fetch_add(size, Relaxed) + size > MOST_WAITING {
                        (shared.tell)(Event::Overwhelmed);
                        return End::Closed;
                    }
                    if frames.send(packet).is_err() {
                        return End::Closed;
                    }
                }
            }
            Ok(piece) = connection.read_datagram() => { _ = shared.sound.try_send(piece); }
            read = hear.read(&mut heard), if listens => {
                let Ok(Some(n)) = read else {
                    listens = false;
                    continue;
                };
                ear.hear(&heard[..n]);
                listens = attend(&mut ear, &mut gif, &mut chosen, &mut told, shared).is_ok();
            }
            _ = shared.want_key.notified() => mouth.say(WANT_KEY, &[]),
            _ = shared.hidden.1.notified() => mouth.say(talk::HIDDEN, &[shared.hidden.0.load(Relaxed) as u8]),
            _ = shared.pick.1.notified() => {
                let wanted = *shared.pick.0.lock().unwrap();
                if std::mem::replace(&mut chosen, wanted) != wanted {
                    mouth.say(talk::PICK, &talk::write_pick(wanted));
                }
            }
            _ = shared.wishes.1.notified() => {
                for wish in std::mem::take(&mut *shared.wishes.0.lock().unwrap()) {
                    match wish {
                        Wish::Play(id) => mouth.say(talk::PLAY, &id.to_be_bytes()),
                        Wish::Bring(gift) => mouth.give(talk::GIFT, gift.into()),
                    }
                }
            }
            _ = look.tick() => detour.look(&connection),
            _ = tick.tick() => {
                shared.rested();
                let mbps = bytes as f64 * 8.0 / since.elapsed().as_secs_f64() / 1e6;
                (bytes, since) = (0, Instant::now());
                let route = Route::of(&connection);
                let mut playout = shared.playout.lock().unwrap();
                if let Some(route) = &route {
                    playout.far(route.rtt);
                }
                let buffer = (playout.delay() + playout.hold) / 1000;
                drop(playout);
                // There is nothing to say before the first picture.
                if size != (0, 0) {
                    *shared.board.figures.lock().unwrap() = Some(Figures { size, mbps, route, buffer });
                }
            }
        }
    }
}

/// Does what the host has said. Whoever says nonsense, or far too much, is not listened to any more.
fn attend(ear: &mut Ear, gif: &mut Pieces, chosen: &mut Option<usize>, told: &mut Count, shared: &Shared) -> Result<()> {
    while let Some((kind, what)) = ear.next()? {
        // The window has work with each of the others.
        ensure!(kind == talk::GIF || told.stays_below(MOST_TOLD), "the host says too much");
        match kind {
            talk::GIF => {
                if let Some(whole) = gif.take(&what, gifs::HEAVIEST)? {
                    shared.board.set_gif((!whole.is_empty()).then(|| whole.into()));
                }
            }
            talk::OFFER => {
                let offer = talk::read_offer(&what)?;
                // The host decides, and may have said no. But we may have chosen anew meanwhile.
                let before = std::mem::replace(chosen, offer.pick);
                let mut wanted = shared.pick.0.lock().unwrap();
                if *wanted == before {
                    *wanted = offer.pick;
                }
                drop(wanted);
                shared.offered(offer);
            }
            talk::BUTTONS => shared.dealt(talk::read_buttons(&what)?),
            talk::PLAYED => (shared.tell)(Event::Played(talk::read_played(&what)?.1)),
            talk::HUSHED => {
                shared.clips.cut(talk::read_number(&what)?);
                (shared.tell)(Event::Hushed);
            }
            // Others may come from a newer version.
            _ => {}
        }
    }
    Ok(())
}

/// Frames can overtake each other. This hands them out so that each builds on the one before.
#[derive(Default)]
struct Order {
    last: Option<u32>,
    waiting: BTreeMap<u32, Packet>,
}

impl Order {
    /// Far more than a bad link ever leaves waiting. Only a hostile host gets here.
    fn overflowing(&self) -> bool {
        self.waiting.len() > 600 || self.waiting.values().map(|p| p.data.len()).sum::<usize>() > 64 << 20
    }

    /// Returns what can be decoded now, and whether frames were skipped to get there.
    fn add(&mut self, packet: Packet) -> (Vec<Packet>, bool) {
        let (mut ready, mut jumped) = (Vec::new(), false);
        if self.last.is_none_or(|last| packet.number > last) {
            self.waiting.insert(packet.number, packet);
        }
        loop {
            while let Some(first) = self.waiting.first_entry() {
                if self.last.is_none() || self.last != Some(first.get().after) {
                    break;
                }
                self.last = Some(*first.key());
                ready.push(first.remove());
            }
            // A gap, but a keyframe beyond it needs nothing from before.
            let Some(key) = self.waiting.values().find(|p| p.key).map(|p| p.number) else { break };
            self.waiting = self.waiting.split_off(&key);
            jumped |= self.last.is_some();
            self.last = Some(key);
            ready.extend(self.waiting.remove(&key));
        }
        (ready, jumped)
    }
}

/// Decides when to show each frame. A resent packet arrives a round trip late, so frames are held
/// just long enough that most late ones still make it, and motion stays even.
pub struct Playout {
    /// When it became ready and how long after it was made. The two clocks differ by an unknown
    /// constant, so only differences between these mean anything.
    history: VecDeque<(i64, i64)>,
    /// Smallest of those over a longer time: the trip without any waiting.
    base: VecDeque<(i64, i64)>,
    /// The same for sound, how it was when the last picture came, and how much longer it takes since then.
    sound: VecDeque<(i64, i64)>,
    before: Option<i64>,
    drift: i64,
    delay: i64,
    /// Longer still, because sound takes longer than the picture.
    pub hold: i64,
    counted: u32,
    began: i64,
    most: i64,
}

impl Playout {
    const REMEMBER: i64 = 2_000_000;
    /// The first keyframe, and what queued behind it, say little about the link.
    const SETTLE: i64 = 400_000;
    const BASE: i64 = 20_000_000;
    /// The longest wait, unless the round trip is so long that a resent packet takes more.
    const MOST: i64 = 250_000;

    pub fn new() -> Self {
        Self {
            history: VecDeque::new(),
            base: VecDeque::new(),
            sound: VecDeque::new(),
            before: None,
            drift: 0,
            delay: 0,
            hold: 0,
            counted: 0,
            began: 0,
            most: Self::MOST,
        }
    }

    /// Forgets old trouble, after a jump or a new connection.
    pub fn restart(&mut self) {
        self.history.clear();
        self.base.clear();
        self.delay = 0;
        self.counted = 0;
    }

    /// Allows for a resent packet, which takes about two and a half round trips.
    pub fn far(&mut self, rtt: Duration) {
        self.most = (rtt.as_micros() as i64 * 5 / 2).clamp(Self::MOST, 700_000);
    }

    /// Notes a frame that can now be decoded. Times are in microseconds.
    pub fn ready(&mut self, made: i64, now: i64) {
        let trip = now - made;
        self.history.push_back((now, trip));
        while self.history.front().is_some_and(|(at, _)| now - at > Self::REMEMBER) {
            self.history.pop_front();
        }
        Self::note(&mut self.base, now, trip);
        self.drift = 0;

        if self.counted == 0 {
            self.began = now;
        }
        self.counted += 1;
        if now - self.began < Self::SETTLE {
            self.history.clear();
            return;
        }
        if !self.counted.is_multiple_of(12) {
            return;
        }
        let base = self.base[0].1;
        let mut late: Vec<i64> = self.history.iter().map(|(_, trip)| trip - base).collect();
        let nth = late.len() * 97 / 100;
        let need = (*late.select_nth_unstable(nth).1 + 1000).min(self.most);
        // Up at once, down gently, so that motion and sound do not lurch.
        self.delay = need.max(self.delay - 1000 - (self.delay - need) / 10);
    }

    /// Notes a piece of sound. A minimised window gets no pictures for hours, and the clocks of two PCs drift apart by a
    /// few milliseconds each minute. Only sound shows that then, and would run dry if nobody followed.
    pub fn heard(&mut self, made: i64, now: i64) {
        Self::note(&mut self.sound, now, now - made);
        let trip = self.sound[0].1;
        if self.base.back().is_none_or(|(at, _)| now - at < 1_000_000) {
            self.before = Some(trip);
        } else {
            self.drift = trip - *self.before.get_or_insert(trip);
        }
    }

    /// Keeps only values that can still become the minimum.
    fn note(trips: &mut VecDeque<(i64, i64)>, now: i64, trip: i64) {
        while trips.back().is_some_and(|(_, t)| *t >= trip) {
            trips.pop_back();
        }
        trips.push_back((now, trip));
        while trips.front().is_some_and(|(at, _)| now - at > Self::BASE) {
            trips.pop_front();
        }
    }

    pub fn delay(&self) -> i64 {
        self.delay
    }

    /// The quickest trip lately, if known.
    pub fn base(&self) -> Option<i64> {
        self.base.front().map(|(_, trip)| trip + self.drift)
    }

    /// When something made at `made` by the host's clock should be shown, by ours.
    pub fn due(&self, made: i64) -> i64 {
        self.base.front().map_or(0, |(_, base)| made + base + self.delay + self.hold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::Coding;

    fn packet(number: u32, after: u32, key: bool) -> Packet {
        Packet {
            number,
            after,
            key,
            paused: false,
            away: false,
            full: false,
            coding: Coding::Hevc,
            size: (1280, 720),
            made: 0,
            arrived: 0,
            data: Default::default(),
        }
    }

    fn numbers((packets, jumped): (Vec<Packet>, bool)) -> (Vec<u32>, bool) {
        (packets.iter().map(|p| p.number).collect(), jumped)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_host_that_stays_silent_is_given_up() {
        let net = Net::Loopback((std::net::Ipv4Addr::LOCALHOST, 0).into());
        let secrets = Secrets::derive("abacus-abdomen-zoom-yam-zen");
        // An endpoint for connecting to others takes no streams.
        let host = net::endpoint(&net, secrets.host.clone()).await.unwrap();
        let address = EndpointAddr::new(host.id()).with_ip_addr(host.bound_sockets()[0]);
        let door = Door::new(net, address, secrets, true, SecretKey::generate()).await.unwrap();
        let silent = async { host.accept().await.unwrap().await.unwrap().closed().await };
        tokio::select! {
            joined = timeout(Duration::from_secs(9), door.join()) => assert!(joined.expect("it waits forever").is_err()),
            _ = silent => panic!("the viewer has to give up by itself"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn another_version_is_told_apart() {
        use crate::net::{VERSION, endpoint};
        let here = || Net::Loopback((std::net::Ipv4Addr::LOCALHOST, 0).into());
        for (theirs, older) in [(VERSION - 1, Some(true)), (VERSION + 1, Some(false)), (0, None)] {
            let secrets = Secrets::derive("abacus-abdomen-zoom-yam-zen");
            let host = endpoint(&here(), secrets.host.clone()).await.unwrap();
            host.set_alpns(vec![format!("beam/{theirs}").into_bytes()]);
            let there = host.clone();
            tokio::spawn(async move {
                while let Some(incoming) = there.accept().await {
                    tokio::spawn(incoming.into_future());
                }
            });
            let address = EndpointAddr::new(host.id()).with_ip_addr(host.bound_sockets()[0]);
            let door = Door::new(here(), address, secrets, true, SecretKey::generate()).await.unwrap();
            let failed = door.persist(Duration::from_secs(20)).await.err().unwrap();
            let Some(Failure::OtherVersion { older: found }) = failed.downcast_ref() else { panic!("{failed:#}") };
            assert_eq!(*found, older, "they have {theirs}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn there_are_no_stats_without_a_picture_or_a_connection() {
        let net = Net::Loopback((std::net::Ipv4Addr::LOCALHOST, 0).into());
        let secrets = Secrets::derive("abacus-abdomen-zoom-yam-zen");
        let host = net::endpoint(&net, secrets.host.clone()).await.unwrap();
        let config = host.create_server_config_builder(vec![net::ALPN.to_vec()]);
        let config = Arc::new(config.set_transport_config(net::transport(crate::pace::Flow::new(1_000_000), true)).build());
        let address = EndpointAddr::new(host.id()).with_ip_addr(host.bound_sockets()[0]);
        let door = Door::new(net, address.clone(), secrets, true, SecretKey::generate()).await.unwrap();
        let answering = async { host.accept().await.unwrap().accept_with(config).unwrap().await.unwrap() };
        let calling = async { door.endpoint.connect(address, net::ALPN).await.unwrap() };
        let (_theirs, connection) = tokio::join!(answering, calling);
        let shared = Shared::new(false, Arc::new(|_| ()));
        let (frames, _packets) = std::sync::mpsc::channel();
        let welcome = Welcome { width: 640, height: 360, fps: 60 };

        // A host who has not sent anything yet, for longer than the numbers take.
        let talk = Some(connection.open_bi().await.unwrap());
        let mut session = Session { connection, welcome, talk };
        assert!(timeout(Duration::from_millis(1500), receive(&mut session, &frames, &shared)).await.is_err());
        assert!(shared.board.figures.lock().unwrap().is_none());

        // The connection breaks while nobody is at their PC, which is not said.
        let figures = Figures { size: (640, 360), mbps: 15.0, route: None, buffer: 29 };
        *shared.board.figures.lock().unwrap() = Some(figures);
        shared.board.set_rest(Rest::Away);
        // Without `talk`, `receive` takes it for lost at once.
        assert!(timeout(Duration::from_millis(500), door.stay(session, frames, &shared)).await.is_err());
        assert!(shared.board.figures.lock().unwrap().is_none());
    }

    #[test]
    fn a_heavy_gif_is_not_too_much() {
        let (heard, events) = std::sync::mpsc::channel();
        let heard = Mutex::new(heard);
        let shared = Shared::new(false, Arc::new(move |event| _ = heard.lock().unwrap().send(event)));
        let (mut ear, mut gif, mut told) = (Ear::default(), Pieces::default(), Count::new());
        let mut hear = |kind: u8, what: &[u8], times: usize| {
            let message = [&[kind, 0, 0, what.len() as u8], what].concat();
            ear.hear(&message.repeat(times));
            attend(&mut ear, &mut gif, &mut None, &mut told, &shared)
        };
        hear(talk::GIF, &[0, 7], 10 * MOST_TOLD).unwrap();
        hear(talk::HUSHED, &[0; 4], MOST_TOLD).unwrap();
        assert!(hear(talk::HUSHED, &[0; 4], 1).is_err());
        assert_eq!(events.try_iter().count(), MOST_TOLD);
    }

    #[test]
    fn a_host_who_pauses_all_the_time_is_told_now_and_then() {
        let (heard, events) = std::sync::mpsc::channel();
        let heard = Mutex::new(heard);
        let shared = Shared::new(false, Arc::new(move |event| _ = heard.lock().unwrap().send(event)));
        let told =
            || events.try_iter().map(|e| if let Event::HostPaused(rest) = e { rest } else { panic!() }).collect::<Vec<_>>();
        for rest in [Rest::ByHand, Rest::None].repeat(500) {
            shared.board.set_rest(rest);
            shared.rested();
        }
        assert_eq!(told(), [Rest::ByHand, Rest::None].repeat(MOST_RESTS / 2));
        // The last word gets there, only later.
        shared.board.set_rest(Rest::Away);
        shared.rested();
        assert_eq!(told(), []);
        shared.rest.lock().unwrap().1 = Count::new();
        shared.rested();
        shared.rested();
        assert_eq!(told(), [Rest::Away]);
    }

    #[test]
    fn frames_come_out_in_order_and_only_skip_to_a_keyframe() {
        let mut order = Order::default();
        assert_eq!(numbers(order.add(packet(4, 3, false))), (vec![], false), "nothing to build on yet");
        assert_eq!(numbers(order.add(packet(3, 0, true))), (vec![3, 4], false));
        assert_eq!(numbers(order.add(packet(8, 6, false))), (vec![], false), "6 is missing");
        assert_eq!(numbers(order.add(packet(6, 4, false))), (vec![6, 8], false), "5 and 7 never existed");
        assert_eq!(numbers(order.add(packet(11, 10, true))), (vec![11], true));
        assert_eq!(numbers(order.add(packet(10, 8, false))), (vec![], false), "too late to matter");
        assert_eq!(numbers(order.add(packet(12, 11, false))), (vec![12], false));
    }

    #[test]
    fn sound_shows_how_clocks_drift_while_no_pictures_come() {
        for drift in [-100, 100] {
            let mut playout = Playout::new();
            // Two hours. Our clock is off by so many microseconds each second.
            for made in (0..7200 * 100).map(|n| n * 10_000) {
                let now = made + 5_000_000 + made / 1_000_000 * drift;
                playout.heard(made, now + 12_000 + made / 10_000 % 7 * 1000);
                if made < 30_000_000 {
                    playout.ready(made, now + 20_000);
                }
            }
            let off = playout.base().unwrap() - (5_020_000 + 7200 * drift);
            assert!(off.abs() < 3000, "{off} us off");
            // Pictures know better.
            playout.restart();
            playout.ready(0, 1000);
            assert_eq!(playout.base(), Some(1000));
        }
    }

    #[test]
    fn playout_waits_for_most_late_frames_and_no_longer() {
        let mut playout = Playout::new();
        // Clocks 5 s apart, 10 ms trip, every tenth frame 40 ms late.
        for n in 0..600 {
            let made = n * 8333;
            playout.ready(made, made + 5_000_000 + 10_000 + if n % 10 == 0 { 40_000 } else { 0 });
        }
        assert_eq!(playout.due(1_000_000), 1_000_000 + 5_000_000 + 10_000 + 41_000);
        for n in 600..3000 {
            let made = n * 8333;
            playout.ready(made, made + 5_010_000);
        }
        assert_eq!(playout.delay(), 1000);
    }
}
