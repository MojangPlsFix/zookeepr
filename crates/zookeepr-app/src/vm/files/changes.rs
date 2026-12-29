//! What changed in a worktree as a list: the files under a row for their folder, in the groups Staged and Not staged, and
//! those that differ in their line endings alone in one row. The changes view shows them in the same order.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};

use zookeepr_proto::files::{
    Against, Change, ChangeGroup, ChangeId, ChangeKind, Changes, EndingChange, LineEnding, Only,
};
use zookeepr_proto::model::LineCount;

use super::ask::Comparison;
use super::tree::{Outcome, name, parent};
use crate::vm::keymap::ListKey;

/// From this many on, the files of a group that differ in their line endings alone share one row.
const FOLD_ENDINGS: usize = 3;

pub const MORE: &str = "More changes are not shown";

/// Whether nothing but the line endings of `change` differs.
pub fn only_endings(change: &Change) -> bool {
    change.endings.is_some()
        && change.kind == ChangeKind::Modified
        && change.added.unwrap_or(0) == 0
        && change.removed.unwrap_or(0) == 0
}

/// What is said until the comparison is there.
pub fn comparing(against: &Against) -> String {
    match against {
        Against::Branch(base) => format!("Comparing with {base}…"),
        _ => super::block::LOADING.to_owned(),
    }
}

/// Why the list is empty. With spacing left out nobody knows whether nothing else differs.
pub fn nothing(of: &Comparison) -> String {
    match &of.against {
        _ if of.ignore_spacing => "Nothing changed but maybe spacing, which is hidden.".to_owned(),
        Against::Branch(base) => format!("Everything here is already in {base}."),
        _ => "Nothing changed.".to_owned(),
    }
}

pub fn id(change: &Change) -> ChangeId {
    ChangeId {
        group: change.group,
        path: change.path.clone(),
    }
}

/// The letter that stands for `kind`.
pub fn letter(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "A",
        ChangeKind::Modified => "M",
        ChangeKind::Deleted => "D",
        ChangeKind::Renamed => "R",
        ChangeKind::Conflicted => "!",
        ChangeKind::Changed => "T",
    }
}

/// `kind` in a word, for a tooltip and assistive technology.
pub fn word(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "New",
        ChangeKind::Modified => "Changed",
        ChangeKind::Deleted => "Deleted",
        ChangeKind::Renamed => "Renamed",
        ChangeKind::Conflicted => "In conflict",
        ChangeKind::Changed => "Of another kind now",
    }
}

/// What a file's row says of `change`: its kind, and what it is where no line changed.
pub fn told(change: &Change) -> &'static str {
    match change.only.and_then(only_note) {
        Some(only) => only,
        None => word(change.kind),
    }
}

/// The line about a change without a changed line; `None` for one this app does not know.
pub fn only_note(only: Only) -> Option<&'static str> {
    match only {
        Only::Mode => Some("Only the permission to run the file changed"),
        Only::Newline => Some("Only the newline at the end of the file changed"),
        Only::Unknown => None,
    }
}

fn ending(ending: LineEnding) -> &'static str {
    match ending {
        LineEnding::Lf => "LF",
        LineEnding::Crlf => "CRLF",
        LineEnding::Mixed => "mixed",
    }
}

/// The line about changed line endings.
pub fn endings_note(EndingChange(from, to): EndingChange, only: bool) -> String {
    let (from, to) = (ending(from), ending(to));
    if only {
        format!("Only the line endings changed, from {from} to {to}")
    } else {
        format!("The line endings changed too, from {from} to {to}")
    }
}

/// The row that stands for `count` files with other line endings.
pub fn endings_row(count: usize) -> String {
    format!("{count} files differ only in line endings")
}

pub fn group_title(group: ChangeGroup) -> &'static str {
    match group {
        ChangeGroup::Staged => "Staged",
        ChangeGroup::Unstaged => "Not staged",
        ChangeGroup::Branch => "",
    }
}

/// What a row stands for, by which it is found again in the next list.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Group(ChangeGroup),
    Folder(ChangeGroup, String),
    File(ChangeId),
    Endings(ChangeGroup),
}

impl Key {
    pub fn group(&self) -> ChangeGroup {
        match self {
            Key::Group(group) | Key::Folder(group, _) | Key::Endings(group) => *group,
            Key::File(id) => id.group,
        }
    }

    /// The key of the row's element id.
    pub fn ui_key(&self) -> String {
        let group = match self.group() {
            ChangeGroup::Staged => "staged",
            ChangeGroup::Unstaged => "unstaged",
            ChangeGroup::Branch => "branch",
        };
        match self {
            Key::Group(_) => group.to_owned(),
            Key::Folder(_, dir) => format!("{group}/{dir}/"),
            Key::File(id) => format!("{group}/{}", id.path),
            Key::Endings(_) => format!("{group}:endings"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Group {
        count: usize,
    },
    Folder {
        open: bool,
    },
    /// Index into [`ChangeList::files`].
    File {
        at: usize,
    },
    Endings {
        count: usize,
        open: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub key: Key,
    /// 1 for a file under a folder row.
    pub level: usize,
    pub kind: Kind,
}

/// A piece of the changes view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// Index into [`ChangeList::files`].
    File(usize),
    /// So many files that differ in their line endings alone.
    Endings(ChangeGroup, usize),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeList {
    /// In the order they are shown.
    files: Vec<Change>,
    more: bool,
    endings: Endings,
    rows: Vec<Row>,
    /// Folders that are folded.
    folded: BTreeSet<(ChangeGroup, String)>,
    /// Groups whose files with other line endings are shown one by one.
    unfolded: BTreeSet<ChangeGroup>,
    cursor: Option<Key>,
    hovered: Option<Key>,
}

/// How many files of each group differ in their line endings alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Endings([usize; 3]);

impl Endings {
    fn of(files: &[Change]) -> Endings {
        let mut counts = Endings::default();
        for file in files.iter().filter(|file| only_endings(file)) {
            counts.0[file.group as usize] += 1;
        }
        counts
    }

    /// How many share the row of `group`, when they do.
    fn shared(self, group: ChangeGroup) -> Option<usize> {
        Some(self.0[group as usize]).filter(|count| *count >= FOLD_ENDINGS)
    }

    /// Whether `file` stands under the row of the line endings.
    fn holds(self, file: &Change) -> bool {
        only_endings(file) && self.shared(file.group).is_some()
    }

    /// Folders by name, a folder's files by name; then the files of the root, then those under the row of the line endings.
    fn order(self, a: &Change, b: &Change) -> Ordering {
        let of = |file: &Change| (file.group, self.holds(file), parent(&file.path).is_empty());
        let by_name = || (parent(&a.path), name(&a.path)).cmp(&(parent(&b.path), name(&b.path)));
        of(a).cmp(&of(b)).then_with(by_name)
    }
}

impl ChangeList {
    /// The core's list in the place of the last one; folded folders stay so, and the cursor where it was.
    pub fn set(&mut self, changes: Changes) {
        let at = self.cursor_index();
        self.files = changes.files;
        self.endings = Endings::of(&self.files);
        self.files.sort_by(|a, b| self.endings.order(a, b));
        self.more = changes.more;
        self.rebuild();
        if self.cursor.is_some() && self.cursor_index().is_none() {
            let last = self.rows.len().checked_sub(1);
            self.cursor = at.zip(last).map(|(at, last)| self.rows[at.min(last)].key.clone());
        }
    }

    pub fn files(&self) -> &[Change] {
        &self.files
    }

    pub fn more(&self) -> bool {
        self.more
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn find(&self, id: &ChangeId) -> Option<&Change> {
        self.files
            .iter()
            .find(|file| file.group == id.group && file.path == id.path)
    }

    /// How many files changed; one that is in both groups counts once.
    pub fn count(&self) -> usize {
        self.files.iter().map(|file| &file.path).collect::<BTreeSet<_>>().len()
    }

    pub fn lines(&self) -> LineCount {
        self.files.iter().fold(LineCount::default(), |sum, file| LineCount {
            added: sum.added.saturating_add(file.added.unwrap_or(0)),
            removed: sum.removed.saturating_add(file.removed.unwrap_or(0)),
        })
    }

    /// What happened to each file, for the tree; what is not staged yet says more than what is.
    pub fn marks(&self) -> HashMap<String, ChangeKind> {
        // Staged comes before.
        let mut marks: HashMap<String, ChangeKind> = HashMap::new();
        for file in &self.files {
            // A new file that was changed again after it was staged is still new.
            let new = marks.get(&file.path) == Some(&ChangeKind::Added) && file.kind == ChangeKind::Modified;
            if !new {
                marks.insert(file.path.clone(), file.kind);
            }
        }
        marks
    }

    /// The pieces of the changes view in their order, the same as the rows'.
    pub fn parts(&self) -> Vec<Part> {
        let mut parts = Vec::with_capacity(self.files.len());
        for (at, file) in self.files.iter().enumerate() {
            let shared = self.endings.shared(file.group).filter(|_| self.endings.holds(file));
            match shared.filter(|_| !self.unfolded.contains(&file.group)) {
                Some(count) => {
                    let part = Part::Endings(file.group, count);
                    if parts.last() != Some(&part) {
                        parts.push(part);
                    }
                }
                None => parts.push(Part::File(at)),
            }
        }
        parts
    }

    pub fn cursor(&self) -> Option<&Key> {
        self.cursor.as_ref()
    }

    pub fn cursor_index(&self) -> Option<usize> {
        let cursor = self.cursor.as_ref()?;
        self.rows.iter().position(|row| row.key == *cursor)
    }

    pub fn set_cursor(&mut self, key: &Key) {
        self.cursor = Some(key.clone());
    }

    pub fn focus(&mut self) -> Option<usize> {
        if self.cursor_index().is_none() {
            let file = self.rows.iter().find(|row| matches!(row.kind, Kind::File { .. }));
            self.cursor = file.or(self.rows.first()).map(|row| row.key.clone());
        }
        self.cursor_index()
    }

    pub fn hovered(&self) -> Option<&Key> {
        self.hovered.as_ref()
    }

    pub fn hover(&mut self, key: &Key, hovered: bool) -> bool {
        if hovered == (self.hovered.as_ref() == Some(key)) {
            return false;
        }
        self.hovered = hovered.then(|| key.clone());
        true
    }

    /// Folds or unfolds a folder's row or that of the line endings.
    pub fn toggle(&mut self, key: &Key) {
        match key {
            Key::Folder(group, dir) => {
                let folder = (*group, dir.clone());
                if !self.folded.remove(&folder) {
                    self.folded.insert(folder);
                }
            }
            Key::Endings(group) => {
                if !self.unfolded.remove(group) {
                    self.unfolded.insert(*group);
                }
            }
            Key::Group(_) | Key::File(_) => return,
        }
        self.rebuild();
    }

    /// Unfolds what hides the file `id` and puts the cursor on it.
    pub fn reveal(&mut self, id: &ChangeId) {
        let Some(file) = self.find(id) else { return };
        if self.endings.holds(file) {
            self.unfolded.insert(id.group);
        }
        self.folded.remove(&(id.group, parent(&id.path).to_owned()));
        self.cursor = Some(Key::File(id.clone()));
        self.rebuild();
    }

    /// The paths `key` stands for as `changes.stage` takes them: a renamed file's old one too.
    pub fn paths(&self, key: &Key) -> Vec<String> {
        let stands = |file: &&Change| {
            file.group == key.group()
                && match key {
                    Key::Group(_) => true,
                    Key::Folder(_, dir) => parent(&file.path) == dir && !self.endings.holds(file),
                    Key::File(id) => file.path == id.path,
                    Key::Endings(_) => self.endings.holds(file),
                }
        };
        let files = self.files.iter().filter(stands);
        files
            .flat_map(|file| std::iter::once(file.path.clone()).chain(file.old_path.clone()))
            .collect()
    }

    /// Whether git could stage or unstage a file of those `key` stands for: not while each is in conflict.
    pub fn stageable(&self, key: &Key) -> bool {
        self.paths(key).iter().any(|path| !self.conflicted(path))
    }

    pub fn conflicted(&self, path: &str) -> bool {
        let of = |file: &Change| file.kind == ChangeKind::Conflicted && file.path == path;
        self.files.iter().any(of)
    }

    pub fn key(&mut self, key: ListKey) -> Outcome {
        let at = self.cursor_index();
        let row = at.map(|at| self.rows[at].clone());
        let to = |list: &mut ChangeList, to: Option<usize>| match to.and_then(|to| list.rows.get(to)) {
            Some(row) => {
                list.cursor = Some(row.key.clone());
                Outcome::Moved
            }
            None => Outcome::None,
        };
        match key {
            ListKey::Up => to(self, at.map_or(Some(0), |at| at.checked_sub(1))),
            ListKey::Down => to(self, Some(at.map_or(0, |at| at + 1))),
            ListKey::First => to(self, Some(0)),
            ListKey::Last => to(self, self.rows.len().checked_sub(1)),
            ListKey::Leave => Outcome::Leave,
            ListKey::Activate | ListKey::Left | ListKey::Right => {
                let (Some(row), Some(at)) = (row, at) else {
                    return Outcome::None;
                };
                match (row.kind, key) {
                    (Kind::File { .. }, ListKey::Activate) => Outcome::Open(self.path_of(&row.key)),
                    (Kind::Folder { .. } | Kind::Endings { .. }, ListKey::Activate)
                    | (Kind::Folder { open: false } | Kind::Endings { open: false, .. }, ListKey::Right)
                    | (Kind::Folder { open: true } | Kind::Endings { open: true, .. }, ListKey::Left) => {
                        self.toggle(&row.key);
                        Outcome::Folded
                    }
                    (Kind::File { .. }, ListKey::Left) if row.level > 0 => {
                        let folder = self.rows[..at].iter().rposition(|row| row.level == 0);
                        to(self, folder)
                    }
                    _ => Outcome::None,
                }
            }
            _ => Outcome::None,
        }
    }

    fn path_of(&self, key: &Key) -> String {
        match key {
            Key::File(id) => id.path.clone(),
            _ => String::new(),
        }
    }

    fn rebuild(&mut self) {
        let mut rows = Vec::with_capacity(self.files.len());
        // Without anything staged there is one group, which needs no heading.
        let headed = self.files.iter().any(|file| file.group == ChangeGroup::Staged);
        let mut group = None;
        let mut folder: Option<(ChangeGroup, &str)> = None;
        let mut endings = None;
        for (at, file) in self.files.iter().enumerate() {
            if headed && group != Some(file.group) {
                group = Some(file.group);
                rows.push(Row {
                    key: Key::Group(file.group),
                    level: 0,
                    kind: Kind::Group {
                        count: self.files.iter().filter(|other| other.group == file.group).count(),
                    },
                });
            }
            let key = Key::File(id(file));
            let kind = Kind::File { at };
            if let Some(count) = self.endings.shared(file.group).filter(|_| self.endings.holds(file)) {
                let open = self.unfolded.contains(&file.group);
                if endings != Some(file.group) {
                    endings = Some(file.group);
                    rows.push(Row {
                        key: Key::Endings(file.group),
                        level: 0,
                        kind: Kind::Endings { count, open },
                    });
                }
                if open {
                    rows.push(Row { key, level: 1, kind });
                }
                continue;
            }
            let dir = parent(&file.path);
            let open = !self.folded.contains(&(file.group, dir.to_owned()));
            if !dir.is_empty() && folder != Some((file.group, dir)) {
                folder = Some((file.group, dir));
                rows.push(Row {
                    key: Key::Folder(file.group, dir.to_owned()),
                    level: 0,
                    kind: Kind::Folder { open },
                });
            }
            if dir.is_empty() || open {
                rows.push(Row {
                    key,
                    level: usize::from(!dir.is_empty()),
                    kind,
                });
            }
        }
        self.rows = rows;
        if self
            .hovered
            .as_ref()
            .is_some_and(|key| !self.rows.iter().any(|row| row.key == *key))
        {
            self.hovered = None;
        }
    }
}

#[cfg(test)]
#[path = "changes_tests.rs"]
pub(crate) mod tests;
