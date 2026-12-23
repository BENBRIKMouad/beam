//! How fast to send. One place decides, from what each viewer's link shows; QUIC only follows.
//!
//! Standard congestion control treats every lost packet as a full link, and 1% random loss would
//! hold it to a few Mbps. This one reacts to delay and to data that does not get through, like
//! video-call software does.
use iroh::endpoint::{Controller, ControllerFactory, ControllerMetrics, RttEstimator};
use std::any::Any;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// One connection's speed. The app sets it and the congestion controller obeys.
#[derive(Debug)]
pub struct Flow {
    /// The stream's bitrate.
    rate: AtomicU64,
    /// How fast packets may leave, in bits per second.
    pace: AtomicU64,
    /// Total bytes the other side has confirmed.
    pub delivered: AtomicU64,
}

impl Flow {
    pub fn new(rate: u64) -> Arc<Self> {
        Arc::new(Self { rate: rate.into(), pace: (rate * 4).into(), delivered: 0.into() })
    }

    /// Sending each frame quickly keeps delay down, but a link that just filled up needs to drain.
    pub fn set(&self, rate: u64, draining: bool) {
        self.rate.store(rate, Relaxed);
        self.pace.store(if draining { rate * 5 / 4 } else { rate * 4 }, Relaxed);
    }
}

impl ControllerFactory for Flow {
    fn build(self: Arc<Self>, _: Instant, mtu: u16) -> Box<dyn Controller> {
        Box::new(Follow { flow: self, rtt: Duration::from_millis(100), mtu })
    }
}

/// A QUIC congestion controller that sends at the rate the app chose.
#[derive(Debug, Clone)]
struct Follow {
    flow: Arc<Flow>,
    rtt: Duration,
    mtu: u16,
}

impl Controller for Follow {
    fn on_ack(&mut self, _: Instant, _: Instant, bytes: u64, _: u64, _: bool, rtt: &RttEstimator) {
        self.flow.delivered.fetch_add(bytes, Relaxed);
        self.rtt = rtt.get();
    }

    /// Losses are judged in `Adapt`, together with everything else.
    fn on_congestion_event(&mut self, _: Instant, _: Instant, _: bool, _: bool, _: u64, _: u64) {}

    fn on_mtu_update(&mut self, mtu: u16) {
        self.mtu = mtu;
    }

    fn window(&self) -> u64 {
        // Room for what the link holds, resends, and a tenth of a second of hiccup.
        let bytes = self.flow.rate.load(Relaxed) as f64 / 8.0 * (self.rtt.as_secs_f64() + 0.1) * 2.0;
        (bytes as u64).max(256 * 1024)
    }

    fn metrics(&self) -> ControllerMetrics {
        let rate = (self.flow.pace.load(Relaxed) / 8).max(100_000);
        let mut metrics = ControllerMetrics::default();
        metrics.congestion_window = self.window();
        metrics.pacing_rate = Some(rate);
        metrics.send_quantum = Some((rate / 1000).clamp(2 * self.mtu as u64, 64 * 1024));
        metrics
    }

    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(self.clone())
    }

    fn initial_window(&self) -> u64 {
        16 * self.mtu as u64
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

/// One look at a viewer's link. The byte counts are running totals.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub at: Instant,
    pub rtt: Duration,
    /// How overdue the oldest frame is that has not fully arrived.
    pub oldest: Duration,
    pub sent: u64,
    pub lost: u64,
    /// Confirmed by the other side.
    pub arrived: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    Fine,
    /// Frames still under way will come too late to be useful. Drop them, and send nothing for this
    /// long, so that the next one does not have to queue behind them.
    Late(Duration),
    /// Nothing gets through at all. Send nothing until something does.
    Silent,
    /// Even the lowest rate has not fitted for a while.
    TooSlow,
}

/// Picks one viewer's rate.
#[derive(Debug)]
pub struct Adapt {
    pub want: u64,
    max: u64,
    floor: u64,
    recent: VecDeque<Sample>,
    /// Lowest round trip in this and the previous period: the link with nothing queued.
    quiet: [Duration; 2],
    quiet_since: Option<Instant>,
    /// Since when the link has been in trouble.
    trouble: Option<Instant>,
    /// Since when it has been in trouble at the lowest rate.
    hopeless: Option<Instant>,
    cut: Option<Instant>,
    /// The round trip at that time.
    cut_rtt: Duration,
    /// What had arrived when the link went silent.
    silent: Option<u64>,
    rose: Option<Instant>,
    /// What the link could carry when it was last full.
    capacity: Option<(u64, Instant)>,
}

impl Adapt {
    /// The best and the lowest useful rate can change with the size of the picture.
    pub fn limit(&mut self, max: u64, floor: u64) {
        (self.max, self.floor) = (max, floor.min(max));
        self.want = self.want.clamp(self.floor, self.max);
    }

    /// `floor` is the lowest rate worth sending.
    pub fn new(max: u64, start: u64, floor: u64) -> Self {
        Self {
            want: start.min(max),
            max,
            floor: floor.min(max),
            recent: VecDeque::new(),
            quiet: [Duration::MAX; 2],
            quiet_since: None,
            trouble: None,
            hopeless: None,
            cut: None,
            cut_rtt: Duration::ZERO,
            silent: None,
            rose: None,
            capacity: None,
        }
    }

    pub fn update(&mut self, s: Sample) -> Verdict {
        /// Long enough to tell a full link from a hiccup, and to measure what it still delivers.
        const LOOK: Duration = Duration::from_millis(150);
        const QUIET_PERIOD: Duration = Duration::from_secs(15);
        /// How long to stay below a known limit before testing it again.
        const TRUST: Duration = Duration::from_secs(20);
        if self.silent == Some(s.arrived) {
            return Verdict::Silent;
        }
        if self.silent.take().is_some() {
            // What was measured before and during the silence says nothing about now.
            self.recent.clear();
            self.trouble = None;
        }
        let since = |t: Option<Instant>| t.map_or(Duration::MAX, |t| s.at.saturating_duration_since(t));

        if since(self.quiet_since) > QUIET_PERIOD {
            self.quiet = [Duration::MAX, self.quiet[0]];
            self.quiet_since = Some(s.at);
        }
        self.quiet[0] = self.quiet[0].min(s.rtt);
        let quiet = self.quiet[0].min(self.quiet[1]);

        self.recent.push_back(s);
        while self.recent.len() > 2 && s.at - self.recent[1].at >= LOOK {
            self.recent.pop_front();
        }
        let first = self.recent[0];
        if s.at - first.at < LOOK {
            return Verdict::Fine;
        }
        let rate = |now: u64, then: u64| (now.saturating_sub(then) as f64 * 8.0 / (s.at - first.at).as_secs_f64()) as u64;
        let (sent, lost, arrived) = (rate(s.sent, first.sent), rate(s.lost, first.lost), rate(s.arrived, first.arrived));

        // A resend takes one more round trip, and two in a row happen on a healthy lossy link.
        let late = s.oldest > quiet * 4 + Duration::from_millis(80);
        let queued = s.rtt > quiet + (quiet / 2).max(Duration::from_millis(30));
        let losing = lost * 100 > sent * 12 && sent > 200_000;
        if late || queued || losing {
            let began = *self.trouble.get_or_insert(s.at);
            let waiting = since(Some(began)) < LOOK || since(self.cut) < quiet * 2 + Duration::from_millis(350);
            if !waiting && arrived == 0 {
                // A dead link, not a slow one. The rate is not to blame.
                self.silent = Some(s.arrived);
                return Verdict::Silent;
            }
            let again = self.cut.is_some_and(|cut| cut >= began);
            if !waiting && again && !late && !losing && s.rtt + Duration::from_millis(10) > self.cut_rtt {
                // Sending less did not shorten the round trip, so the delay is not our queue.
                (self.quiet, self.capacity, self.trouble) = ([s.rtt; 2], None, None);
                return Verdict::Fine;
            }
            if self.want == self.floor {
                self.hopeless.get_or_insert(s.at);
                if since(self.hopeless) > Duration::from_secs(5) {
                    return Verdict::TooSlow;
                }
            }
            // Measure for a moment before cutting, and give the last cut time to show.
            if waiting {
                return Verdict::Fine;
            }
            // A full link delivers what it can carry. A nearly idle one says nothing about that, and
            // neither does one that only just came back from a hiccup.
            let telling = sent > self.want / 2 && (queued || again);
            let carries = if telling { arrived.min(self.want) } else { self.want };
            if telling {
                self.capacity = Some((carries, s.at));
            }
            (self.cut, self.cut_rtt) = (Some(s.at), s.rtt);
            // Either start over with an empty queue, or go low enough for it to drain.
            let start_over = late || losing;
            self.want = (carries * if start_over { 85 } else { 70 } / 100).clamp(self.floor, self.max);
            return if start_over { Verdict::Late(s.rtt.saturating_sub(quiet)) } else { Verdict::Fine };
        }
        self.trouble = None;
        if since(self.cut) > Duration::from_secs(1) {
            self.hopeless = None;
        }

        // Rise only while the picture needs the rate, or nothing is learned from it.
        let pause = Duration::from_millis(1500);
        if sent > self.want * 6 / 10 && self.want < self.max && since(self.cut) > pause && since(self.rose) > pause {
            // Every step costs a keyframe, so take large ones until the link has shown a limit.
            let mut next = if self.cut.is_none() { self.want * 3 / 2 } else { self.want * 5 / 4 };
            if let Some((capacity, when)) = self.capacity
                && since(Some(when)) < TRUST
            {
                next = next.min(capacity * 9 / 10);
            }
            // Not for a gain too small to see.
            if next > self.want * 11 / 10 || next >= self.max {
                self.want = next.min(self.max);
                self.rose = Some(s.at);
            }
        }
        Verdict::Fine
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `Adapt` against a link of `capacity` with 100 ms of buffer. Returns the time in
    /// seconds, the rate and the queueing delay at each step.
    fn settle(adapt: &mut Adapt, capacity: impl Fn(f64) -> f64, loss: f64, seconds: f64) -> Vec<(f64, u64, f64)> {
        let start = Instant::now();
        let (mut sent, mut lost, mut arrived, mut queue) = (0.0, 0.0, 0.0, 0.0f64);
        let mut log = Vec::new();
        for step in 0..(seconds / 0.05) as u64 {
            let t = step as f64 * 0.05;
            let link = capacity(t);
            let offered = adapt.want as f64 * 0.05;
            sent += offered / 8.0;
            let served = (queue + offered).min(link * 0.05);
            arrived += served / 8.0;
            queue += offered - served;
            let overflow = (queue - link * 0.1).max(0.0);
            queue -= overflow;
            lost += overflow / 8.0 + offered * loss / 8.0;
            let delay = queue / link;
            let verdict = adapt.update(Sample {
                at: start + Duration::from_secs_f64(t),
                rtt: Duration::from_secs_f64(0.03 + delay),
                oldest: Duration::from_secs_f64(0.07 + delay + if overflow > 0.0 { 0.2 } else { 0.0 }),
                sent: sent as u64,
                lost: lost as u64,
                arrived: arrived as u64,
            });
            assert_ne!(verdict, Verdict::TooSlow, "at {t} s");
            log.push((t, adapt.want, delay));
        }
        log
    }

    #[test]
    fn random_loss_alone_does_not_slow_it_down() {
        let mut adapt = Adapt::new(36_000_000, 18_000_000, 3_000_000);
        settle(&mut adapt, |_| 1e9, 0.03, 20.0);
        assert_eq!(adapt.want, 36_000_000);
    }

    #[test]
    fn a_smaller_link_is_fitted_quickly_and_growth_is_found_again() {
        let mut adapt = Adapt::new(36_000_000, 18_000_000, 3_000_000);
        let log = settle(&mut adapt, |t| if (2.0..20.0).contains(&t) { 13e6 } else { 40e6 }, 0.0, 60.0);
        for (t, want, delay) in &log {
            if (4.0..20.0).contains(t) {
                assert!(*want < 14_500_000 && *want > 7_000_000, "{want} at {t} s");
                assert!(*delay < 0.08, "queue of {delay} s at {t} s");
            }
        }
        assert_eq!(log.last().unwrap().1, 36_000_000);
    }

    #[test]
    fn a_hopeless_link_is_given_up_on() {
        let mut adapt = Adapt::new(36_000_000, 18_000_000, 3_000_000);
        let start = Instant::now();
        let gave_up = (0..400u64).find(|step| {
            let at = start + Duration::from_millis(step * 50);
            let rtt = Duration::from_millis(if *step == 0 { 30 } else { 900 });
            adapt.update(Sample { at, rtt, oldest: Duration::from_secs(2), sent: step * 20_000, lost: 0, arrived: step * 5_000 })
                == Verdict::TooSlow
        });
        let seconds = gave_up.expect("never gave up") as f64 * 0.05;
        assert!((5.0..15.0).contains(&seconds), "after {seconds} s");
    }

    /// Runs a link with room to spare whose round trip and deliveries change over time.
    fn watch(rtt: impl Fn(f64) -> f64, alive: impl Fn(f64) -> bool, seconds: f64) -> Vec<(f64, u64, Verdict)> {
        let mut adapt = Adapt::new(36_000_000, 36_000_000, 3_000_000);
        let start = Instant::now();
        let (mut sent, mut lost, mut arrived, mut heard) = (0, 0, 0, 0.0);
        let mut log = Vec::new();
        for step in 0..(seconds / 0.05) as u64 {
            let t = step as f64 * 0.05;
            let bytes = adapt.want / 160;
            sent += bytes;
            if alive(t) {
                arrived += bytes;
                heard = t;
            } else {
                lost += bytes;
            }
            let sample = Sample {
                at: start + Duration::from_secs_f64(t),
                rtt: Duration::from_secs_f64(rtt(t)),
                oldest: Duration::from_secs_f64(t - heard + rtt(t)),
                sent,
                lost,
                arrived,
            };
            let verdict = adapt.update(sample);
            log.push((t, adapt.want, verdict));
        }
        log
    }

    #[test]
    fn a_longer_route_is_not_mistaken_for_a_full_link() {
        let log = watch(|t| if t < 3.0 { 0.03 } else { 0.08 }, |_| true, 30.0);
        assert!(log.iter().all(|(_, want, verdict)| *want > 20_000_000 && *verdict != Verdict::TooSlow));
        assert!(log.iter().filter(|(t, _, _)| *t > 10.0).all(|(_, want, _)| *want == 36_000_000));
    }

    #[test]
    fn a_hiccup_costs_little_and_silence_nothing() {
        for length in [0.3, 0.6, 4.0] {
            let log = watch(|_| 0.03, |t| !(3.0..3.0 + length).contains(&t), 15.0);
            let least = log.iter().map(|(_, want, _)| *want).min().unwrap();
            assert!(least >= 30_000_000, "fell to {least} after {length} s");
            assert_eq!(log.last().unwrap().1, 36_000_000);
        }
    }
}
