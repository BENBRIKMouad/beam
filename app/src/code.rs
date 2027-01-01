//! Reads a code while it is being typed or pasted.

use std::net::SocketAddr;
use std::sync::LazyLock;

/// The list that the engine makes codes from.
static WORDS: LazyLock<Vec<&str>> = LazyLock::new(|| include_str!("../../src/words.txt").lines().collect());
const LENGTH: usize = 5;

#[derive(Debug, PartialEq)]
pub enum Typed {
    Nothing,
    /// So many words are fine, and the unfinished one could become this.
    Partly(usize, Option<&'static str>),
    /// This is not one of the words, but may be meant to be that one.
    Wrong(String, Option<&'static str>),
    TooMany,
    /// A whole code, the way the engine wants it.
    Whole(String),
}

fn known(word: &str) -> bool {
    WORDS.binary_search(&word).is_ok()
}

pub fn read(text: &str) -> Typed {
    let text = text.to_lowercase();
    // Pasted from a message, with other words around it. A code is the only place with hyphens like that.
    if let Some(code) = text
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphabetic()))
        .find(|w| w.split('-').count() == LENGTH && w.split('-').all(known))
    {
        return Typed::Whole(code.into());
    }
    let words: Vec<&str> = text.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| !w.is_empty()).collect();
    let Some((last, before)) = words.split_last() else { return Typed::Nothing };
    if let Some(wrong) = before.iter().find(|w| !known(w)) {
        return Typed::Wrong(wrong.to_string(), closest(wrong));
    }
    if words.len() > LENGTH {
        return Typed::TooMany;
    }
    match WORDS.binary_search(last) {
        Ok(_) if words.len() == LENGTH => Typed::Whole(words.join("-")),
        Ok(_) => Typed::Partly(words.len(), None),
        // The first word with this prefix would be at the insertion point.
        Err(i) if WORDS.get(i).is_some_and(|w| w.starts_with(last)) => Typed::Partly(before.len(), Some(WORDS[i])),
        Err(_) => Typed::Wrong(last.to_string(), closest(last)),
    }
}

/// The address of a private share, if there is one. It can also be the end of a whole command.
pub fn address(text: &str) -> Option<SocketAddr> {
    text.split_whitespace().find_map(|word| beam::private::address(word.strip_prefix("--private=").unwrap_or(word)).ok())
}

/// What someone needs to join a private share. The app reads it, and it is a whole command for a terminal.
pub fn with_address(code: &str, address: SocketAddr) -> String {
    format!("beam {code} --private={address}")
}

/// What a friend pastes to pair: only the code, and in private mode the address after it.
pub fn for_pairing(code: &str, address: Option<SocketAddr>) -> String {
    address.map_or_else(|| code.into(), |a| format!("{code} {a}"))
}

/// Whether this is the command for pairing, which a terminal shows and older versions copy.
pub fn pairs(text: &str) -> bool {
    text.split_whitespace().any(|word| word == "--pair")
}

/// Broken after a hyphen, so that even the longest words fit at the size in which a code is shown.
pub fn lines(code: &str) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in code.split_inclusive('-') {
        if lines.last().unwrap().len() + word.len() > 22 {
            lines.push(String::new());
        }
        lines.last_mut().unwrap().push_str(word);
    }
    lines
}

/// Whether a key makes a letter or a digit, and so belongs into a search.
pub fn types(key: &str) -> bool {
    !key.is_empty() && key.chars().all(char::is_alphanumeric)
}

/// A word that is one or two slips away.
fn closest(word: &str) -> Option<&'static str> {
    let mut rows = Default::default();
    let mut two_away = None;
    for &w in WORDS.iter() {
        let limit = if two_away.is_some() { 1 } else { 2 };
        if w.len().abs_diff(word.len()) > limit {
            continue;
        }
        // The list is alphabetical, so the first word wins a tie. Exact matches were already handled.
        match distance(w, word, limit, &mut rows) {
            0 | 1 => return Some(w),
            2 if two_away.is_none() => two_away = Some(w),
            _ => {}
        }
    }
    two_away
}

/// Letters to add, drop, change or swap with the next one.
pub fn slips(a: &str, b: &str) -> usize {
    distance(a, b, usize::MAX, &mut Default::default())
}

/// Only a swap needs the row before the previous one. Reuse all three rows across suggestions.
fn distance(a: &str, b: &str, limit: usize, rows: &mut [Vec<usize>; 3]) -> usize {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    for row in rows.iter_mut() {
        row.resize(b.len() + 1, 0);
    }
    let [mut older, mut previous, mut row] = rows.each_mut();
    for (j, cell) in previous.iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        row[0] = i;
        let mut least = i;
        for j in 1..=b.len() {
            let change = previous[j - 1] + (a[i - 1] != b[j - 1]) as usize;
            let best = change.min(previous[j] + 1).min(row[j - 1] + 1);
            let swapped = i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1];
            row[j] = if swapped { best.min(older[j - 2] + 1) } else { best };
            least = least.min(row[j]);
        }
        if least > limit {
            return least;
        }
        (older, previous, row) = (previous, row, older);
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "copper-otter-lantern-walnut-quill";

    #[test]
    fn lookups_and_ties_follow_dictionary_order() {
        assert!(WORDS.is_sorted());
        assert_eq!(read("copper-lan"), Typed::Partly(1, Some("lance")));
        assert_eq!(read("coper"), Typed::Wrong("coper".into(), Some("cope")));
        assert_eq!(read("zzz"), Typed::Wrong("zzz".into(), Some("buzz")));
        assert_eq!(read("lnaetrn"), Typed::Wrong("lnaetrn".into(), Some("lantern")));
    }

    #[test]
    fn a_long_paste_can_still_contain_a_code() {
        let long = "q".repeat(1999);
        assert_eq!(read(&format!("{long} ({CODE}), thanks")), Typed::Whole(CODE.into()));
        assert_eq!(read(&long), Typed::Wrong(long, None));
    }

    #[test]
    fn settings_search_gets_the_full_distance() {
        assert_eq!(slips("lantern", ""), 7);
        assert_eq!(slips("", "lantern"), 7);
        assert_eq!(slips("abcd", "badc"), 2);
        assert_eq!(slips("abcd", "wxyz"), 4);
    }

    #[test]
    fn a_code_is_found_however_it_is_written() {
        for text in [
            CODE,
            "Copper Otter  lantern walnut quill ",
            "COPPER-OTTER-LANTERN-WALNUT-QUILL",
            "hey, use copper-otter-lantern-walnut-quill, see you there",
            "beam copper-otter-lantern-walnut-quill",
            "\"copper-otter-lantern-walnut-quill\".",
        ] {
            assert_eq!(read(text), Typed::Whole(CODE.into()), "{text}");
        }
    }

    #[test]
    fn a_whole_command_leads_to_a_private_share() {
        let place = "100.101.102.103:51234".parse().unwrap();
        for text in [with_address(CODE, place), format!("{CODE} {place}"), format!("{place}\r\n{CODE}")] {
            assert_eq!(read(&text), Typed::Whole(CODE.into()));
            assert_eq!(address(&text), Some(place), "{text}");
        }
        assert_eq!(address(CODE), None);
        assert_eq!(address("--private=nonsense"), None);
    }

    #[test]
    fn only_the_code_is_copied_for_pairing() {
        let place = "100.101.102.103:51234".parse().unwrap();
        assert_eq!(for_pairing(CODE, None), CODE);
        assert_eq!(for_pairing(CODE, Some(place)), format!("{CODE} {place}"));
        for address in [None, Some(place)] {
            let text = for_pairing(CODE, address);
            assert_eq!((read(&text), super::address(&text)), (Typed::Whole(CODE.into()), address));
        }
    }

    #[test]
    fn a_command_for_pairing_is_told_from_one_for_watching() {
        let place = "100.101.102.103:51234".parse().unwrap();
        for (way, address) in [("", None), (" --private=100.101.102.103:51234", Some(place))] {
            let text = format!("beam --pair {CODE}{way}");
            assert!(pairs(&text));
            assert_eq!((read(&text), super::address(&text)), (Typed::Whole(CODE.into()), address));
        }
        assert!(!pairs(CODE) && !pairs(&with_address(CODE, place)));
    }

    #[test]
    fn typing_is_followed_word_by_word() {
        assert_eq!(read(" "), Typed::Nothing);
        assert_eq!(read("copper"), Typed::Partly(1, None));
        assert!(matches!(read("copper-lant"), Typed::Partly(1, Some(w)) if w.starts_with("lant")));
        assert_eq!(read("copper-ottre-lantern"), Typed::Wrong("ottre".into(), Some("otter")));
        assert_eq!(read("copper-xqzvvk"), Typed::Wrong("xqzvvk".into(), None));
        assert_eq!(read("copper otter lantern walnut quill copper"), Typed::TooMany);
    }
}
