//! How far a branch is ahead of the one it follows and behind it, in the texts that say so (AC-TREE-30): `↑2 ↓955 5d`,
//! `400 behind origin/main`. The view colours the numbers with their arrows; the words say it without.

use std::ops::Range;

/// To which side a number counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Ahead,
    Behind,
}

/// Where in `text`, which the app wrote, the counters stand: the arrow with its number, or the number with `behind`.
pub fn counters(text: &str) -> Vec<(Range<usize>, Way)> {
    const WORD: &str = " behind";
    let number = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let mut found = Vec::new();
    let mut at = 0;
    for word in text.split(' ') {
        let way = match word.chars().next() {
            Some('↑') => Some(Way::Ahead),
            Some('↓') => Some(Way::Behind),
            _ => None,
        };
        let digits = number(word);
        if let Some(way) = way.filter(|_| number(&word['↑'.len_utf8()..]) > 0) {
            found.push((at..at + word.len(), way));
        } else if digits > 0 && digits == word.len() && text[at + digits..].starts_with(WORD) {
            found.push((at..at + digits + WORD.len(), Way::Behind));
            // The rest names a branch.
            return found;
        }
        at += word.len() + 1;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_counters_of_each_text_are_found_with_their_arrow() {
        let of = |text: &'static str| -> Vec<(&str, Way)> {
            counters(text).into_iter().map(|(at, way)| (&text[at], way)).collect()
        };
        assert_eq!(of("* ↑2 ↓1"), [("↑2", Way::Ahead), ("↓1", Way::Behind)]);
        assert_eq!(of("↓955  5d"), [("↓955", Way::Behind)]);
        assert_eq!(of("400 behind origin/main"), [("400 behind", Way::Behind)]);
        assert_eq!(of("main is 10 behind origin/7 behind"), [("10 behind", Way::Behind)]);
        for none in ["", "*", "5d", "Open worktree", "↑", "31 changes", "é 2"] {
            assert_eq!(of(none), [], "{none}");
        }
    }
}
