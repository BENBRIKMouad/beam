//! What a soundboard looks like, for the person who shares and for somebody who watches, worked out from what the engine
//! tells. There is no window in here, so that all of it can be tested.
use beam::clip::Label;
use beam::event::{Buttons, By, Event, Played};
use beam::jukebox::State;
use std::time::{Duration, Instant};

/// How long somebody can be stopped, or a stop be undone, with one click.
const AFTER: Duration = Duration::from_secs(12);
/// How long to say over a video what plays, even if it is shorter, and what is new.
const LEAST: Duration = Duration::from_secs(3);
const NEWS: Duration = Duration::from_secs(8);
/// How many of those that were played are listed.
const LISTED: usize = 4;

/// Something that was played in one's own share.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub label: Label,
    /// The viewer who played it, and their name. None is the person who shares.
    pub by: Option<(u64, String)>,
    pub at: Instant,
}

/// The soundboard of one's own share.
#[derive(Default)]
pub struct Jam {
    /// The newest is the first.
    log: Vec<Entry>,
    stopped: Option<(u64, String, Instant)>,
}

/// What to say beside the buttons, and what can be done about it.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Nothing,
    /// This viewer plays nothing any more, which can be undone.
    Stopped(u64, String),
    Paused,
    /// Somebody plays this, or has just done so. They can be stopped, if it was not us.
    Plays(Entry),
    /// In so many seconds, we can play something again.
    Soon(u64),
}

impl Jam {
    pub fn played(&mut self, label: Label, by: Option<(u64, String)>) {
        self.stopped = None;
        self.log.insert(0, Entry { label, by, at: Instant::now() });
        self.log.truncate(LISTED);
    }

    pub fn log(&self) -> &[Entry] {
        &self.log
    }

    /// `yes` is for somebody who may play again.
    pub fn let_play(&mut self, viewer: u64, name: String, yes: bool) {
        self.stopped = (!yes).then(|| (viewer, name, Instant::now()));
    }

    pub fn status(&self, state: &State, paused: bool) -> Status {
        if let Some((viewer, name, _)) = self.stopped.as_ref().filter(|(_, _, since)| since.elapsed() < AFTER) {
            return Status::Stopped(*viewer, name.clone());
        }
        if paused {
            return Status::Paused;
        }
        let last = self.log.first();
        // After a sound of somebody else, there is still a moment to stop them.
        let still = |e: &&Entry| state.now.is_some() || (e.by.is_some() && e.at.elapsed() < AFTER);
        if let Some(entry) = last.filter(still) {
            return Status::Plays(entry.clone());
        }
        if state.wait.is_zero() { Status::Nothing } else { Status::Soon(state.wait.as_secs_f32().ceil() as u64) }
    }
}

/// Something new about what somebody who watches can do.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    CanPlay,
    Off,
    Allowed(String),
    Refused(String),
    Waits(String),
}

/// The soundboard of a friend whom we watch.
#[derive(Default)]
pub struct Hearing {
    pub buttons: Buttons,
    now: Option<(Played, Instant)>,
    /// Still said, although it is over.
    past: Option<(Played, Instant)>,
    /// When the last one of ours ended.
    ended: Option<Instant>,
    news: Option<(News, Instant)>,
}

impl Hearing {
    pub fn hear(&mut self, event: &Event) {
        match event {
            Event::Buttons(buttons) => {
                let before = std::mem::replace(&mut self.buttons, buttons.clone());
                if let Some(news) = Self::compare(&before, buttons) {
                    self.news = Some((news, Instant::now()));
                }
            }
            Event::Played(played) => {
                self.ended = self.last();
                (self.now, self.past) = (Some((played.clone(), Instant::now())), None);
            }
            Event::Hushed => {
                self.past = self.now.take();
                if self.past.as_ref().is_some_and(|(played, _)| played.by == By::You) {
                    self.ended = Some(Instant::now());
                }
            }
            _ => {}
        }
    }

    fn compare(before: &Buttons, now: &Buttons) -> Option<News> {
        // The first word about it, or the last one of a share.
        if !before.on || (!now.on && !before.plays) {
            return None;
        }
        if before.plays != now.plays {
            return Some(if now.plays { News::CanPlay } else { News::Off });
        }
        let then = before.all.iter().filter(|b| b.waits).find_map(|was| {
            let name = was.label.name.clone();
            match now.all.iter().find(|b| b.id == was.id) {
                Some(is) if is.waits => None,
                Some(_) => Some(News::Allowed(name)),
                None => Some(News::Refused(name)),
            }
        });
        let new = || now.all.iter().find(|b| b.waits && !before.all.iter().any(|was| was.id == b.id));
        then.or_else(|| new().map(|b| News::Waits(b.label.name.clone())))
    }

    /// What plays now, and since when. Nobody tells us when it is over, only when it is cut off.
    pub fn now(&self) -> Option<&(Played, Instant)> {
        self.now.as_ref().filter(|(played, since)| since.elapsed() < played.length)
    }

    /// What to say over the picture about what plays.
    pub fn said(&self) -> Option<&Played> {
        let past = self.now.as_ref().or(self.past.as_ref()).filter(|(_, since)| since.elapsed() < LEAST);
        self.now().or(past).map(|(played, _)| played)
    }

    pub fn news(&self) -> Option<&News> {
        self.news.as_ref().filter(|(_, since)| since.elapsed() < NEWS).map(|(news, _)| news)
    }

    fn last(&self) -> Option<Instant> {
        let whole = self.now.as_ref().filter(|(played, _)| played.by == By::You && self.now().is_none());
        whole.map(|(played, since)| *since + played.length).or(self.ended)
    }

    /// How long until we can play again. The host decides about it, and this only shows it.
    pub fn wait(&self) -> Duration {
        self.last().map_or(Duration::ZERO, |ended| beam::jukebox::WAIT.saturating_sub(ended.elapsed()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beam::event::Button;
    use beam::jukebox::Now;

    fn label(name: &str) -> Label {
        Label::new(name, "👏")
    }

    fn state(playing: bool, wait: u64) -> State {
        let (id, by, viewer) = (1, By::You, None);
        let (since, length) = (Duration::ZERO, Duration::from_secs(2));
        let now = playing.then(|| Now { id, label: label("Applause"), by, viewer, since, length });
        State { on: true, now, wait: Duration::from_secs(wait) }
    }

    #[test]
    fn whoever_played_can_be_stopped_for_a_while() {
        let mut jam = Jam::default();
        assert_eq!(jam.status(&state(false, 0), false), Status::Nothing);
        jam.played(label("Airhorn"), None);
        assert!(matches!(jam.status(&state(true, 0), false), Status::Plays(e) if e.by.is_none()));
        assert_eq!(jam.status(&state(false, 3), false), Status::Soon(3), "one's own is over when it is over");
        jam.played(label("Applause"), Some((7, "Anna".into())));
        for playing in [true, false] {
            let Status::Plays(entry) = jam.status(&state(playing, 0), false) else { panic!("nothing to stop") };
            assert_eq!(entry.by, Some((7, "Anna".into())));
        }
        jam.let_play(7, "Anna".into(), false);
        assert_eq!(jam.status(&state(false, 0), false), Status::Stopped(7, "Anna".into()));
        jam.let_play(7, "Anna".into(), true);
        assert_eq!(jam.status(&state(false, 0), true), Status::Paused);
        jam.log[0].at -= AFTER;
        assert_eq!(jam.status(&state(false, 0), false), Status::Nothing);
        (0..9).for_each(|_| jam.played(label("Airhorn"), None));
        assert_eq!(jam.log().len(), LISTED);
    }

    #[test]
    fn it_is_said_what_a_friend_lets_us_play() {
        let button = |id, waits| Button { id, label: label(&format!("Sound {id}")), waits };
        let buttons = |plays, all| Event::Buttons(Buttons { on: true, hears: true, plays, brings: plays, all });
        let mut hearing = Hearing::default();
        hearing.hear(&buttons(true, vec![button(1, false)]));
        assert_eq!(hearing.news(), None, "that is how it begins");
        hearing.hear(&buttons(true, vec![button(1, false), button(5, true), button(6, true)]));
        assert_eq!(hearing.news(), Some(&News::Waits("Sound 5".into())));
        hearing.hear(&buttons(true, vec![button(1, false), button(5, false), button(6, true)]));
        assert_eq!(hearing.news(), Some(&News::Allowed("Sound 5".into())));
        hearing.hear(&buttons(true, vec![button(1, false), button(5, false)]));
        assert_eq!(hearing.news(), Some(&News::Refused("Sound 6".into())));
        hearing.hear(&buttons(false, vec![]));
        assert_eq!(hearing.news(), Some(&News::Off));
        hearing.hear(&buttons(true, vec![button(1, false)]));
        assert_eq!(hearing.news(), Some(&News::CanPlay));
        // The connection was lost for a moment, which is no news about sounds.
        hearing.news = None;
        hearing.hear(&buttons(false, vec![]));
        hearing.news = None;
        hearing.hear(&Event::Buttons(Buttons::default()));
        hearing.hear(&buttons(true, vec![button(1, false)]));
        assert_eq!(hearing.news(), None);
    }

    #[test]
    fn only_after_ones_own_sound_there_is_a_wait() {
        let played = |by| Event::Played(Played { id: 1, label: label("Applause"), by, length: Duration::from_secs(1) });
        let mut hearing = Hearing::default();
        hearing.hear(&played(By::Host));
        assert!(hearing.now().is_some() && hearing.said().is_some());
        hearing.hear(&Event::Hushed);
        assert!(hearing.now().is_none() && hearing.said().is_some(), "short ones are read more slowly than heard");
        assert!(hearing.wait().is_zero());
        hearing.hear(&played(By::You));
        hearing.hear(&Event::Hushed);
        assert!(hearing.wait() > Duration::from_secs(3));
    }

    #[test]
    fn a_sound_is_over_when_it_is_over() {
        let played = |by| Event::Played(Played { id: 1, label: label("Applause"), by, length: Duration::from_secs(9) });
        let mut hearing = Hearing::default();
        hearing.hear(&played(By::You));
        assert!(hearing.now().is_some() && hearing.wait().is_zero());
        hearing.now.as_mut().unwrap().1 -= Duration::from_secs(10);
        assert!(hearing.now().is_none() && hearing.said().is_none());
        assert!((Duration::from_secs(2)..Duration::from_secs(3)).contains(&hearing.wait()));
        hearing.hear(&played(By::Host));
        assert!(!hearing.wait().is_zero(), "it goes on while somebody else plays");
    }
}
