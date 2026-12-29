//! `Find a file` above the tree: while something is typed, the files that fit stand in the tree's place; before that, the
//! ones he opened last stand above it. `main.rs:42` finds `main.rs`, to be opened at that line.

use zookeepr_proto::files::{FOUND_MAX, FoundFiles};
use zookeepr_proto::fit::fit;

use super::goes::with_line;
use super::pace::{Heard, Topic};
use super::recent::{Opened, Recent};
use crate::vm::keymap::ListKey;

pub const NOTHING: &str = "No file fits";
pub const PARTIAL: &str = "The folder is too large to search whole";

/// So many of the files opened last stand above the tree.
const LAST: usize = 5;

/// A file that can be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: String,
    /// When he opened it last, in Unix ms.
    pub at_ms: Option<u64>,
}

/// What a key in the field did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    /// Opens it, at the line that was typed behind its name.
    Open(String, Option<u32>),
    /// On into the tree.
    Tree,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Find {
    text: String,
    /// What of it names a file, and the line behind that.
    name: String,
    line: Option<u32>,
    topic: Topic,
    /// The answer to what is typed, or to what was typed before while the new one is on its way.
    found: Option<Result<FoundFiles, String>>,
    /// The answer is to what is typed now.
    current: bool,
    recent: Vec<Opened>,
    /// The file on the page: he has it before him.
    shown: Option<String>,
    rows: Vec<Row>,
    cursor: usize,
}

/// The name in `text` and the line behind it, also while that is still being typed.
fn parts(text: &str) -> (&str, Option<u32>) {
    let text = text.trim();
    let (name, line) = with_line(text.strip_suffix(':').unwrap_or(text));
    (name.strip_prefix("./").unwrap_or(name), line)
}

impl Find {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The part of the text that names a file.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn line(&self) -> Option<u32> {
        self.line
    }

    /// Something is typed.
    pub fn is_on(&self) -> bool {
        !self.name.is_empty()
    }

    /// The field reads `text` now; true when it is to be asked for.
    pub fn set(&mut self, text: &str) -> bool {
        text.trim().clone_into(&mut self.text);
        let (name, line) = parts(text);
        self.line = line;
        if self.name == name {
            return false;
        }
        name.clone_into(&mut self.name);
        (self.cursor, self.current) = (0, false);
        let empty = name.is_empty();
        if empty {
            self.found = None;
            self.topic.replace();
        }
        self.arrange();
        // One question at a time: the next one asks for what is typed by then.
        !empty && self.topic.want()
    }

    pub fn sent(&mut self, serial: u64, now: u64) {
        self.topic.sent(serial, now);
    }

    #[cfg(feature = "ui-test")]
    pub fn waits(&self) -> bool {
        self.topic.waits()
    }

    /// The answer about `name`; true when what is typed now is to be asked for.
    pub fn answered(&mut self, name: &str, serial: u64, found: Result<FoundFiles, String>, now: u64) -> bool {
        if self.topic.answered(serial, now) == Heard::Stale || !self.is_on() {
            return false;
        }
        self.found = Some(found);
        self.current = self.name == name;
        self.arrange();
        !self.current
    }

    /// The files he opened last.
    pub fn set_recent(&mut self, recent: &Recent) {
        self.recent = recent.iter().cloned().collect();
        self.arrange();
    }

    /// The file `path` stands on the page.
    pub fn set_shown(&mut self, path: Option<&str>) {
        if self.shown.as_deref() != path {
            self.shown = path.map(str::to_owned);
            self.arrange();
        }
    }

    /// What was opened last comes first among the files that fit equally well.
    fn arrange(&mut self) {
        let row = |opened: &Opened| Row {
            path: opened.path.clone(),
            at_ms: Some(opened.at_ms),
        };
        if !self.is_on() {
            let others = self
                .recent
                .iter()
                .filter(|opened| Some(&opened.path) != self.shown.as_ref());
            self.rows = others.take(LAST).map(row).collect();
        } else {
            let paths = match &self.found {
                Some(Ok(found)) => &found.paths[..],
                _ => &[],
            };
            // The core names them all, or only the best of many.
            let all =
                self.current && matches!(&self.found, Some(Ok(found)) if !found.partial && paths.len() < FOUND_MAX);
            let needle = self.name.replace('\\', "/").to_lowercase();
            let mut rows: Vec<(u8, Row)> = Vec::new();
            for opened in &self.recent {
                if let Some(fit) = fit(&opened.path, &needle)
                    && (!all || paths.contains(&opened.path))
                {
                    rows.push((fit, row(opened)));
                }
            }
            let new = |path: &&String| !self.recent.iter().any(|opened| opened.path == **path);
            rows.extend(paths.iter().filter(new).map(|path| {
                let row = Row {
                    path: path.clone(),
                    at_ms: None,
                };
                (fit(path, &needle).unwrap_or(u8::MAX), row)
            }));
            rows.sort_by_key(|(fit, _)| *fit);
            self.rows = rows.into_iter().map(|(_, row)| row).collect();
        }
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The line below the files, or in their place.
    pub fn note(&self) -> Option<(&str, bool)> {
        match self.found.as_ref()? {
            Err(why) => Some((why, true)),
            Ok(found) if found.partial => Some((PARTIAL, false)),
            Ok(_) if self.rows.is_empty() => Some((NOTHING, false)),
            Ok(_) => None,
        }
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Up and down move the mark, from the last file opened on into the tree; the path it stands on is opened.
    pub fn key(&mut self, key: ListKey) -> Outcome {
        let last = self.rows.len().saturating_sub(1);
        match key {
            ListKey::Up => self.cursor = self.cursor.saturating_sub(1),
            ListKey::Down if !self.is_on() && self.cursor == last => return Outcome::Tree,
            ListKey::Down => self.cursor = (self.cursor + 1).min(last),
            ListKey::Activate => {
                if let Some(row) = self.rows.get(self.cursor) {
                    return Outcome::Open(row.path.clone(), self.line);
                }
            }
            _ => {}
        }
        Outcome::None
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
        assert_eq!(find.rows().len(), 2);
        find.sent(2, 5);
        assert!(!find.answered("car", 2, found(&["car"]), 9));
        assert_eq!((find.rows().len(), find.note()), (1, None));
        find.set("x");
        find.sent(3, 9);
        find.set("");
        assert!(!find.answered("x", 3, found(&["x"]), 12));
        assert_eq!((find.rows().len(), find.is_on()), (0, false));
    }

    #[test]
    fn the_mark_stays_among_the_files_found() {
        let mut find = Find::default();
        find.set("a");
        find.sent(1, 0);
        find.answered("a", 1, found(&["a", "ab"]), 1);
        assert_eq!(find.key(ListKey::Activate), Outcome::Open("a".into(), None));
        for _ in 0..3 {
            find.key(ListKey::Down);
        }
        assert_eq!(find.key(ListKey::Activate), Outcome::Open("ab".into(), None));
        find.set("ab");
        find.sent(2, 1);
        find.answered("ab", 2, found(&[]), 2);
        assert_eq!(
            (find.key(ListKey::Activate), find.note()),
            (Outcome::None, Some((NOTHING, false)))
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

    fn paths(find: &Find) -> Vec<&str> {
        find.rows().iter().map(|row| row.path.as_str()).collect()
    }

    fn recent(paths: &[&str]) -> Recent {
        let mut recent = Recent::default();
        paths.iter().rev().for_each(|path| recent.note(path, 7));
        recent
    }

    /// A line behind the name is where to go, while it is typed too, and is asked of nobody.
    #[test]
    fn a_name_with_a_line_finds_the_file_and_the_line() {
        for (text, name, line) in [
            ("main.rs:42", "main.rs", Some(42)),
            (" ./src/main.rs:42:7 ", "src/main.rs", Some(42)),
            ("main.rs:", "main.rs", None),
            ("main.rs:0", "main.rs:0", None),
            ("a:b", "a:b", None),
            (":42", ":42", None),
        ] {
            assert_eq!(parts(text), (name, line), "{text:?}");
        }
        let mut find = Find::default();
        assert!(find.set("main.rs"));
        find.sent(1, 0);
        find.answered("main.rs", 1, found(&["src/main.rs"]), 1);
        assert!(!find.set("main.rs:") && !find.set("main.rs:42"), "the same file");
        assert_eq!(
            find.key(ListKey::Activate),
            Outcome::Open("src/main.rs".into(), Some(42))
        );
        assert_eq!(find.text(), "main.rs:42");
    }

    #[test]
    fn an_empty_field_has_the_files_opened_last_and_then_the_tree() {
        let mut find = Find::default();
        assert_eq!(find.key(ListKey::Down), Outcome::Tree, "nothing was opened yet");
        find.set_recent(&recent(&["a", "b", "c", "d", "e", "f", "g"]));
        find.set_shown(Some("b"));
        assert_eq!(paths(&find), ["a", "c", "d", "e", "f"], "but for the one before him");
        assert_eq!(find.key(ListKey::Down), Outcome::None);
        assert_eq!(find.key(ListKey::Activate), Outcome::Open("c".into(), None));
        for _ in 0..3 {
            assert_eq!(find.key(ListKey::Down), Outcome::None);
        }
        assert_eq!(find.key(ListKey::Down), Outcome::Tree);
    }

    /// Among equals the one opened last is first, but one that fits better stays before it.
    #[test]
    fn a_file_opened_before_comes_first_among_those_that_fit_as_well() {
        let mut find = Find::default();
        find.set_recent(&recent(&["src/domain.rs", "src/maple.rs", "gone/main.rs"]));
        find.set("ma");
        assert_eq!(
            paths(&find),
            ["src/maple.rs", "gone/main.rs", "src/domain.rs"],
            "before the core answers"
        );
        find.sent(1, 0);
        let all = ["src/main.rs", "src/maple.rs", "src/domain.rs", "made/x.rs"];
        find.answered("ma", 1, found(&all), 1);
        assert_eq!(
            paths(&find),
            ["src/maple.rs", "src/main.rs", "src/domain.rs", "made/x.rs"],
            "one the core does not know is gone"
        );
        find.set("main.rs");
        find.sent(2, 1);
        find.answered("main.rs", 2, found(&["src/main.rs", "src/domain.rs"]), 2);
        assert_eq!(paths(&find), ["src/main.rs", "src/domain.rs"]);
        // Of too many the core names only the best.
        find.set("m");
        find.sent(3, 2);
        let many: Vec<String> = (0..FOUND_MAX).map(|at| format!("m{at}")).collect();
        find.answered("m", 3, found(&many.iter().map(String::as_str).collect::<Vec<_>>()), 3);
        assert_eq!(paths(&find)[..2], ["src/maple.rs", "gone/main.rs"]);
    }
}
