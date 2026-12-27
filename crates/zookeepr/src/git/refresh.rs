//! Status refresh decisions (M2.G4; PLAN "Git command table" G5, "Refresh policy"): single flight per project with
//! one pending rerun that absorbs every trigger arriving meanwhile, the per-project `-uno` downgrade after a G5
//! slower than [`SLOW_STATUS`] (for a pause, [`retry_after`]), and which worktrees get a G5. [`Triggers`]
//! (M2.G5, D36) decides when the event, focus and fallback triggers refresh what.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

use super::porcelain::{Batch, Worktree};
use super::script::Untracked;

/// A G5 slower than this switches its project to `--untracked-files=no`.
pub const SLOW_STATUS: Duration = Duration::from_millis(1500);

/// What a refresh covers. The Linux/WSL batch always covers every worktree; the per-command path (Windows) runs
/// G5 only for the worktrees named here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Project,
    Worktrees(BTreeSet<String>),
}

impl Scope {
    /// One worktree, by the path git lists for it.
    #[must_use]
    pub fn worktree(path: impl Into<String>) -> Self {
        Self::Worktrees(BTreeSet::from([path.into()]))
    }

    /// The smallest scope covering both.
    #[must_use]
    pub fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Worktrees(mut a), Self::Worktrees(b)) => {
                a.extend(b);
                Self::Worktrees(a)
            }
            _ => Self::Project,
        }
    }
}

/// How long a project is left alone after something of it took `took`, more than [`SLOW_STATUS`]: a busy minute passes,
/// a project that is slow by itself is rarely tried.
#[must_use]
pub fn retry_after(took: Duration) -> Duration {
    took.saturating_mul(20)
        .clamp(Duration::from_secs(30), Duration::from_secs(600))
}

/// A refresh result: the parsed sections (a `None` section keeps the previous value) and the untracked mode used
/// (`No`: untracked counts are unknown, not zero).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub batch: Batch,
    pub untracked: Untracked,
}

/// A refresh to run now, and everyone waiting for its outcome.
#[derive(Debug)]
pub struct Run<W> {
    pub scope: Scope,
    pub untracked: Untracked,
    /// Worktrees the last successful listing had; sizes the batch timeout.
    pub known: usize,
    pub waiters: Vec<W>,
}

/// What a finished refresh measured.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    /// The slowest G5 of the run.
    pub slowest_status: Option<Duration>,
    /// Worktrees listed, when the listing succeeded.
    pub listed: Option<usize>,
}

impl Report {
    /// Report of an outcome and the G5 durations it took.
    #[must_use]
    pub fn of(batch: &Batch, status_times: &[Duration]) -> Self {
        Self {
            slowest_status: status_times.iter().copied().max(),
            listed: batch.worktrees.as_ref().map(Vec::len),
        }
    }
}

#[derive(Debug, Default)]
struct Project {
    /// Until when G5 leaves the untracked files out.
    slow_until: Option<Instant>,
    known: usize,
}

/// Single-flight state over project roots. `W` is whatever a waiter needs to receive the outcome.
#[derive(Debug)]
pub struct Flights<W> {
    /// Projects in flight, each with the rerun queued behind it.
    flights: HashMap<String, Option<(Scope, Vec<W>)>>,
    projects: HashMap<String, Project>,
}

impl<W> Default for Flights<W> {
    fn default() -> Self {
        Self {
            flights: HashMap::new(),
            projects: HashMap::new(),
        }
    }
}

impl<W> Flights<W> {
    /// A refresh of `root` was asked for. Returns the run to start, or `None` when one is in flight: the request
    /// then joins the single pending rerun.
    pub fn request(&mut self, root: &str, scope: Scope, waiter: W, now: Instant) -> Option<Run<W>> {
        if let Some(pending) = self.flights.get_mut(root) {
            let (scope, mut waiters) = match pending.take() {
                Some((queued, waiters)) => (queued.merge(scope), waiters),
                None => (scope, Vec::new()),
            };
            waiters.push(waiter);
            *pending = Some((scope, waiters));
            return None;
        }
        self.flights.insert(root.to_owned(), None);
        Some(self.run(root, scope, vec![waiter], now))
    }

    /// The run of `root` finished. Returns the pending rerun to start, if any; otherwise the project is idle.
    pub fn finish(&mut self, root: &str, report: Report, now: Instant) -> Option<Run<W>> {
        let project = self.projects.entry(root.to_owned()).or_default();
        // A quick run without the untracked files says nothing: the pause runs out by itself.
        if let Some(took) = report.slowest_status.filter(|&took| took > SLOW_STATUS) {
            project.slow_until = Some(now + retry_after(took));
        }
        if let Some(n) = report.listed {
            project.known = n;
        }
        let pending = self.flights.get_mut(root)?.take();
        let Some((scope, waiters)) = pending else {
            self.flights.remove(root);
            return None;
        };
        Some(self.run(root, scope, waiters, now))
    }

    /// `true` while a refresh of `root` runs.
    #[must_use]
    pub fn in_flight(&self, root: &str) -> bool {
        self.flights.contains_key(root)
    }

    /// The untracked mode G5 uses for `root`.
    #[must_use]
    pub fn untracked(&self, root: &str, now: Instant) -> Untracked {
        if self
            .projects
            .get(root)
            .and_then(|p| p.slow_until)
            .is_some_and(|until| now < until)
        {
            Untracked::No
        } else {
            Untracked::Normal
        }
    }

    fn run(&self, root: &str, scope: Scope, waiters: Vec<W>, now: Instant) -> Run<W> {
        let known = self.projects.get(root).map_or(0, |p| p.known);
        Run {
            scope,
            untracked: self.untracked(root, now),
            known,
            waiters,
        }
    }
}

/// `true` when a listed worktree can have a status: not bare, not prunable (its directory is gone).
#[must_use]
pub fn wants_status(w: &Worktree) -> bool {
    !w.bare && w.prunable.is_none()
}

/// Worktrees the per-command path runs G5 in: every listed one that can have a status for the whole project
/// (none when the listing failed), else exactly the triggered ones.
#[must_use]
pub fn status_targets(scope: &Scope, listed: Option<&[Worktree]>) -> Vec<String> {
    match scope {
        Scope::Project => listed
            .unwrap_or_default()
            .iter()
            .filter(|w| wants_status(w))
            .map(|w| w.path.clone())
            .collect(),
        Scope::Worktrees(set) => set.iter().cloned().collect(),
    }
}

/// Debounce of the event triggers (OSC 133 D, OSC 7, agent state), counted from the first event of a burst.
pub const DEBOUNCE_MS: u64 = 300;
/// Focus refreshes of one project are at least this far apart.
pub const FOCUS_GAP_MS: u64 = 5_000;
/// Period of the fallback refresh of the project a focused window shows.
pub const FALLBACK_MS: u64 = 60_000;

/// The windows the user may be at: per app connection whose window is visible and focused, the root of its selected project
/// when that is a git project. Two computers on one core have one each.
pub type Focus = BTreeMap<u64, Option<String>>;

/// Refreshes to start now: project roots with their scopes, one entry per root.
pub type Due = Vec<(String, Scope)>;

fn add(due: &mut Due, root: &str, scope: Scope) {
    match due.iter_mut().find(|(r, _)| r == root) {
        Some((_, queued)) => *queued = std::mem::replace(queued, Scope::Project).merge(scope),
        None => due.push((root.to_owned(), scope)),
    }
}

fn hold(map: &mut BTreeMap<String, Scope>, root: &str, scope: Scope) {
    let merged = match map.remove(root) {
        Some(old) => old.merge(scope),
        None => scope,
    };
    map.insert(root.to_owned(), merged);
}

/// The refresh triggers over one millisecond clock (D36, PLAN "Refresh policy", R5). While a window is focused, an event
/// refreshes its scope [`DEBOUNCE_MS`] after the first event of its project's burst; a window that gains the focus, or
/// selects another project while focused, refreshes its project unless that had a focus refresh less than
/// [`FOCUS_GAP_MS`] ago, and the project is refreshed every [`FALLBACK_MS`] after that. With no focused window, events only mark their scope stale, and the stale set is refreshed in one pass on
/// the next focus; nothing else runs. Explicit requests and mutations bypass the triggers.
#[derive(Debug, Default)]
pub struct Triggers {
    focus: Focus,
    focus_refreshed: HashMap<String, u64>,
    /// When each project of `focus` has its next fallback refresh.
    fallback_at: BTreeMap<String, u64>,
    debounced: BTreeMap<String, (Scope, u64)>,
    stale: BTreeMap<String, Scope>,
}

impl Triggers {
    /// An event (OSC 133 D, OSC 7, agent state) asks for `scope` of the project at `root`.
    pub fn event(&mut self, now: u64, root: &str, scope: Scope) {
        if self.focus.is_empty() {
            hold(&mut self.stale, root, scope);
            return;
        }
        match self.debounced.get_mut(root) {
            Some((queued, _)) => *queued = std::mem::replace(queued, Scope::Project).merge(scope),
            None => {
                self.debounced
                    .insert(root.to_owned(), (scope, now.saturating_add(DEBOUNCE_MS)));
            }
        }
    }

    /// The focused windows are now `focus`. Returns what to refresh now.
    pub fn view(&mut self, now: u64, focus: Focus) -> Due {
        let was = std::mem::replace(&mut self.focus, focus);
        let mut due = Due::new();
        if self.focus.is_empty() {
            self.fallback_at.clear();
            for (root, (scope, _)) in std::mem::take(&mut self.debounced) {
                hold(&mut self.stale, &root, scope);
            }
            return due;
        }
        if was.is_empty() {
            for (root, scope) in std::mem::take(&mut self.stale) {
                add(&mut due, &root, scope);
            }
        }
        for (app, selected) in &self.focus {
            let Some(root) = selected.as_ref().filter(|_| was.get(app) != Some(selected)) else {
                continue;
            };
            self.fallback_at.insert(root.clone(), now.saturating_add(FALLBACK_MS));
            let last = self.focus_refreshed.get(root);
            if last.is_none_or(|&at| now.saturating_sub(at) >= FOCUS_GAP_MS) {
                self.focus_refreshed.insert(root.clone(), now);
                add(&mut due, root, Scope::Project);
            }
        }
        let focus = &self.focus;
        self.fallback_at
            .retain(|root, _| focus.values().flatten().any(|shown| shown == root));
        due
    }

    /// The refreshes due at `now`: debounced events and the fallback.
    pub fn due(&mut self, now: u64) -> Due {
        let mut due = Due::new();
        self.debounced.retain(|root, (scope, at)| {
            if *at > now {
                return true;
            }
            add(&mut due, root, scope.clone());
            false
        });
        for (root, at) in self.fallback_at.iter_mut().filter(|(_, at)| **at <= now) {
            let periods = (now - *at) / FALLBACK_MS + 1;
            *at = at.saturating_add(periods.saturating_mul(FALLBACK_MS));
            add(&mut due, root, Scope::Project);
        }
        due
    }

    /// When [`Triggers::due`] next has something; `None` leaves the timer unarmed.
    #[must_use]
    pub fn deadline(&self) -> Option<u64> {
        let events = self.debounced.values().map(|(_, at)| *at);
        events.chain(self.fallback_at.values().copied()).min()
    }

    /// The focused windows the triggers act on.
    #[must_use]
    pub fn focus(&self) -> &Focus {
        &self.focus
    }

    /// The project at `root` was removed: nothing more is refreshed for it.
    pub fn forget(&mut self, root: &str) {
        self.debounced.remove(root);
        self.stale.remove(root);
        self.focus_refreshed.remove(root);
        self.fallback_at.remove(root);
        for selected in self.focus.values_mut() {
            selected.take_if(|shown| shown == root);
        }
    }
}

/// Matches a batch's status sections to its listing. Sections for unlisted paths are dropped (a path the script
/// split, such as one containing a newline); returned are the listed worktrees that can have a status but got no
/// section, for a direct G5. Without a listing nothing changes.
pub fn reconcile(batch: &mut Batch) -> Vec<String> {
    let Some(listed) = &batch.worktrees else {
        return Vec::new();
    };
    batch.status.retain(|(p, _)| listed.iter().any(|w| &w.path == p));
    listed
        .iter()
        .filter(|w| wants_status(w) && !batch.status.iter().any(|(p, _)| p == &w.path))
        .map(|w| w.path.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn slow(d: Duration) -> Report {
        Report {
            slowest_status: Some(d),
            listed: None,
        }
    }

    /// Runs one refresh of `root` to completion with the given G5 duration; returns the mode it used.
    #[test]
    fn slow_status_downgrades_to_uno() {
        let mut f = Flights::default();
        let start = Instant::now();
        let run = |f: &mut Flights<u32>, root: &str, took: Duration, at: Duration| {
            let now = start + at;
            let run = f.request(root, Scope::Project, 0, now).unwrap();
            assert!(f.finish(root, slow(took), now).is_none());
            run.untracked
        };
        let s = Duration::from_secs;
        assert_eq!(run(&mut f, "/p", ms(1400), s(0)), Untracked::Normal);
        assert_eq!(run(&mut f, "/p", ms(1500), s(0)), Untracked::Normal);
        assert_eq!(
            f.untracked("/p", start),
            Untracked::Normal,
            "1.4 s and exactly 1.5 s do not switch"
        );
        assert_eq!(run(&mut f, "/p", ms(1600), s(0)), Untracked::Normal);
        // 20 times as long, so 32 s: the quick runs without the untracked files do not end it.
        assert_eq!(run(&mut f, "/p", ms(10), s(1)), Untracked::No);
        assert_eq!(run(&mut f, "/p", ms(10), s(31)), Untracked::No);
        assert_eq!(
            run(&mut f, "/q", ms(10), s(1)),
            Untracked::Normal,
            "project Q is unaffected"
        );
        // Tried again, slow again: a longer pause. Then one quick run, and all is as before.
        assert_eq!(run(&mut f, "/p", s(5), s(32)), Untracked::Normal);
        assert_eq!(run(&mut f, "/p", ms(10), s(131)), Untracked::No);
        assert_eq!(run(&mut f, "/p", ms(10), s(132)), Untracked::Normal);
        assert_eq!(run(&mut f, "/p", ms(10), s(132)), Untracked::Normal);
    }

    #[test]
    fn the_pause_grows_with_the_time_taken_within_its_bounds() {
        assert_eq!(retry_after(ms(1400)), Duration::from_secs(30));
        assert_eq!(retry_after(ms(1600)), Duration::from_secs(32));
        assert_eq!(retry_after(Duration::from_secs(10)), Duration::from_secs(200));
        assert_eq!(retry_after(Duration::from_secs(60)), Duration::from_secs(600));
    }

    #[test]
    fn single_flight_with_one_pending_rerun() {
        let mut f = Flights::default();
        let first = f.request("/p", Scope::worktree("/p/a"), 1, Instant::now()).unwrap();
        assert_eq!((first.scope, first.waiters), (Scope::worktree("/p/a"), vec![1]));
        assert!(f.in_flight("/p"));
        assert!(f.request("/p", Scope::worktree("/p/b"), 2, Instant::now()).is_none());
        assert!(f.request("/p", Scope::worktree("/p/a"), 3, Instant::now()).is_none());
        assert!(f.request("/p", Scope::worktree("/p/c"), 4, Instant::now()).is_none());
        let q = f.request("/q", Scope::Project, 9, Instant::now()).unwrap();
        assert_eq!(q.waiters, [9], "another project runs in parallel");
        let rerun = f.finish("/p", Report::default(), Instant::now()).unwrap();
        let want: BTreeSet<String> = ["/p/a", "/p/b", "/p/c"].map(String::from).into();
        assert_eq!((rerun.scope, rerun.waiters), (Scope::Worktrees(want), vec![2, 3, 4]));
        assert!(f.in_flight("/p"), "the rerun is the new flight");
        assert!(f.request("/p", Scope::Project, 5, Instant::now()).is_none());
        let again = f.finish("/p", Report::default(), Instant::now()).unwrap();
        assert_eq!((again.scope, again.waiters), (Scope::Project, vec![5]));
        assert!(f.finish("/p", Report::default(), Instant::now()).is_none());
        assert!(!f.in_flight("/p") && f.in_flight("/q"));
        assert!(
            f.request("/p", Scope::Project, 6, Instant::now()).is_some(),
            "idle again: starts at once"
        );
    }

    #[test]
    fn finish_of_an_idle_project_starts_nothing() {
        let mut f = Flights::<u32>::default();
        assert!(f.finish("/p", Report::default(), Instant::now()).is_none());
        assert!(!f.in_flight("/p"));
    }

    #[test]
    fn known_count_follows_successful_listings() {
        let mut f = Flights::default();
        assert_eq!(f.request("/p", Scope::Project, 0, Instant::now()).unwrap().known, 0);
        assert!(f.request("/p", Scope::Project, 1, Instant::now()).is_none());
        let rerun = f
            .finish(
                "/p",
                Report {
                    slowest_status: None,
                    listed: Some(7),
                },
                Instant::now(),
            )
            .unwrap();
        assert_eq!((rerun.known, rerun.untracked), (7, Untracked::Normal));
        assert!(
            f.finish(
                "/p",
                Report {
                    slowest_status: Some(ms(1501)),
                    listed: None
                },
                Instant::now()
            )
            .is_none()
        );
        let next = f.request("/p", Scope::Project, 2, Instant::now()).unwrap();
        assert_eq!(
            (next.known, next.untracked),
            (7, Untracked::No),
            "a failed listing keeps the count"
        );
    }

    fn wt(path: &str) -> Scope {
        Scope::worktree(path)
    }

    fn focused(selected: Option<&str>) -> Focus {
        Focus::from([(1, selected.map(str::to_owned))])
    }

    fn one(root: &str, scope: Scope) -> Due {
        vec![(root.to_owned(), scope)]
    }

    #[test]
    fn trigger_scope_and_debounce() {
        // AC-GIT-14 (unit part).
        let mut t = Triggers::default();
        assert_eq!(
            t.view(0, focused(Some("/p"))),
            one("/p", Scope::Project),
            "focus refreshes the selection"
        );
        assert_eq!(t.deadline(), Some(FALLBACK_MS));

        // One OSC 133 D in worktree A: exactly one refresh of A at t + 300 ms.
        t.event(1_000, "/p", wt("/p/a"));
        assert_eq!(t.deadline(), Some(1_300));
        assert!(t.due(1_299).is_empty());
        assert_eq!(t.due(1_300), one("/p", wt("/p/a")));
        assert!(t.due(1_301).is_empty());
        assert_eq!(t.deadline(), Some(FALLBACK_MS));

        // Five marks within 250 ms: one refresh.
        for n in 0..5 {
            t.event(2_000 + n * 60, "/p", wt("/p/a"));
        }
        assert_eq!(t.deadline(), Some(2_300));
        assert_eq!(t.due(2_300), one("/p", wt("/p/a")));
        assert!(t.due(2_900).is_empty());

        // Worktrees of one project merge; OSC 7 outside every worktree re-lists the project; projects stay apart.
        t.event(3_000, "/p", wt("/p/a"));
        t.event(3_100, "/p", wt("/p/b"));
        t.event(3_150, "/q", wt("/q/c"));
        let ab: BTreeSet<String> = ["/p/a", "/p/b"].map(String::from).into();
        assert_eq!(t.due(3_300), one("/p", Scope::Worktrees(ab)));
        assert_eq!(t.due(3_450), one("/q", wt("/q/c")));
        t.event(4_000, "/p", wt("/p/a"));
        t.event(4_010, "/p", Scope::Project);
        assert_eq!(t.due(4_300), one("/p", Scope::Project));
        t.event(4_400, "/p", Scope::Project);
        t.event(4_410, "/p", wt("/p/a"));
        assert_eq!(t.due(4_700), one("/p", Scope::Project));

        // Focus: a second focus 2 s after the first refreshes nothing, a third 5 s after it refreshes again.
        let mut f = Triggers::default();
        assert_eq!(f.view(10_000, focused(Some("/p"))), one("/p", Scope::Project));
        assert!(f.view(11_000, Focus::default()).is_empty());
        assert!(f.view(12_000, focused(Some("/p"))).is_empty());
        assert!(f.view(13_000, Focus::default()).is_empty());
        assert_eq!(f.view(15_000, focused(Some("/p"))), one("/p", Scope::Project));
        assert!(
            f.view(15_500, focused(Some("/p"))).is_empty(),
            "an unchanged view is no focus"
        );
        // Selecting another project while focused refreshes it, under the same gap.
        assert_eq!(f.view(16_000, focused(Some("/q"))), one("/q", Scope::Project));
        assert!(f.view(17_000, focused(Some("/p"))).is_empty(), "/p had one 2 s ago");
        assert!(f.view(18_000, focused(None)).is_empty());
        assert_eq!(f.deadline(), None, "no selection, no fallback");
        assert_eq!(f.view(21_000, focused(Some("/q"))), one("/q", Scope::Project));
    }

    #[test]
    fn fallback_only_selected_while_focused() {
        // AC-GIT-15 (unit part).
        let mut t = Triggers::default();
        assert_eq!(t.view(0, focused(Some("/p"))), one("/p", Scope::Project));
        for at in [60_000, 120_000, 180_000] {
            assert_eq!(t.deadline(), Some(at));
            assert!(t.due(at - 1).is_empty());
            assert_eq!(t.due(at), one("/p", Scope::Project), "timer at {at}");
        }
        // A late tick runs once and keeps the 60 s grid.
        assert_eq!(t.due(250_000), one("/p", Scope::Project));
        assert_eq!(t.deadline(), Some(300_000));

        // Unfocused: no timer; events only mark stale.
        t.event(260_000, "/p", wt("/p/a"));
        assert!(t.view(261_000, Focus::default()).is_empty());
        assert_eq!(t.deadline(), None, "the pending event and the timer are dropped");
        t.event(300_000, "/p", wt("/p/b"));
        t.event(400_000, "/q", wt("/q/c"));
        assert_eq!(t.deadline(), None);
        assert!(t.due(900_000).is_empty());

        // The next focus refreshes the stale set in one pass, plus the selection.
        let mut due = t.view(900_000, focused(Some("/p")));
        due.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            due,
            vec![("/p".to_owned(), Scope::Project), ("/q".to_owned(), wt("/q/c"))]
        );
        assert!(t.view(900_500, Focus::default()).is_empty());
        let ab: BTreeSet<String> = ["/p/a"].map(String::from).into();
        t.event(901_000, "/p", wt("/p/a"));
        assert_eq!(
            t.view(901_500, focused(Some("/p"))),
            one("/p", Scope::Worktrees(ab)),
            "within the gap only the stale worktree"
        );
        assert_eq!(t.deadline(), Some(961_500));

        // App EOF or `visible:false` (the default view) clears the timer.
        assert!(t.view(902_000, Focus::default()).is_empty());
        assert_eq!(t.deadline(), None);
        assert!(t.due(10_000_000).is_empty());

        // Focused without a selection: nothing is armed and nothing runs.
        let mut idle = Triggers::default();
        assert!(idle.focus().is_empty());
        assert!(idle.view(0, focused(None)).is_empty());
        assert_eq!(idle.focus(), &focused(None));
        assert_eq!(idle.deadline(), None);
        assert!(idle.due(600_000).is_empty());

        // A tick several periods late runs once and lands on the next grid point.
        let mut late = Triggers::default();
        assert_eq!(late.view(0, focused(Some("/p"))), one("/p", Scope::Project));
        assert_eq!(late.due(190_000), one("/p", Scope::Project));
        assert_eq!(late.deadline(), Some(240_000));

        // A debounced event pending at the unfocus is kept as stale.
        let mut m = Triggers::default();
        assert_eq!(m.view(0, focused(Some("/p"))), one("/p", Scope::Project));
        m.event(100, "/q", wt("/q/x"));
        assert!(m.view(200, Focus::default()).is_empty());
        assert!(m.due(1_000).is_empty());
        assert_eq!(m.view(1_100, focused(Some("/p"))), one("/q", wt("/q/x")));
    }

    /// AC-SSH-88: two computers on one core, each at its own project, or both at one.
    #[test]
    fn every_focused_window_keeps_its_project_fresh() {
        let both = |desk: &str, laptop: &str| Focus::from([(1, Some(desk.to_owned())), (2, Some(laptop.to_owned()))]);
        let mut t = Triggers::default();
        assert_eq!(t.view(0, focused(Some("/p"))), one("/p", Scope::Project));
        assert_eq!(t.view(10_000, both("/p", "/q")), one("/q", Scope::Project));
        assert_eq!(t.deadline(), Some(60_000));
        assert_eq!(t.due(60_000), one("/p", Scope::Project));
        assert_eq!(t.due(70_000), one("/q", Scope::Project));

        // The laptop goes to the desk's project: it is looked at now, and `/q` by nobody.
        assert_eq!(t.view(80_000, both("/p", "/p")), one("/p", Scope::Project));
        assert_eq!(t.due(140_000), one("/p", Scope::Project));
        // The desk's window loses the focus; the laptop's stays, so nothing stops and nothing is asked again.
        let laptop = || Focus::from([(2, Some("/p".to_owned()))]);
        assert!(t.view(150_000, laptop()).is_empty());
        t.event(150_100, "/p", wt("/p/a"));
        assert_eq!(t.due(150_400), one("/p", wt("/p/a")));
        assert_eq!(t.deadline(), Some(200_000));
        // The user comes back to the desk while the laptop's window still has its focus.
        assert_eq!(t.view(160_000, both("/p", "/p")), one("/p", Scope::Project));
        t.forget("/p");
        assert_eq!(t.deadline(), None);
    }

    #[test]
    fn forget_drops_a_removed_project() {
        let mut t = Triggers::default();
        assert_eq!(t.view(0, focused(Some("/p"))), one("/p", Scope::Project));
        t.event(10, "/p", wt("/p/a"));
        t.event(10, "/q", wt("/q/a"));
        t.forget("/p");
        assert_eq!(t.due(310), one("/q", wt("/q/a")));
        assert_eq!(t.deadline(), None, "no selection left for the fallback");
        assert!(t.due(60_000).is_empty());
        assert!(t.view(1_000, Focus::default()).is_empty());
        t.event(1_100, "/q", wt("/q/b"));
        t.event(1_200, "/r", wt("/r/b"));
        t.event(1_250, "/r", wt("/r/c"));
        t.forget("/q");
        let bc: BTreeSet<String> = ["/r/b", "/r/c"].map(String::from).into();
        assert_eq!(
            t.view(2_000, focused(Some("/p"))),
            vec![
                ("/r".to_owned(), Scope::Worktrees(bc)),
                ("/p".to_owned(), Scope::Project)
            ]
        );
        t.forget("/x");
        assert_eq!(t.deadline(), Some(62_000));
    }

    #[test]
    fn scope_merge() {
        let ab = Scope::worktree("a").merge(Scope::worktree("b"));
        assert_eq!(ab, Scope::Worktrees(["a", "b"].map(String::from).into()));
        assert_eq!(ab.clone().merge(Scope::Project), Scope::Project);
        assert_eq!(Scope::Project.merge(ab), Scope::Project);
    }
}
