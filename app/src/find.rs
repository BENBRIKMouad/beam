//! Finds a setting by what somebody types: in any order, without accents, by words that mean the same, and with a slip.
use crate::{Entry, Hits, Index, MainWindow, Mark, code};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

/// How sure it is that this is what they mean, best first.
const BEGINS: u8 = 0;
const INSIDE: u8 = 1;
const EXPLAINED: u8 = 2;
const SLIPPED: u8 = 3;

pub fn connect(window: &MainWindow) {
    let index = window.global::<Index>();
    index.on_find(|all, text| find(&all.iter().collect::<Vec<_>>(), &text));
    index.on_marks(|name, text| list(marks(&name, &text)));
    index.on_caps(|keys| list(keys.split('+').filter(|k| !k.is_empty()).map(SharedString::from)));
}

fn list<T: Clone + 'static>(items: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from_iter(items))
}

/// Only the best ones are shown: whoever types "theme" does not want everything that mentions one.
fn find(all: &[Entry], text: &str) -> Hits {
    let text = fold(text);
    let words: Vec<&str> = text.split_whitespace().collect();
    let shown: Vec<bool> = if words.is_empty() {
        vec![false; all.len()]
    } else {
        let fits: Vec<Option<u8>> = all.iter().map(|entry| fit(entry, &words)).collect();
        let best = fits.iter().flatten().min().copied();
        fits.iter().map(|fit| best.is_some() && *fit == best).collect()
    };
    let tabs = all.iter().map(|e| e.tab + 1).max().unwrap_or(0);
    let hits = |tab| all.iter().zip(&shown).filter(|(entry, on)| **on && entry.tab == tab).count() as i32;
    Hits {
        on: !words.is_empty(),
        count: shown.iter().filter(|on| **on).count() as i32,
        first: shown.iter().position(|on| *on).map_or(-1, |n| n as i32),
        tabs: list((0..tabs).map(hits)),
        shown: list(shown),
    }
}

/// How well an entry fits all of the words. That is as well as the worst of them does.
fn fit(entry: &Entry, words: &[&str]) -> Option<u8> {
    let named = fold(&format!("{} {}", entry.name, entry.words));
    let about = fold(&entry.about);
    let begins = |text: &str, word: &str| text.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(word));
    let slipped = |word: &str| {
        let most = if word.len() < 4 { 0 } else { 1 + word.len() / 8 };
        if most == 0 {
            return false; // An exact prefix would already have matched.
        }
        // Each slip can change the byte length by at most one.
        let close = |w: &str| word.len().abs_diff(w.len()) <= most && code::slips(word, w) <= most;
        named.split(|c: char| !c.is_alphanumeric()).any(|w| {
            // Also while they are still typing it.
            close(w) || (w.len() > word.len() && w.get(..word.len()).is_some_and(close))
        })
    };
    let one = |word: &&str| match *word {
        w if begins(&named, w) => Some(BEGINS),
        w if named.contains(w) => Some(INSIDE),
        w if begins(&about, w) => Some(EXPLAINED),
        w if slipped(w) => Some(SLIPPED),
        _ => None,
    };
    words.iter().map(one).try_fold(BEGINS, |worst, fit| Some(worst.max(fit?)))
}

/// The parts of a name that were typed, each with what stands before it.
fn marks(name: &str, text: &str) -> Vec<Mark> {
    // Where each folded letter came from, because some become two.
    let from: Vec<(usize, char)> = name.char_indices().flat_map(|(at, c)| plain(c).map(move |c| (at, c))).collect();
    let mut all = Vec::new();
    for word in fold(text).split_whitespace().map(|w| w.chars().collect::<Vec<_>>()) {
        let is = |at: &usize| from[*at..].iter().map(|f| f.1).take(word.len()).eq(word.iter().copied());
        let begins = |at: &usize| *at == 0 || !from[at - 1].1.is_alphanumeric();
        let there: Vec<usize> = (0..from.len()).filter(is).collect();
        let Some(at) = there.iter().copied().find(begins).or(there.first().copied()) else { continue };
        let (start, last) = (from[at].0, from[at + word.len() - 1].0);
        let end = last + name[last..].chars().next().map_or(0, char::len_utf8);
        all.push(Mark { before: name[..start].into(), hit: name[start..end].into() });
    }
    all
}

/// Small letters without accents, as people type them in a hurry.
fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    folded.extend(text.chars().flat_map(plain));
    folded
}

fn plain(c: char) -> impl Iterator<Item = char> {
    let c = c.to_lowercase().next().unwrap_or(c);
    let (first, second) = match c {
        'à'..='å' => ('a', None),
        'ç' => ('c', None),
        'è'..='ë' => ('e', None),
        'ì'..='ï' => ('i', None),
        'ñ' => ('n', None),
        'ò'..='ö' => ('o', None),
        'ù'..='ü' => ('u', None),
        'ß' => ('s', Some('s')),
        'œ' => ('o', Some('e')),
        'æ' => ('a', Some('e')),
        _ => (c, None),
    };
    std::iter::once(first).chain(second)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::ComponentHandle;

    #[test]
    fn an_empty_search_and_a_miss_keep_every_row_and_tab() {
        let all =
            [Entry { name: "Theme".into(), ..Default::default() }, Entry { tab: 2, name: "Pause".into(), ..Default::default() }];
        for text in ["", " \t\u{2003}", &"q".repeat(1999)] {
            let hits = find(&all, text);
            assert_eq!(hits.on, !text.trim().is_empty());
            assert_eq!((hits.count, hits.first), (0, -1));
            assert_eq!(hits.shown.iter().collect::<Vec<_>>(), [false, false]);
            assert_eq!(hits.tabs.iter().collect::<Vec<_>>(), [0, 0, 0]);
        }
    }

    #[test]
    fn a_slip_can_match_the_whole_word_or_just_the_part_typed() {
        let entry = Entry { name: "Theme Shortcuts abcλ".into(), ..Default::default() };
        assert_eq!(fit(&entry, &["teme"]), Some(SLIPPED));
        assert_eq!(fit(&entry, &["shrot"]), Some(SLIPPED));
        assert_eq!(fit(&entry, &["abcx"]), None); // The prefix would split λ.
        assert_eq!(fit(&entry, &["thm"]), None);
    }

    /// What is found in a language, by the place of each in the list.
    fn found(text: &str, language: &str) -> Vec<String> {
        let window = MainWindow::new().unwrap();
        slint::select_bundled_translation(language).unwrap();
        crate::live::show_settings(&window, &crate::settings::Settings::default());
        let all: Vec<Entry> = window.global::<Index>().get_all().iter().collect();
        let found = find(&all, text);
        assert_eq!(found.count as usize, found.shown.iter().filter(|s| *s).count());
        assert_eq!(found.count, found.tabs.iter().sum::<i32>());
        let names = all.iter().zip(found.shown.iter()).filter(|(_, on)| *on).map(|(e, _)| e.name.to_string()).collect();
        slint::select_bundled_translation("").unwrap();
        names
    }

    #[test]
    fn people_find_what_they_mean() {
        i_slint_backend_testing::init_no_event_loop();
        for (typed, wanted) in [
            ("theme", "Theme"),
            ("dark mode", "Theme"),
            ("DARK", "Theme"),
            ("hotkey", "Shortcuts"),
            ("autostart", "Start with Windows"),
            ("boot", "Start with Windows"),
            ("bandwidth", "Total upload limit"),
            ("mbps", "Total upload limit"),
            ("teamspeak", "Voice app to exclude"),
            ("parsec", "Show beam while sharing a monitor"),
            ("notification", "Sharing alerts"),
            ("vpn", "Private network mode"),
            ("permission", "Approval for paired friends"),
            ("espanol", "Language"),
            ("deutsch", "Language"),
            ("update", "Check for updates"),
            ("codec", "Video engine"),
            ("gstreamer", "Video engine"),
            ("reset", "Reset settings"),
            ("connection", "Custom relay URL"),
            // What something was called before.
            ("corner", "In-app pop-ups"),
            ("remember", "Default audio and stream quality"),
            ("picture quality", "Default audio and stream quality"),
            ("soundboard", "Soundboard access"),
            ("keep running", "When I close the main window"),
            ("friends can choose", "Who chooses the source?"),
            ("tell my friends", "Sharing alerts"),
            ("two windows or monitors, viewers see", "Who chooses the source?"),
            ("use the soundboard while I share", "Soundboard access"),
            ("hear soundboard sounds", "Soundboard audio while watching"),
            ("your soundboard sounds", "Your sounds"),
            ("paired-friend sharing alerts", "Sharing alerts"),
            ("ask to see my screen", "Allow sharing requests"),
            ("mute what I watch", "Shortcuts"),
            ("gif", "Pause"),
            // Slips, also in what is not finished yet.
            ("shortcit", "Shortcuts"),
            ("langauge", "Language"),
            ("notifcation", "Sharing alerts"),
            ("privte", "Private network mode"),
        ] {
            let names = found(typed, "");
            assert!(names.iter().any(|n| n == wanted), "{typed} finds only {names:?}");
            assert!(names.len() <= 6, "{typed} finds too much: {names:?}");
        }
        assert_eq!(found("theme", ""), ["Theme"]);
        assert_eq!(found("mute shortcut", ""), found("shortcut mute", ""));
        for nothing in ["", "   ", "xyzzy", "theme xyzzy", "!"] {
            assert!(found(nothing, "").is_empty(), "{nothing}");
        }
    }

    #[test]
    fn every_setting_is_found_by_its_name_in_every_language() {
        i_slint_backend_testing::init_no_event_loop();
        for (_, language) in crate::settings::LANGUAGES {
            let window = MainWindow::new().unwrap();
            slint::select_bundled_translation(language).unwrap();
            let all: Vec<Entry> = window.global::<Index>().get_all().iter().collect();
            slint::select_bundled_translation("").unwrap();
            assert!(all.iter().enumerate().all(|(n, entry)| entry.n == n as i32));
            assert!(all.is_sorted_by_key(|entry| entry.tab));
            for entry in &all {
                assert!(find(&all, &entry.name).shown.row_data(entry.n as usize).unwrap(), "{}", entry.name);
                assert!(!entry.words.is_empty());
            }
        }
        assert!(found("tastenkurzel", "de").len() >= 2);
    }

    #[test]
    fn what_was_typed_is_marked_where_it_stands() {
        let one =
            |name, text| marks(name, text).into_iter().map(|m| (m.before.to_string(), m.hit.to_string())).collect::<Vec<_>>();
        let is = |before: &str, hit: &str| vec![(before.to_string(), hit.to_string())];
        assert_eq!(one("Upload limit", "LIM"), is("Upload ", "lim"));
        // The beginning of a word before the middle of another one.
        assert_eq!(one("Restart, then start", "start"), is("Restart, then ", "start"));
        assert_eq!(one("Größe", "grosse"), is("", "Größe"));
        assert_eq!(one("Ein Maß", "s"), is("Ein Ma", "ß"));
        assert_eq!(one("Cœur", "eu"), is("C", "œu"));
        assert_eq!(one("Æsir", "ae"), is("", "Æ"));
        assert_eq!(one("Thème", "eme"), is("Th", "ème"));
        assert_eq!(one("Theme", "x"), []);
        assert_eq!(one("Upload limit", "lim up").len(), 2);
    }
}
