//! The line count of a worktree's status (`+13 −6`, [`GitStatus::lines`]): counted only for the dirty worktree the user
//! has selected in a focused window and kept while that window is visible, the number `changes.list` against the last commit adds up to. The status is published
//! first; the count follows on a thread of its own, one per worktree at a time. A project whose count took too long keeps
//! the number it got and is left alone for a pause ([`retry_after`]), as a slow status scan stops listing untracked files for one.

use std::collections::HashMap;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::ids::WorktreeId;
use zookeepr_proto::model::{GitStatus, LineCount, ProjectKind};

use super::{Git, Shared, lock};
use crate::changes;
use crate::git::refresh::{SLOW_STATUS, retry_after};
use crate::git::view::View;

/// No git of a count runs past this.
const LIMIT: Duration = Duration::from_secs(4);

fn ms(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

/// The counts in flight and the projects too slow to count.
#[derive(Default)]
pub(super) struct Counting {
    /// Worktree paths being counted; `true` once asked again meanwhile.
    running: HashMap<String, bool>,
    /// By project root: until when, in ms of the core's clock, it is not counted, after a count of it took too long.
    slow: HashMap<String, u64>,
    stopped: bool,
}

impl Counting {
    pub(super) fn stop(&mut self) {
        self.stopped = true;
    }

    fn paused(&self, root: &str, now: u64) -> bool {
        self.slow.get(root).is_some_and(|&until| now < until)
    }

    /// Whether a count of the worktree at `path` of the project at `root` is to be started now.
    fn begin(&mut self, root: &str, path: &str, now: u64) -> bool {
        if self.stopped || self.paused(root, now) {
            return false;
        }
        if let Some(again) = self.running.get_mut(path) {
            *again = true;
            return false;
        }
        self.running.insert(path.to_owned(), false);
        true
    }

    /// A count that took `took` ended.
    fn ended(&mut self, root: &str, took: Duration, now: u64) {
        if took <= SLOW_STATUS {
            self.slow.remove(root);
        } else {
            self.slow.insert(root.to_owned(), now + ms(retry_after(took)));
        }
    }

    /// Whether the worktree at `path` is counted once more, for what was asked meanwhile.
    fn again(&mut self, root: &str, path: &str, now: u64) -> bool {
        let again = !self.stopped && !self.paused(root, now) && self.running.get(path) == Some(&true);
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
    status.untracked.is_some() && changed(status)
}

/// Whether a worktree with `status` surely has changes, so that a count it had stays: also while its project is a slow one,
/// whose untracked files are not known.
pub(super) fn changed(status: &GitStatus) -> bool {
    status.untracked.unwrap_or(0) + status.staged + status.unstaged + status.conflicted > 0
}

impl Git {
    /// Counts the worktree `id` at `path` of the project at `root` in the background and puts the number into its status.
    pub(super) fn count_lines(&self, root: &str, id: WorktreeId, path: String) {
        let Some(weak) = self.shared.get().cloned() else { return };
        let Some(clock) = weak.upgrade().map(|shared| Arc::clone(&shared.clock)) else {
            return;
        };
        if !lock(&self.counting).begin(root, &path, clock.mono_ms()) {
            return;
        }
        let (run, counting, root) = (Arc::clone(&self.run), Arc::clone(&self.counting), root.to_owned());
        let at = path.clone();
        let spawned = thread::Builder::new().name("git-lines".into()).spawn(move || {
            loop {
                let started = clock.mono_ms();
                let view = View {
                    run: &*run,
                    root: &at,
                    until: Instant::now() + LIMIT,
                };
                let lines = changes::total(&view)
                    .inspect_err(|err| tracing::debug!(worktree = %at, error = %err.message, "cannot count lines"))
                    .ok()
                    .flatten();
                let now = clock.mono_ms();
                lock(&counting).ended(&root, Duration::from_millis(now.saturating_sub(started)), now);
                if let Some(shared) = weak.upgrade() {
                    shared.git.set_lines(&shared, &id, lines);
                }
                if !lock(&counting).again(&root, &at, clock.mono_ms()) {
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
        status.lines = lines.filter(|_| changed(&status));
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

    /// One count of a worktree at a time, once more for what came meanwhile, and none for a while after a slow one.
    #[test]
    fn a_slow_project_is_left_alone_for_a_pause() {
        let mut counting = Counting::default();
        let now = 1_000;
        assert!(counting.begin("/p", "/p/w", now));
        assert!(!counting.begin("/p", "/p/w", now), "already at it");
        assert!(counting.again("/p", "/p/w", now));
        assert!(!counting.again("/p", "/p/w", now), "nothing came meanwhile");
        assert!(counting.begin("/p", "/p/w", now));
        assert!(!counting.begin("/p", "/p/w", now));
        let took = SLOW_STATUS + Duration::from_millis(100);
        counting.ended("/p", took, now);
        assert!(!counting.again("/p", "/p/w", now), "also not for what came meanwhile");
        let later = now + ms(retry_after(took));
        assert!(!counting.begin("/p", "/p/other", later - 1));
        assert!(counting.begin("/q", "/q", now));
        counting.ended("/q", SLOW_STATUS, now);
        assert!(counting.begin("/p", "/p/w", later), "tried again");
        counting.ended("/p", SLOW_STATUS, later);
        assert!(!counting.paused("/p", now), "one quick count ends the pause");
        counting.stop();
        assert!(!counting.begin("/r", "/r", now));
    }
}
