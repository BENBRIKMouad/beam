//! What a share and what watching look like, worked out from what the engine tells. There is no window in here, so
//! that all of it can be tested.
use crate::{Notice, Returned, Trouble};
use beam::event::{Back, Event, Failure, Figures, Invitation, Offer, Place, Question, Unasked, Unpaired, Watcher};
use beam::net::{Bye, Route};
use beam::tailscale;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// How long to show what only matters for a moment.
const MOMENT: Duration = Duration::from_secs(15);
/// The same over a video, where it is in the way.
const BRIEF: Duration = Duration::from_secs(8);

/// Something that is shared.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    /// What it is called here, and what friends may call it.
    pub title: String,
    pub name: String,
    pub id: isize,
    pub monitor: bool,
    /// The highest rate anyone gets.
    pub most: u64,
}

/// What became of one of two things.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// It was closed, and nobody had seen it.
    Closed(String),
    /// The other one was closed, so friends see this one now.
    Shows(String),
    /// There are fewer pictures of this one.
    Calmer(String),
}

/// One's own share.
pub struct Sharing {
    /// There is no picture of it before, so nobody can think that it shows already.
    pub open: bool,
    /// What is in both places, and the place of what everybody sees who did not choose.
    pub parts: [Option<Part>; 2],
    pub shown: usize,
    /// What was somewhere before, in case the new one cannot be shared.
    before: Option<(usize, Option<Part>)>,
    said: Option<(Said, Instant)>,
    calmer: Option<String>,
    pub people: usize,
    /// Nobody new gets in with the code.
    pub shut: bool,
    pub paused: bool,
    pub question: Option<Question>,
    /// Only in private mode. One of these addresses has to go with the code, or is for the friend with this name. Those for
    /// the code come first.
    pub places: Vec<(String, Place)>,
    /// What stays true.
    fact: Notice,
    news: Option<(Notice, Instant)>,
    /// How long nobody was here, what became of the pause, and when that was.
    back: Option<(Duration, Back, Instant)>,
}

/// What has to be done about something that the engine has told.
#[derive(Debug, PartialEq)]
pub enum Todo {
    Nothing,
    Ask,
    StopAsking,
}

impl Sharing {
    pub fn new(part: Part, second: Option<Part>, people: usize) -> Self {
        Self {
            open: false,
            before: second.is_some().then_some((1, None)),
            parts: [Some(part), second],
            shown: 0,
            said: None,
            calmer: None,
            people,
            shut: false,
            paused: false,
            question: None,
            places: Vec::new(),
            fact: Notice::None,
            news: None,
            back: None,
        }
    }

    /// Nobody new gets in with the code, so nobody needs where to go with it. Friends still do, unless all are in.
    fn shut_for(&mut self, why: Notice) {
        (self.shut, self.fact) = (true, why);
        self.places.retain(|(friend, _)| why == Notice::Shut && !friend.is_empty());
    }

    pub fn hear(&mut self, event: Event) -> Todo {
        match event {
            Event::Invitation(Invitation::Code { places, .. }) => {
                self.open = true;
                // What friends need stands below it.
                self.places.retain(|(friend, _)| !friend.is_empty());
                self.places.splice(..0, places.into_iter().flatten().map(|p| (String::new(), p)));
            }
            Event::Invitation(Invitation::Friends(all)) => {
                self.open = true;
                self.places.retain(|(friend, _)| friend.is_empty());
                self.places.extend(all.into_iter().flat_map(|(name, own)| own.into_iter().map(move |p| (name.clone(), p))));
            }
            // It comes a while after the start, and by then something else may matter more.
            Event::NoRelay if self.shut => {}
            Event::NoRelay => self.fact = Notice::NoRelay,
            Event::Asked(question) => {
                (self.question, self.news) = (Some(question), None);
                return Todo::Ask;
            }
            Event::Unasked(why) => {
                self.question = None;
                self.news(if why == Unasked::Late { Notice::Missed } else { Notice::GaveUp });
                return Todo::StopAsking;
            }
            Event::Shut { .. } => self.shut_for(Notice::Shut),
            Event::Complete { .. } => self.shut_for(Notice::Complete),
            Event::Joined { format, most, .. } | Event::Moved { format, most, .. } => {
                self.news = None;
                if most < format.bitrate {
                    self.news(Notice::SlowRoute);
                }
            }
            Event::Paused(paused) => (self.paused, self.back) = (paused, None),
            Event::Away => self.back = None,
            Event::Returned(after, back) => self.back = Some((after, back, Instant::now())),
            Event::SoundStopped(_) => self.news(Notice::NoSound),
            Event::NotSwitched(_) | Event::NotAdded(_) => {
                if let Some((place, before)) = self.before.take() {
                    self.parts[place] = before;
                }
                self.news(Notice::NotSwitched);
            }
            Event::Swapped { to } => self.shown = self.place_of(&to).unwrap_or(self.shown),
            Event::Closed { name, now } => {
                if let Some(place) = self.place_of(&name) {
                    self.parts[place] = None;
                    if now.is_some() {
                        self.shown = 1 - place;
                    }
                }
                self.said = Some((now.map_or(Said::Closed(name), Said::Shows), Instant::now()));
            }
            Event::Calmer(name) => self.calmer = name,
            _ => {}
        }
        Todo::Nothing
    }

    /// Something else is in this place, or something for the first time.
    pub fn put(&mut self, place: usize, part: Part) {
        self.before = Some((place, self.parts[place].replace(part)));
    }

    /// What everybody sees who did not choose, and what waits.
    pub fn now(&self) -> Option<&Part> {
        self.parts[self.shown].as_ref()
    }

    pub fn other(&self) -> Option<&Part> {
        self.parts[1 - self.shown].as_ref()
    }

    fn place_of(&self, name: &str) -> Option<usize> {
        self.parts.iter().position(|p| p.as_ref().is_some_and(|p| p.name == name))
    }

    /// What to say about two things. That one of them has fewer pictures stays true, and the rest is soon old news.
    pub fn said(&self) -> Option<Said> {
        let news = self.said.as_ref().filter(|(_, since)| since.elapsed() < MOMENT).map(|(said, _)| said.clone());
        news.or_else(|| self.calmer.clone().map(Said::Calmer))
    }

    /// What became of a pause because nobody was here, and after how many minutes. For a moment, or for as long as it
    /// waits for a click.
    pub fn returned(&self) -> (Returned, i32) {
        let Some((after, back, since)) = self.back else { return (Returned::None, 0) };
        let how = match back {
            Back::Waits => Returned::Waits,
            _ if since.elapsed() > MOMENT => Returned::None,
            Back::GoesOn => Returned::GoesOn,
            Back::Stays => Returned::Stays,
        };
        (how, (after.as_secs_f64() / 60.0).round() as i32)
    }

    fn news(&mut self, notice: Notice) {
        self.news = Some((notice, Instant::now()));
    }

    pub fn notice(&self) -> Notice {
        self.news.filter(|(_, since)| since.elapsed() < MOMENT).map_or(self.fact, |(notice, _)| notice)
    }
}

/// How good it is for someone who watches: 3 is good, 1 is weak.
pub fn mark(watcher: &Watcher, most: u64) -> i32 {
    let Some(route) = &watcher.route else { return 1 };
    // Before the first measurement, and while the link takes all that the picture needs, only the way says something.
    let part = watcher.rate.filter(|_| watcher.held_back).map_or(1.0, |rate| rate as f64 / most.max(1) as f64);
    let mark = if part >= 0.8 { 3 } else { 1 + (part >= 0.35) as i32 };
    if route.relayed || route.rtt > Duration::from_millis(150) { mark.min(2) } else { mark }
}

/// About how many milliseconds we are behind: one way through the network, which is half of the round trip, and the buffer.
pub fn delay(route: &Route, buffer: i64) -> i32 {
    (route.rtt.as_secs_f64() * 500.0 + buffer as f64).round() as i32
}

/// Watching someone else.
#[derive(Default)]
pub struct Watching {
    pub number: String,
    lost: bool,
    /// The largest picture so far.
    largest: (u32, u32),
    /// The size and since when, once it is smaller.
    smaller: Option<Instant>,
    /// Why it ended, if the engine said so.
    pub over: Option<(Trouble, String)>,
    /// Until when to say that two shares with sound can echo.
    pub echo: Option<Instant>,
    /// Until when to say what gives a false host away.
    pub doubt: Option<Instant>,
    /// What there is to see, what to say about that, and since when.
    pub offer: Offer,
    offered: Option<(Line, Instant)>,
}

/// What to say over the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Line {
    Doubt,
    Lost,
    /// There are two things to choose from.
    Two,
    /// They show something else now, or we see something else because we chose it.
    Shows,
    Sees,
    Slower,
    Echo,
}

impl Watching {
    pub fn hear(&mut self, event: &Event) {
        match event {
            Event::Announced { number } => self.number = number.clone(),
            Event::Watching(_) => self.over = None,
            Event::Lost => self.lost = true,
            Event::Back => self.lost = false,
            Event::Overwhelmed => self.over = Some((Trouble::Overwhelmed, String::new())),
            Event::Tampered => self.over = Some((Trouble::Suspicious, String::new())),
            Event::Over(why) => self.over = Some(trouble(why, false)),
            Event::Offered(offer) => {
                let before = std::mem::replace(&mut self.offer, offer.clone());
                let (was, is) = (before.names[before.seen()].as_ref(), offer.names[offer.seen()].as_ref());
                let line = if offer.pick.is_some() && offer.pick != before.pick {
                    Some(Line::Sees)
                } else if offer.is_open() && !before.is_open() {
                    Some(Line::Two)
                } else {
                    (offer.pick.is_none() && is.is_some() && was != is).then_some(Line::Shows)
                };
                if let Some(line) = line {
                    self.offered = Some((line, Instant::now()));
                }
            }
            _ => {}
        }
    }

    /// What we see is called this.
    pub fn sees(&self) -> &str {
        self.offer.names[self.offer.seen()].as_deref().unwrap_or_default()
    }

    pub fn note(&mut self, figures: &Figures) {
        let (now, before) = (figures.size, self.largest);
        if now.0 == 0 || now.1 == 0 {
            return;
        }
        let shape = |s: (u32, u32)| s.0 as f64 / s.1.max(1) as f64;
        // Something else is shared now, or their window has another shape. The numbers come a little later than that.
        let other = self.offered.is_some_and(|(_, since)| since.elapsed() < Duration::from_secs(3));
        if other || (shape(now) / shape(before) - 1.0).abs() > 0.03 || now.0 > before.0 {
            self.largest = now;
        }
        let less = (now.0 as f64 * now.1 as f64) < 0.9 * self.largest.0 as f64 * self.largest.1 as f64;
        self.smaller = less.then(|| self.smaller.unwrap_or_else(Instant::now));
    }

    /// The largest picture so far, if it is smaller now.
    pub fn larger_before(&self) -> Option<(u32, u32)> {
        self.smaller.map(|_| self.largest)
    }

    pub fn line(&self) -> Option<Line> {
        // First, because a false host can cause all the others.
        if self.doubt.is_some_and(|until| Instant::now() < until) {
            Some(Line::Doubt)
        } else if self.lost {
            Some(Line::Lost)
        } else if let Some((line, _)) = self.offered.filter(|(_, since)| since.elapsed() < BRIEF) {
            Some(line)
        } else if self.echo.is_some_and(|until| Instant::now() < until) {
            Some(Line::Echo)
        } else {
            // Said once each time, and then it is old news.
            self.smaller.filter(|since| since.elapsed() < MOMENT).map(|_| Line::Slower)
        }
    }
}

/// Tailscale itself cannot reach the other PC. That is not beam's fault, nor that of their firewall.
#[derive(Debug)]
struct Apart;

impl std::fmt::Display for Apart {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Tailscale does not reach the other PC")
    }
}

impl std::error::Error for Apart {}

/// Finds out more about a private share that does not answer. Takes a few seconds.
pub fn look_closer(error: anyhow::Error) -> anyhow::Error {
    let Some(Failure::NothingAt { address, tailscale: true, .. }) = error.downcast_ref() else { return error };
    let ip = address.parse().map(|a: SocketAddr| a.ip());
    if ip.is_ok_and(|ip| tailscale::reaches(ip) == Some(false)) { Apart.into() } else { error }
}

/// What people have to know about an error, and a name or an address to go with it.
pub fn trouble(error: &anyhow::Error, monitor: bool) -> (Trouble, String) {
    if let Some(bye) = error.downcast_ref::<Bye>() {
        let trouble = match bye {
            Bye::WrongCode => Trouble::WrongCode,
            Bye::Full => Trouble::Full,
            Bye::TooSlow => Trouble::TooSlow,
            Bye::Ended => Trouble::Ended,
            Bye::NoRoute => Trouble::NoRoute,
            Bye::Refused => Trouble::Refused,
            Bye::Unanswered => Trouble::Unanswered,
            Bye::Used => Trouble::Used,
            Bye::Busy => Trouble::Busy,
            Bye::Again => Trouble::Again,
        };
        return (trouble, String::new());
    }
    let plain = |trouble| (trouble, String::new());
    if error.is::<Apart>() {
        return plain(Trouble::TailscaleApart);
    }
    let Some(failure) = error.downcast_ref::<Failure>() else { return (Trouble::Other, sentence(&format!("{error:#}"))) };
    match failure {
        Failure::NotACode | Failure::NotAWord(_) => plain(Trouble::WrongCode),
        Failure::CannotEncode { gpu } => (Trouble::CannotShare, gpu.clone()),
        Failure::NoSuchWindow(_) | Failure::SourceGone => plain(if monitor { Trouble::MonitorGone } else { Trouble::WindowGone }),
        Failure::CannotDecode { gpu, size: None } => (Trouble::CannotWatch, gpu.clone()),
        Failure::CannotDecode { size: Some((w, h)), .. } => (Trouble::CannotWatchSize, format!("{w} x {h}")),
        Failure::Unreachable => plain(Trouble::Unreachable),
        Failure::FriendUnreachable(name) => (Trouble::NotSharing, self::plain(name)),
        Failure::NothingAt { address, .. } | Failure::NotAnAddress(address) => (Trouble::NothingThere, address.clone()),
        Failure::OtherVersion { older: Some(true) } => plain(Trouble::TheyAreOlder),
        Failure::OtherVersion { older: Some(false) } => plain(Trouble::TheyAreNewer),
        Failure::OtherVersion { older: None } => plain(Trouble::OtherVersion),
        Failure::Suspicious => plain(Trouble::Suspicious),
        // If the host has said why, that is the better reason.
        Failure::LostFor(why) => match why.downcast_ref::<Bye>() {
            Some(_) => trouble(why, monitor),
            None => plain(Trouble::Lost),
        },
        Failure::NotBack => plain(Trouble::NotBack),
        Failure::Stopped => plain(Trouble::None),
        Failure::NoOwnNetwork => plain(Trouble::NoNetwork),
        Failure::TailscaleOff(_) => plain(Trouble::TailscaleOff),
        Failure::OtherNetwork(ip) => (Trouble::OtherNetwork, ip.to_string()),
        Failure::AlreadyShared => plain(Trouble::AlreadyShared),
        Failure::NoFriends | Failure::NoSuchFriend { .. } => plain(Trouble::NotPaired),
        Failure::NobodyCame => plain(Trouble::NobodyCame),
        Failure::NotPaired(Unpaired::TooLong) => plain(Trouble::PairLate),
        Failure::NotPaired(Unpaired::TheyStopped) => plain(Trouble::PairTheyStopped),
        Failure::NotPaired(Unpaired::Refused) => plain(Trouble::PairDifferent),
        Failure::NoPartner => plain(Trouble::NoPartner),
        // The app has looked at the name before, but somebody may have been quicker in a terminal.
        Failure::BadName | Failure::NameTaken(_) => (Trouble::Other, sentence(&failure.to_string())),
        // It always expects somebody.
        Failure::NobodyExpected => plain(Trouble::Other),
    }
}

/// Keeps an error of some library short, and lets nothing in that could pass for more than text.
fn sentence(text: &str) -> String {
    let mut text: String = plain(text).chars().take(200).collect();
    if let Some(first) = text.chars().next() {
        text.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
    }
    text
}

/// Text from other programs, without what could change how the rest of the line reads.
pub fn plain(text: &str) -> String {
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{61c}')
    };
    text.chars().map(|c| if odd(c) { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Help, MainWindow, Say};
    use beam::codec::Format;
    use beam::event::Viewer;
    use beam::net::Route;
    use slint::ComponentHandle;

    fn question(id: u64) -> Question {
        Question { id, friend: None, from: None, number: "123 456".into(), patience: Duration::from_secs(60) }
    }

    fn part(name: &str) -> Part {
        Part { title: format!("{name} and more"), name: name.into(), most: 10_000_000, ..Default::default() }
    }

    fn sharing(people: usize) -> Sharing {
        Sharing::new(part("Glider"), None, people)
    }

    fn figures(width: u32, height: u32) -> Figures {
        Figures { size: (width, height), mbps: 1.0, route: None, buffer: 0 }
    }

    fn invited() -> Event {
        Event::Invitation(Invitation::Code { code: "a-b".into(), places: None })
    }

    fn joined(id: u64, relayed: bool, most: u64) -> Event {
        let route = Route { id: "0".into(), relayed, rtt: Duration::from_millis(20), sent: 0, lost: 0 };
        let format = Format { width: 1920, height: 1080, fps: 60, bitrate: 10_000_000 };
        Event::Joined { viewer: Viewer { id, friend: None, from: None }, route, format, most }
    }

    #[test]
    fn a_share_is_not_live_before_it_is() {
        let mut share = sharing(1);
        share.hear(Event::Open);
        share.hear(Event::NoRelay);
        assert!(!share.open);
        share.hear(invited());
        assert!(share.open && share.notice() == Notice::NoRelay);
    }

    #[test]
    fn each_friend_gets_the_address_that_is_theirs() {
        let mut share = sharing(2);
        let place = |port| Place { address: ([100, 101, 102, 103], port).into(), tailscale: true, network: "x".into() };
        let all = vec![("anna".into(), vec![place(1)]), ("ben".into(), vec![place(2), place(3)])];
        share.hear(Event::Invitation(Invitation::Friends(all)));
        let ports: Vec<_> = share.places.iter().map(|(name, p)| (&name[..], p.address.port())).collect();
        assert!(share.open);
        assert_eq!(ports, [("anna", 1), ("ben", 2), ("ben", 3)]);
        assert_eq!(trouble(&Failure::FriendUnreachable("anna".into()).into(), false), (Trouble::NotSharing, "anna".into()));
    }

    #[test]
    fn friends_keep_their_addresses_beside_the_code() {
        let mut share = sharing(2);
        let place = |port| Place { address: ([100, 101, 102, 103], port).into(), tailscale: true, network: "x".into() };
        let friends = |port| Event::Invitation(Invitation::Friends(vec![("anna".into(), vec![place(port)])]));
        let ports = |share: &Sharing| share.places.iter().map(|(_, p)| p.address.port()).collect::<Vec<_>>();
        share.hear(friends(2));
        share.hear(Event::Invitation(Invitation::Code { code: "a-b".into(), places: Some(vec![place(1)]) }));
        assert_eq!(ports(&share), [1, 2]);
        // The next day hers is another one, and that of the code stays.
        share.hear(friends(3));
        assert_eq!(ports(&share), [1, 3]);
        // Nobody needs that of a code that was refused too often, and none at all once everyone is in.
        share.hear(Event::Shut { refused: 5 });
        assert_eq!(ports(&share), [3]);
        share.hear(Event::Complete { people: 2 });
        assert!(share.places.is_empty());
    }

    #[test]
    fn a_question_comes_and_goes() {
        let mut share = sharing(1);
        share.hear(invited());
        assert_eq!(share.hear(Event::Asked(question(1))), Todo::Ask);
        assert_eq!(share.question, Some(question(1)));
        assert_eq!(share.hear(Event::Unasked(Unasked::Late)), Todo::StopAsking);
        assert_eq!((share.question.clone(), share.notice()), (None, Notice::Missed));
        // The next one makes the old news worthless.
        assert_eq!(share.hear(Event::Asked(question(2))), Todo::Ask);
        assert_eq!(share.notice(), Notice::None);
        share.hear(Event::Unasked(Unasked::Left));
        assert_eq!(share.notice(), Notice::GaveUp);
        share.hear(joined(1, false, 10_000_000));
        assert_eq!(share.notice(), Notice::None);
        share.hear(Event::Complete { people: 1 });
        assert!(share.shut && share.notice() == Notice::Complete);

        let mut share = sharing(1);
        share.hear(invited());
        share.hear(Event::Shut { refused: 5 });
        assert!(share.shut && share.notice() == Notice::Shut);
    }

    #[test]
    fn a_detour_that_is_too_narrow_is_explained() {
        let mut share = sharing(4);
        share.hear(joined(1, true, 2_000_000));
        assert_eq!(share.notice(), Notice::SlowRoute);
        share.hear(Event::SoundStopped(anyhow::anyhow!("gone")));
        assert_eq!(share.notice(), Notice::NoSound);
    }

    #[test]
    fn what_cannot_be_shared_does_not_look_shared() {
        let mut share = sharing(4);
        share.put(0, part("Notes"));
        assert_eq!(share.now(), Some(&part("Notes")));
        share.hear(Event::NotSwitched(anyhow::anyhow!("closed")));
        assert_eq!((share.now(), share.notice()), (Some(&part("Glider")), Notice::NotSwitched));
        // The same with a second thing, from the beginning or later.
        let mut share = Sharing::new(part("Glider"), Some(part("Browser")), 4);
        assert_eq!(share.other(), Some(&part("Browser")));
        share.hear(Event::NotAdded(anyhow::anyhow!("closed")));
        assert_eq!((share.now(), share.other()), (Some(&part("Glider")), None));
        share.put(1, part("Notes"));
        share.hear(Event::NotAdded(anyhow::anyhow!("closed")));
        assert_eq!(share.parts, [Some(part("Glider")), None]);
    }

    #[test]
    fn two_things_stay_what_they_are_when_they_are_swapped_or_closed() {
        let mut share = Sharing::new(part("Glider"), Some(part("Browser")), 4);
        share.hear(Event::Swapped { to: "Browser".into() });
        assert_eq!((share.shown, share.now(), share.other()), (1, Some(&part("Browser")), Some(&part("Glider"))));
        assert_eq!(share.said(), None, "whoever swaps knows it");
        share.hear(Event::Calmer(Some("Glider".into())));
        assert_eq!(share.said(), Some(Said::Calmer("Glider".into())));
        share.hear(Event::Calmer(None));
        // The one on show closes, and the other one takes over.
        share.hear(Event::Closed { name: "Browser".into(), now: Some("Glider".into()) });
        assert_eq!((share.shown, share.now(), share.other()), (0, Some(&part("Glider")), None));
        assert_eq!(share.said(), Some(Said::Shows("Glider".into())));
        // The one that waits closes.
        share.put(1, part("Notes"));
        share.hear(Event::Closed { name: "Notes".into(), now: None });
        assert_eq!((share.shown, share.other()), (0, None));
        assert_eq!(share.said(), Some(Said::Closed("Notes".into())));
    }

    #[test]
    fn it_is_said_what_a_friend_shows_now_and_what_there_is_to_choose() {
        let offer = |names: [&str; 2], shown, pick, choose| {
            let names = names.map(|n| Some(n.to_string()).filter(|n| !n.is_empty()));
            Event::Offered(Offer { names, shown, pick, choose })
        };
        let mut watch = Watching::default();
        // Nobody may choose, so they hear only of what is shown now.
        watch.hear(&offer(["", "Browser"], 1, None, false));
        assert_eq!((watch.line(), watch.sees()), (Some(Line::Shows), "Browser"));
        watch.hear(&offer(["Glider", "Browser"], 1, None, true));
        assert_eq!(watch.line(), Some(Line::Two));
        watch.hear(&offer(["Glider", "Browser"], 1, Some(0), true));
        assert_eq!((watch.line(), watch.sees()), (Some(Line::Sees), "Glider"));
        // A swap changes nothing for whoever has chosen, so there is nothing new to say.
        watch.offered = None;
        watch.hear(&offer(["Glider", "Browser"], 0, Some(0), true));
        assert_eq!(watch.line(), None);
        watch.hear(&offer(["Glider", "Browser"], 1, Some(0), true));
        // What they chose closes.
        watch.hear(&offer(["", "Browser"], 1, None, true));
        assert_eq!((watch.line(), watch.sees()), (Some(Line::Shows), "Browser"));
        // Something smaller is no sign of a slow connection then.
        watch.note(&figures(1600, 900));
        watch.note(&figures(800, 450));
        watch.offered = None;
        watch.note(&figures(800, 450));
        assert_eq!(watch.line(), None);
    }

    #[test]
    fn whoever_comes_back_is_told_what_became_of_the_share() {
        let mut share = sharing(4);
        let away = |share: &mut Sharing| _ = (share.hear(Event::Paused(true)), share.hear(Event::Away));
        away(&mut share);
        assert!(share.paused && share.returned().0 == Returned::None);
        // As the engine tells it when it goes on by itself.
        share.hear(Event::Paused(false));
        share.hear(Event::Returned(Duration::from_secs(230), Back::GoesOn));
        assert!(!share.paused);
        assert_eq!(share.returned(), (Returned::GoesOn, 4));
        away(&mut share);
        assert_eq!(share.returned().0, Returned::None);
        share.hear(Event::Returned(Duration::from_secs(9 * 3600), Back::Waits));
        assert!(share.paused);
        assert_eq!(share.returned(), (Returned::Waits, 540));
        // Until they click.
        share.hear(Event::Paused(false));
        assert_eq!(share.returned().0, Returned::None);
    }

    #[test]
    fn marks_follow_the_connection() {
        let watcher = |relayed, ms, rate| Watcher {
            sees: 0,
            picked: false,
            hears: true,
            plays: true,
            viewer: Viewer { id: 1, friend: None, from: None },
            route: Some(Route { id: "0".into(), relayed, rtt: Duration::from_millis(ms), sent: 0, lost: 0 }),
            rate,
            held_back: true,
        };
        let marks =
            [(false, 20, None), (false, 20, Some(100)), (false, 20, Some(50)), (false, 20, Some(10)), (true, 20, Some(100))]
                .map(|(relayed, ms, rate)| mark(&watcher(relayed, ms, rate), 100));
        assert_eq!(marks, [3, 3, 2, 1, 2]);
        assert_eq!(mark(&Watcher { route: None, ..watcher(false, 1, None) }, 100), 1);
        // A calm picture, which needs no more.
        assert_eq!(mark(&Watcher { held_back: false, ..watcher(false, 20, Some(10)) }, 100), 3);
    }

    #[test]
    fn the_delay_is_one_way_and_the_buffer() {
        let route = Route { id: "0".into(), relayed: false, rtt: Duration::from_millis(14), sent: 0, lost: 0 };
        assert_eq!((delay(&route, 0), delay(&route, 29)), (7, 36));
    }

    #[test]
    fn stats_say_how_large_the_picture_was() {
        let mut watching = Watching::default();
        watching.note(&figures(1920, 1080));
        assert_eq!(watching.larger_before(), None);
        watching.note(&figures(960, 540));
        assert_eq!(watching.larger_before(), Some((1920, 1080)));
        watching.note(&figures(1920, 1080));
        assert_eq!(watching.larger_before(), None);
    }

    #[test]
    fn the_worst_is_said_first() {
        let mut watching = Watching::default();
        assert_eq!(watching.line(), None);
        watching.note(&figures(1920, 1080));
        assert_eq!(watching.line(), None);
        watching.note(&figures(960, 540));
        assert_eq!(watching.line(), Some(Line::Slower));
        watching.hear(&Event::Lost);
        assert_eq!(watching.line(), Some(Line::Lost));
        watching.hear(&Event::Back);
        // They share something smaller now, of another shape. That is not slow.
        watching.note(&figures(500, 700));
        assert_eq!(watching.line(), None);
    }

    fn every_failure() -> Vec<anyhow::Error> {
        use Failure::*;
        let ip = || "192.0.2.7".parse().unwrap();
        let mut all: Vec<anyhow::Error> = [
            NotACode,
            NotAWord("x".into()),
            CannotEncode { gpu: "GPU".into() },
            NoSuchWindow("x".into()),
            SourceGone,
            AlreadyShared,
            NobodyExpected,
            CannotDecode { gpu: "GPU".into(), size: None },
            CannotDecode { gpu: "GPU".into(), size: Some((5120, 2160)) },
            Unreachable,
            NothingAt { address: "192.0.2.7:5000".into(), tailscale: true, network: "x".into() },
            FriendUnreachable("x".into()),
            OtherVersion { older: Some(true) },
            OtherVersion { older: Some(false) },
            OtherVersion { older: None },
            Suspicious,
            LostFor(anyhow::anyhow!("x")),
            LostFor(Bye::Full.into()),
            NotBack,
            Stopped,
            NoOwnNetwork,
            TailscaleOff(ip()),
            OtherNetwork(ip()),
            NotAnAddress("x".into()),
            NoFriends,
            NoSuchFriend { name: "x".into(), friends: "x".into() },
            BadName,
            NameTaken("x".into()),
            NobodyCame,
            NotPaired(Unpaired::Refused),
            NotPaired(Unpaired::TooLong),
            NotPaired(Unpaired::TheyStopped),
            NoPartner,
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        let byes = [
            Bye::WrongCode,
            Bye::Full,
            Bye::TooSlow,
            Bye::Ended,
            Bye::NoRoute,
            Bye::Refused,
            Bye::Unanswered,
            Bye::Used,
            Bye::Busy,
            Bye::Again,
        ];
        all.extend(byes.map(anyhow::Error::from));
        all.push(anyhow::anyhow!("the driver \u{202e}fell\r\n over"));
        all
    }

    /// The table of everything that can go wrong. It also checks that each has words of its own.
    #[test]
    fn every_failure_has_words_and_a_way_out() {
        i_slint_backend_testing::init_no_event_loop();
        let window = MainWindow::new().unwrap();
        let say = window.global::<Say>();
        let mut titles = std::collections::HashMap::new();
        for error in every_failure() {
            let (kind, detail) = trouble(&error, false);
            if kind == Trouble::None {
                continue;
            }
            let (title, why) = (say.invoke_title(kind), say.invoke_why(kind, detail.clone().into()));
            let button = say.invoke_button(say.invoke_help(kind));
            println!("{title} | {why} | {button}");
            assert!(!title.is_empty() && !button.is_empty());
            for text in [&title, &why] {
                assert!(!text.contains("--") && !text.contains("{}") && !text.contains(['\n', '\u{202e}']), "{text}");
            }
            assert!(titles.insert(title, kind).is_none_or(|k| k == kind), "two with the same title");
            if kind != Trouble::Other {
                assert!(why.len() > 20 && detail.is_empty() || why.contains(&detail), "{why}");
            }
        }
        // Everything in the table can be reached, but for what only happens at a monitor or from inside a window.
        assert_eq!(trouble(&Failure::SourceGone.into(), true).0, Trouble::MonitorGone);
        assert_eq!(say.invoke_help(Trouble::NoRoute), Help::Tailscale);
    }

    #[test]
    fn text_from_elsewhere_is_only_text() {
        assert_eq!(plain("a\u{202e}b\r\n\t c\u{0}"), "a b c");
        assert_eq!(sentence("the end"), "The end");
        assert_eq!(sentence(&"é".repeat(500)).chars().count(), 200);
    }
}
