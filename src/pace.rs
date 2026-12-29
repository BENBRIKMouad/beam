//! How fast to send. One place decides, from what each viewer's link shows; QUIC only follows.
//!
//! Standard congestion control treats every lost packet as a full link, and 1% random loss would
//! hold it to a few Mbps. This one reacts to delay and to data that does not get through, like
//! video-call software does.
use iroh::endpoint::{Connection, Controller, ControllerFactory, ControllerMetrics, PathId, RttEstimator};
use std::any::Any;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};

/// One connection's speed. The app sets it and the congestion controller obeys.
#[derive(Debug)]
pub struct Flow {
    /// The stream's bitrate.
    rate: AtomicU64,
    /// How fast packets may leave, in bits per second.
    pace: AtomicU64,
    /// Large pictures go out slowly, so that they do not flood the link. That takes longer.
    pub even: AtomicBool,
    /// Total bytes the other side has confirmed.
    pub delivered: AtomicU64,
    /// How often a packet was let out although the window was full, see `knock`.
    knocks: AtomicU64,
    /// What had been confirmed when `knock` last looked.
    known: AtomicU64,
}

impl Flow {
    pub fn new(rate: u64) -> Arc<Self> {
        Arc::new(Self {
            rate: rate.into(),
            pace: (rate * 4).into(),
            even: false.into(),
            delivered: 0.into(),
            knocks: 0.into(),
            known: 0.into(),
        })
    }

    pub fn rate(&self) -> u64 {
        self.rate.load(Relaxed)
    }

    /// Sending each frame quickly keeps delay down, but a link that just filled up needs to drain.
    pub fn set(&self, rate: u64, draining: bool) {
        self.rate.store(rate, Relaxed);
        let pace = match (self.even.load(Relaxed), draining) {
            (true, _) => rate * 11 / 10,
            (_, true) => rate * 5 / 4,
            _ => rate * 4,
        };
        self.pace.store(pace, Relaxed);
    }

    /// Asks a silent viewer for an answer. What went into a cut counts as under way until something newer is answered. It
    /// fills the window, and QUIC itself asks less and less often, so the picture came back seconds after the network.
    pub fn knock(&self, connection: &Connection) {
        let delivered = self.delivered.load(Relaxed);
        if self.known.swap(delivered, Relaxed) != delivered {
            return;
        }
        let paths = connection.paths();
        let Some(path) = paths.iter().find(|p| p.is_selected()) else { return };
        let (Some(follow), Some(way)) = (Follow::of(connection, path.id()), connection.quic_path(path.id())) else { return };
        if follow.is_stuck(Instant::now()) {
            self.knocks.fetch_add(1, Relaxed);
            _ = way.ping();
        }
    }
}

impl ControllerFactory for Flow {
    fn build(self: Arc<Self>, _: Instant, mtu: u16) -> Box<dyn Controller> {
        let knocks = self.knocks.load(Relaxed);
        let rtt = Duration::from_millis(100);
        Box::new(Follow { flow: self, rtt, mtu, answered: None, waiting: None, asked: None, knocks })
    }
}

/// While this lives, waits end within a millisecond or two. Windows rounds them up to 15 otherwise, and QUIC, which waits
/// after every few packets, took 200 ms for a keyframe on a link that could have had it in 40.
pub struct Punctual;

impl Punctual {
    pub fn new() -> Self {
        unsafe { timeBeginPeriod(1) };
        Self
    }
}

impl Drop for Punctual {
    fn drop(&mut self) {
        unsafe { timeEndPeriod(1) };
    }
}

/// A QUIC congestion controller that sends at the rate the app chose.
#[derive(Debug, Clone)]
struct Follow {
    flow: Arc<Flow>,
    rtt: Duration,
    mtu: u16,
    /// When the newest packet was sent that the other side has confirmed.
    answered: Option<Instant>,
    /// Since when no answer has come although something is under way, and when the last packet went out.
    waiting: Option<Instant>,
    asked: Option<Instant>,
    /// The knocks that have had their packet.
    knocks: u64,
}

impl Follow {
    fn of(connection: &Connection, path: PathId) -> Option<Box<Self>> {
        connection.congestion_state(path)?.into_any().downcast().ok()
    }

    /// Whether answers are overdue and nothing goes out that could bring one. On a slow or full link they keep coming.
    fn is_stuck(&self, now: Instant) -> bool {
        let longer = |t: Option<Instant>, than| t.is_some_and(|t| now.saturating_duration_since(t) >= than);
        longer(self.waiting, Duration::from_millis(300).max(self.rtt * 3)) && longer(self.asked, Duration::from_millis(200))
    }
}

/// When we sent the newest packet that the other side has confirmed, on this path.
pub fn answered(connection: &Connection, path: PathId) -> Option<Instant> {
    Follow::of(connection, path)?.answered
}

impl Controller for Follow {
    fn on_packet_sent(&mut self, now: Instant, _: u16, _: u64) {
        self.waiting.get_or_insert(now);
        self.asked = Some(now);
        self.knocks = self.flow.knocks.load(Relaxed);
    }

    fn on_ack(&mut self, _: Instant, sent: Instant, bytes: u64, _: u64, _: bool, rtt: &RttEstimator) {
        self.answered = self.answered.max(Some(sent));
        self.flow.delivered.fetch_add(bytes, Relaxed);
        self.rtt = rtt.get();
    }

    fn on_end_acks(&mut self, now: Instant, under_way: u64, _: bool, _: Option<u64>) {
        self.waiting = (under_way > 0).then_some(now);
    }

    /// Losses are judged in `Adapt`, together with everything else.
    fn on_congestion_event(&mut self, _: Instant, _: Instant, _: bool, _: bool, _: u64, _: u64) {}

    fn on_mtu_update(&mut self, mtu: u16) {
        self.mtu = mtu;
    }

    fn window(&self) -> u64 {
        if self.knocks != self.flow.knocks.load(Relaxed) {
            return u64::MAX;
        }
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
    /// A keyframe is on its way, and not for longer than one takes at this rate. It queues for a moment.
    pub burst: bool,
    /// Bytes that have yet to arrive, including those that wait for their turn to be sent.
    pub waiting: u64,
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
    /// How much longer than usual pictures may take. See `care::Policy`.
    pub wait: Duration,
    max: u64,
    floor: u64,
    recent: VecDeque<Sample>,
    /// Lowest round trip in this and the previous period: the link with nothing queued.
    quiet: [Duration; 2],
    quiet_since: Option<Instant>,
    /// The lowest round trip ever.
    shortest: Duration,
    /// Since when the link has been in trouble.
    trouble: Option<Instant>,
    /// Since when it has been in trouble at the lowest rate.
    hopeless: Option<Instant>,
    cut: Option<Instant>,
    /// Until when the last cut takes to show.
    draining: Option<Instant>,
    /// The round trip at that time.
    cut_rtt: Duration,
    /// What had arrived when the link went silent, and when that was.
    silent: Option<(u64, Instant)>,
    rose: Option<Instant>,
    /// What the link could carry when it was last full.
    capacity: Option<(u64, Instant)>,
    /// How much more than that to try, for each second since. Less after it turned out to be true.
    hope: f64,
    /// When the picture last needed more than the link took.
    missed: Option<Instant>,
}

impl Adapt {
    /// Whether the picture is worse than it could be because of this link. A low rate alone does not say so, since a
    /// calm picture needs no more, and it only rises when needed.
    pub fn is_held_back(&self, now: Instant) -> bool {
        self.missed.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(5))
    }

    const HOPE: f64 = 0.05;

    /// The best and the lowest useful rate can change with the size of the picture.
    pub fn limit(&mut self, max: u64, floor: u64) {
        (self.max, self.floor) = (max, floor.min(max));
        self.want = self.want.clamp(self.floor, self.max);
    }

    /// `floor` is the lowest rate worth sending.
    pub fn new(max: u64, start: u64, floor: u64) -> Self {
        Self {
            want: start.min(max),
            wait: Duration::ZERO,
            max,
            floor: floor.min(max),
            recent: VecDeque::new(),
            quiet: [Duration::MAX; 2],
            quiet_since: None,
            shortest: Duration::MAX,
            trouble: None,
            hopeless: None,
            cut: None,
            draining: None,
            cut_rtt: Duration::ZERO,
            silent: None,
            rose: None,
            capacity: None,
            hope: Self::HOPE,
            missed: None,
        }
    }

    /// Answers come another way for now, and need longer. So that is no queue, and starts a new comparison.
    pub fn new_round_trip(&mut self, rtt: Duration) {
        (self.quiet, self.shortest, self.trouble) = ([rtt; 2], rtt, None);
        self.recent.clear();
    }

    /// Pictures are sent again after a while without any. What was measured before says nothing about now.
    pub fn go_on(&mut self, rtt: Duration) {
        self.new_round_trip(rtt);
        self.hopeless = None;
    }

    /// Whether everything sent has arrived or is known to be lost, so that waiting any longer is no use.
    pub fn drained(&mut self, s: Sample) -> bool {
        let empty = s.sent.saturating_sub(s.lost + s.arrived) < 20_000;
        if empty {
            let soon = s.at + self.quiet[0].min(self.quiet[1]).min(s.rtt) * 2 + Duration::from_millis(350);
            self.draining = self.draining.map(|t| t.min(soon));
        }
        empty
    }

    pub fn update(&mut self, s: Sample) -> Verdict {
        /// Long enough to tell a full link from a hiccup.
        const LOOK: Duration = Duration::from_millis(150);
        /// On Wi-Fi the round trip wobbles all the time. Only a queue keeps it long for this whole while, and then the
        /// link shows what it can carry.
        const STEADY: Duration = Duration::from_millis(300);
        /// The longest look back, for losses at a low rate. Fewer bytes than `ENOUGH` say little: a single lost packet
        /// would be a large part of them.
        const MEMORY: Duration = Duration::from_secs(2);
        const ENOUGH: u64 = 40_000;
        const QUIET_PERIOD: Duration = Duration::from_secs(15);
        if self.silent.is_some_and(|(arrived, _)| arrived == s.arrived) {
            return Verdict::Silent;
        }
        if let Some((_, began)) = self.silent.take() {
            // Nor does it count as trouble that a lower rate would have avoided.
            self.hopeless = self.hopeless.map(|t| t + s.at.saturating_duration_since(began));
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
        self.shortest = self.shortest.min(s.rtt);

        self.recent.push_back(s);
        while self.recent.len() > 2 && s.at - self.recent[1].at >= MEMORY {
            self.recent.pop_front();
        }
        // The newest one that is at least this old, or the oldest.
        let ago = |long: Duration| *self.recent.iter().rev().find(|r| s.at - r.at >= long).unwrap_or(&self.recent[0]);
        if s.at - ago(LOOK).at < LOOK {
            return Verdict::Fine;
        }
        let rate = |now: u64, then: u64, first: Sample| {
            (now.saturating_sub(then) as f64 * 8.0 / (s.at - first.at).as_secs_f64().max(0.05)) as u64
        };
        let steady = ago(STEADY);
        let (sent, arrived) = (rate(s.sent, steady.sent, steady), rate(s.arrived, steady.arrived, steady));

        // Some delay is better than a poor picture. A resend takes one more round trip, and two in a row happen on a
        // healthy lossy link.
        let late = s.oldest > quiet * 4 + Duration::from_millis(200) + self.wait;
        let least = self.recent.iter().rev().take_while(|r| s.at - r.at <= STEADY).map(|r| r.rtt).min().unwrap_or(s.rtt);
        let queue = if s.at - steady.at >= STEADY { least.saturating_sub(quiet) } else { Duration::ZERO };
        // What was lost before the last cut has been answered already.
        let answered = |r: &&Sample| self.draining.is_none_or(|t| r.at >= t);
        let looks = || self.recent.iter().rev().take_while(answered).filter(|r| s.at - r.at >= LOOK);
        let first = *looks().find(|r| s.sent - r.sent >= ENOUGH).or(looks().last()).unwrap_or(&s);
        let (tried, lost) = (rate(s.sent, first.sent, first), rate(s.lost, first.lost, first));
        // Far below the rate, it is not to blame. Before the first picture, the two PCs only look for the best way to each
        // other, and a few lost packets are most of what they send.
        let losing = lost * 100 > tried * 12 && tried > self.want / 4 && s.sent - first.sent >= ENOUGH / 2;
        // What waits here can be dropped, so that only what the network holds has to drain.
        let behind =
            Duration::from_secs_f64((s.waiting as f64 * 8.0 / arrived.max(100_000) as f64).min(3.0)).saturating_sub(quiet);
        // While as much arrives as is sent, a short queue does not grow, and it may also be the wobble of a weak Wi-Fi.
        let growing = arrived * 100 < sent * 93 || lost * 100 > tried * 5 || behind > Duration::from_millis(300) + self.wait;
        let queued = queue > (quiet / 2).max(Duration::from_millis(if growing { 60 } else { 100 }));
        if late || queued || losing {
            let began = *self.trouble.get_or_insert(s.at);
            let waiting = s.burst || since(Some(began)) < LOOK || self.draining.is_some_and(|t| s.at < t);
            if !waiting && arrived == 0 {
                // A dead link, not a slow one. The rate is not to blame.
                self.silent = Some((s.arrived, s.at));
                return Verdict::Silent;
            }
            let again = self.cut.is_some_and(|cut| cut >= began);
            // No route gets this much longer, but a slow link can queue seconds of data.
            let plausible = s.rtt < self.shortest + Duration::from_millis(500);
            if !waiting && again && !late && !losing && plausible && s.rtt + Duration::from_millis(10) > self.cut_rtt {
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
            // After a stall, as Wi-Fi often has, everything arrives at once. That link is not full.
            if !losing && arrived > self.want * 12 / 10 && since(Some(began)) < Duration::from_secs(1) {
                return Verdict::Fine;
            }
            // Measure for a moment before cutting, and give the last cut time to show.
            if waiting {
                return Verdict::Fine;
            }
            // A full link delivers what it can carry. A nearly idle one says nothing about that, and
            // neither does one that only just came back from a hiccup.
            // What is under way takes this long to arrive. The round trip only shows it afterwards.
            let under_way = s.sent.saturating_sub(s.lost + s.arrived) as f64 * 8.0;
            let queue = Duration::from_secs_f64((under_way / arrived.max(100_000) as f64).min(3.0)).saturating_sub(quiet);
            let long = queue > Duration::from_millis(400) + self.wait || behind > Duration::from_millis(300) + self.wait;
            let telling = long || sent > self.want / 2 && (queued || again);
            // Without a long queue, a calm picture may just not have needed more. And while much is lost or held up for a
            // moment, less arrives than the link could carry.
            let known = match queue.max(behind) {
                _ if !long => self.want * 7 / 10,
                time if time < Duration::from_secs(1) => self.want * 4 / 10,
                _ => 0,
            };
            let carries = if telling { arrived.clamp(known, self.want) } else { self.want };
            if telling {
                self.capacity = Some((carries, s.at));
            }
            // Going up was a mistake, so be slower to try again.
            let mistake = since(self.rose) < Duration::from_secs(3);
            self.hope = if mistake { (self.hope / 2.0).max(Self::HOPE / 3.0) } else { Self::HOPE };
            (self.cut, self.cut_rtt) = (Some(s.at), s.rtt);
            self.missed = Some(s.at);
            // With a long queue, start over with an empty one. A short one drains by itself, and nothing has to be dropped.
            let start_over = late || long;
            self.want = (carries * if queued && !start_over { 80 } else { 85 } / 100).clamp(self.floor, self.max);
            let ours = s.rtt.saturating_sub(quiet);
            let wait = if start_over { queue.max(ours) } else { Duration::ZERO };
            // What is left free by the lower rate empties the queue, and that is a fifth.
            let empties = if start_over { wait } else { (ours * 5).min(Duration::from_secs(1)) };
            self.draining = Some(s.at + empties + quiet * 2 + Duration::from_millis(350));
            return if start_over { Verdict::Late(wait) } else { Verdict::Fine };
        }
        self.trouble = None;
        if since(self.cut) > Duration::from_secs(1) {
            self.hopeless = None;
        }

        // Rise only while the picture needs the rate, or nothing is learned from it.
        let fresh = self.cut.is_none();
        let pause = if fresh { (quiet * 3).max(Duration::from_millis(500)) } else { Duration::from_millis(1500) };
        // The first moment counts as a rise.
        self.rose.get_or_insert(s.at);
        if !fresh && sent > self.want * 6 / 10 && self.want < self.max {
            self.missed = Some(s.at);
        }
        // Where there is a queue, there is no more to have.
        let free = queue < Duration::from_millis(60) && since(self.cut) > pause && since(self.rose) > pause;
        if free && sent > self.want * 6 / 10 && self.want < self.max {
            // It has carried clearly more than the old limit for a while, so that is history.
            self.capacity = self.capacity.filter(|(capacity, _)| *capacity * 6 / 5 > self.want);
            // Every step costs a keyframe, so take large ones until the link has shown a limit.
            let mut next = match self.capacity {
                None if queue > Duration::from_millis(20) => self.want * 5 / 4,
                None => self.want * if fresh { 4 } else { 3 } / 2,
                Some(_) => self.want * 5 / 4,
            };
            if let Some((capacity, when)) = self.capacity {
                // Carefully at first. But the longer it goes well, the less that limit still means.
                let hope = self.hope * since(Some(when)).as_secs_f64();
                let more = 1.0 + hope + 10.0 * hope * hope;
                next = next.min((capacity as f64 * 0.85 * more) as u64);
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

    #[test]
    fn a_full_window_lets_one_packet_out_when_answers_stay_away() {
        let (start, flow) = (Instant::now(), Flow::new(20_000_000));
        let ms = |ms| start + Duration::from_millis(ms);
        let mut path = Follow {
            flow: flow.clone(),
            rtt: Duration::from_millis(30),
            mtu: 1400,
            answered: None,
            waiting: None,
            asked: None,
            knocks: 0,
        };
        let full = path.window();
        // A slow link answers late, but all the time.
        for now in (0..3000).step_by(50) {
            path.on_packet_sent(ms(now), 1400, 0);
            path.on_end_acks(ms(now + 20), full, false, None);
            assert!(!path.is_stuck(ms(now + 40)));
        }
        // Then nothing more comes, and the full window keeps everything here.
        assert!(!path.is_stuck(ms(3200)));
        assert!(path.is_stuck(ms(3300)));
        flow.knocks.fetch_add(1, Relaxed);
        assert!(path.window() > full * 100);
        path.on_packet_sent(ms(3300), 40, 0);
        assert_eq!(path.window(), full, "more than one got out");
        // Not at every look, but until there is an answer.
        assert!(!path.is_stuck(ms(3450)));
        assert!(path.is_stuck(ms(3500)));
        path.on_end_acks(ms(3510), 0, false, None);
        assert!(!path.is_stuck(ms(9000)));
    }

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
                burst: false,
                waiting: 0,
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
        for (t, want, _) in &log {
            if (4.0..20.0).contains(t) {
                assert!(*want < 15_500_000 && *want > 7_000_000, "{want} at {t} s");
            }
        }
        // Now and then it tries for more, and then there is a queue for a moment.
        let queues: Vec<_> = log.iter().filter(|(t, ..)| (4.0..20.0).contains(t)).map(|(.., delay)| *delay).collect();
        let usual = queues.iter().sum::<f64>() / queues.len() as f64;
        assert!(usual < 0.03, "a queue of {usual} s most of the time");
        assert_eq!(log.last().unwrap().1, 36_000_000);
    }

    #[test]
    fn only_a_link_that_fell_short_holds_the_picture_back() {
        let mut calm = Adapt::new(36_000_000, 9_000_000, 300_000);
        let start = Instant::now();
        for step in 0..200u64 {
            let (at, sent) = (start + Duration::from_millis(step * 50), step * 3_000);
            let rtt = Duration::from_millis(15);
            calm.update(Sample { at, rtt, oldest: rtt, sent, lost: 0, arrived: sent, burst: false, waiting: 0 });
        }
        assert_eq!(calm.want, 9_000_000);
        assert!(!calm.is_held_back(start + Duration::from_secs(10)));

        let mut short = Adapt::new(36_000_000, 18_000_000, 300_000);
        let start = Instant::now();
        settle(&mut short, |_| 13e6, 0.0, 10.0);
        assert!(short.is_held_back(start + Duration::from_secs(10)));
    }

    /// Measured between two PCs, before the first picture: about three packets lost while they still looked for the best
    /// way to each other.
    #[test]
    fn a_few_packets_lost_before_the_first_picture_say_nothing_about_the_link() {
        let mut adapt = Adapt::new(13_000_000, 3_300_000, 300_000);
        let (start, rtt) = (Instant::now(), Duration::from_millis(16));
        for step in 0..60u64 {
            let (sent, lost) = (step.min(12) * 1_700, step.min(12) * 1_400);
            let at = start + Duration::from_millis(step * 50);
            let arrived = sent - lost;
            let verdict = adapt.update(Sample { at, rtt, oldest: Duration::ZERO, sent, lost, arrived, burst: false, waiting: 0 });
            assert_eq!((verdict, adapt.want), (Verdict::Fine, 3_300_000), "after {step} steps");
        }
    }

    #[test]
    fn a_hopeless_link_is_given_up_on() {
        let mut adapt = Adapt::new(36_000_000, 18_000_000, 3_000_000);
        let start = Instant::now();
        let gave_up = (0..400u64).find(|step| {
            let at = start + Duration::from_millis(step * 50);
            let rtt = Duration::from_millis(if *step == 0 { 30 } else { 900 });
            adapt.update(Sample {
                at,
                rtt,
                oldest: Duration::from_secs(2),
                sent: step * 20_000,
                lost: 0,
                arrived: step * 5_000,
                burst: false,
                waiting: 0,
            }) == Verdict::TooSlow
        });
        let seconds = gave_up.expect("never gave up") as f64 * 0.05;
        assert!((5.0..15.0).contains(&seconds), "after {seconds} s");
    }

    #[test]
    fn a_break_does_not_make_a_link_hopeless() {
        let mut adapt = Adapt::new(36_000_000, 3_000_000, 3_000_000);
        let start = Instant::now();
        let look = |adapt: &mut Adapt, step: u64| {
            let (at, rtt) = (start + Duration::from_millis(step * 50), Duration::from_millis(if step == 0 { 30 } else { 900 }));
            let (sent, arrived) = (step * 20_000, step * 5_000);
            adapt.update(Sample { at, rtt, oldest: Duration::from_secs(2), sent, lost: 0, arrived, burst: false, waiting: 0 })
        };
        assert!((0..60).all(|step| look(&mut adapt, step) != Verdict::TooSlow));
        // Half a minute without pictures.
        adapt.go_on(Duration::from_millis(30));
        assert!((600..660).all(|step| look(&mut adapt, step) != Verdict::TooSlow));
        assert!((660..800).any(|step| look(&mut adapt, step) == Verdict::TooSlow));
    }

    /// Like a public relay: far too slow, and it queues seconds of data without losing any.
    #[test]
    fn frames_that_wait_here_are_dropped_when_the_link_shrinks() {
        let mut adapt = Adapt::new(35_000_000, 35_000_000, 1_000_000);
        let start = Instant::now();
        let (mut made, mut sent, mut arrived) = (0.0, 0.0, 0.0);
        for step in 0..60 {
            let link = if step < 40 { 40e6 } else { 14e6 } * 0.05 / 8.0;
            made += adapt.want as f64 * 0.05 / 8.0;
            // QUIC keeps 100 ms under way, and the rest waits its turn.
            arrived += f64::min(link, made - arrived);
            sent = f64::max(sent, f64::min(made, arrived + link * 2.0));
            let verdict = adapt.update(Sample {
                at: start + Duration::from_millis(step * 50),
                rtt: Duration::from_millis(33) + Duration::from_secs_f64((sent - arrived) / link * 0.05),
                oldest: Duration::from_millis(33),
                sent: sent as u64,
                lost: 0,
                arrived: arrived as u64,
                burst: false,
                waiting: (made - arrived) as u64,
            });
            if step < 40 {
                assert_eq!(verdict, Verdict::Fine);
            } else if verdict != Verdict::Fine {
                assert!(matches!(verdict, Verdict::Late(_)), "{verdict:?}");
                assert!((11_000_000..13_000_000).contains(&adapt.want), "{}", adapt.want);
                return;
            }
        }
        panic!("everything was kept");
    }

    #[test]
    fn a_long_queue_is_not_mistaken_for_a_longer_route() {
        let mut adapt = Adapt::new(8_000_000, 4_000_000, 2_900_000);
        let start = Instant::now();
        let (mut sent, mut arrived, mut hold) = (0.0, 0.0, 0.0);
        // When each byte left, because a round trip only shows once it is over.
        let mut left = VecDeque::new();
        let gave_up = (0..600).map(|step| step as f64 * 0.05).find(|&t| {
            if t >= hold {
                sent += adapt.want as f64 * 0.05 / 8.0;
                left.push_back((sent, t));
            }
            arrived += f64::min(400_000.0 * 0.05 / 8.0, sent - arrived);
            while left.len() > 1 && left[0].0 < arrived {
                left.pop_front();
            }
            let queue = Duration::from_secs_f64(t - left[0].1);
            let rtt = Duration::from_millis(240) + queue;
            let at = start + Duration::from_secs_f64(t);
            // Once frames are given up on, there are none left to be overdue.
            let oldest = if t >= hold { queue } else { Duration::ZERO };
            match adapt.update(Sample {
                at,
                rtt,
                oldest,
                sent: sent as u64,
                lost: 0,
                arrived: arrived as u64,
                burst: false,
                waiting: 0,
            }) {
                Verdict::Late(wait) => hold = t + wait.as_secs_f64(),
                Verdict::TooSlow => return true,
                _ => {}
            }
            false
        });
        let seconds = gave_up.expect("never gave up");
        assert!(seconds < 12.0, "after {seconds} s");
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
                burst: false,
                waiting: 0,
            };
            let verdict = adapt.update(sample);
            log.push((t, adapt.want, verdict));
        }
        log
    }

    #[test]
    fn answers_that_go_around_say_nothing_about_the_link() {
        // 10 Mbps arrive all the time, but from the third second on, what confirms them takes half a second longer.
        let follow = |told: bool| {
            let (start, mut adapt) = (Instant::now(), Adapt::new(10_000_000, 10_000_000, 300_000));
            for step in 0..120 {
                let at = start + Duration::from_millis(step * 50);
                let around = step >= 60;
                let rtt = Duration::from_millis(if around { 20 + (step - 60).min(10) * 50 } else { 20 });
                if told && (60..74).contains(&step) {
                    adapt.new_round_trip(rtt);
                }
                let sent = step * 62_500;
                let arrived = sent.saturating_sub(rtt.as_millis() as u64 * 1250);
                adapt.update(Sample { at, rtt, oldest: rtt, sent, lost: 0, arrived, burst: false, waiting: sent - arrived });
            }
            adapt.want
        };
        assert_eq!(follow(true), 10_000_000);
        assert!(follow(false) < 8_000_000);
    }

    #[test]
    fn a_longer_route_is_not_mistaken_for_a_full_link() {
        let log = watch(|t| if t < 3.0 { 0.03 } else { 0.08 }, |_| true, 30.0);
        assert!(log.iter().all(|(_, want, verdict)| *want > 20_000_000 && *verdict != Verdict::TooSlow));
        assert!(log.iter().filter(|(t, _, _)| *t > 10.0).all(|(_, want, _)| *want == 36_000_000));
    }

    /// Seen between two homes: beam fell to its lowest rate and stayed there, on a link that had 60 times as much.
    #[test]
    fn a_wobbling_round_trip_is_not_mistaken_for_a_full_link() {
        for calm in [0.08, 0.3] {
            let wobble = |t: f64| 0.02 + 0.08 * ((t / calm).sin() * (t / calm * 0.37).sin()).abs();
            let log = watch(wobble, |_| true, 60.0);
            let least = log.iter().map(|(_, want, _)| *want).min().unwrap();
            assert!(least >= 30_000_000, "fell to {least}");
        }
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
