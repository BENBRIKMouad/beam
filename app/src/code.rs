//! Reads a code while it is being typed or pasted.

use std::net::SocketAddr;

/// The list that the engine makes codes from.
const WORDS: &str = include_str!("../../src/words.txt");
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

fn find(word: &str) -> Option<&'static str> {
    WORDS.lines().find(|w| *w == word)
}

pub fn read(text: &str) -> Typed {
    let text = text.to_lowercase();
    let words: Vec<&str> = text.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| !w.is_empty()).collect();
    // Pasted from a message, with other words around it. A code is the only place with hyphens like that.
    if let Some(code) = text.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_ascii_alphabetic())).find(|w| {
        let parts: Vec<_> = w.split('-').collect();
        parts.len() == LENGTH && parts.iter().all(|p| find(p).is_some())
    }) {
        return Typed::Whole(code.into());
    }
    let Some((last, before)) = words.split_last() else { return Typed::Nothing };
    if let Some(wrong) = before.iter().find(|w| find(w).is_none()) {
        return Typed::Wrong(wrong.to_string(), closest(wrong));
    }
    if words.len() > LENGTH {
        return Typed::TooMany;
    }
    if find(last).is_some() {
        return if words.len() == LENGTH { Typed::Whole(words.join("-")) } else { Typed::Partly(words.len(), None) };
    }
    match WORDS.lines().find(|w| w.starts_with(last)) {
        Some(word) => Typed::Partly(before.len(), Some(word)),
        None => Typed::Wrong(last.to_string(), closest(last)),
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
    WORDS.lines().map(|w| (slips(word, w), w)).min().filter(|(n, _)| *n <= 2).map(|(_, w)| w)
}

/// Letters to add, drop, change or swap with the next one.
pub fn slips(a: &str, b: &str) -> usize {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            rows[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let change = rows[i - 1][j - 1] + (a[i - 1] != b[j - 1]) as usize;
                let best = change.min(rows[i - 1][j] + 1).min(rows[i][j - 1] + 1);
                let swapped = i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1];
                if swapped { best.min(rows[i - 2][j - 2] + 1) } else { best }
            };
        }
    }
    rows[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "copper-otter-lantern-walnut-quill";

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
