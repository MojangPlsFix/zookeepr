//! IO shell of the status refresh: one thread per project in flight runs the refresh through the internal runner
//! (M1.D10), hands the outcome to every waiter, then starts the pending rerun if one queued. Decisions live in
//! `refresh` and `script`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::model::EnvId;

use super::list;
use super::porcelain::Batch;
use super::refresh::{self, Flights, Outcome, Report, Run, Scope};
use super::script::{self, Untracked};
use crate::exec::{self, ExecError, ExecOutput, ExecRequest};
use crate::model::{PathStyle, normalize};

/// Receives the outcome of a requested refresh, on the refresh thread.
pub type Callback = Box<dyn FnOnce(&Result<Outcome, ExecError>) + Send>;
/// Runs one command and waits for it; [`exec::run`] in the daemon.
pub type Runner = Arc<dyn Fn(ExecRequest) -> Result<ExecOutput, ExecError> + Send + Sync>;

/// The worktree looked at, by its project's root.
pub type LookedAt = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;
/// Receives the outcome of the project at that root.
pub type Told = Box<dyn Fn(&str, &Outcome) + Send + Sync>;

/// The worktree of a project whose status is read before those of its others: the one the user looks at.
pub struct First {
    /// Its path, by the project's root; `None` when nobody looks at one, or it is the only one.
    pub worktree: LookedAt,
    /// Gets the status alone as soon as it is there. It is not in the outcome that follows.
    pub done: Told,
    /// Runs git beside the refreshes of other projects.
    pub run: Runner,
}

/// How a project refresh reaches git.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// One `sh -s` batch per refresh (Linux/WSL).
    Batch,
    /// One `git` call per command, G5 only for the worktrees in scope (Windows: no guaranteed `sh`).
    PerCommand,
}

impl Mode {
    /// The mode of the daemon's own environment.
    #[must_use]
    pub const fn native() -> Self {
        if cfg!(windows) { Self::PerCommand } else { Self::Batch }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Inner {
    mode: Mode,
    /// The given runner behind the [`Refresher::stop`] check.
    run: Runner,
    stopped: Arc<AtomicBool>,
    flights: Mutex<Flights<Callback>>,
    first: OnceLock<First>,
}

/// The daemon's status refresher. Cloning shares the single-flight state.
#[derive(Clone)]
pub struct Refresher {
    inner: Arc<Inner>,
}

impl Default for Refresher {
    fn default() -> Self {
        Self::new(Mode::native(), Arc::new(exec::run))
    }
}

impl Refresher {
    #[must_use]
    pub fn new(mode: Mode, run: Runner) -> Self {
        let stopped = Arc::new(AtomicBool::new(false));
        let gate = Arc::clone(&stopped);
        let run: Runner = Arc::new(move |req| {
            if gate.load(Ordering::Acquire) {
                return Err(ExecError::Pool("the core is stopping".into()));
            }
            run(req)
        });
        Self {
            inner: Arc::new(Inner {
                mode,
                run,
                stopped,
                flights: Mutex::new(Flights::default()),
                first: OnceLock::new(),
            }),
        }
    }

    /// From now on `first` is read before the rest of its project. A second call changes nothing.
    pub fn set_first(&self, first: First) {
        let _ = self.inner.first.set(first);
    }

    /// The core is stopping: no refresh starts from now on (its `done` is dropped uncalled), and one in flight
    /// starts no further command (each fails with [`ExecError::Pool`]), so the daemon's end neither waits for git
    /// started meanwhile nor cuts it off.
    pub fn stop(&self) {
        self.inner.stopped.store(true, Ordering::Release);
    }

    /// Refresh the project whose main checkout is `root` (a path in the daemon's own environment). `done` gets
    /// the outcome: of a run starting now, or, while one is in flight, of the single rerun after it.
    pub fn request(&self, root: &str, scope: Scope, done: Callback) {
        if self.inner.stopped.load(Ordering::Acquire) {
            return;
        }
        let Some(run) = lock(&self.inner.flights).request(root, scope, done, Instant::now()) else {
            return;
        };
        let slot = Arc::new(Mutex::new(Some(run)));
        let (inner, theirs, owned) = (Arc::clone(&self.inner), Arc::clone(&slot), root.to_owned());
        let spawned = thread::Builder::new().name("git-refresh".into()).spawn(move || {
            if let Some(run) = lock(&theirs).take() {
                drive(&inner, &owned, run, |run| execute(&inner, &owned, run));
            }
        });
        if let Err(e) = spawned
            && let Some(run) = lock(&slot).take()
        {
            let e = ExecError::Pool(format!("cannot start refresh thread: {e}"));
            drive(&self.inner, root, run, |_| (Err(e.clone()), Report::default()));
        }
    }
}

/// Runs `run`, then each rerun queued meanwhile, until the project is idle.
fn drive(
    inner: &Inner,
    root: &str,
    mut run: Run<Callback>,
    exec: impl Fn(&Run<Callback>) -> (Result<Outcome, ExecError>, Report),
) {
    loop {
        let (result, report) = exec(&run);
        for done in run.waiters.drain(..) {
            done(&result);
        }
        match lock(&inner.flights).finish(root, report, Instant::now()) {
            Some(next) => run = next,
            None => return,
        }
    }
}

fn execute(inner: &Inner, root: &str, run: &Run<Callback>) -> (Result<Outcome, ExecError>, Report) {
    let first = first(inner, root, run);
    let read = first.as_ref().map(|(worktree, _)| worktree.as_str());
    let done = match inner.mode {
        Mode::Batch => batched(&inner.run, root, run.untracked, run.known, read),
        Mode::PerCommand => per_command(&inner.run, root, &run.scope, run.untracked, read),
    };
    match done {
        Ok((batch, mut times)) => {
            times.extend(first.map(|(_, took)| took));
            let report = Report::of(&batch, &times);
            (
                Ok(Outcome {
                    batch,
                    untracked: run.untracked,
                }),
                report,
            )
        }
        Err(e) => (Err(e), Report::default()),
    }
}

/// Reads the status of the worktree the user looks at, where `run` covers it, and hands it out: which one that was and how
/// long it took. `None` when it is left to the rest of the refresh.
fn first(inner: &Inner, root: &str, run: &Run<Callback>) -> Option<(String, Duration)> {
    let first = inner.first.get().filter(|_| !inner.stopped.load(Ordering::Acquire))?;
    let worktree = (first.worktree)(root)?;
    let covered = match &run.scope {
        Scope::Worktrees(scope) if inner.mode == Mode::PerCommand => scope.contains(&worktree),
        _ => true,
    };
    if !covered {
        return None;
    }
    let out = (first.run)(script::status_request(&worktree, run.untracked)).ok()?;
    let status = script::status_result(&out)?;
    let outcome = Outcome {
        batch: Batch {
            status: vec![(worktree.clone(), Some(status))],
            ..Batch::default()
        },
        untracked: run.untracked,
    };
    (first.done)(root, &outcome);
    Some((worktree, out.elapsed))
}

/// G5 in each of `worktrees`, appended to `batch`; durations of the calls that ran go to `times`.
fn statuses(run: &Runner, worktrees: Vec<String>, untracked: Untracked, batch: &mut Batch, times: &mut Vec<Duration>) {
    for wt in worktrees {
        let out = run(script::status_request(&wt, untracked));
        times.extend(out.as_ref().ok().map(|o| o.elapsed));
        batch
            .status
            .push((wt, out.ok().and_then(|o| script::status_result(&o))));
    }
}

fn batched(
    run: &Runner,
    root: &str,
    untracked: Untracked,
    known: usize,
    read: Option<&str>,
) -> Result<(Batch, Vec<Duration>), ExecError> {
    let out = run(script::batch_request(root, untracked, known, read))?;
    let (mut batch, mut times) = script::parse_batch_output(out.stdout.as_bytes());
    // A shell that did not finish may have stopped anywhere in the listing, a record's end included.
    if out.code != Some(0) {
        batch.worktrees = None;
    }
    if let Some(listing) = &mut batch.worktrees {
        list::name_main(listing, root);
    }
    let mut missed = refresh::reconcile(&mut batch);
    missed.retain(|worktree| Some(worktree.as_str()) != read);
    statuses(run, missed, untracked, &mut batch, &mut times);
    Ok((batch, times))
}

fn per_command(
    run: &Runner,
    root: &str,
    scope: &Scope,
    untracked: Untracked,
    read: Option<&str>,
) -> Result<(Batch, Vec<Duration>), ExecError> {
    let mut worktrees = script::list_result(&run(script::list_request(root))?);
    if let Some(listing) = &mut worktrees {
        list::name_main(listing, root);
    }
    let refs = run(script::refs_request(root))
        .ok()
        .and_then(|o| script::refs_result(&o));
    let mut targets = refresh::status_targets(scope, worktrees.as_deref());
    if let Some(read) = read {
        // Git for Windows lists `C:/a` for what the core knows as `C:\a`.
        let style = PathStyle::of(&EnvId::Native, cfg!(windows));
        let spelled = |path: &str| normalize(style, path).unwrap_or_else(|_| path.to_owned());
        let read = spelled(read);
        targets.retain(|worktree| spelled(worktree) != read);
    }
    let mut batch = Batch {
        worktrees,
        refs,
        status: Vec::new(),
    };
    let mut times = Vec::new();
    statuses(run, targets, untracked, &mut batch, &mut times);
    Ok((batch, times))
}
