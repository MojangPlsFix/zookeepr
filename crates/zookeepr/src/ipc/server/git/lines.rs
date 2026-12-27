//! The line counts of a worktree's status (`+13 −6`): only for the worktrees of a project a focused app has in view,
//! only those git's status found changed, and not where the status was found slow.

use std::time::Instant;

use zookeepr_proto::model::{GitStatus, ProjectKind};

use super::{Git, Shared};
use crate::changes;
use crate::git::script::STEP_TIMEOUT;
use crate::git::view::View;

/// Whether the lines of a worktree with `status` are counted, and if so, its new files too.
fn counts(status: &GitStatus) -> Option<bool> {
    // Without the untracked count the project is a slow one.
    let new = status.untracked?;
    (status.staged > 0 || status.unstaged > 0 || status.conflicted > 0 || new > 0).then_some(new > 0)
}

impl Git {
    /// Fills [`GitStatus::lines`] of the statuses a refresh of the project at `root` found. git runs here: no model
    /// lock may be held.
    pub(super) fn count_lines(&self, shared: &Shared, root: &str, statuses: &mut [(String, Option<GitStatus>)]) {
        let viewed = shared.hub.focused();
        let in_view = shared.projects.lock().as_ref().is_some_and(|model| {
            model.workspace().projects.iter().any(|project| {
                project.kind == ProjectKind::Git
                    && project.root.as_str() == root
                    && viewed
                        .iter()
                        .any(|(_, selected)| selected.as_ref() == Some(&project.id))
            })
        });
        if !in_view {
            return;
        }
        for (path, status) in statuses {
            let Some(status) = status else { continue };
            let Some(new_files) = counts(status) else {
                continue;
            };
            let view = View {
                run: &*self.run,
                root: path,
                until: Instant::now() + STEP_TIMEOUT,
            };
            match changes::total(&view, new_files) {
                Ok(lines) => status.lines = Some(lines),
                Err(err) => tracing::debug!(worktree = %path, error = %err.message, "cannot count the changed lines"),
            }
        }
    }
}
