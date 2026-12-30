//! The line between two paired friends whose beams are both open. Small things go over it: that one of them shares, that
//! one would like to see the other's screen, and how good the connection between them is.
//!
//! Each friend has a way in of their own, as for a share, whose address changes every day. So strangers cannot find it,
//! and the public servers cannot recognise a PC by it. In private mode, where nobody can be asked for the way, both use a
//! port that follows from their secret, at the address that Tailscale knows.
use crate::bell::{self, LISTEN, PATIENCE};
use crate::code::Secrets;
use crate::friends::{Book, Friend, today};
use crate::net::{self, Net, Route};
use crate::pace::Flow;
use crate::private;
use crate::speed::{self, Outcome, Progress};
use crate::strangers::Strangers;
use crate::tailscale;
use crate::talk::{Count, Ear, Mouth, PART};
use anyhow::{Result, ensure};
use iroh::address_lookup::{EndpointInfo, MemoryLookup, N0_DNS_PKARR_RELAY_PROD, PkarrRelayClient};
use iroh::dns::{DnsError, DnsResolver, LookupError, N0_DNS_ENDPOINT_ORIGIN_PROD};
use iroh::endpoint::{
    ConnectOptions, Connection, ConnectionError, IdleTimeout, QuicTransportConfig, RecvStream, SendStream, VarInt,
};
use iroh::tls::{CaTlsConfig, default_provider};
use iroh::{Endpoint, EndpointAddr, PublicKey, SecretKey, TransportAddr};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::sync::{Notify, Semaphore, oneshot, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{sleep, timeout};

const ALPN: &[u8] = b"beam-line/1";
/// Between two looks at the list of friends and the date.
const LOOK: Duration = Duration::from_secs(20);
/// Before a friend who is not there is tried again. Whoever opens their beam calls as well, so this hardly matters.
const AGAIN: [u64; 5] = [5, 20, 60, 120, 300];
/// Links to one friend at once. Two are usual, and when a network comes and goes, dead ones stay for half a minute.
const MOST_LINKS: usize = 4;
/// How long a question to share waits for an answer. If the link to them breaks before that, it is asked again on the next.
const COUNTS: Duration = Duration::from_secs(15 * 60);
/// So many words and calls from one friend in ten seconds. A beam says a few things when it connects, and then one for
/// each click.
const MOST_SAID: usize = 100;

// What goes over it.
const ALLOWS: u8 = 1;
const ASK: u8 = 2;
const NOT_NOW: u8 = 3;
const COME: u8 = 4;

/// What a friend may ask of us, for `Line::allow`.
pub const MAY_ASK: u8 = 1;

/// What is heard from a friend.
#[derive(Clone, Debug, PartialEq)]
pub enum Word {
    /// They have begun to share with their paired friends, or stopped.
    Shares(bool),
    /// Their beam is open and can be reached, or not any more.
    Here(bool),
    /// What they let us ask for.
    Allows(u8),
    /// They would like to see this screen. The same question may arrive twice, with the same number.
    Ask(u32),
    /// They do not want to show theirs for so many seconds.
    NotNow(u32),
    /// They share because we asked, or have stopped.
    Come(bool),
    /// About a test of the connection.
    Test(Test),
}

/// How a test of the connection goes, see speed.rs.
#[derive(Clone, Debug, PartialEq)]
pub enum Test {
    /// They would like one, for `Line::answer_test`.
    Wanted,
    /// Their beam is asking them now.
    Asked,
    Refused,
    Unanswered,
    /// They share, watch or test something already.
    Busy,
    NotThere,
    Runs(Progress),
    Done(Arc<Outcome>),
    /// One of the two stopped it, or took the question back.
    Stopped,
    /// The connection broke after so long.
    Broke(Duration),
}

/// An answer to somebody who wants to test the connection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    NotNow = 0,
    Yes = 1,
    Busy = 2,
    Late = 3,
}

/// What can be said to a friend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Say {
    Ask(u32),
    NotNow(u32),
    Come(bool),
}

/// Our side of all these lines, until it is dropped.
pub struct Line {
    all: Arc<All>,
    net: Net,
    book: Book,
    runtime: Runtime,
}

type Tell = Arc<dyn Fn(String, Word) + Send + Sync>;

struct All {
    look: Notify,
    posts: Mutex<Vec<Arc<Post>>>,
    /// By the names of friends.
    allows: Mutex<HashMap<String, u8>>,
    /// For whom we share because they asked, by their secrets. Each new link begins with that, because the last word about
    /// it may have been lost with an old one.
    comes: Mutex<HashSet<[u8; 32]>>,
    /// Our last question to each friend, by their secrets, until they answer. A dead link looks alive for half a minute, and
    /// what is said over it is lost. They leave out a number that they have heard already.
    asks: Mutex<HashMap<[u8; 32], (u32, Instant)>>,
    tell: Tell,
    /// Friends may tell that they share.
    hear: bool,
    /// The test that goes on, of which there is never more than one.
    trial: Mutex<Option<Trial>>,
}

struct Trial {
    friend: String,
    /// While they wait for our answer.
    answer: Option<oneshot::Sender<Answer>>,
    stop: Arc<Notify>,
}

/// Everything about one friend.
struct Post {
    friend: Friend,
    /// There can be two for a while, because both sides call.
    links: Mutex<Vec<Link>>,
    changed: Notify,
    /// They share because we asked, as the newest link says.
    comes: Mutex<bool>,
    count: AtomicU64,
    /// What they say, over every link.
    said: Mutex<Count>,
}

struct Link {
    id: u64,
    connection: Connection,
    mouth: Mouth,
}

/// Hardly anything goes over it, and it stays open for hours.
fn quiet(flow: Arc<Flow>) -> QuicTransportConfig {
    let silence: IdleTimeout = Duration::from_secs(30).try_into().expect("short enough");
    QuicTransportConfig::builder()
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .max_concurrent_bidi_streams(VarInt::from_u32(1))
        .datagram_receive_buffer_size(None)
        // Of which a test uses more, once it is known that a friend is there.
        .stream_receive_window(VarInt::from_u32(speed::ROOM))
        .receive_window(VarInt::from_u32(1 << 14))
        .max_idle_timeout(Some(silence))
        .keep_alive_interval(Duration::from_secs(10))
        .congestion_controller_factory(flow)
        .build()
}

impl Line {
    /// `tell` gets the name of a friend and what is heard from them. With `hear` they may tell that they share.
    pub fn open(net: Net, book: Book, hear: bool, tell: impl Fn(String, Word) + Send + Sync + 'static) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build()?;
        let all = All {
            look: Notify::new(),
            posts: Default::default(),
            allows: Default::default(),
            comes: Default::default(),
            asks: Default::default(),
            tell: Arc::new(tell),
            hear,
            trial: Default::default(),
        };
        let all = Arc::new(all);
        runtime.spawn(attend(net.clone(), book.clone(), all.clone()));
        Ok(Self { all, net, book, runtime })
    }

    /// The list of friends has changed.
    pub fn look(&self) {
        self.all.look.notify_one();
    }

    /// What each friend may ask of us, by their names. Nothing for whoever is not in it.
    pub fn allow(&self, allows: HashMap<String, u8>) {
        *self.all.allows.lock().unwrap() = allows;
        for post in self.all.posts.lock().unwrap().iter() {
            post.say(ALLOWS, &[self.all.allowed(&post.friend.name)]);
        }
    }

    /// False if they are not there. That we share because they asked, or not any more, they hear once they are back.
    pub fn say(&self, friend: &str, what: Say) -> bool {
        let posts = self.all.posts.lock().unwrap();
        posts.iter().find(|p| p.friend.name == friend).is_some_and(|post| match what {
            Say::Ask(id) => self.all.ask(post, id),
            Say::NotNow(seconds) => post.say(NOT_NOW, &seconds.to_be_bytes()),
            Say::Come(on) => self.all.come(post, on),
        })
    }

    /// Asks a friend for a test of the connection, and tests it as soon as they say yes. How it goes comes as
    /// `Word::Test`. False if there is one already, or if they are not there.
    pub fn test(&self, friend: &str) -> bool {
        let post = self.all.posts.lock().unwrap().iter().find(|p| p.friend.name == friend).cloned();
        let Some(post) = post.filter(|p| p.is_linked()) else { return false };
        let Some(turn) = self.all.begin(&post, None) else { return false };
        let (net, book, all) = (self.net.clone(), self.book.clone(), self.all.clone());
        self.runtime.spawn(async move {
            let test = ask_for_test(&net, &book, &post, &all);
            let how = tokio::select! {
                how = test => how,
                _ = turn.stop.notified() => Test::Stopped,
            };
            turn.end(how);
        });
        true
    }

    /// Answers the friend who wants to test the connection.
    pub fn answer_test(&self, friend: &str, answer: Answer) {
        let mut trial = self.all.trial.lock().unwrap();
        let waiting = trial.as_mut().filter(|t| t.friend == friend).and_then(|t| t.answer.take());
        waiting.map(|w| w.send(answer));
    }

    /// Ends a test, whoever asked for it.
    pub fn stop_test(&self) {
        self.all.trial.lock().unwrap().as_ref().inspect(|t| t.stop.notify_one());
    }

    /// How the connection to a friend is right now, if there is one.
    pub fn route(&self, friend: &str) -> Option<Route> {
        let post = self.all.posts.lock().unwrap().iter().find(|p| p.friend.name == friend)?.clone();
        post.route()
    }

    /// The current connections for all the friend cards in one pass.
    pub fn routes(&self) -> HashMap<String, Route> {
        let posts = self.all.posts.lock().unwrap().clone();
        routes(&posts)
    }
}

fn routes(posts: &[Arc<Post>]) -> HashMap<String, Route> {
    let mut seen = HashSet::with_capacity(posts.len());
    posts
        .iter()
        // Like Line::route, take the first post with this name, even if it is offline.
        .filter(|p| seen.insert(&p.friend.name))
        .filter_map(|p| p.route().map(|route| (p.friend.name.clone(), route)))
        .collect()
}

impl Drop for Line {
    fn drop(&mut self) {
        // Friends should not have to find out by themselves, half a minute later.
        let posts = std::mem::take(&mut *self.all.posts.lock().unwrap());
        posts.iter().for_each(|p| p.hang_up());
        if posts.iter().any(|p| p.is_linked()) {
            std::thread::sleep(Duration::from_millis(300));
        }
    }
}

impl All {
    fn allowed(&self, name: &str) -> u8 {
        self.allows.lock().unwrap().get(name).copied().unwrap_or(0)
    }

    fn come(&self, post: &Post, on: bool) -> bool {
        {
            let mut comes = self.comes.lock().unwrap();
            if on { _ = comes.insert(post.friend.secret) } else { _ = comes.remove(&post.friend.secret) }
        }
        post.say(COME, &[on as u8])
    }

    fn ask(&self, post: &Post, id: u32) -> bool {
        // First, so that a link that comes up now asks as well.
        self.asks.lock().unwrap().insert(post.friend.secret, (id, Instant::now()));
        let said = post.say(ASK, &id.to_be_bytes());
        if !said {
            self.is_answered(post);
        }
        said
    }

    /// Our question to them needs no answer any more.
    fn is_answered(&self, post: &Post) {
        self.asks.lock().unwrap().remove(&post.friend.secret);
    }

    /// Makes room for a test. None if there is one already.
    fn begin(self: &Arc<Self>, post: &Arc<Post>, answer: Option<oneshot::Sender<Answer>>) -> Option<Turn> {
        let mut trial = self.trial.lock().unwrap();
        if trial.is_some() {
            return None;
        }
        let stop = Arc::new(Notify::new());
        *trial = Some(Trial { friend: post.friend.name.clone(), answer, stop: stop.clone() });
        Some(Turn { all: self.clone(), post: post.clone(), stop, how: Test::Stopped })
    }

    fn tell(&self, post: &Post, word: Word) {
        (self.tell)(post.friend.name.clone(), word);
    }
}

/// The one test that goes on. However it ends, also in the middle, there is room for another one, and it is told.
struct Turn {
    all: Arc<All>,
    post: Arc<Post>,
    /// Stops it.
    stop: Arc<Notify>,
    how: Test,
}

impl Turn {
    fn end(mut self, how: Test) {
        self.how = how;
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.all.trial.lock().unwrap().take();
        self.all.tell(&self.post, Word::Test(self.how.clone()));
    }
}

impl Post {
    fn route(&self) -> Option<Route> {
        let links = self.links.lock().unwrap();
        // The better one, if both have called.
        links.iter().filter_map(|l| Route::of(&l.connection)).min_by_key(|r| (r.relayed, r.rtt))
    }

    fn new(friend: Friend) -> Arc<Self> {
        let said = Mutex::new(Count::new());
        let (links, changed, comes) = Default::default();
        Arc::new(Self { friend, links, changed, comes, count: 0.into(), said })
    }

    /// Something came from them. False if it is far more than a beam says.
    fn hears(&self) -> bool {
        self.said.lock().unwrap().stays_below(MOST_SAID)
    }

    /// Over every link, because one of them may be dead without anybody knowing yet.
    fn say(&self, kind: u8, what: &[u8]) -> bool {
        let links = self.links.lock().unwrap();
        links.iter().for_each(|l| l.mouth.say(kind, what));
        !links.is_empty()
    }

    fn hang_up(&self) {
        self.links.lock().unwrap().iter().for_each(|l| l.connection.close(0u32.into(), b""));
    }

    fn is_linked(&self) -> bool {
        !self.links.lock().unwrap().is_empty()
    }
}

/// Keeps one way in open for each friend that there is now, and calls those who are not connected.
async fn attend(net: Net, book: Book, all: Arc<All>) {
    struct Hung {
        post: Arc<Post>,
        day: u64,
        endpoint: Endpoint,
        tasks: [AbortHandle; 2],
        /// Whether they share.
        shares: watch::Receiver<bool>,
    }
    let mut hung: Vec<Hung> = Vec::new();
    let mut names = DnsResolver::new();
    let mut tasks = JoinSet::new();
    loop {
        // A list that cannot be read now stays as it was.
        if let Ok(friends) = book.friends() {
            let day = today();
            let stays = |h: &Hung| {
                let friend = &h.post.friend;
                h.day == day && friends.iter().any(|f| f.secret == friend.secret && f.name == friend.name)
            };
            for old in hung.extract_if(.., |h| !stays(h)) {
                all.posts.lock().unwrap().retain(|p| !Arc::ptr_eq(p, &old.post));
                if *old.shares.borrow() {
                    all.tell(&old.post, Word::Shares(false));
                }
                old.post.hang_up();
                tokio::spawn(async move {
                    // For the goodbyes.
                    sleep(Duration::from_millis(300)).await;
                    old.tasks.iter().for_each(AbortHandle::abort);
                    old.endpoint.close().await
                });
            }
            if hung.is_empty() {
                // This PC may be in another network by now, and only an endpoint tells the old one.
                names = DnsResolver::new();
            }
            for friend in friends {
                if hung.iter().any(|h| h.post.friend.secret == friend.secret) {
                    continue;
                }
                let secrets = friend.bell(false, day);
                let port = if matches!(net, Net::Private(_)) { port(&secrets) } else { 0 };
                let endpoint = net::endpoint_with(&net, secrets.host.clone(), port, Some(names.clone())).await;
                let Ok(endpoint) = endpoint else { continue };
                endpoint.set_alpns(endpoint_alpns(all.hear));
                let post = Post::new(friend);
                all.posts.lock().unwrap().push(post.clone());
                let (say, shares) = watch::channel(false);
                let tasks = [
                    tasks.spawn(serve(net.clone(), endpoint.clone(), secrets.into(), post.clone(), say, all.clone())),
                    tasks.spawn(call(net.clone(), endpoint.clone(), book.clone(), post.clone(), all.clone())),
                ];
                hung.push(Hung { post, day, endpoint, tasks, shares });
            }
        }
        while tasks.try_join_next().is_some() {}
        tokio::select! {
            _ = all.look.notified() => {}
            _ = sleep(LOOK) => {}
        }
    }
}

/// Takes the calls of one friend. Of those that tell that they share, only the newest one counts.
async fn serve(net: Net, endpoint: Endpoint, secrets: Arc<Secrets>, post: Arc<Post>, shares: watch::Sender<bool>, all: Arc<All>) {
    let strangers = Strangers::default();
    let mut checking = JoinSet::new();
    let mut held = JoinSet::new();
    let mut ringing: Option<Connection> = None;
    let say = |now: bool| {
        if shares.send_replace(now) != now {
            all.tell(&post, Word::Shares(now));
        }
    };
    loop {
        let over = async {
            match &ringing {
                Some(call) => _ = call.closed().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { return };
                if !private::allows(&net, &incoming.remote_addr().into()) {
                    incoming.ignore();
                    continue;
                }
                let Some((incoming, place)) = strangers.admit(incoming) else { continue };
                let flow = Flow::new(1_000_000);
                let config = endpoint.create_server_config_builder(endpoint_alpns(all.hear));
                let config = config.set_transport_config(quiet(flow.clone()));
                let (config, secrets) = (Arc::new(config.build()), secrets.clone());
                checking.spawn(async move {
                    let checked = async {
                        let connection = incoming.accept_with(config)?.await?;
                        let (mut say, mut hear) = connection.accept_bi().await?;
                        let mut proof = [0; net::PROOF];
                        hear.read_exact(&mut proof).await?;
                        ensure!(secrets.accepts(&connection, &proof), "somebody else");
                        say.write_all(&[net::ENTER]).await?;
                        anyhow::Ok((connection, say, hear, flow))
                    };
                    let checked = timeout(PATIENCE, checked).await;
                    if let Ok(Ok(_)) = checked {
                        place.passed();
                    }
                    checked
                });
            }
            Some(checked) = checking.join_next() => {
                let Ok(Ok(Ok((connection, mut send, hear, flow)))) = checked else { continue };
                if !post.hears() {
                    connection.close(0u32.into(), b"");
                    continue;
                }
                tokio::spawn(private::guard(net.clone(), connection.clone()));
                if connection.alpn() == bell::ALPN {
                    _ = send.finish();
                    ringing = Some(connection);
                    say(true);
                } else if connection.alpn() == speed::ALPN {
                    let most = most(&net);
                    held.spawn(tested(post.clone(), all.clone(), connection, flow, send, hear, most));
                } else {
                    held.spawn(hold(post.clone(), all.clone(), connection, Mouth::new(send, PART, || 500_000), hear));
                }
            }
            _ = held.join_next(), if !held.is_empty() => {}
            _ = over => {
                ringing = None;
                say(false);
            }
        }
    }
}

fn endpoint_alpns(hear: bool) -> Vec<Vec<u8>> {
    let all = [ALPN, speed::ALPN, bell::ALPN];
    all.iter().filter(|alpn| hear || **alpn != bell::ALPN).map(|alpn| alpn.to_vec()).collect()
}

/// Listens to a friend for as long as they are connected.
async fn hold(post: Arc<Post>, all: Arc<All>, connection: Connection, mouth: Mouth, mut hear: RecvStream) {
    /// Also when this ends in the middle.
    struct Held(Arc<Post>, Arc<All>, u64);
    impl Drop for Held {
        fn drop(&mut self) {
            let gone = {
                let mut links = self.0.links.lock().unwrap();
                let before = links.len();
                links.extract_if(.., |l| l.id == self.2).for_each(|l| l.connection.close(0u32.into(), b""));
                before > 0 && links.is_empty()
            };
            if gone {
                *self.0.comes.lock().unwrap() = false;
                self.1.tell(&self.0, Word::Here(false));
                self.0.changed.notify_one();
            }
        }
    }
    let id = post.count.fetch_add(1, Relaxed);
    let first = {
        let mut links = post.links.lock().unwrap();
        // With the lock held, so that a change goes over this link as well, or is in here already.
        mouth.say(ALLOWS, &[all.allowed(&post.friend.name)]);
        mouth.say(COME, &[all.comes.lock().unwrap().contains(&post.friend.secret) as u8]);
        let asks = all.asks.lock().unwrap().get(&post.friend.secret).copied();
        if let Some((id, _)) = asks.filter(|(_, since)| since.elapsed() < COUNTS) {
            mouth.say(ASK, &id.to_be_bytes());
        }
        if links.len() >= MOST_LINKS {
            links.remove(0).connection.close(0u32.into(), b"");
        }
        links.push(Link { id, connection: connection.clone(), mouth });
        links.len() == 1
    };
    let _held = Held(post.clone(), all.clone(), id);
    if first {
        all.tell(&post, Word::Here(true));
    }
    let (mut ear, mut allows) = (Ear::default(), None);
    let mut bytes = [0; 1024];
    while let Ok(Some(length)) = hear.read(&mut bytes).await {
        ear.hear(&bytes[..length]);
        loop {
            let (kind, said) = match ear.next() {
                Ok(Some(message)) => message,
                Ok(None) => break,
                Err(_) => return,
            };
            let Some(word) = word(kind, &said) else { continue };
            if matches!(word, Word::Come(true) | Word::NotNow(_)) {
                all.is_answered(&post);
            }
            // This one comes with every change of their settings, mostly without being new.
            if let Word::Allows(now) = word
                && allows.replace(now) == Some(now)
            {
                continue;
            }
            // So does this one with every link.
            if let Word::Come(now) = word
                && std::mem::replace(&mut *post.comes.lock().unwrap(), now) == now
            {
                continue;
            }
            if !post.hears() {
                return;
            }
            all.tell(&post, word);
        }
    }
}

/// None for what a newer version says.
fn word(kind: u8, said: &[u8]) -> Option<Word> {
    let number = || Some(u32::from_be_bytes(said.try_into().ok()?));
    Some(match kind {
        ALLOWS => Word::Allows(*said.first()?),
        ASK => Word::Ask(number()?),
        NOT_NOW => Word::NotNow(number()?),
        COME => Word::Come(*said.first()? == 1),
        _ => return None,
    })
}

/// Calls one friend whenever there is no connection.
async fn call(net: Net, own: Endpoint, book: Book, post: Arc<Post>, all: Arc<All>) {
    // Two who start at the same time need only one of the two calls.
    sleep(if post.friend.first { Duration::ZERO } else { Duration::from_secs(2) }).await;
    let mut tries = 0;
    loop {
        if post.is_linked() {
            tries = 0;
            post.changed.notified().await;
            sleep(Duration::from_secs(2)).await;
            continue;
        }
        let flow = Flow::new(1_000_000);
        if let Some((endpoint, connection, say, hear)) =
            reach(&net, Some(&own), tries == 0, &book, &post.friend, ALPN, &flow).await
        {
            let mouth = Mouth::new(say, PART, || 500_000);
            hold(post.clone(), all.clone(), connection, mouth, hear).await;
            if endpoint.id() != own.id() {
                endpoint.close().await;
            }
            tries = 0;
        }
        let pause = Duration::from_secs(AGAIN[tries.min(AGAIN.len() - 1)]);
        tries += 1;
        // They may have called in the meantime.
        _ = timeout(pause, post.changed.notified()).await;
    }
}

/// How fast a test may be. Public relays are there for everyone, and are used only a little.
fn most(net: &Net) -> impl Fn(&Connection) -> u64 + use<> {
    let own = matches!(net, Net::Internet { relay: Some(_), .. });
    move |connection| {
        let relayed = Route::of(connection).is_some_and(|r| r.relayed);
        if relayed && !own { 8_000_000 } else { speed::MOST }
    }
}

/// A friend wants to test the connection. They hold the call until there is an answer.
async fn tested(
    post: Arc<Post>,
    all: Arc<All>,
    connection: Connection,
    flow: Arc<Flow>,
    mut say: SendStream,
    hear: RecvStream,
    most: impl Fn(&Connection) -> u64,
) {
    let (answer, answered) = oneshot::channel();
    let Some(turn) = all.begin(&post, Some(answer)) else {
        _ = say.write_all(&[Answer::Busy as u8]).await;
        _ = say.finish();
        _ = timeout(PATIENCE, connection.closed()).await;
        return;
    };
    all.tell(&post, Word::Test(Test::Wanted));
    let answer = tokio::select! {
        answer = answered => answer.unwrap_or(Answer::NotNow),
        _ = sleep(speed::PATIENCE) => Answer::Late,
        _ = connection.closed() => return,
        // Whoever stops it before it has begun says no.
        _ = turn.stop.notified() => Answer::NotNow,
    };
    _ = say.write_all(&[answer as u8]).await;
    if answer != Answer::Yes {
        _ = say.finish();
        turn.end(if answer == Answer::Late { Test::Unanswered } else { Test::Refused });
        // They hang up once they know.
        _ = timeout(PATIENCE, connection.closed()).await;
        return;
    }
    let how = measured(&post, &all, &connection, &flow, (say, hear), false, most, &turn.stop).await;
    turn.end(how);
    // For the last words on their way.
    _ = timeout(PATIENCE, connection.closed()).await;
}

#[allow(clippy::too_many_arguments)]
async fn measured(
    post: &Post,
    all: &All,
    connection: &Connection,
    flow: &Flow,
    (say, hear): (SendStream, RecvStream),
    first: bool,
    most: impl Fn(&Connection) -> u64,
    stop: &Notify,
) -> Test {
    let begun = tokio::time::Instant::now();
    let tell = |progress| all.tell(post, Word::Test(Test::Runs(progress)));
    tokio::select! {
        outcome = speed::run(connection, flow, say, hear, first, most, tell) => match outcome {
            Ok(outcome) => Test::Done(Arc::new(outcome)),
            Err(_) if was_stopped(connection) => Test::Stopped,
            Err(_) => Test::Broke(begun.elapsed()),
        },
        _ = stop.notified() => {
            connection.close(speed::STOPPED.into(), b"");
            Test::Stopped
        }
    }
}

/// They ended it, and it did not break.
fn was_stopped(connection: &Connection) -> bool {
    matches!(connection.close_reason(), Some(ConnectionError::ApplicationClosed(why)) if why.error_code == speed::STOPPED.into())
}

/// Asks a friend and waits for the answer. Whoever drops this hangs up, which takes the question back.
async fn ask_for_test(net: &Net, book: &Book, post: &Post, all: &All) -> Test {
    let flow = Flow::new(1_000_000);
    let own = if matches!(net, Net::Private(_)) {
        // Only whoever is called needs a port that the other side knows.
        net::endpoint(net, SecretKey::generate()).await.ok()
    } else {
        None
    };
    let Some((endpoint, connection, say, mut hear)) =
        reach(net, own.as_ref(), false, book, &post.friend, speed::ALPN, &flow).await
    else {
        return Test::NotThere;
    };
    /// Also when this is dropped in the middle.
    struct Call(Endpoint, Connection);
    impl Drop for Call {
        fn drop(&mut self) {
            self.1.close(speed::STOPPED.into(), b"");
            let endpoint = self.0.clone();
            tokio::spawn(async move { endpoint.close().await });
        }
    }
    let call = Call(endpoint, connection.clone());
    tokio::spawn(private::guard(net.clone(), connection.clone()));
    all.tell(post, Word::Test(Test::Asked));
    let mut answer = [0];
    let late = speed::PATIENCE + PATIENCE;
    match timeout(late, hear.read_exact(&mut answer)).await {
        Err(_) => return Test::Unanswered,
        Ok(Err(_)) => return Test::NotThere,
        Ok(Ok(())) => {}
    }
    match answer[0] {
        1 => {}
        2 => return Test::Busy,
        3 => return Test::Unanswered,
        _ => return Test::Refused,
    }
    let never = Notify::new();
    let how = measured(post, all, &connection, &flow, (say, hear), true, most(net), &never).await;
    if matches!(how, Test::Done(_)) {
        // They have what we said last, and need a moment to read it.
        sleep(Duration::from_millis(200)).await;
        connection.close(0u32.into(), b"");
    }
    drop(call);
    how
}

/// Calls a friend, for one of the things that can be talked about there. `own` is where calls come from in private mode.
/// Whoever `starts` waits a moment for a friend who starts too.
async fn reach(
    net: &Net,
    own: Option<&Endpoint>,
    starts: bool,
    book: &Book,
    friend: &Friend,
    alpn: &[u8],
    flow: &Arc<Flow>,
) -> Option<(Endpoint, Connection, SendStream, RecvStream)> {
    let private = matches!(net, Net::Private(_));
    let at = if private { whereabouts(book, friend).await } else { Vec::new() };
    if private && at.is_empty() {
        return None;
    }
    let names = own.filter(|_| matches!(net, Net::Internet { .. })).and_then(|own| own.dns_resolver().ok());
    let now = today();
    // Their clock may be ahead or behind.
    for day in [now, now - 1, now + 1] {
        let secrets = friend.bell(true, day);
        let mut found = None;
        if let Some(names) = names {
            let looking = find(names, secrets.host.public(), starts && day == now);
            found = timeout(LISTEN, looking).await.ok().flatten();
            if found.is_none() {
                continue;
            }
        }
        // As new as the call, so that nobody can tell who calls. In private mode nobody else sees it, and the firewall of
        // the other side knows our usual port.
        let endpoint = if let Some(own) = own.filter(|_| private) {
            own.clone()
        } else {
            let endpoint = net::endpoint_with(net, SecretKey::generate(), 0, names.cloned()).await.ok()?;
            if let (Some(found), Ok(lookup)) = (found, endpoint.address_lookup()) {
                // It need not ask again.
                lookup.clear();
                lookup.add(MemoryLookup::from_endpoint_info([found]));
            }
            tokio::spawn(net::refuse(endpoint.clone()));
            endpoint
        };
        let to: Vec<SocketAddr> = at.iter().map(|ip| (*ip, port(&secrets)).into()).collect();
        if let Ok(Ok((connection, say, hear))) = timeout(LISTEN, dial(&endpoint, &secrets, &to, alpn, flow)).await {
            return Some((endpoint, connection, say, hear));
        }
        if !private {
            endpoint.close().await;
        }
    }
    None
}

/// Where a friend's way in is, as the public servers know once their beam has opened it. A call would ask the same ones and
/// find nobody either, but it takes an endpoint, which costs far more. With `again`, a no is not believed at once.
async fn find(names: &DnsResolver, id: PublicKey, again: bool) -> Option<EndpointInfo> {
    /// With many friends, all of these at once are too much for some name servers.
    static TURNS: Semaphore = Semaphore::const_new(16);
    // It takes 3.3 s from the start of a beam until the servers know where it is.
    for _ in 0..if again { 6 } else { 4 } {
        let mut unknown = false;
        // Each question goes out on its own, as from an endpoint, so that nothing ties together for whom we ask. Only the
        // names of the servers are shared.
        let web = async {
            let tls = CaTlsConfig::default().client_config(default_provider()).ok()?;
            let client = PkarrRelayClient::new(N0_DNS_PKARR_RELAY_PROD.parse().ok()?, tls, names.clone());
            let answer = client.resolve(id).await.ok()?;
            EndpointInfo::from_pkarr_signed_packet(&answer).ok().filter(|f| f.data.has_addrs())
        };
        // Name servers may remember an old answer, and some say no to every name of this kind. So they come second, and their
        // no ends nothing while the other question is still open.
        let name = async {
            sleep(Duration::from_secs(1)).await;
            let _turn = TURNS.acquire().await;
            let found = DnsResolver::new().lookup_endpoint_by_id(&id, N0_DNS_ENDPOINT_ORIGIN_PROD).await;
            unknown = matches!(found, Err(LookupError::LookupFailed { source: DnsError::NxDomain { .. }, .. }));
            // A beam that has just opened may be known already, but not yet where it is.
            found.ok().filter(|f| f.data.has_addrs())
        };
        tokio::select! {
            Some(found) = web => return Some(found),
            Some(found) = name => return Some(found),
            else => {}
        }
        // Otherwise the answer may have got lost.
        if unknown && !again {
            return None;
        }
    }
    None
}

async fn dial(
    endpoint: &Endpoint,
    secrets: &Secrets,
    at: &[SocketAddr],
    alpn: &[u8],
    flow: &Arc<Flow>,
) -> Result<(Connection, SendStream, RecvStream)> {
    let mut address = EndpointAddr::new(secrets.host.public());
    address.addrs.extend(at.iter().map(|at| TransportAddr::Ip(*at)));
    let options = ConnectOptions::new().with_transport_config(quiet(flow.clone()));
    let connection = endpoint.connect_with_opts(address, alpn, options).await?.await?;
    let (mut say, mut hear) = connection.open_bi().await?;
    say.write_all(&secrets.proof(&connection)?).await?;
    let mut answer = [0];
    hear.read_exact(&mut answer).await?;
    ensure!(answer == [net::ENTER], "they said something else");
    Ok((connection, say, hear))
}

/// Where a way in is without anybody who could be asked for it. Outside of what Windows gives to programs by itself.
fn port(secrets: &Secrets) -> u16 {
    let id = secrets.host.public();
    20_000 + u16::from_be_bytes([id.as_bytes()[0], id.as_bytes()[1]]) % 25_000
}

/// The PCs of a friend that are on, as Tailscale says. It only knows them once they have met there.
async fn whereabouts(book: &Book, friend: &Friend) -> Vec<std::net::IpAddr> {
    let Some(owner) = book.owners().ok().and_then(|mut all| all.remove(&friend.tag())) else { return Vec::new() };
    let people = tokio::task::spawn_blocking(tailscale::people).await;
    let people = people.ok().and_then(Result::ok).unwrap_or_default();
    let pcs = people.into_iter().filter(|p| p.id == owner && !p.mine).flat_map(|p| p.pcs);
    pcs.filter(|(_, on)| *on).map(|(ip, _)| ip.into()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::friends::tests::friend;
    use std::net::Ipv4Addr;

    fn loopback() -> Net {
        Net::Loopback((Ipv4Addr::LOCALHOST, 0).into())
    }

    /// The other one of the two PCs.
    fn other(friend: &Friend) -> Friend {
        Friend { first: !friend.first, ..friend.clone() }
    }

    struct Side {
        endpoint: Endpoint,
        post: Arc<Post>,
        all: Arc<All>,
        heard: Arc<Mutex<Vec<Word>>>,
        serving: AbortHandle,
    }

    /// One friend's way in, and what is heard there.
    async fn side(friend: &Friend, hear: bool, allows: u8) -> Side {
        let secrets = friend.bell(false, today());
        let endpoint = net::endpoint(&loopback(), secrets.host.clone()).await.unwrap();
        endpoint.set_alpns(endpoint_alpns(hear));
        let heard = Arc::new(Mutex::new(Vec::new()));
        let tell: Tell = Arc::new({
            let heard = heard.clone();
            move |_, word| heard.lock().unwrap().push(word)
        });
        let allows = Mutex::new([(friend.name.clone(), allows)].into());
        let (look, posts, comes, asks, trial) = Default::default();
        let all = Arc::new(All { look, posts, allows, comes, asks, tell, hear, trial });
        let post = Post::new(friend.clone());
        all.posts.lock().unwrap().push(post.clone());
        let serving = serve(loopback(), endpoint.clone(), secrets.into(), post.clone(), watch::channel(false).0, all.clone());
        Side { endpoint, post, all, heard, serving: tokio::spawn(serving).abort_handle() }
    }

    impl Side {
        fn answers(&self, answer: Answer) {
            self.all.trial.lock().unwrap().as_mut().unwrap().answer.take().unwrap().send(answer).unwrap();
        }

        async fn until(&self, what: &[Word]) {
            let waiting = async {
                while *self.heard.lock().unwrap() != what {
                    sleep(Duration::from_millis(10)).await;
                }
            };
            let done = timeout(Duration::from_secs(5), waiting).await.is_ok();
            assert!(done, "{:?} instead of {what:?}", self.heard.lock().unwrap());
        }

        async fn calls(&self, other: &Side) -> tokio::task::JoinHandle<()> {
            let secrets = self.post.friend.bell(true, today());
            let at = other.endpoint.bound_sockets()[0];
            let ours = net::endpoint(&loopback(), SecretKey::generate()).await.unwrap();
            let (connection, mouth, hear) = dial(&ours, &secrets, &[at], ALPN, &Flow::new(1_000_000)).await.unwrap();
            let mouth = Mouth::new(mouth, PART, || 500_000);
            let (post, all) = (self.post.clone(), self.all.clone());
            tokio::spawn(async move {
                hold(post, all, connection, mouth, hear).await;
                ours.close().await
            })
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cards_use_the_first_post_with_each_name_on_each_refresh() {
        let ben = friend("ben");
        let (sam, ben) = (side(&ben, false, MAY_ASK).await, side(&other(&ben), false, 0).await);
        let _call = ben.calls(&sam).await;
        sam.until(&[Word::Here(true), Word::Allows(0)]).await;
        let offline = Post::new(friend("ben"));
        let other = Post::new(friend("pat"));
        assert!(routes(&[offline.clone(), sam.post.clone()]).is_empty());
        let cards = routes(&[other.clone(), sam.post.clone(), offline]);
        assert_eq!(cards.len(), 1);
        assert!(!cards["ben"].relayed);
        assert!(routes(&[other]).is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn friends_whose_beams_are_open_can_ask_and_answer() {
        let ben = friend("ben");
        let (sam, ben) = (side(&ben, false, MAY_ASK).await, side(&other(&ben), false, 0).await);
        let call = ben.calls(&sam).await;
        sam.until(&[Word::Here(true), Word::Allows(0)]).await;
        ben.until(&[Word::Here(true), Word::Allows(MAY_ASK)]).await;
        assert!(ben.post.say(ASK, &7u32.to_be_bytes()));
        sam.until(&[Word::Here(true), Word::Allows(0), Word::Ask(7)]).await;
        // Something that only a newer version knows harms nobody.
        sam.post.say(200, b"what");
        sam.post.say(NOT_NOW, &900u32.to_be_bytes());
        sam.post.say(COME, &[1]);
        ben.until(&[Word::Here(true), Word::Allows(MAY_ASK), Word::NotNow(900), Word::Come(true)]).await;
        assert!(Route::of(&ben.post.links.lock().unwrap()[0].connection).is_some_and(|r| !r.relayed));
        // The other side calls as well, which is no news, and neither is it when only one of the two ends.
        let _second = sam.calls(&ben).await;
        sleep(Duration::from_millis(200)).await;
        ben.post.links.lock().unwrap()[0].connection.close(0u32.into(), b"");
        call.await.unwrap();
        sleep(Duration::from_millis(200)).await;
        assert!(sam.post.is_linked() && !sam.heard.lock().unwrap().contains(&Word::Here(false)));
        sam.post.hang_up();
        let last = |side: &Side| side.heard.lock().unwrap().last().cloned();
        let gone = async {
            while last(&sam) != Some(Word::Here(false)) || last(&ben) != Some(Word::Here(false)) {
                sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(Duration::from_secs(5), gone).await.expect("both notice the end");
        assert!(!ben.post.say(ASK, &8u32.to_be_bytes()));
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "asks the public servers"]
    async fn a_friend_who_starts_at_the_same_time_is_found() {
        let net = Net::through("", false);
        let (names, way_in) = (DnsResolver::new(), SecretKey::generate());
        let id = way_in.public();
        assert!(timeout(LISTEN, find(&names, id, false)).await.expect("a no takes a moment").is_none());
        let opens = async {
            sleep(Duration::from_millis(500)).await;
            net::endpoint(&net, way_in).await.unwrap()
        };
        let (found, theirs) = tokio::join!(timeout(LISTEN, find(&names, id, true)), opens);
        assert!(found.unwrap().unwrap().data.has_addrs());
        theirs.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_friend_hears_of_the_beginning_and_of_the_end() {
        let anna = friend("anna");
        let bell = side(&anna, true, 0).await;
        let at = Some(bell.endpoint.bound_sockets()[0]);
        let ours = net::endpoint(&loopback(), SecretKey::generate()).await.unwrap();
        let first = bell::ring(&ours, &other(&anna), today(), at).await.unwrap();
        bell.until(&[Word::Shares(true)]).await;
        // A second call takes the place of the first, and that is no news.
        let second = bell::ring(&ours, &other(&anna), today(), at).await.unwrap();
        sleep(Duration::from_millis(200)).await;
        first.close(0u32.into(), b"");
        sleep(Duration::from_millis(200)).await;
        bell.until(&[Word::Shares(true)]).await;
        second.close(0u32.into(), b"");
        bell.until(&[Word::Shares(true), Word::Shares(false)]).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn whoever_does_not_want_to_hear_of_shares_does_not() {
        let anna = friend("anna");
        let bell = side(&anna, false, 0).await;
        let at = Some(bell.endpoint.bound_sockets()[0]);
        let ours = net::endpoint(&loopback(), SecretKey::generate()).await.unwrap();
        assert!(bell::ring(&ours, &other(&anna), today(), at).await.is_err());
        assert!(bell.heard.lock().unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nobody_else_can_call() {
        let anna = friend("anna");
        let side = side(&anna, true, MAY_ASK).await;
        let at = side.endpoint.bound_sockets()[0];
        let ours = net::endpoint(&loopback(), SecretKey::generate()).await.unwrap();
        // Another friend does not even know the address, and somebody who does has no proof.
        let ben = friend("ben").bell(true, today());
        assert!(!matches!(
            timeout(Duration::from_secs(2), dial(&ours, &ben, &[at], ALPN, &Flow::new(1_000_000))).await,
            Ok(Ok(_))
        ));
        let known = EndpointAddr::new(side.endpoint.id()).with_ip_addr(at);
        for alpn in [ALPN, speed::ALPN, bell::ALPN] {
            let connection = ours.connect(known.clone(), alpn).await.unwrap();
            let (mut say, mut hear) = connection.open_bi().await.unwrap();
            say.write_all(&[7; net::PROOF]).await.unwrap();
            assert!(hear.read_exact(&mut [0]).await.is_err());
        }
        // Nor is it a way to watch.
        assert!(ours.connect(known, net::ALPN).await.is_err());
        assert!(side.heard.lock().unwrap().is_empty());
    }

    /// The call of another beam than ours, which says whatever it wants.
    async fn strange_call(sam: &Side, ben: &Friend, alpn: &[u8]) -> (Endpoint, Connection, SendStream, RecvStream) {
        let ours = net::endpoint(&loopback(), SecretKey::generate()).await.unwrap();
        // As fast as it can.
        let (flow, at) = (Flow::new(2_000_000_000), sam.endpoint.bound_sockets()[0]);
        let (connection, say, hear) = dial(&ours, &ben.bell(true, today()), &[at], alpn, &flow).await.unwrap();
        (ours, connection, say, hear)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_friend_who_never_stops_talking_is_left() {
        let ben = friend("ben");
        let sam = side(&ben, false, MAY_ASK).await;
        let (_ours, connection, mut say, _hear) = strange_call(&sam, &other(&ben), ALPN).await;
        // The same again is no news, however often it comes.
        let allows = [ALLOWS, 0, 0, 1, MAY_ASK].repeat(1000);
        say.write_all(&allows).await.unwrap();
        say.write_all(&[ASK, 0, 0, 4, 0, 0, 0, 7]).await.unwrap();
        sam.until(&[Word::Here(true), Word::Allows(MAY_ASK), Word::Ask(7)]).await;
        // But this is work each time.
        let flood = async {
            for n in 0..5000u32 {
                let [a, b, c, d] = n.to_be_bytes();
                say.write_all(&[ASK, 0, 0, 4, a, b, c, d]).await?;
            }
            anyhow::Ok(())
        };
        _ = flood.await;
        timeout(Duration::from_secs(3), connection.closed()).await.expect("they are hung up on");
        sleep(Duration::from_millis(100)).await;
        let heard = sam.heard.lock().unwrap().len();
        assert!((MOST_SAID / 2..MOST_SAID + 5).contains(&heard), "{heard}");
        // Nor does it help to call again before a while has passed.
        let ours = net::endpoint(&loopback(), SecretKey::generate()).await.unwrap();
        let (secrets, at) = (other(&ben).bell(true, today()), sam.endpoint.bound_sockets()[0]);
        if let Ok((connection, ..)) = dial(&ours, &secrets, &[at], ALPN, &Flow::new(1_000_000)).await {
            timeout(Duration::from_secs(3), connection.closed()).await.expect("they are hung up on again");
        }
        assert_eq!(sam.heard.lock().unwrap().len(), heard);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_share_that_ended_with_a_crash_is_over_once_they_are_back() {
        let ben = friend("ben");
        let sam = side(&ben, false, MAY_ASK).await;
        // Nobody closes this one, as when the program is killed. For half a minute it looks alive.
        let (_ours, _connection, mut say, _hear) = strange_call(&sam, &other(&ben), ALPN).await;
        say.write_all(&[COME, 0, 0, 1, 1]).await.unwrap();
        sam.until(&[Word::Here(true), Word::Come(true)]).await;
        // Their beam starts again, and shares nothing.
        let again = side(&other(&ben), false, 0).await;
        let _call = again.calls(&sam).await;
        let over = async {
            while !sam.heard.lock().unwrap().contains(&Word::Come(false)) {
                sleep(Duration::from_millis(10)).await;
            }
        };
        assert!(timeout(Duration::from_secs(3), over).await.is_ok(), "{:?}", sam.heard.lock().unwrap());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn whoever_comes_back_hears_how_it_is_now() {
        let ben = friend("ben");
        let (sam, ben) = (side(&ben, false, 0).await, side(&other(&ben), false, 0).await);
        // Nobody is there to hear it.
        assert!(!ben.all.come(&ben.post, true));
        let _call = ben.calls(&sam).await;
        let begun = [Word::Here(true), Word::Allows(0), Word::Come(true)];
        sam.until(&begun).await;
        // A second link says the same, which is no news. The end is, and only once.
        let _second = sam.calls(&ben).await;
        sleep(Duration::from_millis(200)).await;
        ben.all.come(&ben.post, false);
        sleep(Duration::from_millis(200)).await;
        let news = sam.heard.lock().unwrap().iter().filter(|w| matches!(w, Word::Come(_))).cloned().collect::<Vec<_>>();
        assert_eq!(news, [Word::Come(true), Word::Come(false)]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_question_that_got_lost_is_asked_once_more() {
        let ben = friend("ben");
        let ours = side(&other(&ben), false, 0).await;
        let asks =
            |side: &Side| side.heard.lock().unwrap().iter().filter(|w| matches!(w, Word::Ask(_))).cloned().collect::<Vec<_>>();
        // Nobody is there, so nobody is asked later either.
        assert!(!ours.all.ask(&ours.post, 6));
        // Their beam has crashed, which nobody knows for half a minute. So the question goes nowhere.
        let _dead = strange_call(&ours, &ben, ALPN).await;
        ours.until(&[Word::Here(true)]).await;
        assert!(ours.all.ask(&ours.post, 7));
        let after = side(&ben, false, MAY_ASK).await;
        let _call = ours.calls(&after).await;
        after.until(&[Word::Here(true), Word::Allows(0), Word::Ask(7)]).await;
        // Once they have answered, it is over.
        after.post.say(NOT_NOW, &900u32.to_be_bytes());
        let answered = async {
            while ours.heard.lock().unwrap().last() != Some(&Word::NotNow(900)) {
                sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(Duration::from_secs(5), answered).await.unwrap();
        let _again = ours.calls(&after).await;
        sleep(Duration::from_millis(300)).await;
        assert_eq!(asks(&after), [Word::Ask(7)]);
        // So it is after a while without an answer.
        assert!(ours.all.ask(&ours.post, 8));
        ours.all.asks.lock().unwrap().values_mut().for_each(|a| a.1 -= COUNTS);
        let last = side(&ben, false, MAY_ASK).await;
        let _last = ours.calls(&last).await;
        sleep(Duration::from_millis(300)).await;
        assert_eq!(asks(&last), []);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_friend_holds_only_a_few_links() {
        let ben = friend("ben");
        let sam = side(&ben, false, 0).await;
        let mut calls = Vec::new();
        for _ in 0..3 * MOST_LINKS {
            calls.push(strange_call(&sam, &other(&ben), ALPN).await);
            sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(sam.post.links.lock().unwrap().len(), MOST_LINKS);
        // The newest ones are left.
        let open = calls.iter().map(|(_, connection, ..)| connection.close_reason().is_none()).collect::<Vec<_>>();
        assert!(open.iter().rev().take(MOST_LINKS).all(|o| *o) && open.iter().filter(|o| **o).count() == MOST_LINKS, "{open:?}");
        sam.until(&[Word::Here(true)]).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_test_that_is_cut_short_makes_room_for_the_next_one() {
        let ben = friend("ben");
        let (sam, ben) = (side(&ben, false, 0).await, side(&other(&ben), false, 0).await);
        let _test = asks_for_test(&ben, &sam, Default::default());
        sam.until(&[Word::Test(Test::Wanted)]).await;
        // As when the friend is renamed or removed, or when a new day begins.
        sam.serving.abort();
        sam.until(&[Word::Test(Test::Wanted), Word::Test(Test::Stopped)]).await;
        assert!(sam.all.trial.lock().unwrap().is_none());
        // Nobody is told twice.
        sleep(Duration::from_millis(200)).await;
        sam.until(&[Word::Test(Test::Wanted), Word::Test(Test::Stopped)]).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_test_uses_no_more_than_it_may_whatever_they_send() {
        let ben = friend("ben");
        let sam = side(&ben, false, 0).await;
        let (_ours, connection, _say, mut hear) = strange_call(&sam, &other(&ben), speed::ALPN).await;
        sam.until(&[Word::Test(Test::Wanted)]).await;
        sam.answers(Answer::Yes);
        hear.read_exact(&mut [0]).await.unwrap();
        // They allow a stream only once it has begun.
        let mut out = connection.open_uni().await.unwrap();
        let (noise, mut sent) = (vec![7; 1 << 16], 0);
        while sent < 200_000_000 && out.write_all(&noise).await.is_ok() {
            sent += noise.len();
        }
        // A bit more than what arrived was under way.
        assert!((40_000_000..60_000_000).contains(&sent), "{sent}");
        let broke = async {
            while !matches!(sam.heard.lock().unwrap().last(), Some(Word::Test(Test::Broke(_)))) {
                sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(Duration::from_secs(3), broke).await.expect("it ends at once");
        assert!(sam.all.trial.lock().unwrap().is_none());
    }

    /// Asks for a test, until `back` takes the question back.
    fn asks_for_test(ben: &Side, sam: &Side, back: Arc<Notify>) -> tokio::task::JoinHandle<Test> {
        let (post, all) = (ben.post.clone(), ben.all.clone());
        let at = sam.endpoint.bound_sockets()[0];
        tokio::spawn(async move {
            let ours = net::endpoint(&loopback(), SecretKey::generate()).await.unwrap();
            let flow = Flow::new(1_000_000);
            let secrets = post.friend.bell(true, today());
            let (connection, say, mut hear) = dial(&ours, &secrets, &[at], speed::ALPN, &flow).await.unwrap();
            let mut answer = [0];
            tokio::select! {
                read = hear.read_exact(&mut answer) => read.unwrap(),
                _ = back.notified() => {
                    connection.close(speed::STOPPED.into(), b"");
                    ours.close().await;
                    return Test::Stopped;
                }
            }
            if answer[0] != Answer::Yes as u8 {
                return if answer[0] == Answer::Busy as u8 { Test::Busy } else { Test::Refused };
            }
            // Slow enough for any PC that runs the tests.
            let never = Notify::new();
            let how = measured(&post, &all, &connection, &flow, (say, hear), true, |_| 8_000_000, &never).await;
            sleep(Duration::from_millis(200)).await;
            connection.close(0u32.into(), b"");
            how
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_connection_is_tested_once_a_friend_allows_it() {
        let ben = friend("ben");
        let (sam, ben) = (side(&ben, false, 0).await, side(&other(&ben), false, 0).await);
        let test = asks_for_test(&ben, &sam, Default::default());
        sam.until(&[Word::Test(Test::Wanted)]).await;
        // There is only ever one.
        assert_eq!(asks_for_test(&ben, &sam, Default::default()).await.unwrap(), Test::Busy);
        sam.answers(Answer::Yes);
        let Test::Done(ours) = test.await.unwrap() else { panic!("no result") };
        let theirs = async {
            loop {
                if let Some(Word::Test(Test::Done(outcome))) = sam.heard.lock().unwrap().last() {
                    return outcome.clone();
                }
                sleep(Duration::from_millis(10)).await;
            }
        };
        let theirs = timeout(Duration::from_secs(5), theirs).await.unwrap();
        // Both know the same about both ways.
        assert_eq!((ours.there / 1000, ours.back / 1000), (theirs.back / 1000, theirs.there / 1000));
        // On one PC everything gets through that may.
        assert!((6_000_000..=8_000_000).contains(&ours.there) && ours.back > 20_000_000, "{ours:?}");
        assert!(ours.used > 1_000_000 && ours.used < 80_000_000 && !ours.relayed && ours.pings.len() > 30, "{ours:?}");
        assert!(sam.all.trial.lock().unwrap().is_none(), "and then there can be another one");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nothing_is_tested_without_a_yes() {
        let ben = friend("ben");
        let (sam, ben) = (side(&ben, false, 0).await, side(&other(&ben), false, 0).await);
        let test = asks_for_test(&ben, &sam, Default::default());
        sam.until(&[Word::Test(Test::Wanted)]).await;
        sam.answers(Answer::NotNow);
        assert_eq!(test.await.unwrap(), Test::Refused);
        sam.until(&[Word::Test(Test::Wanted), Word::Test(Test::Refused)]).await;
        // Whoever takes the question back is not asked about any more.
        sam.heard.lock().unwrap().clear();
        let back = Arc::new(Notify::new());
        let test = asks_for_test(&ben, &sam, back.clone());
        sam.until(&[Word::Test(Test::Wanted)]).await;
        back.notify_one();
        assert_eq!(test.await.unwrap(), Test::Stopped);
        sam.until(&[Word::Test(Test::Wanted), Word::Test(Test::Stopped)]).await;
    }

    #[test]
    fn both_sides_know_the_port() {
        let anna = friend("anna");
        let day = today();
        assert_eq!(port(&anna.bell(true, day)), port(&other(&anna).bell(false, day)));
        assert_ne!(port(&anna.bell(true, day)), port(&anna.bell(false, day)));
        assert!((20_000..45_000).contains(&port(&anna.bell(true, day))));
    }
}
