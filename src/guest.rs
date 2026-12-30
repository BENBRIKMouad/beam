//! Asks whoever shares before someone new gets in. Then a code that leaked is not enough.
use crate::event::{Event, NoAnswer, Question, Tell, Unasked, silent};
use anyhow::Result;
use iroh::PublicKey;
use std::net::IpAddr;

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, SemaphorePermit, oneshot};
use tokio::time::timeout;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Yes,
    No,
    /// Nobody answered in time.
    Silence,
    /// Too many others are waiting.
    Busy,
    /// As many people as expected are in, so the code is used up.
    Used,
}

pub struct Guests {
    /// The code is enough, until somebody is thrown out.
    open: AtomicBool,
    /// How many people the code is for.
    most: usize,
    /// After so many a no is for everyone.
    most_refused: usize,
    patience: Duration,
    /// Who may wait for an answer at once, and whose question is on the screen.
    places: Semaphore,
    turn: Semaphore,
    list: Mutex<List>,
    /// Who hears what happens, also in the rest of the share.
    pub tell: Tell,
}

#[derive(Default)]
struct List {
    /// By network identity, which nobody can fake. A PC keeps the same one for the same code.
    welcome: HashSet<PublicKey>,
    refused: HashSet<PublicKey>,
    /// Which paired friend it is. They have other identities on other days, and with the code.
    friends: HashMap<PublicKey, PublicKey>,
    question: Option<Open>,
    /// Questions so far. An answer names the one it is for.
    asked: u64,
    /// Until when no new question comes up, and how many in a row nobody answered.
    quiet: Option<Instant>,
    unanswered: u32,
}

impl List {
    fn person(&self, id: PublicKey) -> PublicKey {
        *self.friends.get(&id).unwrap_or(&id)
    }

    /// Who was let in. A friend is one person, however they came.
    fn people(&self) -> HashSet<PublicKey> {
        self.welcome.iter().map(|id| self.person(*id)).collect()
    }

    /// Whether there is no room for somebody new.
    fn is_used(&self, id: PublicKey, most: usize) -> bool {
        let people = self.people();
        people.len() >= most && !people.contains(&self.person(id))
    }

    /// How many were refused who are no friends. Only those say that the code is in the wrong hands.
    fn strangers_refused(&self) -> usize {
        self.refused.iter().filter(|&id| !self.friends.contains_key(id)).count()
    }
}

/// A question on the screen.
struct Open {
    question: Question,
    since: Instant,
    /// Where the answer goes.
    say: oneshot::Sender<bool>,
}

/// How long the host has to answer.
const PATIENCE: Duration = Duration::from_secs(60);
const PLACES: usize = 4;
/// After this many, the code is in the wrong hands, and more questions would only be a nuisance.
const MOST_REFUSED: usize = 5;
/// An answer this quick was typed for something else.
const READING: Duration = Duration::from_millis(500);
/// How long it stays quiet after a question that nobody answered. Whoever was about to say yes would say it
/// about someone else otherwise. It doubles each time, so that nobody can ring the bell all day.
const QUIET: Duration = Duration::from_secs(3);
const MOST_QUIET: Duration = Duration::from_secs(48);

impl Guests {
    /// Lets in everyone who has the code.
    pub fn anyone(most: usize) -> Self {
        Self { open: true.into(), ..Self::ask(most) }
    }

    pub fn ask(most: usize) -> Self {
        Self::ask_first(most, PATIENCE)
    }

    /// For paired friends. There is no code that could be used up or in the wrong hands.
    pub fn friends() -> Self {
        Self { most_refused: usize::MAX, ..Self::ask(usize::MAX) }
    }

    /// Lets in only so many.
    pub fn up_to(self, most: usize) -> Self {
        Self { most, ..self }
    }

    pub fn ask_first(most: usize, patience: Duration) -> Self {
        let (places, turn) = (Semaphore::new(PLACES), Semaphore::new(1));
        let (open, list) = (false.into(), Default::default());
        Self { open, most, most_refused: MOST_REFUSED, patience, places, turn, list, tell: silent() }
    }

    pub fn telling(self, tell: Tell) -> Self {
        Self { tell, ..self }
    }

    /// Whether everyone who has the code gets in.
    pub fn is_open(&self) -> bool {
        self.open.load(Relaxed)
    }

    /// From now on nobody new gets in without a question. Whoever is in may still come back.
    pub fn ask_from_now_on(&self) {
        if self.open.swap(false, Relaxed) {
            (self.tell)(Event::AsksNow);
        }
    }

    /// This is that paired friend. When a code was refused too often, it is not over for them.
    pub fn befriend(&self, id: PublicKey, friend: PublicKey) {
        self.list.lock().unwrap().friends.insert(id, friend);
    }

    /// Lets in a friend who came without a code and about whom we do not ask, if there is room.
    pub fn take_in(&self, id: PublicKey) -> Answer {
        let mut list = self.list.lock().unwrap();
        if list.is_used(id, self.most) { Answer::Used } else { self.let_in(&mut list, id) }
    }

    /// What is already decided about someone.
    pub fn known(&self, id: PublicKey) -> Option<Answer> {
        self.settled(&mut self.list.lock().unwrap(), id)
    }

    /// Whether something was decided about them, and not only that everyone gets in.
    pub fn knows(&self, id: PublicKey) -> bool {
        self.list.lock().unwrap().welcome.contains(&id)
    }

    fn settled(&self, list: &mut List, id: PublicKey) -> Option<Answer> {
        let friend = list.friends.contains_key(&id);
        if list.welcome.contains(&id) {
            Some(Answer::Yes)
        } else if list.is_used(id, self.most) {
            Some(Answer::Used)
        } else if self.is_open() {
            Some(self.let_in(list, id))
        } else if list.refused.contains(&id) || !friend && list.strangers_refused() >= self.most_refused {
            Some(Answer::No)
        } else {
            None
        }
    }

    /// Lets in a friend about whom we do not ask, unless it is decided already. They have one place, so it replaces the
    /// `others` with which they came before.
    pub fn welcome(&self, id: PublicKey, others: &[PublicKey]) -> Answer {
        let mut list = self.list.lock().unwrap();
        list.welcome.retain(|w| !others.contains(w));
        self.settled(&mut list, id).unwrap_or_else(|| self.let_in(&mut list, id))
    }

    /// A place to wait for an answer. None if too many others do.
    pub fn place(&self) -> Option<SemaphorePermit<'_>> {
        self.places.try_acquire().ok()
    }

    /// Asks about someone, unless it is decided already. Others wait for their turn. `gone` ends when the
    /// one who asks has given up. `friend` is their name, if they are paired. `who` is their address and number, and only asked for when their turn has come.
    pub async fn decide(
        &self,
        _place: SemaphorePermit<'_>,
        id: PublicKey,
        friend: Option<&str>,
        who: impl Future<Output = Result<(Option<IpAddr>, String)>>,
        gone: impl Future<Output = ()>,
    ) -> Answer {
        let shown = AtomicBool::new(false);
        let asked = async {
            let _turn = self.turn.acquire().await.expect("never closed");
            let quiet = self.list.lock().unwrap().quiet;
            if let Some(until) = quiet {
                tokio::time::sleep_until(until.into()).await;
            }
            // It may have been decided while waiting.
            if let Some(answer) = self.known(id) {
                return answer;
            }
            let Ok(Ok((from, number))) = timeout(Duration::from_secs(2), who).await else { return Answer::Silence };
            let (say, hear) = oneshot::channel();
            let question = {
                let mut list = self.list.lock().unwrap();
                list.asked += 1;
                let question = Question { id: list.asked, friend: friend.map(Into::into), from, number, patience: self.patience };
                list.question = Some(Open { question: question.clone(), since: Instant::now(), say });
                question
            };
            let _over = Over(self);
            shown.store(true, Relaxed);
            (self.tell)(Event::Asked(question));
            match timeout(self.patience, hear).await {
                Ok(Ok(yes)) => self.note(id, yes),
                _ => {
                    (self.tell)(Event::Unasked(Unasked::Late));
                    Answer::Silence
                }
            }
        };
        tokio::select! {
            answer = asked => answer,
            _ = gone => {
                if shown.load(Relaxed) {
                    (self.tell)(Event::Unasked(Unasked::Left));
                }
                Answer::Silence
            }
        }
    }

    fn note(&self, id: PublicKey, yes: bool) -> Answer {
        let mut list = self.list.lock().unwrap();
        if yes {
            return self.let_in(&mut list, id);
        }
        list.refused.insert(id);
        if !list.friends.contains_key(&id) && list.strangers_refused() == self.most_refused {
            (self.tell)(Event::Shut { refused: self.most_refused });
        }
        Answer::No
    }

    fn let_in(&self, list: &mut List, id: PublicKey) -> Answer {
        let before = list.people().len();
        list.welcome.insert(id);
        if before < self.most && list.people().len() == self.most {
            (self.tell)(Event::Complete { people: self.most });
        }
        Answer::Yes
    }

    #[cfg(test)]
    pub fn forget_answers(&self) {
        self.list.lock().unwrap().refused.clear();
    }

    /// The question on the screen.
    pub fn question(&self) -> Option<Question> {
        self.list.lock().unwrap().question.as_ref().map(|q| q.question.clone())
    }

    /// Answers a question. It has to be the one on the screen, for long enough to have been read.
    pub fn answer(&self, id: u64, yes: bool) -> Result<(), NoAnswer> {
        let mut list = self.list.lock().unwrap();
        let open = list.question.take_if(|q| q.question.id == id).ok_or(NoAnswer::Gone)?;
        if open.since.elapsed() < READING {
            list.question = Some(open);
            return Err(NoAnswer::TooQuick);
        }
        list.unanswered = 0;
        _ = open.say.send(yes);
        Ok(())
    }

    /// Whether `answer` would still be too quick.
    pub fn too_quick(&self) -> bool {
        self.list.lock().unwrap().question.as_ref().is_some_and(|q| q.since.elapsed() < READING)
    }
}

/// Takes the question back, whatever ended it.
struct Over<'a>(&'a Guests);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        let mut list = self.0.list.lock().unwrap();
        // An answer would have taken it.
        if list.question.take().is_some() {
            list.quiet = Some(Instant::now() + (QUIET * (1 << list.unanswered.min(4))).min(MOST_QUIET));
            list.unanswered += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;
    use std::future::pending;
    use std::sync::Arc;

    async fn until(done: impl Fn() -> bool) {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn someone() -> anyhow::Result<(Option<IpAddr>, String)> {
        Ok((None, "123 456".into()))
    }

    fn asking(guests: &Guests) -> bool {
        guests.question().is_some()
    }

    /// Answers whatever is on the screen.
    fn say(guests: &Guests, yes: bool) -> Result<(), NoAnswer> {
        guests.answer(guests.question().map_or(0, |q| q.id), yes)
    }

    #[test]
    fn a_friend_counts_once_however_they_come() {
        let new = || SecretKey::generate().public();
        let guests = Guests::ask(2);
        let (anna, ben) = (new(), new());
        let hers = [new(), new(), new()];
        hers.iter().for_each(|id| guests.befriend(*id, anna));
        // Today, with the code, and tomorrow.
        for id in hers {
            assert_eq!(guests.take_in(id), Answer::Yes);
        }
        assert_eq!((guests.note(new(), true), guests.known(new())), (Answer::Yes, Some(Answer::Used)));
        // Friends count too, and whoever is in may come back.
        let his = new();
        guests.befriend(his, ben);
        assert_eq!((guests.known(his), guests.take_in(his)), (Some(Answer::Used), Answer::Used));
        let again = new();
        guests.befriend(again, anna);
        assert_eq!((guests.known(again), guests.take_in(again)), (None, Answer::Yes));
    }

    #[test]
    fn friends_still_get_in_when_a_code_was_refused_too_often() {
        let new = || SecretKey::generate().public();
        let guests = Guests::ask(9);
        let friends = [new(), new()];
        friends.iter().for_each(|f| guests.befriend(*f, *f));
        guests.note(friends[0], false);
        (1..MOST_REFUSED).for_each(|_| _ = guests.note(new(), false));
        assert_eq!(guests.known(new()), None);
        guests.note(new(), false);
        assert_eq!((guests.known(new()), guests.known(friends[1])), (Some(Answer::No), None));
        assert_eq!(guests.known(friends[0]), Some(Answer::No));
    }

    fn ask(guests: &Arc<Guests>, id: PublicKey) -> tokio::task::JoinHandle<Answer> {
        let guests = guests.clone();
        tokio::spawn(async move {
            let Some(place) = guests.place() else { return Answer::Busy };
            guests.decide(place, id, None, someone(), pending()).await
        })
    }

    #[tokio::test]
    async fn a_hasty_answer_or_one_for_another_question_lets_nobody_in() {
        let guests = Arc::new(Guests::ask(4));
        let asked = ask(&guests, SecretKey::generate().public());
        until(|| asking(&guests)).await;
        assert_eq!(say(&guests, true), Err(NoAnswer::TooQuick));
        assert!(asking(&guests) && guests.too_quick());
        tokio::time::sleep(READING).await;
        assert!(!guests.too_quick());
        let id = guests.question().unwrap().id;
        for other in [0, id - 1, id + 1] {
            assert_eq!(guests.answer(other, true), Err(NoAnswer::Gone));
            assert!(asking(&guests));
        }
        assert_eq!(say(&guests, true), Ok(()));
        // The same answer again is not one for the next question.
        assert_eq!(guests.answer(id, true), Err(NoAnswer::Gone));
        assert_eq!(asked.await.unwrap(), Answer::Yes);
    }

    #[tokio::test]
    async fn a_leaked_code_cannot_flood_the_host() {
        let guests = Arc::new(Guests::ask(4));
        let new = || SecretKey::generate().public();
        let asked: Vec<_> = (0..PLACES).map(|_| ask(&guests, new())).collect();
        until(|| guests.places.available_permits() == 0).await;
        assert_eq!(ask(&guests, new()).await.unwrap(), Answer::Busy);
        let no = async |one: tokio::task::JoinHandle<Answer>| {
            until(|| asking(&guests)).await;
            tokio::time::sleep(READING).await;
            assert_eq!(say(&guests, false), Ok(()));
            assert_eq!(one.await.unwrap(), Answer::No);
        };
        for one in asked {
            no(one).await;
        }
        no(ask(&guests, new())).await;
        // From here on nobody is even asked about.
        assert_eq!(guests.known(new()), Some(Answer::No));
    }

    #[test]
    fn a_code_is_used_up_once_everyone_is_in() {
        for open in [true, false] {
            let guests = if open { Guests::anyone(2) } else { Guests::ask(2) };
            let [a, b, c] = [0; 3].map(|_| SecretKey::generate().public());
            for id in [a, b] {
                if !open {
                    assert_eq!(guests.known(id), None);
                    guests.note(id, true);
                }
                assert_eq!(guests.known(id), Some(Answer::Yes));
            }
            assert_eq!(guests.known(c), Some(Answer::Used));
            // Whoever dropped out can still come back.
            assert_eq!(guests.known(a), Some(Answer::Yes));
        }
    }

    #[test]
    fn once_somebody_was_thrown_out_the_code_is_not_enough() {
        let told = Arc::new(Mutex::new(Vec::new()));
        let heard = told.clone();
        let tell: Tell = Arc::new(move |event| heard.lock().unwrap().push(event));
        let guests = Guests::anyone(9).telling(tell.clone());
        let [early, late] = [0; 2].map(|_| SecretKey::generate().public());
        assert_eq!(guests.known(early), Some(Answer::Yes));
        guests.ask_from_now_on();
        assert_eq!((guests.known(late), guests.known(early)), (None, Some(Answer::Yes)));
        // That is said once, and only where it is new.
        guests.ask_from_now_on();
        Guests::ask(9).telling(tell).ask_from_now_on();
        assert!(matches!(told.lock().unwrap()[..], [Event::AsksNow]));
    }

    #[tokio::test]
    async fn a_question_goes_away_with_the_one_who_asked() {
        let guests = Guests::ask(4);
        let gone = tokio::time::sleep(Duration::from_millis(50));
        let place = guests.place().unwrap();
        assert_eq!(guests.decide(place, SecretKey::generate().public(), None, someone(), gone).await, Answer::Silence);
        assert!(!asking(&guests));
    }

    #[tokio::test]
    async fn a_yes_never_lands_on_the_next_one() {
        let guests = Arc::new(Guests::ask(4));
        let first = ask(&guests, SecretKey::generate().public());
        until(|| asking(&guests)).await;
        let next = ask(&guests, SecretKey::generate().public());
        // The first one gives up just before the host presses Enter.
        first.abort();
        until(|| !asking(&guests)).await;
        for _ in 0..4 {
            tokio::time::sleep(READING).await;
            assert_eq!(say(&guests, true), Err(NoAnswer::Gone));
            assert!(!asking(&guests) && !next.is_finished());
        }
        until(|| asking(&guests)).await;
        tokio::time::sleep(READING).await;
        assert_eq!(say(&guests, false), Ok(()));
        assert_eq!(next.await.unwrap(), Answer::No);
    }

    #[test]
    fn questions_nobody_answers_come_ever_more_rarely() {
        let guests = Guests::ask(4);
        for least in [3, 6, 12, 24, 48, 48] {
            guests.list.lock().unwrap().question = Some(Open {
                question: Question { id: 1, friend: None, from: None, number: String::new(), patience: PATIENCE },
                since: Instant::now(),
                say: oneshot::channel().0,
            });
            let begun = Instant::now();
            drop(Over(&guests));
            let quiet = guests.list.lock().unwrap().quiet.unwrap() - begun;
            assert_eq!(quiet.as_secs(), least);
        }
    }
}
