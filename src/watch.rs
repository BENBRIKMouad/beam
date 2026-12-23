//! The viewer's network side: gets in, puts frames in order, and decides when each is due.
use crate::code::Secrets;
use crate::codec::Packet;
use crate::net::{self, Bye, Route, WANT_KEY, Welcome, read_frame};
use crate::sound;
use crate::telemetry::{micros, now};
use crate::viewer::Board;
use anyhow::{Context, Result, anyhow};
use bytes::Bytes;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::task::JoinSet;
use tokio::time::timeout;

pub struct Session {
    pub connection: Connection,
    pub welcome: Welcome,
    say: SendStream,
    _hear: RecvStream,
}

/// The way to a host.
pub struct Door {
    pub endpoint: Endpoint,
    pub host: EndpointAddr,
    pub secrets: Secrets,
    /// This GPU can decode AV1.
    pub av1: bool,
}

impl Door {
    /// Connects and proves knowledge of the code.
    pub async fn join(&self) -> Result<Session> {
        let connection = self.endpoint.connect(self.host.clone(), net::ALPN).await?;
        let talk = async {
            let (mut say, mut hear) = connection.open_bi().await?;
            say.write_all(&self.secrets.proof(&connection)?).await?;
            say.write_all(&[self.av1 as u8]).await?;
            let mut welcome = [0; Welcome::SIZE];
            hear.read_exact(&mut welcome).await?;
            Ok(Session { connection: connection.clone(), welcome: Welcome::from_bytes(welcome)?, say, _hear: hear })
        };
        let result: Result<Session> = timeout(Duration::from_secs(10), talk).await.context("the host did not answer")?;
        result.map_err(|e| Bye::from(&connection).map_or(e, Into::into))
    }

    /// Keeps trying to join for a while. The host may still be appearing on the network, or coming back.
    pub async fn persist(&self, patience: Duration) -> Result<Session> {
        let begun = Instant::now();
        loop {
            match self.join().await {
                Ok(session) => return Ok(session),
                Err(e) if e.is::<Bye>() && e.downcast_ref() != Some(&Bye::Full) => return Err(e),
                Err(e) if begun.elapsed() > patience => {
                    let lost = "Could not reach the host. Check the code, and that they are still sharing.";
                    return Err(if e.is::<Bye>() { e } else { anyhow!(lost) });
                }
                Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
    }

    /// Watches, and comes back after a dropped connection. Returns why it ended, if not by our choice.
    pub async fn stay(&self, mut session: Session, frames: Sender<Packet>, shared: &Shared) -> Option<String> {
        loop {
            match receive(&mut session, &frames, shared).await {
                End::Told(bye) => return Some(bye.to_string()),
                End::Closed => return None,
                End::Lost => {}
            }
            *shared.board.notice.lock().unwrap() = "Connection lost. Reconnecting...".into();
            match self.persist(Duration::from_secs(60)).await {
                Ok(again) => session = again,
                Err(e) => return Some(format!("The connection was lost. {e}")),
            }
            shared.board.notice.lock().unwrap().clear();
        }
    }
}

/// How the window and the network talk while watching.
#[derive(Clone)]
pub struct Shared {
    pub board: Arc<Board>,
    pub playout: Arc<Mutex<Playout>>,
    /// Sound as it arrives.
    pub sound: Sender<Bytes>,
    pub muted: Arc<AtomicBool>,
    /// The decoder cannot continue without a keyframe.
    pub want_key: Arc<Notify>,
}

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
    pub fn new() -> Self {
        let (sound, pieces) = channel();
        let (playout, muted) = (Arc::new(Mutex::new(Playout::new())), Arc::new(AtomicBool::new(false)));
        std::thread::spawn({
            let (playout, muted) = (playout.clone(), muted.clone());
            move || sound::play(pieces, playout, muted)
        });
        Self { board: Default::default(), playout, sound, muted, want_key: Default::default() }
    }
}

/// Receives until the connection ends.
pub async fn receive(session: &mut Session, frames: &Sender<Packet>, shared: &Shared) -> End {
    let connection = session.connection.clone();
    let mut order = Order::default();
    let mut reading = JoinSet::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let (mut bytes, mut since) = (0, Instant::now());
    shared.playout.lock().unwrap().restart();
    loop {
        tokio::select! {
            stream = connection.accept_uni() => match stream {
                Ok(stream) => { reading.spawn(read_frame(stream)); }
                Err(_) => return Bye::from(&connection).map_or(End::Lost, End::Told),
            },
            Some(read) = reading.join_next() => {
                // The host takes back frames that would come too late, which shows up here as an error.
                let Ok(Ok(packet)) = read else { continue };
                bytes += packet.data.len();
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
                    if frames.send(packet).is_err() {
                        return End::Closed;
                    }
                }
            }
            Ok(piece) = connection.read_datagram() => { _ = shared.sound.send(piece); }
            _ = shared.want_key.notified() => { _ = session.say.write_all(&[WANT_KEY]).await; }
            _ = tick.tick() => {
                let mbps = bytes as f64 * 8.0 / since.elapsed().as_secs_f64() / 1e6;
                (bytes, since) = (0, Instant::now());
                let route = Route::of(&connection).map_or("no route".into(), |r| r.describe());
                let playout = shared.playout.lock().unwrap();
                let delay = (playout.delay() + playout.hold) / 1000;
                drop(playout);
                *shared.board.stats.lock().unwrap() = format!("{mbps:.1} Mbps, {route}, {delay} ms buffer");
            }
        }
    }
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
    delay: i64,
    /// Longer still, because sound takes longer than the picture.
    pub hold: i64,
    counted: u32,
    began: i64,
}

impl Playout {
    const REMEMBER: i64 = 2_000_000;
    /// The first keyframe, and what queued behind it, say little about the link.
    const SETTLE: i64 = 400_000;
    const BASE: i64 = 20_000_000;
    const MOST: i64 = 250_000;

    pub fn new() -> Self {
        Self { history: VecDeque::new(), base: VecDeque::new(), delay: 0, hold: 0, counted: 0, began: 0 }
    }

    /// Forgets old trouble, after a jump or a new connection.
    pub fn restart(&mut self) {
        self.history.clear();
        self.base.clear();
        self.delay = 0;
        self.counted = 0;
    }

    /// Notes a frame that can now be decoded. Times are in microseconds.
    pub fn ready(&mut self, made: i64, now: i64) {
        let trip = now - made;
        self.history.push_back((now, trip));
        while self.history.front().is_some_and(|(at, _)| now - at > Self::REMEMBER) {
            self.history.pop_front();
        }
        // Keeps only values that can still become the minimum.
        while self.base.back().is_some_and(|(_, t)| *t >= trip) {
            self.base.pop_back();
        }
        self.base.push_back((now, trip));
        while self.base.front().is_some_and(|(at, _)| now - at > Self::BASE) {
            self.base.pop_front();
        }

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
        let need = (*late.select_nth_unstable(nth).1 + 1000).min(Self::MOST);
        // Up at once, down gently, so that motion and sound do not lurch.
        self.delay = need.max(self.delay - 1000 - (self.delay - need) / 10);
    }

    pub fn delay(&self) -> i64 {
        self.delay
    }

    /// The quickest trip lately, if known.
    pub fn base(&self) -> Option<i64> {
        self.base.front().map(|(_, trip)| *trip)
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
        Packet { number, after, key, coding: Coding::Hevc, size: (1280, 720), made: 0, arrived: 0, data: Default::default() }
    }

    fn numbers((packets, jumped): (Vec<Packet>, bool)) -> (Vec<u32>, bool) {
        (packets.iter().map(|p| p.number).collect(), jumped)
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
