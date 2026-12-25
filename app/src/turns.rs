//! How often one friend may ask to see the other's screen: three times in a row and then not for a while, and less and less
//! often as long as nobody says yes. Both sides count, so that nobody gets around it with a beam of their own making.
use std::time::{Duration, Instant};

const MINUTE: Duration = Duration::from_secs(60);
/// Between two questions.
pub const APART: Duration = Duration::from_secs(15);
/// Three in a row are a round, and it lasts this long.
pub const ROUND: Duration = Duration::from_secs(15 * 60);
/// Not more than so many in such a time.
const LIMITS: [(usize, Duration); 3] = [(3, ROUND), (6, MINUTE.saturating_mul(60)), (9, MINUTE.saturating_mul(8 * 60))];

/// The questions of one friend to another that nobody has said yes to.
#[derive(Default)]
pub struct Turns {
    asked: Vec<Instant>,
    /// They said "Not now", and that counts until then.
    held: Option<Instant>,
}

impl Turns {
    /// From when the next question is fine. It may be long ago.
    pub fn next(&self, now: Instant) -> Instant {
        let count = self.asked.len();
        let limits = LIMITS.iter().filter_map(|(most, time)| Some(*self.asked.get(count.checked_sub(*most)?)? + *time));
        let apart = self.asked.last().map(|last| *last + APART);
        limits.chain(apart).chain(self.held).max().unwrap_or(now)
    }

    /// Counts a question, unless it comes too soon. Then this is how long it still takes. With `slack` it may come that
    /// much earlier, because some take longer on their way than others.
    pub fn ask(&mut self, now: Instant, slack: Duration) -> Result<(), Duration> {
        let wait = self.next(now).saturating_duration_since(now);
        if wait > slack {
            return Err(wait);
        }
        self.held = None;
        self.asked.push(now);
        // More never matter.
        let more = self.asked.len().saturating_sub(LIMITS[2].0);
        self.asked.drain(..more);
        Ok(())
    }

    /// "Not now" ends the round. Says how long that is.
    pub fn end_round(&mut self, now: Instant) -> Duration {
        let end = self.round(now).map_or(now + ROUND, |(_, end)| end);
        self.hold(end);
        end - now
    }

    pub fn hold(&mut self, until: Instant) {
        self.held = Some(until);
    }

    /// Whether they said "Not now", and that still counts.
    pub fn is_held(&self, now: Instant) -> bool {
        self.held.is_some_and(|until| until > now)
    }

    /// How many questions there were in the round that goes on, and when it ends.
    pub fn round(&self, now: Instant) -> Option<(usize, Instant)> {
        let first = self.asked.iter().position(|t| now < *t + ROUND)?;
        Some((self.asked.len() - first, self.asked[first] + ROUND))
    }

    /// Somebody said yes.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Duration = Duration::ZERO;

    fn minutes(n: u64) -> Duration {
        MINUTE * n as u32
    }

    /// Asks as often as it is allowed, and says when, in seconds.
    fn eager(turns: &mut Turns, from: Instant, seconds: u64) -> Vec<u64> {
        (0..seconds).filter(|s| turns.ask(from + Duration::from_secs(*s), NONE).is_ok()).collect()
    }

    #[test]
    fn whoever_never_gets_an_answer_can_ask_less_and_less() {
        let (mut turns, start) = (Turns::default(), Instant::now());
        let hour = 60 * 60;
        let nine = [0, 15, 30, 900, 915, 930, hour, hour + 15, hour + 30];
        assert_eq!(eager(&mut turns, start, 8 * hour), nine);
        assert_eq!(turns.next(start + minutes(8 * 60)), start + minutes(8 * 60), "and then it starts again");
        let mut turns = Turns::default();
        assert_eq!(eager(&mut turns, start, 8 * hour + 60)[9..], [8 * hour, 8 * hour + 15, 8 * hour + 30]);
    }

    #[test]
    fn a_yes_sets_everything_back() {
        let (mut turns, now) = (Turns::default(), Instant::now());
        eager(&mut turns, now, 31);
        assert!(turns.ask(now + MINUTE, NONE).is_err());
        turns.clear();
        assert_eq!(turns.ask(now + MINUTE, NONE), Ok(()));
        assert_eq!(turns.round(now + MINUTE).unwrap().0, 1);
    }

    #[test]
    fn not_now_ends_the_round_and_nothing_more() {
        let (mut turns, now) = (Turns::default(), Instant::now());
        turns.ask(now, NONE).unwrap();
        let later = now + minutes(1);
        assert_eq!(turns.end_round(later), minutes(14));
        assert!(turns.is_held(later));
        assert_eq!(turns.ask(now + minutes(14), NONE), Err(minutes(1)));
        assert_eq!(turns.ask(now + minutes(15), NONE), Ok(()));
        assert!(!turns.is_held(now + minutes(15)));
        assert_eq!(turns.round(now + minutes(15)).unwrap().0, 1);
    }

    #[test]
    fn a_question_that_was_faster_on_its_way_still_counts() {
        let (mut turns, now) = (Turns::default(), Instant::now());
        turns.ask(now, NONE).unwrap();
        let early = now + APART - Duration::from_secs(1);
        assert!(turns.ask(early, NONE).is_err());
        assert_eq!(turns.ask(early, Duration::from_secs(5)), Ok(()));
        assert_eq!(turns.round(early).map(|r| r.0), Some(2));
    }
}
