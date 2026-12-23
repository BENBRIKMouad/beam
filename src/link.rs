//! A bad network, simulated: a relay for UDP packets that delays, limits and loses them.
//!
//! The viewer only has an IPv6 address and the host only an IPv4 one, so they cannot find a way
//! around it, however hard iroh looks for one.
use crate::host::Clock;
use anyhow::Result;
use socket2::{Domain, Socket, Type};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub struct Conditions {
    /// One way.
    pub delay: Duration,
    /// Chance to lose a packet, each way.
    pub loss: f64,
    /// Bits per second each way. Can change while running.
    pub rate: AtomicU64,
    /// Queue in front of the bottleneck, as time at the current rate. Beyond that, packets are lost.
    pub buffer: Duration,
    /// Nothing gets through.
    pub cut: AtomicBool,
    /// Everything waits until then, as on Wi-Fi when someone else is sending.
    pub stalled: Mutex<Instant>,
}

/// Starts relaying to `host`. Returns the address viewers should use. Runs until the process ends.
pub fn start(host: SocketAddr, conditions: Arc<Conditions>) -> Result<SocketAddr> {
    let front = Arc::new(socket(SocketAddr::from((Ipv6Addr::LOCALHOST, 0)))?);
    let back = Arc::new(socket(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?);
    let address = front.local_addr()?;
    let viewer = Arc::new(OnceLock::new());
    for (from, to, upward) in [(front.clone(), back.clone(), true), (back, front, false)] {
        let (queue, queued) = channel();
        std::thread::spawn({
            let (conditions, viewer) = (conditions.clone(), viewer.clone());
            move || receive(&from, &conditions, &queue, |sender| _ = upward.then(|| viewer.set(sender)))
        });
        let viewer = viewer.clone();
        std::thread::spawn(move || deliver(&to, queued, || if upward { Some(host) } else { viewer.get().copied() }));
    }
    Ok(address)
}

/// With large buffers, so that only the simulated link loses packets.
fn socket(address: SocketAddr) -> Result<UdpSocket> {
    let socket = Socket::new(Domain::for_address(address), Type::DGRAM, None)?;
    socket.set_recv_buffer_size(8 << 20)?;
    socket.set_send_buffer_size(8 << 20)?;
    socket.bind(&address.into())?;
    Ok(socket.into())
}

fn receive(from: &UdpSocket, conditions: &Conditions, queue: &Sender<(Instant, Vec<u8>)>, note: impl Fn(SocketAddr)) {
    let mut buffer = [0; 65536];
    let mut free = Instant::now();
    loop {
        // Windows reports a closed port on the other side as an error here. Carry on.
        let Ok((size, sender)) = from.recv_from(&mut buffer) else { continue };
        note(sender);
        let now = Instant::now();
        free = free.max(now).max(*conditions.stalled.lock().unwrap());
        if conditions.cut.load(Relaxed) || rand::random_bool(conditions.loss) || free - now > conditions.buffer {
            continue;
        }
        free += Duration::from_secs_f64((size + 28) as f64 * 8.0 / conditions.rate.load(Relaxed) as f64);
        if queue.send((free + conditions.delay, buffer[..size].to_vec())).is_err() {
            return;
        }
    }
}

fn deliver(to: &UdpSocket, queued: Receiver<(Instant, Vec<u8>)>, address: impl Fn() -> Option<SocketAddr>) {
    let clock = Clock::new().expect("timer");
    for (due, data) in queued {
        clock.sleep(due.saturating_duration_since(Instant::now()));
        if let Some(address) = address() {
            _ = to.send_to(&data, address);
        }
    }
}
