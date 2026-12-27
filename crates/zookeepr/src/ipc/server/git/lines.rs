//! The line count of a worktree's status (`+13 −6`, [`GitStatus::lines`]): counted only for the dirty worktree the user
//! has selected in a focused window and kept while that window is visible, the number `changes.list` against the last commit adds up to. The status is published
//! first; the count follows on a thread of its own, one per worktree at a time. A project whose count took too long is
//! not counted again while this daemon runs, as a slow status scan stops listing untracked files.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::ids::WorktreeId;
use zookeepr_proto::model::{GitStatus, LineCount, ProjectKind};

use super::{Git, Shared, lock};
use crate::changes;
use crate::git::refresh::SLOW_STATUS;
use crate::git::view::View;

/// No git of a count runs past this.
const LIMIT: Duration = Duration::from_secs(4);

/// The counts in flight and the projects too slow to count.
#[derive(Default)]
pub(super) struct Counting {
    /// Worktree paths being counted; `true` once asked again meanwhile.
    running: HashMap<String, bool>,
    /// Roots of the projects a count was too slow for.
    slow: HashSet<String>,
    stopped: bool,
}

impl Counting {
    pub(super) fn stop(&mut self) {
        self.stopped = true;
    }

    /// Whether a count of the worktree at `path` of the project at `root` is to be started now.
    fn begin(&mut self, root: &str, path: &str) -> bool {
        if self.stopped || self.slow.contains(root) {
            return false;
        }
        if let Some(again) = self.running.get_mut(path) {
            *again = true;
            return false;
        }
        self.running.insert(path.to_owned(), false);
        true
    }

    /// A count that took `took` ended: whether its number is good.
    fn ended(&mut self, root: &str, took: Duration) -> bool {
        let good = took <= SLOW_STATUS;
        if !good {
            self.slow.insert(root.to_owned());
        }
        good
    }

    /// Whether the worktree at `path` is counted once more, for what was asked meanwhile.
    fn again(&mut self, root: &str, path: &str) -> bool {
        let again = !self.stopped && !self.slow.contains(root) && self.running.get(path) == Some(&true);
        if again {
            self.running.insert(path.to_owned(), false);
        } else {
            self.running.remove(path);
        }
        again
    }
}

/// Whether a worktree with `status` has lines to count. Without the untracked count its project is a slow one.
pub(super) fn dirty(status: &GitStatus) -> bool {
    status
        .untracked
        .is_some_and(|new| new > 0 || status.staged > 0 || status.unstaged > 0 || status.conflicted > 0)
}

impl Git {
    /// Whether the project at `root` is still counted.
    pub(super) fn counts_lines(&self, root: &str) -> bool {
        !lock(&self.counting).slow.contains(root)
    }

    /// Counts the worktree `id` at `path` of the project at `root` in the background and puts the number into its status.
    pub(super) fn count_lines(&self, root: &str, id: WorktreeId, path: String) {
        let Some(weak) = self.shared.get().cloned() else { return };
        if !lock(&self.counting).begin(root, &path) {
            return;
        }
        let (run, counting, root) = (Arc::clone(&self.run), Arc::clone(&self.counting), root.to_owned());
        let at = path.clone();
        let spawned = thread::Builder::new().name("git-lines".into()).spawn(move || {
            loop {
                let started = Instant::now();
                let view = View {
                    run: &*run,
                    root: &at,
                    until: started + LIMIT,
                };
                let lines = changes::total(&view)
                    .inspect_err(|err| tracing::debug!(worktree = %at, error = %err.message, "cannot count lines"))
                    .ok();
                // One that took too long shows no number: the next would be as slow.
                let good = lock(&counting).ended(&root, started.elapsed());
                if let Some(shared) = weak.upgrade() {
                    shared.git.set_lines(&shared, &id, lines.filter(|_| good));
                }
                if !lock(&counting).again(&root, &at) {
                    return;
                }
            }
        });
        if let Err(err) = spawned {
            tracing::warn!(%err, "cannot start counting lines");
            lock(&self.counting).running.remove(&path);
        }
    }

    /// Puts `lines` into the status worktree `id` has now; a clean one keeps none.
    fn set_lines(&self, shared: &Shared, id: &WorktreeId, lines: Option<LineCount>) {
        let mut guard = shared.projects.lock();
        let Some(model) = guard.as_mut() else { return };
        let Some(mut status) = model.workspace().worktree_status(id.as_str()).cloned() else {
            return;
        };
        status.lines = lines.filter(|_| dirty(&status));
        if let Ok(done) = model.set_worktree_status(id.as_str(), Some(status)) {
            shared.projects.publish(&done.events);
        }
    }

    /// Counts the selected worktrees that are dirty and have no count yet: the user chose another one, which no refresh
    /// follows by itself.
    pub(super) fn count_selected(&self, shared: &Shared) {
        let selected = shared.hub.focused_worktrees();
        let wanted: Vec<(String, WorktreeId, String)> = {
            let guard = shared.projects.lock();
            let Some(model) = guard.as_ref() else { return };
            let workspace = model.workspace();
            selected
                .into_iter()
                .filter(|id| {
                    model
                        .workspace()
                        .worktree_status(id.as_str())
                        .is_some_and(|status| dirty(status) && status.lines.is_none())
                })
                .filter_map(|id| {
                    let (project, worktree) = workspace.resolve_worktree(id.as_str()).ok()?;
                    let project = &workspace.projects[project];
                    (project.kind == ProjectKind::Git).then(|| {
                        let path = project.worktrees[worktree].path.as_str().to_owned();
                        (project.root.as_str().to_owned(), id, path)
                    })
                })
                .collect()
        };
        for (root, id, path) in wanted {
            self.count_lines(&root, id, path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One count of a worktree at a time, once more for what came meanwhile, and none after a slow one.
    #[test]
    fn a_slow_project_is_counted_no_more() {
        let mut counting = Counting::default();
        assert!(counting.begin("/p", "/p/w"));
        assert!(!counting.begin("/p", "/p/w"), "already at it");
        assert!(counting.again("/p", "/p/w"));
        assert!(!counting.again("/p", "/p/w"), "nothing came meanwhile");
        assert!(counting.begin("/p", "/p/w"));
        assert!(!counting.begin("/p", "/p/w"));
        assert!(!counting.ended("/p", SLOW_STATUS + Duration::from_millis(1)));
        assert!(!counting.again("/p", "/p/w"), "also not for what came meanwhile");
        assert!(!counting.begin("/p", "/p/other"));
        assert!(counting.begin("/q", "/q"));
        assert!(counting.ended("/q", SLOW_STATUS));
        counting.stop();
        assert!(!counting.begin("/r", "/r"));
    }
}
