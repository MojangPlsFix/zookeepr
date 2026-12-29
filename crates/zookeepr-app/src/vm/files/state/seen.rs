//! The ticks of what he has seen of the changes, and the files he opened last: both outlive the app.

use std::collections::HashSet;

use zookeepr_proto::files::{Change, ChangeId};

use super::Files;
use crate::vm::files::block::Key;
use crate::vm::files::changes;
use crate::vm::files::recent::Recent;
use crate::vm::files::ticks::Ticks;

/// What of a worktree's files is remembered over a restart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// The open folders.
    pub open: Vec<String>,
    pub ticks: Ticks,
    pub recent: Recent,
}

impl Files {
    /// The files of `worktree`, with what is remembered of them.
    pub fn with(worktree: &str, kept: Kept) -> Files {
        let mut files = Files::new(worktree, kept.open);
        files.ticks = kept.ticks;
        files.find.set_recent(&kept.recent);
        files.recent = kept.recent;
        files
    }

    /// What is to be remembered now.
    pub fn kept(&self) -> Kept {
        Kept {
            open: self.tree.open().map(str::to_owned).collect(),
            ticks: self.ticks.clone(),
            recent: self.recent.clone(),
        }
    }

    /// Whether that is still `kept`.
    pub fn keeps(&self, kept: &Kept) -> bool {
        let open = self.tree.open().eq(kept.open.iter().map(String::as_str));
        open && self.ticks == kept.ticks && self.recent == kept.recent
    }

    pub fn ticks(&self) -> &Ticks {
        &self.ticks
    }

    pub fn recent(&self) -> &Recent {
        &self.recent
    }

    /// He opened the file `path` at `at_ms`, Unix time.
    pub fn opened(&mut self, path: &str, at_ms: u64) {
        self.recent.note(path, at_ms);
        self.find.set_recent(&self.recent);
    }

    /// The file `path` is not there any more.
    pub(super) fn forget_opened(&mut self, path: &str) {
        self.recent.forget(path);
        self.find.set_recent(&self.recent);
    }

    /// Whether files can be ticked: the core says what a file is, so that an edit is known from none.
    pub fn can_tick(&self) -> bool {
        // Both came with alpha 8.
        self.status.git && self.status.versions
    }

    /// The paths whose contents the core is to tell with the list.
    pub(super) fn told_contents(&self) -> Vec<String> {
        if !self.can_tick() {
            return Vec::new();
        }
        let mut paths: Vec<&str> = self.ticks.paths().collect();
        paths.extend(self.ticking.iter().map(|id| id.path.as_str()));
        paths.sort_unstable();
        paths.dedup();
        paths.into_iter().map(str::to_owned).collect()
    }

    /// `content` is what the file `id` is now, or what its diff on the page is of.
    pub(super) fn content_told(&mut self, id: &ChangeId, content: Option<&str>) {
        let Some(content) = content else { return };
        self.contents.insert(id.clone(), content.to_owned());
        // He ticked it before anyone knew what it was.
        if self.ticking.remove(id) {
            self.ticks.set(&id.path, content);
        }
    }

    /// The list of changes came, with the contents of the files `asked` for.
    pub(super) fn contents_listed(&mut self, asked: &[String]) {
        let listed: HashSet<ChangeId> = self.list.files().iter().map(changes::id).collect();
        self.contents.retain(|id, _| listed.contains(id));
        self.ticking.retain(|id| listed.contains(id));
        let told: Vec<(ChangeId, Option<String>)> = self
            .list
            .files()
            .iter()
            .filter(|change| change.content.is_some())
            .map(|change| (changes::id(change), change.content.clone()))
            .collect();
        for (id, content) in told {
            self.content_told(&id, content.as_deref());
        }
        // Those the core could not read: nobody would know when they change.
        self.ticking.retain(|id| !asked.contains(&id.path));
    }

    fn is_ticked(&self, change: &Change) -> bool {
        let id = changes::id(change);
        let content = self.contents.get(&id);
        self.ticking.contains(&id) || content.is_some_and(|content| self.ticks.has(&id.path, content))
    }

    /// The page folds what he has seen, and opens what changed since.
    pub(super) fn mark_seen(&mut self) {
        let none = self.ticks.is_empty() && self.ticking.is_empty();
        let files = self.list.files().iter().filter(|_| !none && self.can_tick());
        let (seen, others): (Vec<&Change>, Vec<&Change>) = files.partition(|change| self.is_ticked(change));
        // One that is staged in part is seen with both.
        let others: HashSet<&str> = others.iter().map(|change| change.path.as_str()).collect();
        let whole = seen.iter().map(|change| change.path.as_str());
        self.seen = whole
            .filter(|path| !others.contains(path))
            .collect::<HashSet<_>>()
            .len();
        self.changes.set_seen(seen.into_iter().map(changes::id).collect());
    }

    /// How many of the changed files he has seen.
    pub fn seen(&self) -> usize {
        self.seen
    }

    /// Ticks the changed file `id`, or takes its tick away.
    pub fn turn_tick(&mut self, id: &ChangeId, now: u64) {
        let Some(change) = self.list.find(id).filter(|_| self.can_tick()) else {
            return;
        };
        if self.is_ticked(change) {
            self.ticking.remove(id);
            if let Some(content) = self.contents.get(id) {
                self.ticks.clear(&id.path, content);
            }
        } else if let Some(content) = self.shown_content(id) {
            // What he sees may be older than what the list says by now: the next one tells.
            self.contents.insert(id.clone(), content.clone());
            self.ticks.set(&id.path, &content);
        } else {
            self.ticking.insert(id.clone());
            self.want_list(now);
        }
        self.mark_seen();
        self.pump();
    }

    /// What the diff that is here is of.
    fn shown_content(&self, id: &ChangeId) -> Option<String> {
        let block = self.changes.blocks.iter().find(|block| block.id() == Some(id))?;
        block.doc.as_ref()?.content.clone()
    }

    /// Folds the changed file `id`, or opens it.
    pub fn turn_fold(&mut self, id: &ChangeId) {
        if let Some(at) = self.changes.blocks.iter().position(|block| block.id() == Some(id)) {
            self.changes.turn_fold(at);
            self.pump();
        }
    }

    /// Ticks the file at `block` of the page, and the next one he has not seen comes to the top; or takes its tick away.
    pub fn tick_and_go_on(&mut self, block: usize, now: u64) {
        let Some(Key::File(id)) = self.changes.blocks.get(block).map(|block| block.key.clone()) else {
            return;
        };
        self.turn_tick(&id, now);
        if self.changes.is_seen(&id) {
            // The list shows which one is before him now.
            if let Some(next) = self.changes.next_unseen(block) {
                self.list.set_cursor(&changes::Key::File(next));
            }
            self.pump();
        }
    }
}

#[cfg(test)]
#[path = "seen_tests.rs"]
mod tests;
