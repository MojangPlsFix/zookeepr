//! What a find line looks for in text the app has itself: a file, a comparison, a Markdown text, a table. The terminal's is
//! `zookeepr_vt::find`.

use std::ops::Range;

/// A text to be found, in letters of either case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Needle(String);

impl Needle {
    /// `None` for an empty text.
    pub fn new(text: &str) -> Option<Needle> {
        (!text.is_empty()).then(|| Needle(text.chars().flat_map(char::to_lowercase).collect()))
    }

    /// The bytes of `text` that read so, one after the other.
    pub fn find(&self, text: &str) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        let mut at = 0;
        while let Some(start) = self.next(text, at) {
            match self.length(&text[start..]) {
                Some(len) => {
                    found.push(start..start + len);
                    at = start + len;
                }
                None => at = start + text[start..].chars().next().map_or(1, char::len_utf8),
            }
        }
        found
    }

    /// Where from `at` on a character stands that it may begin with.
    fn next(&self, text: &str, at: usize) -> Option<usize> {
        let first = self.0.chars().next()?;
        if first.is_ascii() {
            // Nearly every byte of megabytes is passed here.
            let (lower, upper) = (first as u8, first.to_ascii_uppercase() as u8);
            let mut bytes = text.as_bytes()[at..].iter();
            return bytes
                .position(|byte| *byte == lower || *byte == upper)
                .map(|to| at + to);
        }
        let begins = |c: char| c.to_lowercase().next() == Some(first);
        text[at..].find(begins).map(|to| at + to)
    }

    /// How many bytes of the beginning of `text` it is.
    fn length(&self, text: &str) -> Option<usize> {
        let mut rest = self.0.chars();
        let mut len = 0;
        for c in text.chars() {
            for lower in c.to_lowercase() {
                if rest.next() != Some(lower) {
                    return None;
                }
            }
            len += c.len_utf8();
            if rest.as_str().is_empty() {
                return Some(len);
            }
        }
        None
    }
}

/// The places where something was found, in order, and the one he went to.
#[derive(Clone, Debug)]
pub struct Hits<T> {
    all: Vec<T>,
    at: Option<usize>,
}

impl<T> Default for Hits<T> {
    fn default() -> Hits<T> {
        Hits {
            all: Vec::new(),
            at: None,
        }
    }
}

impl<T: Copy + Ord> Hits<T> {
    pub fn all(&self) -> &[T] {
        &self.all
    }

    /// Which one he went to.
    pub fn at(&self) -> Option<usize> {
        self.at
    }

    pub fn gone_to(&self) -> Option<T> {
        self.all.get(self.at?).copied()
    }

    /// What is found now; he stays at `stays`, if that is still among it.
    pub fn set(&mut self, all: Vec<T>, stays: Option<T>) {
        self.at = stays.and_then(|stays| all.binary_search(&stays).ok());
        self.all = all;
    }

    /// Goes to the first from `from` on, else to the first of all.
    pub fn seek(&mut self, from: T) -> Option<T> {
        let next = self.all.partition_point(|hit| *hit < from);
        self.go(if next < self.all.len() { next } else { 0 })
    }

    /// Goes to the next one or the one before, from `here` where he went to none; from the last to the first.
    pub fn step(&mut self, forward: bool, here: T) -> Option<T> {
        let last = self.all.len().checked_sub(1)?;
        match (self.at, forward) {
            (Some(at), true) => self.go(if at < last { at + 1 } else { 0 }),
            (Some(at), false) => self.go(at.checked_sub(1).unwrap_or(last)),
            (None, true) => self.seek(here),
            (None, false) => {
                let before = self.all.partition_point(|hit| *hit < here);
                self.go(before.checked_sub(1).unwrap_or(last))
            }
        }
    }

    fn go(&mut self, at: usize) -> Option<T> {
        self.at = (at < self.all.len()).then_some(at);
        self.gone_to()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_go_round() {
        let mut hits = Hits::default();
        hits.set(vec![2, 5, 9], None);
        assert_eq!((hits.seek(3), hits.at()), (Some(5), Some(1)));
        assert_eq!([hits.step(true, 0), hits.step(true, 0)], [Some(9), Some(2)]);
        assert_eq!([hits.step(false, 0), hits.step(false, 0)], [Some(9), Some(5)]);
        // The text changed: he stays where it is still found, and else goes on from what is before him.
        hits.set(vec![1, 5], Some(5));
        assert_eq!(hits.at(), Some(1));
        hits.set(vec![1, 4, 7], Some(5));
        assert_eq!((hits.at(), hits.step(false, 5)), (None, Some(4)));
        hits.set(vec![1, 4, 7], None);
        assert_eq!(hits.step(true, 5), Some(7));
        hits.set(vec![1, 4], None);
        assert_eq!(hits.seek(5), Some(1), "from the beginning again");
        hits.set(Vec::new(), None);
        assert_eq!((hits.seek(0), hits.step(true, 0), hits.at()), (None, None, None));
    }

    fn found(needle: &str, text: &str) -> Vec<String> {
        let needle = Needle::new(needle).expect("a text");
        needle
            .find(text)
            .into_iter()
            .map(|range| format!("{}:{}", range.start, &text[range.clone()]))
            .collect()
    }

    #[test]
    fn letters_of_either_case_are_found_one_after_the_other() {
        assert_eq!(
            found("Total", "total TOTAL subtotal tota"),
            ["0:total", "6:TOTAL", "15:total"]
        );
        assert_eq!(found("aa", "aaaaa"), ["0:aa", "2:aa"]);
        assert_eq!(found("aab", "aaab"), ["1:aab"], "one that began too early hides none");
        assert_eq!(found("=> {", "x => {}"), ["2:=> {"]);
        assert_eq!(Needle::new(""), None);
    }

    /// The terminal's search knows ASCII alone.
    #[test]
    fn letters_beyond_ascii_have_cases_too() {
        assert_eq!(found("übel", "Übel, übel, ubel"), ["0:Übel", "7:übel"]);
        assert_eq!(found("grüße", "GRÜßE"), ["0:GRÜßE"]);
        assert_eq!(found("ж", "aЖbж"), ["1:Ж", "4:ж"]);
        // `İ` is two characters in lower case: half of it is no match.
        assert_eq!(found("ai", "aİ"), Vec::<String>::new());
        assert_eq!(found("a", "🦀a"), ["4:a"]);
    }
}
