//! What the two sides agree on: how to connect, and how things look on the wire.
use crate::codec::{Coding, Packet};
use crate::nudge;
use crate::pace::Flow;
use crate::private::Near;
use crate::telemetry::{micros, now};
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use iroh::dns::{BoxIter, DnsError, DnsResolver, Resolver, TxtRecordData};
use iroh::endpoint::{BindOpts, Connection, NetReportConfig, PortmapperConfig, QuicTransportConfig, RecvStream, VarInt, presets};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayMode, RelayUrl, SecretKey, TransportAddr};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, watch};

/// Goes up when two versions cannot talk to each other any more.
pub const VERSION: u8 = 3;
pub const ALPN: &[u8] = &[b'b', b'e', b'a', b'm', b'/', b'0' + VERSION];
/// How long the other side may be silent before the connection counts as lost.
pub const SILENCE: Duration = Duration::from_secs(5);
/// No honest frame comes close: the whole stream is at most 1 Gbit/s.
const MAX_FRAME: u32 = 16 << 20;

#[derive(Clone)]
pub enum Net {
    /// n0's address lookup, with n0's relays or one of the user's own. `ports` is whether the router may be asked to open some.
    Internet { relay: Option<RelayUrl>, ports: bool },
    /// Only through a public relay, for the bench.
    Relay,
    /// Only these networks, and no server at all.
    Private(Arc<[Near]>),
    /// Only this address of this PC, for the bench and tests.
    Loopback(SocketAddr),
}

impl Net {
    /// The internet, through this relay where there is no direct way. Without one, through n0's.
    pub fn through(relay: &str, ports: bool) -> Self {
        Self::Internet { relay: relay.parse().ok(), ports }
    }
}

/// Why the host closed a connection.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Bye {
    WrongCode = 1,
    Full = 2,
    TooSlow = 3,
    Ended = 4,
    NoRoute = 5,
    Refused = 6,
    Unanswered = 7,
    Used = 8,
    Busy = 9,
    Again = 10,
}

impl Bye {
    pub fn say(self, connection: &Connection) {
        connection.close(VarInt::from_u32(self as u32), b"");
    }

    pub fn from(connection: &Connection) -> Option<Self> {
        let iroh::endpoint::ConnectionError::ApplicationClosed(close) = connection.close_reason()? else { return None };
        let all = [
            Self::WrongCode,
            Self::Full,
            Self::TooSlow,
            Self::Ended,
            Self::NoRoute,
            Self::Refused,
            Self::Unanswered,
            Self::Used,
            Self::Busy,
            Self::Again,
        ];
        all.into_iter().find(|b| *b as u64 == close.error_code.into_inner())
    }
}

impl std::error::Error for Bye {}

/// What a host accepts from others is tiny, so that strangers cannot fill its memory.
pub fn transport(flow: Arc<Flow>, host: bool) -> QuicTransportConfig {
    let (streams, stream, all) = if host { (0, 1 << 10, 4 << 10) } else { (512, MAX_FRAME, 4 * MAX_FRAME) };
    QuicTransportConfig::builder()
        // Each frame has its own stream, and a slow link can have many under way.
        .max_concurrent_uni_streams(VarInt::from_u32(streams))
        .max_concurrent_bidi_streams(VarInt::from_u32(3 * host as u32))
        // Without any at all, sending them would be refused too.
        .datagram_receive_buffer_size(Some(if host { 1 << 10 } else { 1 << 20 }))
        .stream_receive_window(VarInt::from_u32(stream))
        .receive_window(VarInt::from_u32(all))
        .send_window(4 * MAX_FRAME as u64)
        .max_idle_timeout(Some(SILENCE.try_into().expect("short enough")))
        .keep_alive_interval(Duration::from_secs(1))
        // Packets overtake each other on real links, most of all through Tailscale. With QUIC's usual 3
        // packets and 1.125 round trips, one in ten counted as lost there although all of them arrived.
        .packet_threshold(100)
        .time_threshold(1.5)
        .congestion_controller_factory(flow)
        .build()
}

/// For the side that comes to a share. In a private one it comes from where the host's firewall expects it, unless
/// others on this PC do so already.
pub async fn visitor(net: &Net, identity: SecretKey) -> Result<Endpoint> {
    visitor_with(net, identity, None).await
}

/// Like `visitor`, sharing `names` with other endpoints so they do not all ask for the same server names at once.
pub async fn visitor_with(net: &Net, identity: SecretKey, names: Option<DnsResolver>) -> Result<Endpoint> {
    if matches!(net, Net::Private(_)) {
        for port in nudge::PORTS {
            if let Ok(endpoint) = endpoint_at(net, identity.clone(), port).await {
                return Ok(endpoint);
            }
        }
    }
    endpoint_with(net, identity, 0, names).await
}

pub async fn endpoint(net: &Net, identity: SecretKey) -> Result<Endpoint> {
    endpoint_at(net, identity, 0).await
}

/// `port` only counts for private ones. Viewers send next to nothing, so the default speed suits them.
pub async fn endpoint_at(net: &Net, identity: SecretKey, port: u16) -> Result<Endpoint> {
    endpoint_with(net, identity, port, None).await
}

/// How long an empty address answer (NODATA, e.g. no IPv6) is remembered so retries do not re-ask it over and over.
const EMPTY_TTL: Duration = Duration::from_secs(30);
/// Upper bound for one inner lookup; callers apply their own shorter timeouts on the outer `DnsResolver`.
const INNER_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_EMPTY: usize = 256;

/// A DNS resolver that merges simultaneous lookups for the same name and briefly remembers empty address answers.
pub fn names() -> DnsResolver {
    calm(DnsResolver::new())
}

/// Wraps `inner` so concurrent lookups for the same `(type, host)` share one wire query and empty A/AAAA answers are cached.
pub(crate) fn calm(inner: DnsResolver) -> DnsResolver {
    DnsResolver::custom(Calm::new(inner))
}

#[derive(Debug)]
struct Calm {
    inner: DnsResolver,
    v4: Arc<Coalesce<Ipv4Addr>>,
    v6: Arc<Coalesce<Ipv6Addr>>,
    txt: Arc<Coalesce<TxtRecordData>>,
}

impl Calm {
    fn new(inner: DnsResolver) -> Self {
        Self { inner, v4: Arc::new(Coalesce::new(true)), v6: Arc::new(Coalesce::new(true)), txt: Arc::new(Coalesce::new(false)) }
    }
}

#[derive(Debug)]
struct Coalesce<T> {
    running: Mutex<HashMap<String, watch::Sender<Option<Vec<T>>>>>,
    empty: Mutex<HashMap<String, Instant>>,
    cache_empty: bool,
}

impl<T: Clone + Send + Sync + 'static> Coalesce<T> {
    fn new(cache_empty: bool) -> Self {
        Self { running: Mutex::default(), empty: Mutex::default(), cache_empty }
    }

    fn key(host: &str) -> String {
        host.trim_end_matches('.').to_ascii_lowercase()
    }

    fn is_empty(&self, key: &str) -> bool {
        if !self.cache_empty {
            return false;
        }
        let mut empty = self.empty.lock().unwrap();
        match empty.get(key) {
            Some(at) if at.elapsed() < EMPTY_TTL => true,
            Some(_) => {
                empty.remove(key);
                false
            }
            None => false,
        }
    }

    fn remember_empty(&self, key: String) {
        if !self.cache_empty {
            return;
        }
        let mut empty = self.empty.lock().unwrap();
        let now = Instant::now();
        empty.retain(|_, at| now.saturating_duration_since(*at) < EMPTY_TTL);
        if empty.len() >= MAX_EMPTY {
            empty.clear();
        }
        empty.insert(key, now);
    }

    fn clear(&self) {
        self.empty.lock().unwrap().clear();
    }

    async fn resolve<F, Fut>(&self, host: String, ask: F) -> Result<BoxIter<T>, DnsError>
    where
        F: Fn(String) -> Fut,
        Fut: Future<Output = Result<Vec<T>, DnsError>>,
    {
        struct Leave<'a, T> {
            running: &'a Mutex<HashMap<String, watch::Sender<Option<Vec<T>>>>>,
            key: String,
            tx: watch::Sender<Option<Vec<T>>>,
        }
        impl<T> Drop for Leave<'_, T> {
            fn drop(&mut self) {
                let mut map = self.running.lock().unwrap();
                if map.get(&self.key).is_some_and(|cur| cur.same_channel(&self.tx)) {
                    map.remove(&self.key);
                }
            }
        }

        let key = Self::key(&host);
        loop {
            if self.is_empty(&key) {
                return Ok(Box::new(std::iter::empty()));
            }
            let wait = {
                let mut running = self.running.lock().unwrap();
                if let Some(tx) = running.get(&key) {
                    Ok(tx.subscribe())
                } else {
                    let (tx, _) = watch::channel(None);
                    running.insert(key.clone(), tx.clone());
                    Err(tx)
                }
            };
            match wait {
                Ok(mut rx) => {
                    if let Ok(found) = rx.wait_for(|v| v.is_some()).await {
                        let items = found.as_ref().expect("is_some").clone();
                        return Ok(Box::new(items.into_iter()));
                    }
                    // The leader failed or was cancelled; loop so one waiter tries next.
                }
                Err(tx) => {
                    let guard = Leave { running: &self.running, key: key.clone(), tx };
                    let items = ask(host.clone()).await?;
                    if items.is_empty() {
                        self.remember_empty(key);
                    }
                    let _ = guard.tx.send(Some(items.clone()));
                    drop(guard);
                    return Ok(Box::new(items.into_iter()));
                }
            }
        }
    }
}

impl Resolver for Calm {
    fn lookup_ipv4(&self, host: String) -> Pin<Box<dyn Future<Output = Result<BoxIter<Ipv4Addr>, DnsError>> + Send>> {
        let (inner, v4) = (self.inner.clone(), self.v4.clone());
        Box::pin(async move {
            v4.resolve(host, move |host| {
                let inner = inner.clone();
                async move {
                    let addrs = inner.lookup_ipv4(host, INNER_TIMEOUT).await?;
                    Ok(addrs
                        .filter_map(|ip| match ip {
                            IpAddr::V4(v4) => Some(v4),
                            IpAddr::V6(_) => None,
                        })
                        .collect())
                }
            })
            .await
        })
    }

    fn lookup_ipv6(&self, host: String) -> Pin<Box<dyn Future<Output = Result<BoxIter<Ipv6Addr>, DnsError>> + Send>> {
        let (inner, v6) = (self.inner.clone(), self.v6.clone());
        Box::pin(async move {
            v6.resolve(host, move |host| {
                let inner = inner.clone();
                async move {
                    let addrs = inner.lookup_ipv6(host, INNER_TIMEOUT).await?;
                    Ok(addrs
                        .filter_map(|ip| match ip {
                            IpAddr::V6(v6) => Some(v6),
                            IpAddr::V4(_) => None,
                        })
                        .collect())
                }
            })
            .await
        })
    }

    fn lookup_txt(&self, host: String) -> Pin<Box<dyn Future<Output = Result<BoxIter<TxtRecordData>, DnsError>> + Send>> {
        let (inner, txt) = (self.inner.clone(), self.txt.clone());
        Box::pin(async move {
            txt.resolve(host, move |host| {
                let inner = inner.clone();
                async move { Ok(inner.lookup_txt(host, INNER_TIMEOUT).await?.collect()) }
            })
            .await
        })
    }

    fn clear_cache(&self) {
        self.v4.clear();
        self.v6.clear();
        self.inner.clear_cache();
    }

    fn reset(&self) -> Box<dyn Resolver> {
        self.inner.reset();
        Box::new(Self::new(self.inner.clone()))
    }
}

/// With `names`, it looks up names together with others, so that each name is asked for once and not by all of them.
pub async fn endpoint_with(net: &Net, identity: SecretKey, port: u16, names: Option<DnsResolver>) -> Result<Endpoint> {
    // iroh asks Windows about its networks through COM. If that starts and stops on several threads at once, all of them
    // can hang for good.
    crate::capture::com();
    let builder = match net {
        Net::Internet { relay, ports } => {
            let mut builder = Endpoint::builder(presets::N0);
            if let Some(url) = relay {
                builder = builder.relay_mode(RelayMode::custom([url.clone()]));
            }
            // iroh asks for one by itself, besides router.rs.
            if *ports { builder } else { builder.portmapper_config(PortmapperConfig::Disabled) }
        }
        Net::Relay => Endpoint::builder(presets::N0).clear_ip_transports(),
        Net::Private(networks) => {
            // Without relays and lookups there is nobody to ask. The rest makes sure of it: the router is not
            // asked to open a port, and names would only be looked up on this PC, where nobody answers.
            let mut builder = Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Disabled)
                .clear_address_lookup()
                .portmapper_config(PortmapperConfig::Disabled)
                .net_report_config(NetReportConfig::minimal())
                .dns_resolver(DnsResolver::with_nameserver((Ipv4Addr::LOCALHOST, 9).into()))
                .clear_ip_transports();
            for near in networks.iter() {
                // Not a default route, so nobody in other networks is ever called. Whoever calls from there is
                // ignored later. But a guest who is in can move to another address, and iroh follows.
                let only = BindOpts::default().set_prefix_len(near.address.prefix_len()).set_is_default_route(false);
                builder = builder.bind_addr_with_opts((near.address.addr(), port), only)?;
            }
            builder
        }
        Net::Loopback(address) => {
            Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled).clear_ip_transports().bind_addr(*address)?
        }
    };
    let builder = match net {
        Net::Internet { .. } => builder.dns_resolver(names.unwrap_or_else(self::names)),
        Net::Relay => builder.dns_resolver(names.unwrap_or_else(self::names)),
        Net::Private(_) | Net::Loopback(_) => builder,
    };
    let builder =
        builder.secret_key(identity).alpns(vec![ALPN.to_vec()]).transport_config(transport(Flow::new(1_000_000), false));
    builder.bind().await.context("could not open a network socket")
}

/// Whether a connection failed because the other side speaks none of our languages.
pub fn another_version(error: &iroh::endpoint::ConnectError) -> bool {
    // How TLS says "no application protocol".
    const NONE_IN_COMMON: u64 = 0x100 + 120;
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(error) = cause {
        use iroh::endpoint::ConnectionError::*;
        match error.downcast_ref() {
            Some(ConnectionClosed(close)) => return u64::from(close.error_code) == NONE_IN_COMMON,
            Some(TransportError(e)) => return u64::from(e.code) == NONE_IN_COMMON,
            _ => cause = error.source(),
        }
    }
    false
}

/// Whether their version is older than ours, or None if that does not become clear.
pub async fn older(endpoint: &Endpoint, host: &EndpointAddr) -> Option<bool> {
    let speaks = async |version: u8| {
        let alpn = [b"beam/", &[b'0' + version][..]].concat();
        let connection = tokio::time::timeout(Duration::from_secs(3), endpoint.connect(host.clone(), &alpn)).await.ok()?.ok()?;
        connection.close(VarInt::from_u32(0), b"");
        Some(version)
    };
    // The nearest ones first.
    for distance in 1..=3 {
        for version in
            [VERSION.checked_sub(distance), Some(VERSION + distance)].into_iter().flatten().filter(|v| (1..=9).contains(v))
        {
            if speaks(version).await.is_some() {
                return Some(version < VERSION);
            }
        }
    }
    None
}

/// What the viewer opens with is proof that it knows the code.
pub const PROOF: usize = 32;
/// Then the viewer comes in, and says whether it can decode AV1.
pub const COME_IN: [u8; 2] = [0, 1];
/// It opens a second stream for the number that both people compare, in case the host will be asked.
pub const NUMBER: u8 = b'N';
/// The same, and its part of the number is followed by whom it is paired with. Versions before 0.3.0 do not look at that.
pub const NUMBER_AND_PAIRS: u8 = b'P';
/// Or it first asks, on a third stream, to be called back, and may come in through that connection instead.
/// Each side answers with where it calls from or can be reached.
pub const CALL_BACK: u8 = b'C';
/// What the host answers: the viewer has to wait until someone decides, or is in, and the welcome follows.
pub const WAIT: u8 = b'W';
pub const ENTER: u8 = b'E';
/// What the viewer may ask for while it watches.
pub const WANT_KEY: u8 = b'K';

/// Its identity, a length, and everywhere it may be reached.
pub fn address_bytes(address: &EndpointAddr) -> Vec<u8> {
    let places = address.addrs.iter().filter_map(|a| match a {
        TransportAddr::Relay(url) => Some(url.to_string()),
        TransportAddr::Ip(ip) => Some(ip.to_string()),
        _ => None,
    });
    let mut places = places.collect::<Vec<_>>().join(" ");
    if places.len() > MAX_PLACES {
        places.clear();
    }
    let mut out = address.id.as_bytes().to_vec();
    out.extend((places.len() as u16).to_be_bytes());
    out.extend(places.as_bytes());
    out
}

const MAX_PLACES: usize = 2048;
/// How many addresses of one viewer are tried. A PC with many networks has about ten.
const MOST_TRIED: usize = 16;

/// Whether the host may be sent to this relay: one of n0's, whichever they have by then, or its `own`.
fn is_known(relay: &RelayUrl, own: Option<&RelayUrl>) -> bool {
    let n0 = relay.host_str().is_some_and(|h| h.trim_end_matches('.').ends_with(".relay.n0.iroh.link"));
    own == Some(relay) || n0 && relay.scheme() == "https" && relay.port().is_none()
}

/// `own` is the relay that this side uses, if it is not one of n0's. Others are left out, because whoever says this has
/// not been let in yet, and could send us anywhere. A friend with such a relay is still tried at their addresses.
pub async fn read_address(stream: &mut RecvStream, own: Option<&RelayUrl>) -> Result<EndpointAddr> {
    let (mut id, mut length) = ([0; 32], [0; 2]);
    stream.read_exact(&mut id).await?;
    stream.read_exact(&mut length).await?;
    let length = u16::from_be_bytes(length) as usize;
    if length > MAX_PLACES {
        bail!("an address of {length} bytes");
    }
    let mut places = vec![0; length];
    stream.read_exact(&mut places).await?;
    let places = worth_trying(std::str::from_utf8(&places)?, own)?;
    Ok(EndpointAddr::new(PublicKey::from_bytes(&id)?).with_addrs(places))
}

fn worth_trying(places: &str, own: Option<&RelayUrl>) -> Result<Vec<TransportAddr>> {
    let (mut all, mut relay) = (Vec::<SocketAddr>::new(), None);
    for place in places.split_whitespace() {
        match place.parse() {
            Ok(ip) => all.push(ip),
            Err(_) => relay = Some(place.parse()?).filter(|r| is_known(r, own)).or(relay),
        }
    }
    // The public ones first, because this is for friends on the other side of a router.
    all.sort_by_key(|a| !public(a.ip()));
    Ok(all.into_iter().take(MOST_TRIED).map(TransportAddr::Ip).chain(relay.map(TransportAddr::Relay)).collect())
}

/// What the host tells a viewer it accepts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Welcome {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

impl Welcome {
    pub const SIZE: usize = 12;

    pub fn to_bytes(self) -> [u8; Self::SIZE] {
        let mut out = [0; Self::SIZE];
        for (chunk, value) in out.as_chunks_mut::<4>().0.iter_mut().zip([self.width, self.height, self.fps]) {
            chunk.copy_from_slice(&value.to_be_bytes());
        }
        out
    }

    pub fn from_bytes(bytes: [u8; Self::SIZE]) -> Result<Self> {
        let at = |i: usize| u32::from_be_bytes(bytes[i * 4..][..4].try_into().unwrap());
        let this = Self { width: at(0), height: at(1), fps: at(2) };
        let sane = (1..=8192).contains(&this.width) && (1..=8192).contains(&this.height) && (1..=240).contains(&this.fps);
        ensure!(sane, "the host sent a stream description that makes no sense");
        Ok(this)
    }
}

/// Number, the number it builds on, when it was made, its size, and whether it is a keyframe, AV1, a pause, one because
/// nobody is there, and one with full colours. Versions before 0.3.0 do not look at the fourth, and nobody gets the last
/// before saying `talk::FULL`.
const HEADER: usize = 21;

pub fn frame_header(packet: &Packet) -> Bytes {
    let mut out = Vec::with_capacity(HEADER);
    out.extend(packet.number.to_be_bytes());
    out.extend(packet.after.to_be_bytes());
    out.extend(packet.made.to_be_bytes());
    out.extend((packet.size.0 as u16).to_be_bytes());
    out.extend((packet.size.1 as u16).to_be_bytes());
    out.push(
        packet.key as u8
            | ((packet.coding == Coding::Av1) as u8) << 1
            | (packet.paused as u8) << 2
            | (packet.away as u8) << 3
            | (packet.full as u8) << 4,
    );
    out.into()
}

/// Bytes of frames that may be on their way in at once. Only a hostile host needs more.
pub const MOST_ARRIVING: usize = 64 << 20;

/// `room` is shared by all frames that are arriving.
pub async fn read_frame(mut stream: RecvStream, room: Arc<Semaphore>) -> Result<Packet> {
    let mut header = [0; HEADER];
    stream.read_exact(&mut header).await?;
    let (mut data, mut held) = (Vec::new(), room.try_acquire_many(0)?);
    while let Some(piece) = stream.read_chunk(1 << 20).await? {
        ensure!(data.len() + piece.len() <= MAX_FRAME as usize, "a frame that is far too large");
        held.merge(room.try_acquire_many(piece.len() as u32)?);
        data.extend_from_slice(&piece);
    }
    let length = |at: usize| u16::from_be_bytes([header[at], header[at + 1]]) as u32;
    Ok(Packet {
        number: u32::from_be_bytes(header[..4].try_into().unwrap()),
        after: u32::from_be_bytes(header[4..8].try_into().unwrap()),
        made: i64::from_be_bytes(header[8..16].try_into().unwrap()),
        size: (length(16), length(18)),
        key: header[20] & 1 != 0,
        paused: header[20] & 4 != 0,
        away: header[20] & 8 != 0,
        full: header[20] & 16 != 0,
        coding: if header[20] & 2 != 0 { Coding::Av1 } else { Coding::Hevc },
        arrived: micros(now()),
        data: data.into(),
    })
}

/// Turns everyone away from an endpoint that only connects to others. Otherwise they would queue there.
pub async fn refuse(endpoint: Endpoint) {
    while let Some(incoming) = endpoint.accept().await {
        incoming.refuse();
    }
}

/// A new endpoint that knows how others can reach it, to connect once more to whom `connection` leads to.
pub async fn reachable(net: &Net, connection: &Connection, names: Option<DnsResolver>) -> Result<Endpoint> {
    let open = async |net: Net| {
        let endpoint = endpoint_with(&net, SecretKey::generate(), 0, names.clone()).await?;
        let known = ready(&net, &endpoint).await;
        anyhow::Ok((endpoint, known))
    };
    // iroh asks several relays and waits three seconds for those that stay silent. The one that connects us
    // already works, and asking only that one takes about a second. But it may be silent about addresses.
    let relay = connection.paths().iter().find_map(|p| match p.remote_addr() {
        TransportAddr::Relay(url) => Some(url.clone()),
        _ => None,
    });
    let short = async {
        if let (Net::Internet { relay: None, ports }, Some(relay)) = (net, relay)
            && let Ok((endpoint, true)) = open(Net::Internet { relay: Some(relay), ports: *ports }).await
        {
            return endpoint;
        }
        std::future::pending().await
    };
    tokio::select! {
        endpoint = short => Ok(endpoint),
        opened = open(net.clone()) => Ok(opened?.0),
    }
}

/// Waits until an endpoint knows how others on the internet can reach it. False if it does not find out in time.
async fn ready(net: &Net, endpoint: &Endpoint) -> bool {
    let known = async {
        endpoint.online().await;
        while !endpoint.addr().ip_addrs().any(|a| public(a.ip())) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    matches!(net, Net::Loopback(_) | Net::Private(_)) || tokio::time::timeout(Duration::from_secs(5), known).await.is_ok()
}

/// Whether an address means the same to everyone on the internet.
pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            // Carriers and Tailscale use 100.64.0.0/10.
            let shared = ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64;
            !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || shared)
        }
        IpAddr::V6(ip) => ip.segments()[0] & 0xe000 == 0x2000,
    }
}

/// Waits for a direct path to carry the traffic. False if none does in time.
pub async fn direct(connection: &Connection, patience: Duration) -> bool {
    let begun = Instant::now();
    while connection.close_reason().is_none() && begun.elapsed() < patience {
        if Route::of(connection).is_some_and(|r| !r.relayed) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

/// How many confirmations have come through the relay although another path carries the traffic. See `detour`.
pub fn came_around(connection: &Connection) -> u64 {
    connection.paths().iter().filter(|p| p.is_relay() && !p.is_selected()).map(|p| p.stats().frame_rx.path_acks).sum()
}

/// The path that carries the traffic.
#[derive(Clone, Debug)]
pub struct Route {
    pub id: String,
    pub relayed: bool,
    pub rtt: Duration,
    /// Totals for this path, in bytes.
    pub sent: u64,
    pub lost: u64,
}

impl Route {
    pub fn of(connection: &Connection) -> Option<Self> {
        let paths = connection.paths();
        let path = paths.iter().find(|p| p.is_selected())?;
        let stats = path.stats();
        Some(Self {
            id: format!("{:?}", path.id()),
            relayed: path.is_relay(),
            rtt: stats.rtt,
            sent: stats.sent_bytes,
            lost: stats.lost_bytes,
        })
    }

    /// Where the other side is. None if this shows only a relay.
    pub fn origin(connection: &Connection) -> Option<IpAddr> {
        let paths = connection.paths();
        match paths.iter().find(|p| p.is_selected())?.remote_addr() {
            TransportAddr::Ip(address) => Some(address.ip().to_canonical()),
            _ => None,
        }
    }

    pub fn describe(&self) -> String {
        format!("{}, {} ms", if self.relayed { "relayed" } else { "direct" }, self.rtt.as_millis())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    type Asked = Arc<Mutex<Vec<String>>>;
    type Answer<T> = Pin<Box<dyn Future<Output = Result<BoxIter<T>, DnsError>> + Send>>;

    #[derive(Debug, Clone)]
    struct Nobody(Asked);

    impl Nobody {
        fn note<T: 'static>(&self, name: String) -> Answer<T> {
            self.0.lock().unwrap().push(name);
            Box::pin(async { Ok(Box::new(std::iter::empty()) as BoxIter<T>) })
        }
    }

    impl Resolver for Nobody {
        fn lookup_ipv4(&self, host: String) -> Answer<Ipv4Addr> {
            self.note(host)
        }

        fn lookup_ipv6(&self, host: String) -> Answer<std::net::Ipv6Addr> {
            self.note(host)
        }

        fn lookup_txt(&self, host: String) -> Answer<TxtRecordData> {
            self.note(host)
        }

        fn clear_cache(&self) {}

        fn reset(&self) -> Box<dyn Resolver> {
            Box::new(self.clone())
        }
    }

    /// Knows no name, so nothing leaves this PC, and notes what it was asked for.
    pub(crate) fn nobody_knows() -> (DnsResolver, Asked) {
        let asked = Asked::default();
        (DnsResolver::custom(Nobody(asked.clone())), asked)
    }

    #[derive(Debug, Clone)]
    struct Slow {
        asked: Asked,
        delay: Duration,
        v4: Vec<Ipv4Addr>,
        v6: Vec<std::net::Ipv6Addr>,
        txt: Vec<TxtRecordData>,
    }

    impl Slow {
        fn reply<T: Clone + Send + 'static>(&self, kind: &str, host: String, items: Vec<T>) -> Answer<T> {
            self.asked.lock().unwrap().push(format!("{kind} {host}"));
            let delay = self.delay;
            Box::pin(async move {
                tokio::time::sleep(delay).await;
                Ok(Box::new(items.into_iter()) as BoxIter<T>)
            })
        }
    }

    impl Resolver for Slow {
        fn lookup_ipv4(&self, host: String) -> Answer<Ipv4Addr> {
            self.reply("A", host, self.v4.clone())
        }

        fn lookup_ipv6(&self, host: String) -> Answer<std::net::Ipv6Addr> {
            self.reply("AAAA", host, self.v6.clone())
        }

        fn lookup_txt(&self, host: String) -> Answer<TxtRecordData> {
            self.reply("TXT", host, self.txt.clone())
        }

        fn clear_cache(&self) {}

        fn reset(&self) -> Box<dyn Resolver> {
            Box::new(self.clone())
        }
    }

    /// Simultaneous lookups for the same name must not multiply queries on the wire, and empty AAAA answers must not be
    /// re-asked on every retry.
    #[tokio::test(flavor = "multi_thread")]
    async fn calm_resolver_merges_concurrent_lookups_and_caches_empty_addresses() {
        let asked = Asked::default();
        let fake = Slow {
            asked: asked.clone(),
            delay: Duration::from_millis(60),
            v4: vec![Ipv4Addr::new(192, 0, 2, 1)],
            v6: Vec::new(),
            txt: Vec::new(),
        };
        let names = calm(DnsResolver::custom(fake));

        // 12 concurrent A lookups for the same host (including mixed case and trailing dot) ask once.
        let mut set = tokio::task::JoinSet::new();
        for i in 0..12 {
            let names = names.clone();
            let host = if i % 2 == 0 { "use1-1.relay.n0.iroh.link." } else { "USE1-1.relay.n0.iroh.link" };
            set.spawn(async move { names.lookup_ipv4(host, Duration::from_secs(2)).await.unwrap().collect::<Vec<_>>() });
        }
        while let Some(res) = set.join_next().await {
            assert_eq!(res.unwrap(), vec![IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))]);
        }
        let seen = asked.lock().unwrap().clone();
        assert_eq!(seen.len(), 1, "concurrent A lookups asked more than once: {seen:?}");

        // Empty AAAA (NODATA) is cached briefly so retries do not re-ask it over and over.
        asked.lock().unwrap().clear();
        for _ in 0..4 {
            let got: Vec<_> = names.lookup_ipv6("use1-1.relay.n0.iroh.link.", Duration::from_secs(2)).await.unwrap().collect();
            assert!(got.is_empty());
        }
        let seen = asked.lock().unwrap().clone();
        assert_eq!(seen.len(), 1, "empty AAAA was asked again: {seen:?}");
        names.clear_cache();
        let _ = names.lookup_ipv6("use1-1.relay.n0.iroh.link.", Duration::from_secs(2)).await.unwrap();
        assert_eq!(asked.lock().unwrap().len(), 2, "clear_cache must forget empty AAAA");

        // reset() forgets cached empty answers too, so a new network is checked afresh.
        let _ = names.lookup_ipv6("use1-1.relay.n0.iroh.link.", Duration::from_secs(2)).await.unwrap();
        names.reset();
        let _ = names.lookup_ipv6("use1-1.relay.n0.iroh.link.", Duration::from_secs(2)).await.unwrap();
        assert_eq!(asked.lock().unwrap().len(), 3, "reset must forget empty AAAA");

        // Empty TXT is NOT cached, so a host that starts sharing a moment later is found right away.
        asked.lock().unwrap().clear();
        for _ in 0..2 {
            let got: Vec<_> = names.lookup_txt("_iroh.abc.dns.iroh.link.", Duration::from_secs(2)).await.unwrap().collect();
            assert!(got.is_empty());
        }
        assert_eq!(asked.lock().unwrap().len(), 2, "TXT empty answers must not be cached");
    }

    /// Dropping the first caller mid-lookup must not strand another caller waiting on the same name.
    #[tokio::test(flavor = "multi_thread")]
    async fn calm_resolver_hands_off_when_leader_is_cancelled() {
        let asked = Asked::default();
        let fake = Slow {
            asked: asked.clone(),
            delay: Duration::from_millis(80),
            v4: vec![Ipv4Addr::new(198, 51, 100, 7)],
            v6: Vec::new(),
            txt: Vec::new(),
        };
        let names = calm(DnsResolver::custom(fake));

        let first = tokio::spawn({
            let names = names.clone();
            async move { names.lookup_ipv4("relay.example", Duration::from_secs(2)).await }
        });
        tokio::time::sleep(Duration::from_millis(15)).await;
        let second = tokio::spawn({
            let names = names.clone();
            async move { names.lookup_ipv4("relay.example", Duration::from_secs(2)).await.unwrap().collect::<Vec<_>>() }
        });
        tokio::time::sleep(Duration::from_millis(15)).await;
        first.abort();
        assert_eq!(second.await.unwrap(), vec![IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7))]);
    }

    #[test]
    fn welcome_rejects_nonsense() {
        let good = Welcome { width: 5120, height: 2160, fps: 120 };
        assert_eq!(Welcome::from_bytes(good.to_bytes()).unwrap(), good);
        assert!(Welcome::from_bytes([0xff; Welcome::SIZE]).is_err());
        assert!(Welcome::from_bytes([0; Welcome::SIZE]).is_err());
    }

    #[test]
    fn a_viewer_cannot_send_the_host_just_anywhere() {
        let own: RelayUrl = "https://relay.example.com/".parse().unwrap();
        // What an honest one says comes through whole.
        let mut address = EndpointAddr::new(SecretKey::generate().public());
        for ip in ["203.0.113.7:4000", "192.168.1.5:5000", "100.64.0.2:5000", "[2001:db8::1]:5000"] {
            address = address.with_ip_addr(ip.parse().unwrap());
        }
        for relay in iroh::defaults::prod::default_relay_map().urls::<Vec<_>>().into_iter().chain([own.clone()]) {
            let said = address_bytes(&address.clone().with_relay_url(relay.clone()));
            let tried = worth_trying(std::str::from_utf8(&said[34..]).unwrap(), Some(&own)).unwrap();
            assert_eq!(EndpointAddr::new(address.id).with_addrs(tried), address.clone().with_relay_url(relay));
        }
        // Another relay is left out, and the addresses still count.
        for relay in [
            own.as_str(),
            "https://use1-1.relay.n0.iroh.link:8443/",
            "http://use1-1.relay.n0.iroh.link/",
            "https://relay.n0.iroh.link.example.com/",
            "https://192.0.2.1/",
        ] {
            let tried = worth_trying(&format!("{relay} 192.0.2.9:1"), None).unwrap();
            assert_eq!(tried, [TransportAddr::Ip("192.0.2.9:1".parse().unwrap())], "{relay}");
        }
        // Of many addresses, those that lead through the internet come first.
        let near = (0..150).map(|n| format!("10.0.0.{n}:1 "));
        let tried = worth_trying(&near.chain(["203.0.113.7:4000".into()]).collect::<String>(), None).unwrap();
        assert_eq!((tried.len(), &tried[0]), (MOST_TRIED, &TransportAddr::Ip("203.0.113.7:4000".parse().unwrap())));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unfinished_frames_cannot_fill_the_memory() {
        let net = Net::Loopback((std::net::Ipv4Addr::LOCALHOST, 0).into());
        let viewer = endpoint(&net, SecretKey::generate()).await.unwrap();
        let host = endpoint(&net, SecretKey::generate()).await.unwrap();
        let address = EndpointAddr::new(viewer.id()).with_ip_addr(viewer.bound_sockets()[0]);
        let (sending, receiving) = tokio::join!(async { host.connect(address, ALPN).await.unwrap() }, async {
            viewer.accept().await.unwrap().await.unwrap()
        });

        // Three parts of 40 KB do not fit in 100 KB while none of them ends.
        let room = Arc::new(Semaphore::new(100_000));
        let (mut open, mut reading) = (Vec::new(), tokio::task::JoinSet::new());
        for n in 1..=3 {
            let mut stream = sending.open_uni().await.unwrap();
            stream.write_all(&[0; HEADER + 40_000]).await.unwrap();
            open.push(stream);
            reading.spawn(read_frame(receiving.accept_uni().await.unwrap(), room.clone()));
            // If all three came at the same moment, more than one could be turned away.
            while n < 3 && room.available_permits() > 100_000 - n * 40_000 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        assert!(reading.join_next().await.unwrap().unwrap().is_err());
        // The other two still arrive, and then the room is free again.
        for stream in &mut open {
            _ = stream.finish();
        }
        while let Some(read) = reading.join_next().await {
            assert_eq!(read.unwrap().unwrap().data.len(), 40_000);
        }
        assert_eq!(room.available_permits(), 100_000);
    }
}
