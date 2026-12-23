//! The host's network side: lets viewers in, sends each one every frame, and watches their links.
use crate::code::Secrets;
use crate::codec::{Format, Packet};
use crate::host::Orders;
use crate::net::{self, Bye, Route, WANT_KEY, Welcome, frame_header};
use crate::pace::{Adapt, Flow, Sample, Verdict};
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use iroh::Endpoint;
use iroh::endpoint::{Accepting, Connection, RecvStream, SendStream, VarInt};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinSet;
use tokio::time::timeout;

/// n0's public relays are shared and rate limited.
const PUBLIC_RELAY_RATE: u64 = 8_000_000;
/// Time for a stranger to prove they know the code.
const PATIENCE: Duration = Duration::from_secs(5);
/// Strangers being checked at once.
const STRANGERS: usize = 16;

pub struct Room {
    pub orders: Orders,
    secrets: Secrets,
    max_viewers: usize,
    /// The user runs their own relay, so it may carry the full rate.
    own_relay: bool,
    members: Mutex<Vec<Member>>,
    count: AtomicU64,
}

struct Member {
    id: u64,
    packets: mpsc::Sender<Packet>,
    connection: Connection,
    flow: Arc<Flow>,
    /// Can decode AV1.
    av1: bool,
    /// The rate for this link. Nothing while its route is not settled yet.
    want: Option<u64>,
    /// When this link last filled up.
    full: Option<Instant>,
}

impl Room {
    pub fn new(secrets: Secrets, format: Format, max_viewers: usize, own_relay: bool) -> Arc<Self> {
        Arc::new(Self {
            orders: Orders::new(format, false),
            secrets,
            max_viewers,
            own_relay,
            members: Mutex::new(Vec::new()),
            count: AtomicU64::new(0),
        })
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

    /// Sends a piece of sound to every viewer. If it gets lost, it is not missed.
    pub fn send_sound(&self, piece: Bytes) {
        for member in self.members.lock().unwrap().iter() {
            _ = member.connection.send_datagram(piece.clone());
        }
    }

    /// Ends the share for everyone.
    pub fn close(&self) {
        for member in self.members.lock().unwrap().drain(..) {
            Bye::Ended.say(&member.connection);
        }
        self.orders.watched.store(false, Relaxed);
    }

    fn join(&self, connection: &Connection, flow: &Arc<Flow>, av1: bool) -> Option<(Seat<'_>, mpsc::Receiver<Packet>)> {
        let mut members = self.members.lock().unwrap();
        if members.len() >= self.max_viewers {
            return None;
        }

        let (packets, receiver) = mpsc::channel(self.format().fps as usize);
        let id = self.count.fetch_add(1, Relaxed) + 1;
        let (connection, flow) = (connection.clone(), flow.clone());
        members.push(Member { id, packets, connection, flow, av1, want: None, full: None });
        Some((Seat { room: self, id }, receiver))
    }

    /// Everyone gets the same stream, so the slowest link sets its rate.
    fn settle(&self) {
        let members = self.members.lock().unwrap();
        let Some(target) = members.iter().filter_map(|m| m.want).min() else { return };
        self.orders.watched.store(true, Relaxed);
        for member in members.iter() {
            member.flow.set(target, member.full.is_some_and(|t| t.elapsed() < Duration::from_secs(1)));
        }
        self.orders.bitrate.store(target, Relaxed);
        self.orders.av1.store(members.iter().filter(|m| m.want.is_some()).all(|m| m.av1), Relaxed);
    }

    /// Lets viewers in until the endpoint closes.
    pub async fn serve(self: Arc<Self>, endpoint: Endpoint) {
        let strangers = Arc::new(Semaphore::new(STRANGERS));
        while let Some(incoming) = endpoint.accept().await {
            let Ok(permit) = strangers.clone().try_acquire_owned() else {
                incoming.refuse();
                continue;
            };
            let room = self.clone();
            // Each viewer has a link of their own, so a speed of their own.
            let flow = Flow::new(self.orders.bitrate.load(Relaxed));
            let config = endpoint.create_server_config_builder(vec![net::ALPN.to_vec()]);
            let config = Arc::new(config.set_transport_config(net::transport(flow.clone(), true)).build());
            tokio::spawn(async move {
                let Ok(accepting) = incoming.accept_with(config) else { return };
                let Ok(Ok((connection, talk, av1))) = timeout(PATIENCE, room.check(accepting)).await else { return };
                drop(permit);
                room.attend(connection, flow, talk, av1).await;
            });
        }
    }

    /// Nothing is sent to someone who has not proven they know the code.
    async fn check(&self, accepting: Accepting) -> Result<(Connection, (SendStream, RecvStream), bool)> {
        let connection = accepting.await?;
        let close = Close(&connection);
        let (send, mut receive) = connection.accept_bi().await?;
        let mut hello = [0; net::HELLO];
        let read = receive.read_exact(&mut hello).await;
        let [proof @ .., av1] = &hello;
        if read.is_err() || !self.secrets.accepts(&connection, proof) {
            Bye::WrongCode.say(&connection);
            read?;
            anyhow::bail!("wrong code");
        }
        std::mem::forget(close);
        Ok((connection, (send, receive), *av1 != 0))
    }

    async fn attend(&self, connection: Connection, flow: Arc<Flow>, talk: (SendStream, RecvStream), av1: bool) {
        let (mut say, mut hear) = talk;
        let Some((seat, packets)) = self.join(&connection, &flow, av1) else {
            Bye::Full.say(&connection);
            return;
        };
        let Format { width, height, fps, .. } = self.format();
        if say.write_all(&Welcome { width, height, fps }.to_bytes()).await.is_ok() {
            // Held open: it ends when the connection does.
            let result = self.stream(&connection, &flow, &seat, packets, &mut hear).await;
            let why = match (result, Bye::from(&connection)) {
                (Ok(Verdict::TooSlow), _) => {
                    Bye::TooSlow.say(&connection);
                    "their connection is too slow for this stream"
                }
                _ => "left",
            };
            println!("  - viewer {} {why}", seat.id);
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
        self.announce(seat.id, &route, true);
        // Half speed at first, because the link is unknown. Unless others already watch.
        let start = if self.orders.watched.load(Relaxed) { self.orders.bitrate.load(Relaxed) } else { self.most(&route) / 2 };
        let mut adapt = self.adapt(&route, start);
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
                        adapt = self.adapt(&now, if other { self.most(&now) / 2 } else { adapt.want });
                        if other {
                            self.announce(seat.id, &now, false);
                        }
                        news = Some(false);
                    }
                    route = now;
                    let before = adapt.want;
                    adapt.limit(self.most(&route), self.least());
                    let oldest = line.overdue(adapt.want);
                    let Route { rtt, sent, lost, .. } = route;
                    let sample = Sample { at: Instant::now(), rtt, oldest, sent, lost, arrived: flow.delivered.load(Relaxed) };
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
                    if hold.is_some_and(|t| Instant::now() < t) {
                        continue;
                    }
                    if hold.take().is_some() {
                        self.orders.key.store(true, Relaxed);
                    }
                    match news.take() {
                        Some(full) => seat.want(adapt.want, full),
                        None => self.settle(),
                    }
                }
            }
        }
    }

    /// Waits a moment for a direct connection. It often takes over from a relay right after joining,
    /// and until then the relay's limit would slow everyone down.
    async fn settled(&self, connection: &Connection) -> Result<Route> {
        let joined = Instant::now();
        loop {
            if let Some(reason) = connection.close_reason() {
                return Err(reason.into());
            }
            match Route::of(connection) {
                Some(route) if self.most(&route) == self.format().bitrate || joined.elapsed() > Duration::from_secs(3) => {
                    return Ok(route);
                }
                _ => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    }

    fn adapt(&self, route: &Route, start: u64) -> Adapt {
        Adapt::new(self.most(route), start, self.least())
    }

    /// Below about a twelfth of the full rate there is no picture worth watching.
    fn least(&self) -> u64 {
        (self.format().bitrate / 12).max(1_000_000)
    }

    /// The highest rate for this route.
    fn most(&self, route: &Route) -> u64 {
        let cap = if route.relayed && !self.own_relay { PUBLIC_RELAY_RATE } else { u64::MAX };
        self.format().bitrate.min(cap)
    }

    fn announce(&self, id: u64, route: &Route, new: bool) {
        let Format { width, height, fps, bitrate } = self.format();
        let max = self.most(route);
        let what = if new { format!("+ viewer {id} joined") } else { format!("~ viewer {id} is now") };
        println!("  {what}, {}, {width}x{height}@{fps}, up to {} Mbps", route.describe(), max / 1_000_000);
        if max < bitrate {
            println!("    No direct connection was possible, so a shared relay limits the quality. --relay uses your own.");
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
    id: u64,
}

impl Seat<'_> {
    fn want(&self, rate: u64, full: bool) {
        if let Some(member) = self.room.members.lock().unwrap().iter_mut().find(|m| m.id == self.id) {
            member.want = Some(rate);
            if full {
                member.full = Some(Instant::now());
            }
        }
        self.room.settle();
    }
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        let mut members = self.room.members.lock().unwrap();
        members.retain(|m| m.id != self.id);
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

    /// Gives up on everything not yet delivered. The next frame has to be a keyframe.
    fn clear(&mut self) {
        for mut frame in self.under_way.drain(..) {
            _ = frame.stream.reset(VarInt::from_u32(0));
        }
        self.last = None;
    }
}

/// Opens a share on the network, under the identity that the code gives.
pub async fn open(net: &net::Net, room: &Arc<Room>) -> Result<Endpoint> {
    ensure!(room.max_viewers > 0, "--max-viewers must be at least 1");
    let endpoint = net::endpoint(net, room.secrets.host.clone()).await?;
    tokio::spawn(room.clone().serve(endpoint.clone()));
    Ok(endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::Coding;
    use crate::net::Net;
    use crate::watch::{self, Door, End, Shared};
    use iroh::{EndpointAddr, SecretKey};
    use std::net::Ipv4Addr;

    const CODE: &str = "abacus-abdomen-zoom-yam";
    const FORMAT: Format = Format { width: 1280, height: 720, fps: 120, bitrate: 20_000_000 };

    struct Rig {
        room: Arc<Room>,
        host: Endpoint,
        viewer: Endpoint,
        secrets: Secrets,
    }

    impl Rig {
        async fn new(max_viewers: usize) -> Self {
            let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
            let room = Room::new(Secrets::derive(CODE), FORMAT, max_viewers, false);
            let host = open(&net, &room).await.unwrap();
            let viewer = net::endpoint(&net, SecretKey::generate()).await.unwrap();
            Self { room, host, viewer, secrets: Secrets::derive(CODE) }
        }

        fn address(&self) -> EndpointAddr {
            EndpointAddr::new(self.host.id()).with_ip_addr(self.host.bound_sockets()[0])
        }

        fn door(&self, code: &str) -> Door {
            Door { endpoint: self.viewer.clone(), host: self.address(), secrets: Secrets::derive(code), av1: false }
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
            size: (1280, 720),
            made: 0,
            arrived: 0,
            data,
        }
    }

    fn shared() -> Shared {
        Shared::new()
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
        let door = rig.door(CODE);
        let mut sessions = Vec::new();
        for _ in 0..2 {
            sessions.push(door.join().await.unwrap());
        }
        let extra = door.join().await.map(|_| ()).unwrap_err();
        assert_eq!(extra.downcast_ref(), Some(&Bye::Full));

        rig.settled().await;
        rig.room.send_sound(Bytes::from_static(b"sound"));
        for session in &sessions {
            assert_eq!(session.connection.read_datagram().await.unwrap(), &b"sound"[..]);
        }
        let mut watching = Vec::new();
        for mut session in sessions {
            let (frames, received) = std::sync::mpsc::channel();
            watching.push((tokio::spawn(async move { watch::receive(&mut session, &frames, &shared()).await }), received));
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
    async fn av1_only_while_everyone_can_decode_it() {
        let rig = Rig::new(4).await;
        let (can, cannot) = (Door { av1: true, ..rig.door(CODE) }, rig.door(CODE));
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
    async fn a_wrong_code_is_turned_away() {
        let rig = Rig::new(4).await;
        let mut wrong = rig.door("abacus-abdomen-zoom-zen");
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
