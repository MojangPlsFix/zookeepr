//! What of a worktree's files outlives the app: the open folders, and the files he opened last.

use zookeepr_proto::files::ChangeId;

use super::Files;
use crate::vm::files::recent::Recent;

/// What of a worktree's files is remembered over a restart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// The open folders.
    pub open: Vec<String>,
    pub recent: Recent,
}

impl Files {
    /// The files of `worktree`, with what is remembered of them.
    pub fn with(worktree: &str, kept: Kept) -> Files {
        let mut files = Files::new(worktree, kept.open);
        files.find.set_recent(&kept.recent);
        files.recent = kept.recent;
        files
    }

    /// What is to be remembered now.
    pub fn kept(&self) -> Kept {
        Kept {
            open: self.tree.open().map(str::to_owned).collect(),
            recent: self.recent.clone(),
        }
    }

    /// Whether that is still `kept`.
    pub fn keeps(&self, kept: &Kept) -> bool {
        let open = self.tree.open().eq(kept.open.iter().map(String::as_str));
        open && self.recent == kept.recent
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

    /// Folds the changed file `id`, or opens it.
    pub fn turn_fold(&mut self, id: &ChangeId) {
        if let Some(at) = self.changes.blocks.iter().position(|block| block.id() == Some(id)) {
            self.changes.turn_fold(at);
            self.pump();
        }
    }
}

#[cfg(test)]
#[path = "kept_tests.rs"]
mod tests;
