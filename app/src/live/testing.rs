//! Tests of the connection to a friend. The engine measures, see speed.rs there, and this says what it means.
use super::*;
use crate::{Fit, Testing, Tip, Trial};
use beam::care::Care;
use beam::engine::Limits;
use beam::line::{Answer, Test};
use beam::net::Route;
use beam::speed::{MOST, Outcome, Progress};

/// After "Not now", nobody is asked again for so long.
const PEACE: Duration = Duration::from_secs(60);
/// What people share: a name, a size and how many pictures a second.
const PICTURES: [(&str, (u32, u32), u32); 4] =
    [("4K", (3840, 2160), 120), ("1440p", (2560, 1440), 120), ("1440p", (2560, 1440), 60), ("1080p", (1920, 1080), 60)];

/// The test that goes on, on either side.
pub(super) struct Going {
    pub friend: String,
    /// We asked for it.
    pub ours: bool,
    /// None before they have allowed it.
    pub progress: Option<Progress>,
    pings: Vec<Duration>,
}

/// The last result with a friend.
#[derive(Clone)]
pub(super) struct Tested {
    at: String,
    outcome: Arc<Outcome>,
    wifi: bool,
}

/// What suits a picture in motion. More only helps with hard ones.
fn usual(size: (u32, u32), fps: u32) -> u64 {
    Limits { aim: Care::Motion.into(), ..Default::default() }.suit(size, fps).bitrate
}

/// Mbps that a picture needs, and whether so many bits a second carry it. A little has to be left over.
fn fits((_, size, fps): (&str, (u32, u32), u32), reach: u64) -> (i32, bool) {
    let needs = usual(size, fps);
    ((needs as f64 / 1e6).round() as i32, needs <= reach / 10 * 9)
}

fn best(reach: u64) -> Option<(&'static str, i32)> {
    PICTURES.into_iter().find(|p| fits(*p, reach).1).map(|(name, _, fps)| (name, fps as i32))
}

/// What helps most. Nothing, if it is good.
fn tip(outcome: &Outcome, wifi: bool) -> Tip {
    let good = fits(PICTURES[1], outcome.there).1;
    if outcome.relayed {
        Tip::Tailscale
    } else if !good && wifi {
        Tip::Cable
    } else {
        Tip::None
    }
}

/// The ping as places in a field, from 0 at its upper edge to 1, and what that edge stands for.
fn drawn(pings: &[Duration]) -> (Vec<f32>, i32) {
    let ms = |d: &Duration| d.as_secs_f32() * 1000.0;
    let highest = pings.iter().map(ms).fold(0.0, f32::max);
    let top = [40, 100, 200, 400, 1000, 2000].into_iter().find(|t| highest <= *t as f32 * 0.95).unwrap_or(5000);
    // Five a second for ten seconds.
    (pings.iter().take(51).map(|ping| 1.0 - (ms(ping) / top as f32).min(1.0)).collect(), top)
}

fn mbps(bits: u64) -> SharedString {
    let mbps = bits as f64 / 1e6;
    match mbps {
        _ if bits == 0 => String::new(),
        0.0..9.95 => format!("{mbps:.1}"),
        _ => format!("{mbps:.0}"),
    }
    .into()
}

/// Puts onto the page how it goes, or what came out.
pub fn show_test(window: &MainWindow, there: u64, back: u64, pings: &[Duration], used: u64) {
    let (trial, say) = (window.global::<Trial>(), window.global::<Say>());
    trial.set_there(mbps(there));
    trial.set_back(mbps(back));
    trial.set_there_part((there as f64 / MOST as f64).min(1.0) as f32);
    trial.set_back_part((back as f64 / MOST as f64).min(1.0) as f32);
    let (line, top) = drawn(pings);
    trial.set_pings(ModelRc::new(VecModel::from(line)));
    trial.set_top(top);
    trial.set_used((used as f64 / 1e6).round() as i32);
    let fit = |picture: (&str, (u32, u32), u32)| {
        let (needs, fits) = fits(picture, there);
        let (name, size, fps) = picture;
        Fit { name: say.invoke_picture(name.into(), fps as i32), size: format!("{} x {}", size.0, size.1).into(), needs, fits }
    };
    trial.set_fits(ModelRc::new(VecModel::from_iter(PICTURES.map(fit))));
}

/// The same once it is over.
pub fn show_outcome(window: &MainWindow, outcome: &Outcome, at: &str, wifi: bool) {
    let trial = window.global::<Trial>();
    show_test(window, outcome.there, outcome.back, &outcome.pings, outcome.used);
    trial.set_usual_ping(outcome.ping().as_millis() as i32);
    trial.set_worst_ping(outcome.worst().as_millis() as i32);
    trial.set_at(at.into());
    trial.set_best(picture(window, best(outcome.there)));
    trial.set_tip(tip(outcome, wifi));
}

fn picture(window: &MainWindow, best: Option<(&str, i32)>) -> SharedString {
    best.map(|(name, fps)| window.global::<Say>().invoke_picture(name.into(), fps)).unwrap_or_default()
}

impl App {
    pub(super) fn connect_testing(&self) {
        let trial = self.window.global::<Trial>();
        trial.on_test(|| later(App::test));
        trial.on_stop(|| later(App::stop_test));
        trial.on_show(|| {
            later(|app| {
                app.window.global::<Trial>().set_now(Testing::Done);
                app.window.set_page(Page::Test);
            })
        });
        trial.on_share(|| later(|app| app.share_with(&app.window.global::<Trial>().get_friend())));
        trial.on_get_tailscale(|| native::open(Site::Tailscale));
    }

    /// What is known about the connection to this friend, on their page.
    pub(super) fn open_connection(&self, name: &str) {
        let trial = self.window.global::<Trial>();
        trial.set_friend(state::plain(name).into());
        trial.set_letter(hello::letter(name).into());
        trial.set_hue(hello::hue(name));
        match self.results.borrow().get(name) {
            Some(last) => show_outcome(&self.window, &last.outcome, &last.at, last.wifi),
            None => trial.set_at("".into()),
        }
        self.show_connection();
    }

    /// How it is right now, which changes all the time.
    pub(super) fn show_connection(&self) {
        let trial = self.window.global::<Trial>();
        let route = self.route(&trial.get_friend());
        trial.set_here(route.is_some());
        trial.set_busy(self.is_occupied());
        // A result keeps the way that it was measured on.
        if self.window.get_page() != Page::Test
            && let Some(route) = route
        {
            trial.set_relayed(route.relayed);
            trial.set_ping(route.rtt.as_millis() as i32);
        }
    }

    pub(super) fn route(&self, name: &str) -> Option<Route> {
        self.line.borrow().as_ref()?.1.route(name)
    }

    fn is_occupied(&self) -> bool {
        self.share.borrow().is_some() || self.watch.borrow().is_some()
    }

    fn test(&self) {
        let trial = self.window.global::<Trial>();
        let friend = trial.get_friend().to_string();
        let asked = !self.is_occupied()
            && self.going.borrow().is_none()
            && self.line.borrow().as_ref().is_some_and(|(_, line)| line.test(&friend));
        if asked {
            self.going.replace(Some(Going { friend, ours: true, progress: None, pings: Vec::new() }));
        }
        trial.set_now(if asked { Testing::Asking } else { Testing::Gone });
        self.window.set_page(Page::Test);
    }

    /// Whoever asked for it. Something more important begins, or somebody does not want it any more.
    pub(super) fn stop_test(&self) {
        if self.going.borrow().is_some() {
            self.line.borrow().as_ref().inspect(|(_, line)| line.stop_test());
        }
    }

    /// The line to that friend is gone, so nobody will tell any more how the test went.
    pub(super) fn lose_test(&self) {
        let Some(going) = self.going.take() else { return };
        if going.ours && self.window.get_page() == Page::Test {
            self.window.global::<Trial>().set_now(Testing::Stopped);
        }
        // Its window in the corner goes as well.
        self.tend();
    }

    /// The page of a test was left.
    pub(super) fn left_test(&self) {
        if self.going.borrow().as_ref().is_some_and(|g| g.ours) {
            self.stop_test();
        }
    }

    /// The first page comes up for this friend. A share that runs stays for whom it was.
    fn share_with(&self, name: &str) {
        if self.share.borrow().is_some() {
            return self.window.set_page(Page::Sharing);
        }
        self.begin_choosing(Some((name.into(), false)));
    }

    pub(super) fn heard_test(&self, name: String, how: Test) {
        let trial = self.window.global::<Trial>();
        let ours = self.going.borrow().as_ref().is_some_and(|g| g.ours);
        let over = |now: Testing| {
            self.going.take();
            // Somebody who left the page does not want to know.
            if ours && self.window.get_page() == Page::Test {
                trial.set_now(now);
            }
        };
        match how {
            Test::Wanted => self.test_wanted(name),
            Test::Asked => {}
            Test::Runs(progress) => self.test_runs(progress, ours),
            Test::Done(outcome) => {
                self.going.take();
                let at = native::time_of_day();
                let wifi = beam::private::on_wifi();
                trial.set_relayed(outcome.relayed);
                if ours || trial.get_friend() == name {
                    show_outcome(&self.window, &outcome, &at, wifi);
                }
                if ours {
                    over(Testing::Done);
                } else {
                    self.test_done(&name, &outcome);
                }
                self.results.borrow_mut().insert(name, Tested { at, outcome, wifi });
            }
            Test::Refused => over(Testing::Refused),
            Test::Unanswered => over(Testing::Unanswered),
            Test::Busy => over(Testing::Busy),
            Test::NotThere => over(Testing::Gone),
            Test::Stopped => over(Testing::Stopped),
            Test::Broke(_) => over(Testing::Broke),
        }
    }

    fn test_wanted(&self, name: String) {
        let answer = |answer| _ = self.line.borrow().as_ref().inspect(|(_, line)| line.answer_test(&name, answer));
        if self.is_occupied() || self.going.borrow().is_some() {
            return answer(Answer::Busy);
        }
        if self.peace.borrow().as_ref().is_some_and(|(who, since)| *who == name && since.elapsed() < PEACE) {
            return answer(Answer::NotNow);
        }
        self.going.replace(Some(Going { friend: name.clone(), ours: false, progress: None, pings: Vec::new() }));
        if self.settings.borrow().notifications.sound {
            native::ring();
        }
    }

    pub(super) fn answer_test(&self, name: &str, yes: bool) {
        if yes {
            if let Some(going) = self.going.borrow_mut().as_mut() {
                going.progress = Some(Progress::default());
            }
        } else {
            self.going.take();
            self.peace.replace(Some((name.into(), Instant::now())));
        }
        let answer = if yes { Answer::Yes } else { Answer::NotNow };
        self.line.borrow().as_ref().inspect(|(_, line)| line.answer_test(name, answer));
    }

    fn test_runs(&self, progress: Progress, ours: bool) {
        let mut going = self.going.borrow_mut();
        let Some(going) = going.as_mut() else { return };
        going.progress = Some(progress);
        going.pings.push(progress.ping);
        if !ours {
            return;
        }
        let trial = self.window.global::<Trial>();
        trial.set_now(Testing::Running);
        trial.set_ran(progress.ran.as_secs_f32());
        let so_far = Outcome { pings: going.pings.clone(), relayed: false, there: 0, back: 0, used: 0 };
        trial.set_usual_ping(so_far.ping().as_millis() as i32);
        trial.set_worst_ping(so_far.worst().as_millis() as i32);
        show_test(&self.window, progress.there, progress.back, &going.pings, progress.used);
    }

    /// Whoever only allowed it reads what it means for them.
    fn test_done(&self, name: &str, outcome: &Outcome) {
        let seen = !self.monitors.borrow().is_empty();
        let say = self.window.global::<Say>();
        if !seen {
            let name = SharedString::from(state::plain(name));
            self.pop_up(
                say.invoke_test_done(name.clone()),
                say.invoke_test_done_more(name, picture(&self.window, best(outcome.back))),
                None,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{app, catch_up, share};
    use super::*;

    #[test]
    fn sharing_with_a_friend_leaves_a_share_that_runs_alone() {
        let (app, _own) = app();
        let trial = app.window.global::<Trial>();
        trial.set_friend("Anna".into());
        trial.invoke_share();
        catch_up();
        assert_eq!((app.window.get_page(), app.only.take()), (Page::Home, Some(("Anna".into(), false))));
        share(&app, true);
        trial.invoke_share();
        catch_up();
        assert_eq!((app.window.get_page(), app.only.take()), (Page::Sharing, None));
    }

    #[test]
    fn a_test_is_over_with_the_line_to_the_friend() {
        let (app, own) = app();
        let begin = |friend: &str, ours| {
            let going = Going { friend: friend.into(), ours, progress: Some(Progress::default()), pings: Vec::new() };
            app.going.replace(Some(going));
            if !ours {
                app.corner_for_test(friend);
            }
            app.tend();
            assert_eq!((app.window.get_asks().row_count(), app.corner.borrow().is_some()), (!ours as usize, !ours));
        };
        let is_over = || {
            assert!(app.going.borrow().is_none() && app.corner.borrow().is_none());
            assert_eq!(app.window.get_asks().row_count(), 0);
        };
        own.befriend(&["Anna", "Ben"]);
        app.list_friends();
        begin("Anna", false);
        app.open_friend("Ben");
        app.window.global::<Pals>().set_name("Benny".into());
        app.window.global::<Pals>().invoke_rename();
        catch_up();
        assert!(app.going.borrow().is_some(), "that was somebody else");
        app.open_friend("Anna");
        app.window.global::<Pals>().set_name("Anne".into());
        app.window.global::<Pals>().invoke_rename();
        catch_up();
        is_over();
        begin("Anne", false);
        app.open_friend("Anne");
        app.window.global::<Pals>().invoke_forget();
        catch_up();
        is_over();
        // The line to everybody is made anew, for example with another relay.
        begin("Benny", false);
        app.hang_line();
        is_over();
        app.window.set_page(Page::Test);
        begin("Benny", true);
        app.hang_line();
        is_over();
        assert_eq!(app.window.global::<Trial>().get_now(), Testing::Stopped);
    }

    #[test]
    fn what_fits_needs_a_little_less_than_there_is() {
        assert_eq!(best(80_000_000), Some(("4K", 120)));
        assert_eq!(best(500_000), None);
        let needs = usual((1920, 1080), 60);
        assert_eq!(best(needs), None);
        assert_eq!(best(needs * 6 / 5), Some(("1080p", 60)));
        // The list goes from the best one down, and each needs less than the one before.
        let all = PICTURES.map(|p| fits(p, 0).0);
        assert!(all.windows(2).all(|two| two[0] > two[1]), "{all:?}");
    }

    #[test]
    fn a_tip_comes_only_where_it_helps() {
        let outcome = |there, relayed| Outcome { pings: vec![], relayed, there, back: there, used: 0 };
        assert_eq!(tip(&outcome(60_000_000, false), true), Tip::None);
        assert_eq!(tip(&outcome(11_000_000, false), true), Tip::Cable);
        assert_eq!(tip(&outcome(11_000_000, false), false), Tip::None);
        assert_eq!(tip(&outcome(400_000, true), true), Tip::Tailscale);
    }

    #[test]
    fn the_line_of_the_ping_stays_in_its_field() {
        let ms = Duration::from_millis;
        assert_eq!(drawn(&[ms(20), ms(30)]), (vec![0.5, 0.25], 40));
        assert_eq!(drawn(&[ms(39)]).1, 100);
        assert_eq!(drawn(&[ms(9000); 60]), (vec![0.0; 51], 5000));
        assert_eq!(drawn(&[]).0, []);
    }

    #[test]
    fn small_numbers_have_a_digit_more() {
        assert_eq!(
            [0, 400_000, 9_940_000, 9_960_000, 48_300_000].map(mbps),
            ["", "0.4", "9.9", "10", "48"].map(SharedString::from)
        );
    }
}
