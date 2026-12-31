//! The line count of a worktree's status (`+13 −6`, [`GitStatus::lines`]), the number `changes.list` against the last commit adds
//! up to. Counted while a window is focused, kept while one is visible: at once for the dirty worktree the user has selected in it, and
//! for the other dirty ones one after another in what [`Others`] leaves them of a core. The status is published first; the
//! count follows on a thread of its own, one per worktree at a time. A project whose count took too long keeps the number it got and is
//! left alone for a pause ([`retry_after`]), as a slow status scan stops listing untracked files for one.

mod others;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::ids::WorktreeId;
use zookeepr_proto::model::{GitStatus, LineCount, ProjectKind, worktree_id};

use super::{Git, Shared, lock};
use crate::changes;
use crate::git::Runner;
use crate::git::refresh::{SLOW_STATUS, retry_after};
use crate::git::view::View;
use crate::ipc::clock::DaemonClock;
use others::{Next, Others};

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
    /// The worktree paths whose number, if they have one, is from before their last change: nothing has begun to count them
    /// since.
    outdated: HashSet<String>,
    others: Others,
    stopped: bool,
}

/// A worktree to count: of the project at `root`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Dirty {
    pub(super) root: String,
    pub(super) id: WorktreeId,
    pub(super) path: String,
}

/// What a counting thread works with.
struct Counter {
    run: Runner,
    clock: Arc<DaemonClock>,
    counting: Arc<Mutex<Counting>>,
    shared: Weak<Shared>,
}

impl Counter {
    /// Counts `of`, once more for what came meanwhile; returns how long git worked. Not begun when it is counted already
    /// or its project is a slow one.
    fn count(&self, of: &Dirty) -> Duration {
        let mut worked = Duration::ZERO;
        loop {
            let started = self.clock.mono_ms();
            let view = View {
                run: &*self.run,
                root: &of.path,
                until: Instant::now() + LIMIT,
            };
            let lines = changes::total(&view)
                .inspect_err(|err| tracing::debug!(worktree = %of.path, error = %err.message, "cannot count lines"))
                .ok()
                .flatten();
            let now = self.clock.mono_ms();
            let took = Duration::from_millis(now.saturating_sub(started));
            worked += took;
            lock(&self.counting).ended(&of.root, took, now);
            if let Some(shared) = self.shared.upgrade() {
                shared.git.set_lines(&shared, &of.id, lines);
            }
            if !lock(&self.counting).again(&of.root, &of.path, self.clock.mono_ms()) {
                return worked;
            }
        }
    }

    /// Counts the waiting ones until none is left or no window is focused.
    fn count_others(&self) {
        loop {
            let focused = |shared: Arc<Shared>| shared.hub.any_view(|view| view.visible && view.focused);
            let watched = self.shared.upgrade().is_some_and(focused);
            let now = self.clock.mono_ms();
            let next = {
                let mut counting = lock(&self.counting);
                let watched = watched && !counting.stopped;
                let next = counting.others.next(watched, now);
                match next {
                    Next::Count(of) if !counting.begin(&of.root, &of.path, now) => continue,
                    next => next,
                }
            };
            match next {
                Next::Count(of) => {
                    let worked = self.count(&of);
                    lock(&self.counting)
                        .others
                        .counted(&of.path, worked, self.clock.mono_ms());
                }
                Next::Wait(time) => thread::sleep(time),
                Next::Done => return,
            }
        }
    }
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
        self.outdated.remove(path);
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

    /// Those of the `dirty` worktrees, each with whether it has a number, that are to be counted. The others need no count
    /// any more.
    fn uncounted(&mut self, dirty: Vec<(Dirty, bool)>) -> Vec<Dirty> {
        self.outdated
            .retain(|path| dirty.iter().any(|(of, _)| of.path == *path));
        let missing = dirty.into_iter();
        let missing = missing.filter(|(of, counted)| !counted || self.outdated.contains(&of.path));
        missing.map(|(of, _)| of).collect()
    }

    /// Whether the worktree at `path` is counted once more, for what was asked meanwhile.
    fn again(&mut self, root: &str, path: &str, now: u64) -> bool {
        let again = !self.stopped && !self.paused(root, now) && self.running.get(path) == Some(&true);
        if again {
            self.outdated.remove(path);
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
    fn counter(&self) -> Option<Counter> {
        let shared = self.shared.get()?.clone();
        Some(Counter {
            run: self.runner(),
            clock: Arc::clone(&shared.upgrade()?.clock),
            counting: Arc::clone(&self.counting),
            shared,
        })
    }

    /// Counts a selected worktree in the background and puts the number into its status.
    fn count_lines(&self, of: Dirty) {
        let Some(counter) = self.counter() else { return };
        if !lock(&self.counting).begin(&of.root, &of.path, counter.clock.mono_ms()) {
            return;
        }
        let path = of.path.clone();
        let spawned = thread::Builder::new()
            .name("git-lines".into())
            .spawn(move || counter.count(&of));
        if let Err(err) = spawned {
            tracing::warn!(%err, "cannot start counting lines");
            lock(&self.counting).running.remove(&path);
        }
    }

    /// What was counted of the dirty worktrees `of` is no longer what they have: they are counted now or, when nobody looks,
    /// once somebody does ([`Git::count_missing`]).
    pub(super) fn outdate(&self, of: &[Dirty]) {
        let paths = of.iter().map(|dirty| dirty.path.clone());
        lock(&self.counting).outdated.extend(paths);
    }

    /// Counts the dirty worktrees `of` in the background: those selected in a focused window now, the others in their turn.
    pub(super) fn count(&self, shared: &Shared, of: Vec<Dirty>) {
        let selected = shared.hub.focused_worktrees();
        let mut waiting = false;
        for dirty in of {
            if selected.contains(&dirty.id) {
                self.count_lines(dirty);
            } else {
                waiting = true;
                lock(&self.counting).others.add(dirty);
            }
        }
        if !waiting || !lock(&self.counting).others.start() {
            return;
        }
        let Some(counter) = self.counter() else { return };
        let spawned = thread::Builder::new()
            .name("git-lines-others".into())
            .spawn(move || counter.count_others());
        if let Err(err) = spawned {
            tracing::warn!(%err, "cannot start counting lines");
            lock(&self.counting).others.stop();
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

    /// Counts the dirty worktrees that have no count yet or an outdated one, once a window is focused: the user came back or chose
    /// another one, which no refresh follows by itself.
    pub(super) fn count_missing(&self, shared: &Shared) {
        if !shared.hub.any_view(|view| view.visible && view.focused) {
            return;
        }
        let missing: Vec<Dirty> = {
            let guard = shared.projects.lock();
            let Some(model) = guard.as_ref() else { return };
            let workspace = model.workspace();
            let of_git = workspace.projects.iter().filter(|p| p.kind == ProjectKind::Git);
            let shown = of_git.flat_map(|project| {
                let shown = project.worktrees.iter().filter(|worktree| !worktree.hidden);
                shown.map(move |worktree| Dirty {
                    root: project.root.as_str().to_owned(),
                    id: worktree_id(&workspace.env, &worktree.path),
                    path: worktree.path.as_str().to_owned(),
                })
            });
            let dirty: Vec<(Dirty, bool)> = shown
                .filter_map(|of| {
                    let status = workspace.worktree_status(of.id.as_str())?;
                    let counted = status.lines.is_some();
                    dirty(status).then_some((of, counted))
                })
                .collect();
            lock(&self.counting).uncounted(dirty)
        };
        self.count(shared, missing);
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

    /// The window lost the focus before a changed worktree had its turn, or its project was left alone: the number it
    /// has is from before, so it is counted when somebody looks again, and once.
    #[test]
    fn a_number_from_before_a_change_is_counted_anew() {
        let mut counting = Counting::default();
        let dirty = |path: &str| Dirty {
            root: "/p".to_owned(),
            id: worktree_id(
                &zookeepr_proto::model::EnvId::Native,
                &zookeepr_proto::model::EnvPath(path.to_owned()),
            ),
            path: path.to_owned(),
        };
        let all = || vec![(dirty("/p/new"), false), (dirty("/p/a"), true), (dirty("/p/b"), true)];
        assert_eq!(counting.uncounted(all()), [dirty("/p/new")]);
        counting.outdated.insert("/p/a".to_owned());
        counting.others.add(dirty("/p/a"));
        assert_eq!(counting.others.next(false, 0), Next::Done, "nobody looks");
        assert_eq!(counting.uncounted(all()), [dirty("/p/new"), dirty("/p/a")]);
        assert!(counting.begin("/p", "/p/a", 0));
        assert_eq!(counting.uncounted(all()), [dirty("/p/new")]);
        // It changed while it was counted, and that took too long to be done again now.
        counting.outdated.insert("/p/a".to_owned());
        assert!(!counting.begin("/p", "/p/a", 0));
        counting.ended("/p", SLOW_STATUS * 2, 0);
        assert!(!counting.again("/p", "/p/a", 0));
        assert_eq!(counting.uncounted(all()), [dirty("/p/new"), dirty("/p/a")]);
        assert_eq!(counting.uncounted(vec![]), []);
        assert_eq!(counting.uncounted(all()), [dirty("/p/new")], "it was clean since");
    }
}
