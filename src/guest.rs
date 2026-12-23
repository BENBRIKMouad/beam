//! Asks whoever shares before someone new gets in. Then a code that leaked is not enough.
use anyhow::Result;
use iroh::PublicKey;

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, oneshot};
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
    /// The code is enough.
    open: bool,
    /// How many people the code is for.
    most: usize,
    patience: Duration,
    /// Who may wait for an answer at once, and whose question is on the screen.
    places: Semaphore,
    turn: Semaphore,
    list: Mutex<List>,
}

#[derive(Default)]
struct List {
    /// By network identity, which nobody can fake. A PC keeps the same one for the same code.
    welcome: HashSet<PublicKey>,
    refused: HashSet<PublicKey>,
    question: Option<Question>,
    /// Until when no new question comes up, and how many in a row nobody answered.
    quiet: Option<Instant>,
    unanswered: u32,
}

/// A question on the screen.
struct Question {
    since: Instant,
    /// Where the answer goes.
    say: oneshot::Sender<bool>,
    #[cfg(test)]
    who: String,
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
        Self { open: true, ..Self::ask(most) }
    }

    pub fn ask(most: usize) -> Self {
        Self::ask_first(most, PATIENCE)
    }

    pub fn ask_first(most: usize, patience: Duration) -> Self {
        let (places, turn) = (Semaphore::new(PLACES), Semaphore::new(1));
        Self { open: false, most, patience, places, turn, list: Default::default() }
    }

    /// What is already decided about someone.
    pub fn known(&self, id: PublicKey) -> Option<Answer> {
        let mut list = self.list.lock().unwrap();
        if list.welcome.contains(&id) {
            Some(Answer::Yes)
        } else if list.welcome.len() >= self.most {
            Some(Answer::Used)
        } else if self.open {
            Some(self.let_in(&mut list, id))
        } else if list.refused.contains(&id) || list.refused.len() >= MOST_REFUSED {
            Some(Answer::No)
        } else {
            None
        }
    }

    /// Asks about someone, unless it is decided already. Others wait for their turn. `gone` ends when the
    /// one who asks has given up. `who` describes them, and is only asked for when their turn has come.
    pub async fn decide(
        &self,
        id: PublicKey,
        who: impl Future<Output = Result<String>>,
        gone: impl Future<Output = ()>,
    ) -> Answer {
        let Ok(_place) = self.places.try_acquire() else { return Answer::Busy };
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
            let Ok(Ok(who)) = timeout(Duration::from_secs(2), who).await else { return Answer::Silence };
            let (say, hear) = oneshot::channel();
            self.list.lock().unwrap().question = Some(Question {
                since: Instant::now(),
                say,
                #[cfg(test)]
                who: who.clone(),
            });
            let _over = Over(self);
            shown.store(true, Relaxed);
            // With the bell, because a game may cover the terminal.
            println!("\x07  ? Someone with the code wants to watch, {who}.");
            println!("    Let them in? Type y or n, then Enter.");
            match timeout(self.patience, hear).await {
                Ok(Ok(yes)) => self.note(id, yes),
                _ => {
                    println!("    No answer, so they were turned away.");
                    Answer::Silence
                }
            }
        };
        tokio::select! {
            answer = asked => answer,
            _ = gone => {
                if shown.load(Relaxed) {
                    println!("    They left.");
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
        if list.refused.len() == MOST_REFUSED {
            println!("    You said no {MOST_REFUSED} times, so nobody new gets in any more. For a new code, share again.");
        }
        Answer::No
    }

    fn let_in(&self, list: &mut List, id: PublicKey) -> Answer {
        list.welcome.insert(id);
        if list.welcome.len() == self.most {
            println!("  That was everyone you expected ({}). The code lets nobody new in now.", self.most);
        }
        Answer::Yes
    }

    /// Whether a question is on the screen.
    #[cfg(test)]
    pub fn asking(&self) -> bool {
        self.asking_about().is_some()
    }

    #[cfg(test)]
    pub fn asking_about(&self) -> Option<String> {
        self.list.lock().unwrap().question.as_ref().map(|q| q.who.clone())
    }

    /// Takes a line that the host typed.
    pub fn answer(&self, line: &str) {
        let mut list = self.list.lock().unwrap();
        let Some(Question { since, .. }) = &list.question else {
            if !line.trim().is_empty() {
                println!("    There is no question to answer now.");
            }
            return;
        };
        let yes = match line.trim().to_lowercase().as_str() {
            _ if since.elapsed() < READING => return println!("    That was too quick. Please type y or n again."),
            "y" | "yes" => true,
            "n" | "no" => false,
            _ => return println!("    Please type y or n, then Enter."),
        };
        list.unanswered = 0;
        if let Some(question) = list.question.take() {
            _ = question.say.send(yes);
        }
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

    fn ask(guests: &Arc<Guests>, id: PublicKey) -> tokio::task::JoinHandle<Answer> {
        let guests = guests.clone();
        tokio::spawn(async move { guests.decide(id, async { Ok("from a test".into()) }, pending()).await })
    }

    #[tokio::test]
    async fn a_hasty_or_unclear_answer_lets_nobody_in() {
        let guests = Arc::new(Guests::ask(4));
        let asked = ask(&guests, SecretKey::generate().public());
        until(|| guests.asking()).await;
        guests.answer("y");
        assert!(guests.asking());
        tokio::time::sleep(READING).await;
        for line in ["", "maybe", "yn"] {
            guests.answer(line);
            assert!(guests.asking());
        }
        guests.answer(" Yes ");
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
            until(|| guests.asking()).await;
            tokio::time::sleep(READING).await;
            guests.answer("n");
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

    #[tokio::test]
    async fn a_question_goes_away_with_the_one_who_asked() {
        let guests = Guests::ask(4);
        let gone = tokio::time::sleep(Duration::from_millis(50));
        assert_eq!(
            guests.decide(SecretKey::generate().public(), async { Ok("from a test".into()) }, gone).await,
            Answer::Silence
        );
        assert!(!guests.asking());
    }

    #[tokio::test]
    async fn a_yes_never_lands_on_the_next_one() {
        let guests = Arc::new(Guests::ask(4));
        let first = ask(&guests, SecretKey::generate().public());
        until(|| guests.asking()).await;
        let next = ask(&guests, SecretKey::generate().public());
        // The first one gives up just before the host presses Enter.
        first.abort();
        until(|| !guests.asking()).await;
        for _ in 0..4 {
            tokio::time::sleep(READING).await;
            guests.answer("y");
            assert!(!guests.asking() && !next.is_finished());
        }
        until(|| guests.asking()).await;
        tokio::time::sleep(READING).await;
        guests.answer("n");
        assert_eq!(next.await.unwrap(), Answer::No);
    }

    #[test]
    fn questions_nobody_answers_come_ever_more_rarely() {
        let guests = Guests::ask(4);
        for least in [3, 6, 12, 24, 48, 48] {
            guests.list.lock().unwrap().question =
                Some(Question { since: Instant::now(), say: oneshot::channel().0, who: String::new() });
            let begun = Instant::now();
            drop(Over(&guests));
            let quiet = guests.list.lock().unwrap().quiet.unwrap() - begun;
            assert_eq!(quiet.as_secs(), least);
        }
    }
}
