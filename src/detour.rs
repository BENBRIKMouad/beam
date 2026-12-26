//! Keeps a stream going when the direct path suddenly works in one direction only.
//!
//! Tailscale does that for about five seconds whenever it finds a shorter way to a PC: pictures still arrive, but nothing
//! gets back. The host hears no answer, takes the link for dead, and stops. So the viewer looks whether its own pings are
//! answered, and if they are not while pictures arrive, it sends everything through the relay for a while. The host sees
//! its packets confirmed again, and needs to know nothing about this.
use crate::pace;
use iroh::endpoint::{Connection, PathId, PathStatus};
use std::time::{Duration, Instant};

/// How often to look.
pub const EVERY: Duration = Duration::from_millis(50);
/// How long answers may be missing. Wi-Fi often stops in one direction for a moment, and the way around can be slow.
const PATIENCE: Duration = Duration::from_millis(500);
/// How long a path has to work in both directions again before it gets everything back.
const PROVEN: Duration = Duration::from_millis(500);

/// One look at the direct path.
#[derive(Clone, Copy)]
struct Look {
    at: Instant,
    rtt: Duration,
    /// When the newest ping was sent that has been answered.
    answered: Instant,
    /// How many packets have come this way.
    heard: u64,
}

/// Judges one direct path.
struct Judge {
    heard: (u64, Instant),
    /// Since when it has been clear that only one direction works, and since when pings are answered in time.
    one_way: Option<Instant>,
    both_ways: Option<Instant>,
    around: bool,
}

impl Judge {
    fn new(at: Instant) -> Self {
        Self { heard: (0, at), one_way: None, both_ways: None, around: false }
    }

    /// Whether to answer through the relay from now on.
    fn update(&mut self, look: Look) -> bool {
        if look.heard != self.heard.0 {
            self.heard = (look.heard, look.at);
        }
        let ago = |t: Instant| look.at.saturating_duration_since(t);
        let due = look.rtt * 3 / 2 + Duration::from_millis(100);
        let unanswered = ago(look.answered) > due;
        // Something came although the answer to an older ping did not. Not so if both directions stop, and the host may
        // have fallen silent since.
        let one_way = self.heard.1.saturating_duration_since(look.answered) > due;
        let hold = |since: &mut Option<Instant>, yes: bool| match yes {
            true => ago(*since.get_or_insert(look.at)),
            false => {
                *since = None;
                Duration::ZERO
            }
        };
        // After a pause of both, the first pictures come just before the first answer.
        let one_way = hold(&mut self.one_way, one_way);
        let both_ways = hold(&mut self.both_ways, !unanswered);
        self.around = if self.around { both_ways < PROVEN } else { one_way >= due && ago(look.answered) >= PATIENCE };
        self.around
    }
}

/// Looks after one connection of a viewer.
#[derive(Default)]
pub struct Detour {
    path: Option<(PathId, Judge)>,
}

impl Detour {
    /// To be called `EVERY` so often.
    pub fn look(&mut self, connection: &Connection) {
        let paths = connection.paths();
        let direct = paths.iter().find(|p| p.is_selected() && !p.is_relay());
        let relay = paths.iter().find(|p| p.is_relay());
        let (Some(direct), Some(relay)) = (direct, relay) else {
            self.path = None;
            return;
        };
        let (Some(way), Some(around)) = (connection.quic_path(direct.id()), connection.quic_path(relay.id())) else { return };
        let now = Instant::now();
        if self.path.as_ref().is_none_or(|(id, _)| *id != direct.id()) {
            self.path = Some((direct.id(), Judge::new(now)));
        }
        let Some((_, judge)) = &mut self.path else { return };
        // Without an answer yet there is nothing to compare with.
        if let Some(answered) = pace::answered(connection, direct.id()) {
            let stats = direct.stats();
            let was = judge.around;
            let look = Look { at: now, rtt: stats.rtt, answered, heard: stats.udp_rx.datagrams };
            if judge.update(look) {
                // iroh sets these too, whenever it selects a path.
                _ = around.set_status(PathStatus::Available);
                _ = way.set_status(PathStatus::Backup);
            } else if was {
                _ = way.set_status(PathStatus::Available);
                _ = around.set_status(PathStatus::Backup);
            }
        }
        _ = way.ping();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Follows a path with a round trip of 20 ms for some seconds. `gone` says whether an answer to a ping of that time
    /// comes back, and `heard` whether anything arrives then. Returns when it switched, in ms, and to what.
    fn follow(seconds: u64, gone: impl Fn(u64) -> bool, heard: impl Fn(u64) -> bool) -> Vec<(u64, bool)> {
        let (start, mut judge) = (Instant::now(), Judge::new(Instant::now()));
        let (mut switches, mut packets, mut answered) = (Vec::new(), 0, 0);
        for now in (50..seconds * 1000).step_by(EVERY.as_millis() as usize) {
            // The ping of the last look has had its round trip.
            if !gone(now - 50) && heard(now) {
                answered = now - 50;
            }
            packets += heard(now) as u64 * 50;
            let ms = |ms: u64| start + Duration::from_millis(ms);
            let was = judge.around;
            let look = Look { at: ms(now), rtt: Duration::from_millis(20), answered: ms(answered), heard: packets };
            if judge.update(look) != was {
                switches.push((now, !was));
            }
        }
        switches
    }

    #[test]
    fn goes_around_only_while_nothing_gets_back() {
        // As Tailscale does it: for five seconds.
        let switches = follow(20, |t| (8000..13000).contains(&t), |_| true);
        let [(there, true), (back, false)] = switches[..] else { panic!("{switches:?}") };
        assert!((8450..8700).contains(&there), "{there}");
        assert!((13500..13700).contains(&back), "{back}");
    }

    #[test]
    fn takes_no_notice_of_hiccups() {
        // Pictures and answers stop together, for up to two seconds. Some answers get lost on top.
        assert_eq!(follow(30, |t| t % 300 == 0, |t| t % 3000 >= t / 3000 * 200), []);
        // Only the answers stop, for a moment.
        assert_eq!(follow(20, |t| t % 2000 < 350, |_| true), []);
        // Nothing was sent to begin with.
        assert_eq!(follow(5, |_| true, |_| false), []);
    }
}
