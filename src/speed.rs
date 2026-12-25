//! How good the connection between two friends is: ten seconds in which one PC sends as fast as it gets through, and then
//! the other. Nothing but noise goes over it, and never more than 80 MB, or hardly more if the other beam does not keep to
//! that.
use crate::net::Route;
use crate::pace::Flow;
use anyhow::{Result, bail, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream, VarInt};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;
use tokio::time::{Instant, interval, sleep, sleep_until, timeout};

/// Its own protocol on the way in that friends keep open for each other.
pub const ALPN: &[u8] = b"beam-test/1";
/// How long the friend has to answer.
pub const PATIENCE: Duration = Duration::from_secs(60);
/// All of it.
pub const LONG: Duration = Duration::from_secs(10);
/// First only the ping, and then one way after the other.
pub const PINGS: Duration = Duration::from_secs(2);
const WAY: Duration = Duration::from_secs(4);
/// Bits per second. More makes no difference for a picture, and with it there are 40 MB each way.
pub const MOST: u64 = 80_000_000;
/// Bytes that may come from them. Honest ones stay below 40 MB, and this is a tenth more.
const MOST_CAUGHT: u64 = MOST / 8 * WAY.as_secs() * 11 / 10;
/// What is tried first.
const START: u64 = 4_000_000;
const STEP: Duration = Duration::from_millis(200);
/// How much may be on its way at once.
pub const ROOM: u32 = 4 << 20;

// What both tell each other meanwhile, with a number of kilobits.
const SPEED: u8 = 1;
const END: u8 = 2;

/// Somebody stopped it. Anything else means that the connection broke.
pub const STOPPED: u32 = 1;

/// How it goes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub ran: Duration,
    pub ping: Duration,
    /// Bits per second from us to them, and from them to us, as far as that is known.
    pub there: u64,
    pub back: u64,
    /// Bytes.
    pub used: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    /// One after the other, over all of the time.
    pub pings: Vec<Duration>,
    pub relayed: bool,
    pub there: u64,
    pub back: u64,
    pub used: u64,
}

impl Outcome {
    /// While nothing else went over it. The middle one of all.
    pub fn ping(&self) -> Duration {
        let count = (PINGS.as_millis() / STEP.as_millis()) as usize;
        let mut first: Vec<_> = self.pings.iter().take(count).copied().collect();
        first.sort();
        first.get(first.len() / 2).copied().unwrap_or_default()
    }

    pub fn worst(&self) -> Duration {
        self.pings.iter().max().copied().unwrap_or_default()
    }
}

/// Finds out how much gets through. It tries more and more until the link is full, which shows when less arrives than was
/// sent or when the ping goes up, and then keeps close to that.
struct Probe {
    rate: u64,
    most: u64,
    /// The ping while nothing was sent.
    calm: Duration,
    /// By how much it goes up in the next step. After a full link it starts small again.
    growth: f64,
    /// Bits per second in the last steps: what arrived, and what was sent.
    last: VecDeque<u64>,
    sent: Vec<u64>,
    best: u64,
}

impl Probe {
    fn new(most: u64, calm: Duration) -> Self {
        Self { rate: START.min(most), most, growth: 2.0, calm, last: VecDeque::new(), sent: Vec::new(), best: 0 }
    }

    /// One step, in which this much arrived. Returns how fast to send in the next one.
    fn step(&mut self, arrived: u64, ping: Duration) -> u64 {
        self.last.push_back(arrived);
        if self.last.len() > 5 {
            self.last.pop_front();
        }
        // A second is long enough to mean something, and at the beginning there is less than that.
        if self.last.len() == 5 {
            self.best = self.best.max(self.last.iter().sum::<u64>() / 5);
        }
        let slow = ping > self.calm + (self.calm / 2).max(Duration::from_millis(40));
        // What was sent last is still on its way, or the answer to it.
        self.sent.push(self.rate);
        let under_way = 1 + (ping.as_secs_f64() / STEP.as_secs_f64()).ceil() as usize;
        let due = self.sent.len().checked_sub(under_way + 1).map_or(0, |i| self.sent[i].min(self.sent[i + 1]));
        if slow || arrived < due / 10 * 7 {
            self.growth = 1.05;
            self.rate = arrived.max(START / 8);
        } else {
            self.rate = (self.rate as f64 * self.growth) as u64;
            self.growth = (1.0 + (self.growth - 1.0) * 1.5).min(2.0);
        }
        self.rate = self.rate.min(self.most);
        self.rate
    }

    /// What got through, for as long as one can say.
    fn reached(&self) -> u64 {
        if self.best > 0 { self.best.min(self.most) } else { self.last.iter().sum::<u64>() / self.last.len().max(1) as u64 }
    }
}

/// Noise, so that nothing on the way can make it smaller.
fn noise() -> Vec<u8> {
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    let next = |_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x.to_le_bytes()
    };
    (0..2048).flat_map(next).collect()
}

/// Both sides run this at the same moment. `first` is the one who asked, and sends first. `most` is in bits per second,
/// and asked for again and again, because the way can change.
pub async fn run(
    connection: &Connection,
    flow: &Flow,
    mut say: SendStream,
    mut hear: RecvStream,
    first: bool,
    most: impl Fn(&Connection) -> u64,
    tell: impl Fn(Progress),
) -> Result<Outcome> {
    connection.set_max_concurrent_uni_streams(VarInt::from_u32(1));
    connection.set_receive_window(VarInt::from_u32(ROOM));
    let start = Instant::now();
    let begin = start + PINGS + if first { Duration::ZERO } else { WAY };
    let (there, back) = (AtomicU64::new(0), AtomicU64::new(0));
    let (sent, got) = (AtomicU64::new(0), AtomicU64::new(0));
    let pings = Mutex::new(Vec::new());

    let look = async {
        let mut steps = interval(STEP);
        while start.elapsed() < LONG {
            steps.tick().await;
            let ping = Route::of(connection).map_or(Duration::ZERO, |r| r.rtt);
            pings.lock().unwrap().push(ping);
            let used = sent.load(Relaxed) + got.load(Relaxed);
            tell(Progress { ran: start.elapsed().min(LONG), ping, there: there.load(Relaxed), back: back.load(Relaxed), used });
        }
        anyhow::Ok(())
    };
    let tell_them = async {
        sleep_until(begin).await;
        let calm = pings.lock().unwrap().last().copied().unwrap_or_default();
        let mut probe = Probe::new(most(connection), calm);
        flow.set(probe.rate, false);
        let before = flow.delivered.load(Relaxed);
        let mut out = connection.open_uni().await?;
        let pour = async {
            let noise = noise();
            let mut last = Instant::now();
            loop {
                sleep(Duration::from_millis(5)).await;
                // As much as a picture of that many bits a second. What a full link held up is not made good.
                let bytes = flow.rate() as f64 / 8.0 * last.elapsed().as_secs_f64().min(0.05);
                last = Instant::now();
                let mut left = bytes as usize;
                while left > 0 {
                    let some = left.min(noise.len());
                    if let Err(error) = out.write_all(&noise[..some]).await {
                        return anyhow::Error::from(error);
                    }
                    left -= some;
                }
            }
        };
        let steer = async {
            let mut last = (Instant::now(), before);
            // A little shorter, so that the two ways do not overlap.
            while begin.elapsed() < WAY - STEP {
                sleep(STEP).await;
                let now = (Instant::now(), flow.delivered.load(Relaxed));
                let arrived = ((now.1 - last.1) as f64 * 8.0 / (now.0 - last.0).as_secs_f64()) as u64;
                last = now;
                let ping = Route::of(connection).map_or(Duration::ZERO, |r| r.rtt);
                probe.most = most(connection);
                flow.set(probe.step(arrived, ping), false);
                there.store(probe.reached(), Relaxed);
                sent.store(now.1 - before, Relaxed);
            }
        };
        // On its own, because the noise can hold it up.
        let report = async {
            loop {
                sleep(STEP).await;
                if let Err(error) = say.write_all(&message(SPEED, there.load(Relaxed))).await {
                    return anyhow::Error::from(error);
                }
            }
        };
        tokio::select! {
            error = pour => bail!(error),
            error = report => bail!(error),
            _ = steer => {}
        }
        _ = out.reset(VarInt::from_u32(0));
        flow.set(1_000_000, false);
        sleep_until(start + LONG).await;
        say.write_all(&message(END, there.load(Relaxed))).await?;
        _ = say.finish();
        // Until it has arrived.
        _ = timeout(Duration::from_secs(3), say.stopped()).await;
        Ok(())
    };
    // Whoever sends far more than they should does not get to use up the data of this PC.
    let take = |bytes: usize| {
        let all = got.fetch_add(bytes as u64, Relaxed) + bytes as u64;
        if all > MOST_CAUGHT {
            connection.close(0u32.into(), b"");
            bail!("they sent more than they may");
        }
        Ok(())
    };
    let listen = async {
        loop {
            let mut said = [0; 5];
            hear.read_exact(&mut said).await?;
            take(said.len())?;
            back.store(u32::from_be_bytes([said[1], said[2], said[3], said[4]]) as u64 * 1000, Relaxed);
            if said[0] == END {
                return anyhow::Ok(());
            }
        }
    };
    let catch = async {
        let Ok(mut from) = connection.accept_uni().await else { return Ok(()) };
        // They reset it when their time is over.
        while let Ok(Some(chunk)) = from.read_chunk(1 << 16).await {
            take(chunk.len())?;
        }
        anyhow::Ok(())
    };
    let all = async { tokio::try_join!(look, tell_them, listen, catch) };
    timeout(LONG + Duration::from_secs(5), all).await??;
    let relayed = Route::of(connection).is_some_and(|r| r.relayed);
    ensure!(there.load(Relaxed) > 0 || back.load(Relaxed) > 0, "nothing got through");
    Ok(Outcome {
        pings: std::mem::take(&mut *pings.lock().unwrap()),
        relayed,
        there: there.load(Relaxed),
        back: back.load(Relaxed),
        used: sent.load(Relaxed) + got.load(Relaxed),
    })
}

fn message(kind: u8, bits: u64) -> [u8; 5] {
    let [a, b, c, d] = ((bits / 1000).min(u32::MAX as u64) as u32).to_be_bytes();
    [kind, a, b, c, d]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tries out a link that lets so much through, with a queue that fills up when there is more.
    fn over(capacity: u64, most: u64, ping: Duration) -> (u64, u64) {
        let mut probe = Probe::new(most, ping);
        let (mut rate, mut queue, mut all) = (probe.rate, 0.0f64, 0.0);
        // One hears of it later, by as long as the ping.
        let mut past = vec![0.0; 9];
        for _ in 0..19 {
            let seconds = STEP.as_secs_f64();
            queue += rate as f64 * seconds;
            let through = queue.min(capacity as f64 * seconds);
            // It holds a fifth of a second.
            queue = (queue - through).min(capacity as f64 / 5.0);
            all += through / 8.0;
            let now = ping + Duration::from_secs_f64(queue / capacity as f64);
            past.push(through / seconds);
            let late = now.as_secs_f64() / seconds;
            let at = |steps: f64| past[past.len() - 1 - steps as usize];
            let heard = at(late) * (1.0 - late.fract()) + at(late + 1.0) * late.fract();
            rate = probe.step(heard as u64, now);
        }
        (probe.reached(), all as u64)
    }

    #[test]
    fn it_finds_out_how_much_a_link_carries() {
        for capacity in [1_500_000, 6_000_000, 22_000_000, 48_000_000] {
            for ping in [5, 40, 200] {
                let (found, _) = over(capacity, MOST, Duration::from_millis(ping));
                assert!(found > capacity / 10 * 8 && found <= capacity, "{found} instead of {capacity} with {ping} ms");
            }
        }
    }

    #[test]
    fn it_never_takes_more_than_it_says() {
        let (found, bytes) = over(900_000_000, MOST, Duration::from_millis(10));
        assert!(found > MOST / 10 * 9 && found <= MOST, "{found}");
        assert!(bytes < 40_000_000, "{bytes}");
        let (found, _) = over(900_000_000, 8_000_000, Duration::from_millis(60));
        assert!(found <= 8_000_000);
    }

    #[test]
    fn the_ping_is_the_one_from_before_anything_was_sent() {
        let ms = Duration::from_millis;
        let pings = [ms(17); 10].into_iter().chain([ms(90); 40]).collect();
        let outcome = Outcome { pings, relayed: false, there: 1, back: 1, used: 1 };
        assert_eq!((outcome.ping(), outcome.worst()), (ms(17), ms(90)));
    }
}
