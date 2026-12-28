//! `Find a file` above the tree: while something is typed, the files that fit stand in the tree's place.

use zookeepr_proto::files::FoundFiles;

use super::pace::{Heard, Topic};
use crate::vm::keymap::ListKey;

pub const NOTHING: &str = "No file fits";
pub const PARTIAL: &str = "The folder is too large to search whole";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Find {
    text: String,
    topic: Topic,
    /// The answer to what is typed, or to what was typed before while the new one is on its way.
    found: Option<Result<FoundFiles, String>>,
    cursor: usize,
}

impl Find {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Something is typed.
    pub fn is_on(&self) -> bool {
        !self.text.is_empty()
    }

    /// The field reads `text` now; true when it is to be asked for.
    pub fn set(&mut self, text: &str) -> bool {
        let text = text.trim();
        if self.text == text {
            return false;
        }
        text.clone_into(&mut self.text);
        self.cursor = 0;
        if text.is_empty() {
            self.found = None;
            self.topic.replace();
            return false;
        }
        // One question at a time: the next one asks for what is typed by then.
        self.topic.want()
    }

    pub fn sent(&mut self, serial: u64, now: u64) {
        self.topic.sent(serial, now);
    }

    #[cfg(feature = "ui-test")]
    pub fn waits(&self) -> bool {
        self.topic.waits()
    }

    /// The answer about `text`; true when what is typed now is to be asked for.
    pub fn answered(&mut self, text: &str, serial: u64, found: Result<FoundFiles, String>, now: u64) -> bool {
        if self.topic.answered(serial, now) == Heard::Stale || !self.is_on() {
            return false;
        }
        self.found = Some(found);
        self.cursor = self.cursor.min(self.paths().len().saturating_sub(1));
        self.text != text
    }

    pub fn paths(&self) -> &[String] {
        match &self.found {
            Some(Ok(found)) => &found.paths,
            _ => &[],
        }
    }

    /// The line below the files, or in their place.
    pub fn note(&self) -> Option<(&str, bool)> {
        match self.found.as_ref()? {
            Err(why) => Some((why, true)),
            Ok(found) if found.partial => Some((PARTIAL, false)),
            Ok(found) if found.paths.is_empty() => Some((NOTHING, false)),
            Ok(_) => None,
        }
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Up and down move the mark; the path it stands on is opened.
    pub fn key(&mut self, key: ListKey) -> Option<String> {
        match key {
            ListKey::Up => self.cursor = self.cursor.saturating_sub(1),
            ListKey::Down => self.cursor = (self.cursor + 1).min(self.paths().len().saturating_sub(1)),
            ListKey::Activate => return self.paths().get(self.cursor).cloned(),
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(paths: &[&str]) -> Result<FoundFiles, String> {
        Ok(FoundFiles {
            paths: paths.iter().map(|path| (*path).to_owned()).collect(),
            partial: false,
        })
    }

    /// Typing faster than the core answers asks for the last text once, and the files shown never belong to a cleared field.
    #[test]
    fn what_is_typed_last_is_asked_for() {
        let mut find = Find::default();
        assert!(find.set("c"));
        find.sent(1, 0);
        assert!(!find.set("ca") && !find.set("car"));
        assert!(find.answered("c", 1, found(&["c", "car"]), 5), "asked for once more");
        assert_eq!(find.paths().len(), 2);
        find.sent(2, 5);
        assert!(!find.answered("car", 2, found(&["car"]), 9));
        assert_eq!((find.paths().len(), find.note()), (1, None));
        find.set("x");
        find.sent(3, 9);
        find.set("");
        assert!(!find.answered("x", 3, found(&["x"]), 12));
        assert_eq!((find.paths().len(), find.is_on()), (0, false));
    }

    #[test]
    fn the_mark_stays_among_the_files_found() {
        let mut find = Find::default();
        find.set("a");
        find.sent(1, 0);
        find.answered("a", 1, found(&["a", "b"]), 1);
        assert_eq!(find.key(ListKey::Activate).as_deref(), Some("a"));
        for _ in 0..3 {
            find.key(ListKey::Down);
        }
        assert_eq!(find.key(ListKey::Activate).as_deref(), Some("b"));
        find.set("ab");
        find.sent(2, 1);
        find.answered("ab", 2, found(&[]), 2);
        assert_eq!(
            (find.key(ListKey::Activate), find.note()),
            (None, Some((NOTHING, false)))
        );
    }

    #[test]
    fn a_folder_too_large_to_search_says_so() {
        let mut find = Find::default();
        find.set("a");
        find.sent(1, 0);
        let partial = FoundFiles {
            paths: vec!["a".to_owned()],
            partial: true,
        };
        find.answered("a", 1, Ok(partial), 1);
        assert_eq!(find.note(), Some((PARTIAL, false)));
    }
}
