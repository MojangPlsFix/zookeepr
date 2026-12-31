//! The files of a worktree as a tree: a folder is read when it is opened, and what is open stays open while its folder is
//! folded or away. Keys do what they do in the project tree.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use zookeepr_proto::files::{ChangeKind, EntryKind, FileEntries};

use super::pace::{Heard, Topic};
use crate::vm::keymap::ListKey;

/// The most folders remembered as open for one worktree.
pub const OPEN_MAX: usize = 200;

pub const LOADING: &str = "Loading…";
pub const EMPTY: &str = "Empty folder";
pub const MORE: &str = "More files are not shown";

/// Where in the tree something without a file of its own stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Dir {
        open: bool,
        /// Something in it changed.
        changed: bool,
    },
    File {
        mark: Option<ChangeKind>,
    },
    /// A line about the folder it stands in: it is empty, or could not be read.
    Note {
        error: bool,
    },
}

/// One visible row. A note's path is its folder's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: String,
    pub name: String,
    pub level: usize,
    pub kind: Kind,
    /// Git ignores it, or a folder it is in.
    pub ignored: bool,
}

/// What a key or a click did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Moved,
    /// A folder opened or closed.
    Folded,
    Open(String),
    /// The focus goes back to what is beside the sidebar.
    Leave,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Dir {
    topic: Topic,
    entries: Option<FileEntries>,
    /// Why the last reading failed.
    failed: Option<String>,
}

/// `path`'s folder, empty for the root.
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The last part of `path`.
pub fn name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTree {
    dirs: BTreeMap<String, Dir>,
    open: BTreeSet<String>,
    marks: HashMap<String, ChangeKind>,
    /// The folders above them.
    changed: HashSet<String>,
    rows: Vec<Row>,
    cursor: Option<String>,
    hovered: Option<String>,
}

impl Default for FileTree {
    fn default() -> FileTree {
        FileTree::new([])
    }
}

impl FileTree {
    /// The tree with the folders `open` as they were left.
    pub fn new(open: impl IntoIterator<Item = String>) -> FileTree {
        let mut tree = FileTree {
            dirs: BTreeMap::new(),
            open: open.into_iter().take(OPEN_MAX).collect(),
            marks: HashMap::new(),
            changed: HashSet::new(),
            rows: Vec::new(),
            cursor: None,
            hovered: None,
        };
        tree.rebuild();
        tree
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The open folders, for `ui.json`.
    pub fn open(&self) -> impl Iterator<Item = &str> {
        self.open.iter().map(String::as_str)
    }

    /// Why the worktree itself could not be read, while nothing of it is shown.
    pub fn failed(&self) -> Option<&str> {
        let root = self.dirs.get("")?;
        root.failed.as_deref().filter(|_| root.entries.is_none())
    }

    pub fn cursor(&self) -> Option<&str> {
        self.cursor.as_deref()
    }

    /// The row the cursor is on; a note never is.
    pub fn cursor_index(&self) -> Option<usize> {
        let cursor = self.cursor.as_deref()?;
        self.rows.iter().position(|row| row.path == cursor && !row.is_note())
    }

    pub fn cursor_row(&self) -> Option<&Row> {
        self.rows.get(self.cursor_index()?)
    }

    pub fn set_cursor(&mut self, path: &str) {
        self.cursor = Some(path.to_owned());
    }

    /// The cursor stands somewhere: where it was, else on the first row.
    pub fn focus(&mut self) -> Option<usize> {
        if self.cursor_index().is_none() {
            self.cursor = self.rows.iter().find(|row| !row.is_note()).map(|row| row.path.clone());
        }
        self.cursor_index()
    }

    pub fn hovered(&self) -> Option<&str> {
        self.hovered.as_deref()
    }

    /// The pointer entered or left `path`; true when that changed what is hovered.
    pub fn hover(&mut self, path: &str, hovered: bool) -> bool {
        if hovered == (self.hovered.as_deref() == Some(path)) {
            return false;
        }
        self.hovered = hovered.then(|| path.to_owned());
        true
    }

    /// Which files changed.
    pub fn set_marks(&mut self, marks: HashMap<String, ChangeKind>) {
        if self.marks != marks {
            self.changed.clear();
            for path in marks.keys() {
                let mut dir = parent(path);
                while !dir.is_empty() && self.changed.insert(dir.to_owned()) {
                    dir = parent(dir);
                }
            }
            self.marks = marks;
            self.rebuild();
        }
    }

    pub fn marks(&self) -> &HashMap<String, ChangeKind> {
        &self.marks
    }

    #[cfg(feature = "ui-test")]
    pub fn waits(&self) -> bool {
        self.dirs.values().any(|dir| dir.topic.waits())
    }

    /// The connection is gone, and with it every question.
    pub fn dropped(&mut self) {
        self.dirs.values_mut().for_each(|dir| dir.topic.replace());
    }

    /// The folders that are in sight and were never read.
    pub fn unread(&self) -> Vec<String> {
        self.in_sight()
            .filter(|dir| {
                self.dirs
                    .get(*dir)
                    .is_none_or(|d| d.entries.is_none() && d.failed.is_none() && !d.topic.waits())
            })
            .map(str::to_owned)
            .collect()
    }

    /// The root and every open folder whose folder shows it.
    fn in_sight(&self) -> impl Iterator<Item = &str> {
        let open = self
            .rows
            .iter()
            .filter(|row| matches!(row.kind, Kind::Dir { open: true, .. }));
        std::iter::once("").chain(open.map(|row| row.path.as_str()))
    }

    /// The folders in sight that were read, for reading them again.
    pub fn read(&self) -> Vec<String> {
        self.in_sight()
            .filter(|dir| self.dirs.contains_key(*dir))
            .map(str::to_owned)
            .collect()
    }

    /// Folder `dir` is to be read: true when the question goes now.
    pub fn want(&mut self, dir: &str) -> bool {
        self.dirs.entry(dir.to_owned()).or_default().topic.want()
    }

    pub fn sent(&mut self, dir: &str, serial: u64, now: u64) {
        self.dirs.entry(dir.to_owned()).or_default().topic.sent(serial, now);
    }

    /// The poll time of the root, which stands for the tree's.
    pub fn due(&self, least: u64) -> Option<u64> {
        self.dirs.get("")?.topic.due(least)
    }

    /// The answer about folder `dir`; true when it is to be asked once more.
    pub fn listed(&mut self, dir: &str, serial: u64, answer: Result<FileEntries, String>, now: u64) -> bool {
        let Some(known) = self.dirs.get_mut(dir) else {
            return false;
        };
        let Heard::Fresh { again } = known.topic.answered(serial, now) else {
            return false;
        };
        match answer {
            Ok(entries) => {
                known.failed = None;
                if known.entries.as_ref() != Some(&entries) {
                    known.entries = Some(entries);
                    self.rebuild();
                }
            }
            // What was read before stays: the connection may come back.
            Err(why) => {
                known.failed = Some(why);
                self.rebuild();
            }
        }
        again
    }

    /// Forgets that folders could not be read, so that they are asked for again.
    pub fn retry(&mut self) {
        self.dirs.retain(|_, dir| dir.entries.is_some() || dir.topic.waits());
        self.rebuild();
    }

    pub fn toggle(&mut self, dir: &str) {
        if !self.open.remove(dir) && self.open.len() < OPEN_MAX {
            self.open.insert(dir.to_owned());
            // One that could not be read is tried again.
            if self
                .dirs
                .get(dir)
                .is_some_and(|d| d.entries.is_none() && !d.topic.waits())
            {
                self.dirs.remove(dir);
            }
        }
        self.rebuild();
    }

    /// Opens the folders around `path` and puts the cursor on it.
    pub fn reveal(&mut self, path: &str) {
        let mut dir = parent(path);
        while !dir.is_empty() {
            self.open.insert(dir.to_owned());
            dir = parent(dir);
        }
        self.cursor = Some(path.to_owned());
        self.rebuild();
    }

    pub fn key(&mut self, key: ListKey) -> Outcome {
        let at = self.cursor_index();
        let row = at.map(|at| self.rows[at].clone());
        match key {
            ListKey::Up => self.step(at, false),
            ListKey::Down => self.step(at, true),
            ListKey::First => self.step(None, true),
            ListKey::Last => self.step(Some(self.rows.len()), false),
            ListKey::Leave => Outcome::Leave,
            ListKey::Activate | ListKey::Right | ListKey::Left => {
                let Some(row) = row else { return Outcome::None };
                match (&row.kind, key) {
                    (Kind::File { .. }, ListKey::Activate) => Outcome::Open(row.path),
                    (Kind::Dir { .. }, ListKey::Activate)
                    | (Kind::Dir { open: false, .. }, ListKey::Right)
                    | (Kind::Dir { open: true, .. }, ListKey::Left) => {
                        self.toggle(&row.path);
                        Outcome::Folded
                    }
                    (Kind::Dir { open: true, .. }, _) => {
                        let inside = at
                            .and_then(|at| self.rows.get(at + 1))
                            .is_some_and(|next| next.level > row.level);
                        if inside { self.step(at, true) } else { Outcome::None }
                    }
                    (_, ListKey::Left) if row.level > 0 => {
                        self.cursor = Some(parent(&row.path).to_owned());
                        Outcome::Moved
                    }
                    _ => Outcome::None,
                }
            }
            _ => Outcome::None,
        }
    }

    /// The next row up or down that is no note; it stops at both ends.
    fn step(&mut self, at: Option<usize>, down: bool) -> Outcome {
        let real = |row: &&Row| !row.is_note();
        let next = match (at, down) {
            (None, _) => self.rows.iter().find(real),
            (Some(at), true) => self.rows[at + 1..].iter().find(real),
            (Some(at), false) => self.rows[..at].iter().rev().find(real),
        };
        match next.map(|row| row.path.clone()) {
            Some(path) => {
                self.cursor = Some(path);
                Outcome::Moved
            }
            None => Outcome::None,
        }
    }

    fn rebuild(&mut self) {
        let mut rows = Vec::new();
        self.rows_of("", 0, false, &mut rows);
        self.rows = rows;
        if self
            .hovered
            .as_ref()
            .is_some_and(|path| !self.rows.iter().any(|row| row.path == *path))
        {
            self.hovered = None;
        }
    }

    fn rows_of(&self, dir: &str, level: usize, ignored: bool, rows: &mut Vec<Row>) {
        let note = |name: &str, error| Row {
            path: dir.to_owned(),
            name: name.to_owned(),
            level,
            kind: Kind::Note { error },
            ignored: false,
        };
        let known = self.dirs.get(dir);
        let Some(entries) = known.and_then(|known| known.entries.as_ref()) else {
            rows.push(match known.and_then(|known| known.failed.as_deref()) {
                Some(why) => note(why, true),
                None => note(LOADING, false),
            });
            return;
        };
        if entries.entries.is_empty() {
            rows.push(note(EMPTY, false));
        }
        for entry in &entries.entries {
            let path = join(dir, &entry.name);
            let ignored = ignored || entry.ignored;
            let open = entry.kind == EntryKind::Dir && self.open.contains(&path);
            let kind = match entry.kind {
                EntryKind::Dir => Kind::Dir {
                    open,
                    changed: self.changed.contains(&path),
                },
                EntryKind::File | EntryKind::Other => Kind::File {
                    mark: self.marks.get(&path).copied(),
                },
            };
            rows.push(Row {
                name: entry.name.clone(),
                path: path.clone(),
                level,
                kind,
                ignored,
            });
            if open {
                self.rows_of(&path, level + 1, ignored, rows);
            }
        }
        if entries.more {
            rows.push(note(MORE, false));
        }
    }
}

impl Row {
    pub fn is_note(&self) -> bool {
        matches!(self.kind, Kind::Note { .. })
    }

    pub fn is_dir(&self) -> bool {
        matches!(self.kind, Kind::Dir { .. })
    }
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
