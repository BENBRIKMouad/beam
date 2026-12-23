//! What the two sides agree on: how to connect, and how things look on the wire.
use crate::codec::{Coding, Packet};
use crate::pace::Flow;
use crate::telemetry::{micros, now};
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use iroh::endpoint::{Connection, QuicTransportConfig, RecvStream, VarInt, presets};
use iroh::{Endpoint, RelayMode, RelayUrl, SecretKey};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

pub const ALPN: &[u8] = b"beam/1";
/// How long the other side may be silent before the connection counts as lost.
pub const SILENCE: Duration = Duration::from_secs(5);
/// No honest frame comes close: the whole stream is at most 1 Gbit/s.
const MAX_FRAME: u32 = 16 << 20;

#[derive(Clone)]
pub enum Net {
    /// n0's address lookup, with n0's relays or one of the user's own.
    Internet { relay: Option<RelayUrl> },
    /// Only this address of this PC, for the bench and tests.
    Loopback(SocketAddr),
}

/// Why the host closed a connection.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Bye {
    WrongCode = 1,
    Full = 2,
    TooSlow = 3,
    Ended = 4,
}

impl Bye {
    pub fn say(self, connection: &Connection) {
        connection.close(VarInt::from_u32(self as u32), b"");
    }

    pub fn from(connection: &Connection) -> Option<Self> {
        let iroh::endpoint::ConnectionError::ApplicationClosed(close) = connection.close_reason()? else { return None };
        let all = [Self::WrongCode, Self::Full, Self::TooSlow, Self::Ended];
        all.into_iter().find(|b| *b as u64 == close.error_code.into_inner())
    }
}

impl std::error::Error for Bye {}

impl std::fmt::Display for Bye {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::WrongCode => "The host did not accept this code.",
            Self::Full => "This share already has as many viewers as it allows.",
            Self::TooSlow => "Your connection is too slow for this stream, so the host stopped sending.",
            Self::Ended => "The share has ended.",
        })
    }
}

/// What a host accepts from others is tiny, so that strangers cannot fill its memory.
pub fn transport(flow: Arc<Flow>, host: bool) -> QuicTransportConfig {
    let (streams, stream, all) = if host { (0, 1 << 10, 4 << 10) } else { (512, MAX_FRAME, 4 * MAX_FRAME) };
    QuicTransportConfig::builder()
        // Each frame has its own stream, and a slow link can have many under way.
        .max_concurrent_uni_streams(VarInt::from_u32(streams))
        .max_concurrent_bidi_streams(VarInt::from_u32(host as u32))
        // Without any at all, sending them would be refused too.
        .datagram_receive_buffer_size(Some(if host { 1 << 10 } else { 1 << 20 }))
        .stream_receive_window(VarInt::from_u32(stream))
        .receive_window(VarInt::from_u32(all))
        .send_window(4 * MAX_FRAME as u64)
        .max_idle_timeout(Some(SILENCE.try_into().expect("short enough")))
        .keep_alive_interval(Duration::from_secs(1))
        .congestion_controller_factory(flow)
        .build()
}

/// Viewers send next to nothing, so the default speed suits them.
pub async fn endpoint(net: &Net, identity: SecretKey) -> Result<Endpoint> {
    let builder = match net {
        Net::Internet { relay: None } => Endpoint::builder(presets::N0),
        Net::Internet { relay: Some(url) } => Endpoint::builder(presets::N0).relay_mode(RelayMode::custom([url.clone()])),
        Net::Loopback(address) => {
            Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled).clear_ip_transports().bind_addr(*address)?
        }
    };
    let builder =
        builder.secret_key(identity).alpns(vec![ALPN.to_vec()]).transport_config(transport(Flow::new(1_000_000), false));
    builder.bind().await.context("could not open a network socket")
}

/// What the viewer opens with: proof that it knows the code, and whether it can decode AV1.
pub const HELLO: usize = 33;
/// What the viewer may ask for afterwards.
pub const WANT_KEY: u8 = b'K';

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

/// Number, the number it builds on, when it was made, its size, and whether it is a keyframe and AV1.
const HEADER: usize = 21;

pub fn frame_header(packet: &Packet) -> Bytes {
    let mut out = Vec::with_capacity(HEADER);
    out.extend(packet.number.to_be_bytes());
    out.extend(packet.after.to_be_bytes());
    out.extend(packet.made.to_be_bytes());
    out.extend((packet.size.0 as u16).to_be_bytes());
    out.extend((packet.size.1 as u16).to_be_bytes());
    out.push(packet.key as u8 | ((packet.coding == Coding::Av1) as u8) << 1);
    out.into()
}

pub async fn read_frame(mut stream: RecvStream) -> Result<Packet> {
    let mut header = [0; HEADER];
    stream.read_exact(&mut header).await?;
    let data = stream.read_to_end(MAX_FRAME as usize).await?;
    let length = |at: usize| u16::from_be_bytes([header[at], header[at + 1]]) as u32;
    Ok(Packet {
        number: u32::from_be_bytes(header[..4].try_into().unwrap()),
        after: u32::from_be_bytes(header[4..8].try_into().unwrap()),
        made: i64::from_be_bytes(header[8..16].try_into().unwrap()),
        size: (length(16), length(18)),
        key: header[20] & 1 != 0,
        coding: if header[20] & 2 != 0 { Coding::Av1 } else { Coding::Hevc },
        arrived: micros(now()),
        data: data.into(),
    })
}

/// The path that carries the traffic.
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

    pub fn describe(&self) -> String {
        format!("{}, {} ms", if self.relayed { "relayed" } else { "direct" }, self.rtt.as_millis())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_rejects_nonsense() {
        let good = Welcome { width: 5120, height: 2160, fps: 120 };
        assert_eq!(Welcome::from_bytes(good.to_bytes()).unwrap(), good);
        assert!(Welcome::from_bytes([0xff; Welcome::SIZE]).is_err());
        assert!(Welcome::from_bytes([0; Welcome::SIZE]).is_err());
    }
}
