//! The soundboard of a share: who may play which sound, one at a time, and who hears it. All of it is decided here, on the
//! PC that shares.
use crate::audio::Sample;
use crate::clip::{self, Clip, Label, Playing};
use crate::event::{Button, Buttons, By};
use iroh::PublicKey;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Whoever has played something waits this long after it.
pub const WAIT: Duration = Duration::from_secs(4);
/// How many sounds of one friend may wait for a yes.
pub const MOST_WAITING: usize = 5;
/// How many sounds one friend may have here, allowed or not.
pub const MOST_GIFTS: usize = 10;
/// How many buttons anybody has, so that they fit into one message.
pub const MOST_BUTTONS: usize = 56;

/// A sound that the person who shares has.
#[derive(Clone, Debug, PartialEq)]
pub struct Own {
    pub id: u32,
    pub label: Label,
    pub clip: Clip,
}

/// A sound that a friend brought. It is a button for that friend and nobody else.
#[derive(Clone, Debug, PartialEq)]
pub struct Gift {
    pub id: u32,
    /// See `Friend::tag`.
    pub friend: String,
    pub label: Label,
    pub clip: Clip,
    /// Nobody can play it before that.
    pub allowed: bool,
}

/// What a share needs to know about sounds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sounds {
    /// Nothing is played while this is off, whoever wants it.
    pub on: bool,
    /// Paired friends may play sounds, unless something else is said for one of them.
    pub friends_play: bool,
    pub own: Vec<Own>,
    pub gifts: Vec<Gift>,
    /// How loud they are on this PC, from 0 to 100.
    pub volume: u32,
}

/// What plays now, as the person who shares sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub id: u32,
    pub label: Label,
    pub by: By,
    /// The viewer who played it.
    pub viewer: Option<u64>,
    pub since: Duration,
    pub length: Duration,
}

/// How the soundboard is, for the person who shares.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub on: bool,
    pub now: Option<Now>,
    /// How long until they can play something again.
    pub wait: Duration,
}

/// Someone who watches, for the soundboard. None is the person who shares.
pub type Who = Option<PublicKey>;

struct Turn {
    now: Now,
    who: Who,
    number: u32,
    begun: Instant,
    /// Lets this PC hear it. It ends with this.
    here: Option<Playing>,
}

/// What everyone starts with, and those for whom it is another way.
struct Rule {
    friends: bool,
    others: bool,
    but: HashMap<PublicKey, bool>,
}

impl Rule {
    fn new(friends: bool, others: bool) -> Self {
        Self { friends, others, but: HashMap::new() }
    }

    fn is_for(&self, who: PublicKey, paired: bool) -> bool {
        self.but.get(&who).copied().unwrap_or(if paired { self.friends } else { self.others })
    }

    /// None for everybody, also for those who come later.
    fn set(&mut self, who: Who, yes: bool) {
        match who {
            Some(who) => _ = self.but.insert(who, yes),
            None => *self = Self::new(yes, yes),
        }
    }
}

pub struct Jukebox {
    sounds: Sounds,
    play: Rule,
    hear: Rule,
    turn: Option<Turn>,
    count: u32,
    /// Since when each has nothing playing any more.
    ended: HashMap<Who, Instant>,
    volume: Arc<AtomicU32>,
}

/// What to do for a sound that has begun.
pub struct Begun {
    pub number: u32,
    pub now: Now,
    pub clip: Clip,
}

impl Default for Jukebox {
    fn default() -> Self {
        Self {
            sounds: Sounds::default(),
            play: Rule::new(false, false),
            hear: Rule::new(true, true),
            turn: None,
            count: 0,
            ended: HashMap::new(),
            volume: Default::default(),
        }
    }
}

impl Jukebox {
    /// Returns whether what plays now has to end, because it is not there any more.
    pub fn set(&mut self, sounds: Sounds) -> bool {
        self.volume.store(sounds.volume, Relaxed);
        // It is the usual choice, so it changes nothing for those who got another one in this share.
        if sounds.friends_play != self.sounds.friends_play {
            self.play.friends = sounds.friends_play;
        }
        self.sounds = sounds;
        let gone = |turn: &Turn| !self.sounds.on || self.find(turn.now.id).is_none();
        self.turn.as_ref().is_some_and(gone)
    }

    /// Its clip, and for whom it is, if it is only for one friend.
    fn find(&self, id: u32) -> Option<(&Label, &Clip, Option<&str>)> {
        let own = self.sounds.own.iter().find(|o| o.id == id).map(|o| (&o.label, &o.clip, None));
        let gift = || self.sounds.gifts.iter().find(|g| g.id == id && g.allowed);
        own.or_else(|| gift().map(|g| (&g.label, &g.clip, Some(g.friend.as_str()))))
    }

    pub fn hears(&self, who: PublicKey) -> bool {
        self.sounds.on && self.hear.is_for(who, true)
    }

    /// `friend` is the tag of a paired friend.
    pub fn plays(&self, who: PublicKey, friend: Option<&str>) -> bool {
        self.sounds.on && self.play.is_for(who, friend.is_some())
    }

    pub fn let_hear(&mut self, who: Who, yes: bool) {
        self.hear.set(who, yes);
    }

    /// Returns whether what plays now has to end.
    pub fn let_play(&mut self, who: Who, yes: bool) -> bool {
        self.play.set(who, yes);
        !yes && self.turn.as_ref().is_some_and(|t| t.who.is_some() && (who.is_none() || t.who == who))
    }

    fn wait(&self, who: Who) -> Duration {
        self.ended.get(&who).map_or(Duration::ZERO, |ended| WAIT.saturating_sub(ended.elapsed()))
    }

    /// Whether this is what this person plays now. Then they want it to end.
    pub fn is_theirs(&self, who: Who, id: u32) -> bool {
        self.turn.as_ref().is_some_and(|t| t.now.id == id && (who.is_none() || t.who == who))
    }

    pub fn is_by(&self, who: PublicKey) -> bool {
        self.turn.as_ref().is_some_and(|t| t.who == Some(who))
    }

    /// Begins one, if this person may, and if nothing else plays.
    pub fn begin(&mut self, who: Who, friend: Option<&str>, viewer: Option<u64>, by: By, id: u32) -> Option<Begun> {
        let may = self.sounds.on && who.is_none_or(|w| self.plays(w, friend) && self.hears(w));
        if !may || self.turn.is_some() || !self.wait(who).is_zero() {
            return None;
        }
        let (label, clip, only) = self.find(id)?;
        if only.is_some() && only != friend {
            return None;
        }
        let (label, clip) = (label.clone(), clip.clone());
        let now = Now { id, label, by, viewer, since: Duration::ZERO, length: clip.length() };
        self.count += 1;
        self.turn = Some(Turn { now: now.clone(), who, number: self.count, begun: Instant::now(), here: None });
        Some(Begun { number: self.count, now, clip })
    }

    /// Lets this PC hear it as well.
    pub fn hear_here(&mut self, number: u32, samples: Vec<Sample>) {
        if let Some(turn) = self.turn.as_mut().filter(|t| t.number == number) {
            turn.here = Some(clip::play(samples, self.volume.clone()));
        }
    }

    pub fn goes_on(&self, number: u32) -> bool {
        self.turn.as_ref().is_some_and(|t| t.number == number)
    }

    /// Ends what plays now. Returns its number, or None if nothing does.
    pub fn end(&mut self) -> Option<u32> {
        let turn = self.turn.take()?;
        self.ended.insert(turn.who, Instant::now());
        Some(turn.number)
    }

    /// Everything that someone who watches has to know.
    pub fn buttons(&self, who: PublicKey, friend: Option<&str>) -> Buttons {
        let (on, hears) = (self.sounds.on, self.hears(who));
        let plays = hears && self.plays(who, friend);
        let gifts = || self.sounds.gifts.iter().filter(|g| Some(g.friend.as_str()) == friend);
        let room = gifts().count() < MOST_GIFTS && gifts().filter(|g| !g.allowed).count() < MOST_WAITING;
        let brings = plays && friend.is_some() && room;
        let gift = |g: &Gift| Button { id: g.id, label: g.label.clone(), waits: !g.allowed };
        let own = |o: &Own| Button { id: o.id, label: o.label.clone(), waits: false };
        let all = gifts().map(gift).chain(self.sounds.own.iter().map(own)).take(MOST_BUTTONS);
        Buttons { on, hears, plays, brings, all: if plays { all.collect() } else { Vec::new() } }
    }

    pub fn state(&self) -> State {
        let now = self.turn.as_ref().map(|t| Now { since: t.begun.elapsed(), ..t.now.clone() });
        State { on: self.sounds.on, now, wait: self.wait(None) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    fn own(id: u32) -> Own {
        // So quiet that nobody hears the test, and long enough to be there for all of it.
        let clip = Clip::new(&vec![[0.5; 2]; 48_000]).unwrap();
        Own { id, label: Label::new("Airhorn", "📢"), clip }
    }

    fn with(sounds: Sounds) -> Jukebox {
        let mut jukebox = Jukebox::default();
        jukebox.set(sounds);
        jukebox
    }

    fn some() -> Sounds {
        let gift = |id, allowed| Gift { id, friend: "anna".into(), label: Label::default(), clip: own(1).clip, allowed };
        Sounds { on: true, friends_play: true, own: vec![own(1), own(2)], gifts: vec![gift(3, true), gift(4, false)], volume: 0 }
    }

    fn someone() -> PublicKey {
        SecretKey::generate().public()
    }

    fn try_it(jukebox: &mut Jukebox, who: Who, friend: Option<&str>, id: u32) -> bool {
        let begun = jukebox.begin(who, friend, None, By::Someone, id).is_some();
        if begun {
            jukebox.end();
            jukebox.ended.clear();
        }
        begun
    }

    #[test]
    fn paired_friends_play_from_the_start_and_others_only_after_a_yes() {
        let (anna, ben) = (someone(), someone());
        let mut jukebox = with(some());
        assert!(try_it(&mut jukebox, None, None, 1) && try_it(&mut jukebox, Some(anna), Some("anna"), 1));
        assert!(!try_it(&mut jukebox, Some(ben), None, 1));
        jukebox.let_play(Some(ben), true);
        assert!(try_it(&mut jukebox, Some(ben), None, 1));
        jukebox.let_play(None, false);
        assert!(!try_it(&mut jukebox, Some(ben), None, 1) && !try_it(&mut jukebox, Some(anna), Some("anna"), 1));
        assert!(try_it(&mut jukebox, None, None, 1));
        // Whoever hears nothing would not know what they do.
        jukebox.let_play(None, true);
        jukebox.let_hear(Some(anna), false);
        assert!(!try_it(&mut jukebox, Some(anna), Some("anna"), 1) && try_it(&mut jukebox, Some(ben), None, 1));
    }

    #[test]
    fn off_means_off() {
        let anna = someone();
        let mut jukebox = with(Sounds { on: false, ..some() });
        jukebox.let_play(None, true);
        assert!(!try_it(&mut jukebox, None, None, 1) && !try_it(&mut jukebox, Some(anna), Some("anna"), 1));
        assert!(!jukebox.hears(anna));
        assert_eq!(jukebox.buttons(anna, Some("anna")), Buttons::default());
        // Also for one that plays at that moment.
        jukebox.set(some());
        assert!(jukebox.begin(Some(anna), Some("anna"), None, By::Someone, 1).is_some());
        assert!(jukebox.set(Sounds { on: false, ..some() }));
        // And with the switch for friends only theirs ends.
        assert!(jukebox.let_play(None, false));
        jukebox.end();
        jukebox.set(some());
        assert!(jukebox.begin(None, None, None, By::Host, 1).is_some());
        assert!(!jukebox.let_play(None, false));
    }

    #[test]
    fn one_sound_at_a_time_and_then_a_wait() {
        let anna = someone();
        let mut jukebox = with(some());
        let begun = jukebox.begin(None, None, None, By::Host, 1).unwrap();
        assert!(jukebox.goes_on(begun.number) && jukebox.is_theirs(None, 1) && !jukebox.is_theirs(Some(anna), 1));
        assert!(jukebox.begin(Some(anna), Some("anna"), None, By::Someone, 2).is_none());
        assert_eq!(jukebox.end(), Some(begun.number));
        assert!(!jukebox.goes_on(begun.number) && jukebox.end().is_none());
        // The others do not wait for it.
        assert!(jukebox.begin(None, None, None, By::Host, 1).is_none());
        assert!(jukebox.begin(Some(anna), Some("anna"), None, By::Someone, 2).is_some());
        assert!(jukebox.is_theirs(None, 2), "whoever shares can end every sound");
        jukebox.end();
        assert!(jukebox.state().wait > WAIT - Duration::from_secs(1));
        jukebox.ended.insert(None, Instant::now().checked_sub(WAIT).unwrap());
        assert!(jukebox.begin(None, None, None, By::Host, 1).is_some());
    }

    #[test]
    fn a_sound_from_a_friend_is_only_for_them_and_only_after_a_yes() {
        let (anna, tom) = (someone(), someone());
        let mut jukebox = with(some());
        assert!(try_it(&mut jukebox, Some(anna), Some("anna"), 3));
        assert!(!try_it(&mut jukebox, Some(tom), Some("tom"), 3) && !try_it(&mut jukebox, None, None, 3));
        assert!(!try_it(&mut jukebox, Some(anna), Some("anna"), 4), "nobody has allowed it");
        let seen = |who, friend| jukebox.buttons(who, Some(friend)).all.iter().map(|b| (b.id, b.waits)).collect::<Vec<_>>();
        assert_eq!(seen(anna, "anna"), [(3, false), (4, true), (1, false), (2, false)]);
        assert_eq!(seen(tom, "tom"), [(1, false), (2, false)]);
        // The yes is taken back while it plays.
        assert!(jukebox.begin(Some(anna), Some("anna"), None, By::Someone, 3).is_some());
        let mut without = some();
        without.gifts.remove(0);
        assert!(jukebox.set(without));
    }

    #[test]
    fn only_so_many_can_wait_for_a_yes() {
        let anna = someone();
        let mut sounds = some();
        assert!(with(sounds.clone()).buttons(anna, Some("anna")).brings);
        assert!(!with(sounds.clone()).buttons(anna, None).brings, "who came with a code brings nothing");
        for id in 5..5 + MOST_WAITING as u32 {
            sounds.gifts.push(Gift { id, ..sounds.gifts[1].clone() });
        }
        assert!(!with(sounds).buttons(anna, Some("anna")).brings);
    }
}
