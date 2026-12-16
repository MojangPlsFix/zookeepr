//! The daemon side of auto-resume (M3.A8) and safe mode (M3.A9): at start the lost terminals are planned
//! ([`crate::resume::plan`]) and durably `stopped{reason}` or `pending`, then launched by the schedule
//! ([`crate::resume::sched`]) on a launch thread the timer wakes; exits, output and user ends come back through
//! [`Watch`]. `core.resume_all` leaves safe mode and resumes what it held back; `terminal.resume` starts one
//! terminal now.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{Retry, TermState, TerminalRec};
use zookeepr_proto::msg::{EventBody, TerminalInfo, TerminalNew};
use zookeepr_proto::terminal::command_note;

use super::clock::DaemonClock;
use super::hub::Hub;
use super::server::Shared;
use crate::agent::launch::Kind;
use crate::agent::sys::Request;
use crate::resume::plan::{self, Decision, Gate, Respawn, World};
use crate::resume::sched::Sched;
use crate::resume::{pid, retry};
use crate::term::{Records, Watch};

/// The resume engine of one daemon.
pub(crate) struct Resumer {
    hub: Arc<Hub>,
    clock: Arc<DaemonClock>,
    sched: Mutex<Sched>,
    /// Serialises launch rounds.
    launching: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How long the duplicate guard waits, in all, for old programs to end: the hangup of the previous daemon's PTYs
/// races its successor's start.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// How often it looks.
const EXIT_POLL: Duration = Duration::from_millis(50);

/// The system facts of resume decisions.
struct Real {
    worktrees: Vec<String>,
    home: String,
    /// The end of the duplicate guard's wait.
    grace: Instant,
}

impl Real {
    fn of(shared: &Shared) -> Real {
        Real {
            worktrees: shared.projects.worktree_paths(),
            home: shared.info.env.home.clone(),
            grace: Instant::now() + EXIT_GRACE,
        }
    }
}

impl World for Real {
    fn is_dir(&self, path: &str) -> bool {
        Path::new(path).is_dir()
    }

    fn is_worktree(&self, path: &str) -> bool {
        self.worktrees.iter().any(|worktree| worktree == path)
    }

    fn alive(&self, pid_start: (u32, u64)) -> bool {
        loop {
            if pid::pid_start(pid_start.0) != Some(pid_start) {
                return false;
            }
            if Instant::now() >= self.grace {
                return true;
            }
            thread::sleep(EXIT_POLL);
        }
    }

    fn home(&self) -> &str {
        &self.home
    }
}

impl Resumer {
    pub(crate) fn new(hub: Arc<Hub>, clock: Arc<DaemonClock>) -> Resumer {
        Resumer {
            hub,
            clock,
            sched: Mutex::new(Sched::new(zookeepr_proto::msg::DEFAULT_MAX_PARALLEL_AGENTS)),
            launching: Mutex::new(()),
        }
    }

    /// Arms the timer for the schedule's next wake (`now` when launches wait).
    fn arm(&self) {
        let (wake, ready) = {
            let sched = lock(&self.sched);
            (sched.wake(), sched.ready())
        };
        let (wall, mono) = (self.clock.wall_ms(), self.clock.mono_ms());
        let at = if ready {
            Some(mono)
        } else {
            wake.map(|at| mono.saturating_add(at.saturating_sub(wall)))
        };
        self.hub.arm_resume(at);
    }

    /// Publishes the `core` banner with the terminals still waiting to come back.
    fn publish(&self, shared: &Shared) {
        let mut event = shared.info.core_event(self.hub.live());
        event.resuming = lock(&self.sched).resuming();
        self.hub.publish(&EventBody::Core(event));
    }

    /// The daemon start, once the socket is bound: a `safe_mode` start (crash loop) stops every lost terminal
    /// `stopped{safe_mode}`, `[resume] enabled = false` stops them `stopped{resume_disabled}`; otherwise they are
    /// queued (shells first, then agents `[resume] max_parallel_agents` at a time).
    pub(crate) fn start(&self, shared: &Shared, safe_mode: bool) {
        let (settings, _) = shared.prefs_now();
        *lock(&self.sched) = Sched::new(settings.resume.max_parallel_agents);
        self.hub.set_safe_mode(safe_mode);
        let gate = if safe_mode {
            Gate::SafeMode
        } else if settings.resume.enabled {
            Gate::Resume
        } else {
            Gate::Disabled
        };
        let queued = self.begin(shared, gate, false);
        tracing::info!(?gate, queued = queued.len(), "auto-resume planned");
    }

    /// `core.resume_all`: leaves safe mode and resumes every `lost` and `stopped{safe_mode}` terminal; returns the
    /// ones queued.
    pub(crate) fn resume_all(&self, shared: &Shared) -> Vec<TerminalId> {
        self.hub.set_safe_mode(false);
        self.begin(shared, Gate::Resume, true)
    }

    /// Plans `records` under `gate`, commits every stop and `pending` in one durable write, then queues and arms.
    fn begin(&self, shared: &Shared, gate: Gate, with_safe_mode: bool) -> Vec<TerminalId> {
        let records = shared.projects.terminals();
        let plan = plan::plan(&records, gate, with_safe_mode, &Real::of(shared));
        let queued: Vec<TerminalId> = plan.shells.iter().chain(&plan.agents).cloned().collect();
        let committed = shared.projects.set_states(|rec| {
            if let Some((_, reason)) = plan.stops.iter().find(|(id, _)| *id == rec.id) {
                return Some(TermState::Stopped {
                    reason: (*reason).to_owned(),
                });
            }
            queued.contains(&rec.id).then_some(TermState::Pending)
        });
        if let Err(err) = committed {
            tracing::error!(error = %err.message, "cannot record the resume plan; nothing is resumed");
            self.publish(shared);
            return Vec::new();
        }
        lock(&self.sched).queue(plan.shells, plan.agents);
        self.publish(shared);
        self.arm();
        queued
    }

    /// The timer: launches what is due on a thread of its own (an agent plan may wait for the login shell).
    pub(crate) fn wake(shared: &Arc<Shared>) {
        let shared = Arc::clone(shared);
        let spawned = thread::Builder::new()
            .name("zk-resume".to_owned())
            .spawn(move || shared.resumer.launch_due(&shared));
        if let Err(err) = spawned {
            tracing::error!(%err, "cannot start the resume launcher");
        }
    }

    /// Launches everything due now, until nothing is, then re-arms and publishes the banner.
    fn launch_due(&self, shared: &Shared) {
        let _round = lock(&self.launching);
        loop {
            let now = self.clock.wall_ms();
            let due = lock(&self.sched).due(now);
            if due.is_empty() {
                break;
            }
            for id in due {
                self.launch_queued(shared, &id, now);
            }
        }
        self.arm();
        self.publish(shared);
    }

    /// Launches queued terminal `id` at `now`, unless it was closed, stopped or started meanwhile. A failed launch
    /// backs off (durably).
    fn launch_queued(&self, shared: &Shared, id: &TerminalId, now: u64) {
        let terminals = &shared.terminals;
        let Some(rec) = terminals
            .rec(id)
            .filter(|rec| matches!(rec.state, TermState::Pending | TermState::Backoff))
        else {
            lock(&self.sched).cancel(id);
            return;
        };
        if terminals.is_live(id) {
            lock(&self.sched).cancel(id);
            return;
        }
        let respawn = match plan::decide(&rec, &Real::of(shared)) {
            Decision::Respawn(respawn) => respawn,
            Decision::Stop(reason) => {
                lock(&self.sched).cancel(id);
                let stopped = shared.projects.update(id, &mut |stored| {
                    stored.state = TermState::Stopped {
                        reason: reason.to_owned(),
                    };
                    stored.retry = None;
                });
                if let Err(err) = stopped {
                    tracing::error!(terminal = %id, error = %err.message, "cannot record a stopped resume");
                }
                return;
            }
        };
        let agent = matches!(respawn, Respawn::Agent { .. });
        match spawn(shared, rec.clone(), respawn) {
            Ok(_) if agent => lock(&self.sched).launched(id, now),
            Ok(_) => {}
            Err(err) => {
                let next = lock(&self.sched).spawn_failed(id, rec.retry.as_ref(), now);
                tracing::warn!(terminal = %id, error = %err.message, failures = next.failures, "resume launch failed");
                let state = retry::state(&next);
                let backed = shared.projects.update(id, &mut |stored| {
                    stored.state = state.clone();
                    stored.retry = Some(next.clone());
                });
                if let Err(err) = backed {
                    tracing::error!(terminal = %id, error = %err.message, "cannot record a resume failure");
                }
            }
        }
    }

    /// `terminal.resume`: starts terminal `id` now (its queue place or backoff timer is dropped): a shell in its
    /// cwd, a command as a fresh shell, an agent through its harness's resume argv. `conflict` while it runs,
    /// `worktree_not_found` when its worktree is gone.
    pub(crate) fn resume_one(&self, shared: &Shared, id: &TerminalId) -> Result<TerminalInfo, ErrorBody> {
        let _round = lock(&self.launching);
        let terminals = &shared.terminals;
        let rec = terminals
            .rec(id)
            .ok_or_else(|| ErrorBody::new(ErrorCode::TerminalNotFound, format!("no terminal {id}")))?;
        if terminals.is_live(id) {
            return Err(ErrorBody::new(ErrorCode::Conflict, format!("terminal {id} is running")));
        }
        let respawn = match plan::decide(&rec, &Real::of(shared)) {
            Decision::Respawn(respawn) => respawn,
            Decision::Stop(plan::WORKTREE_MISSING) => {
                return Err(ErrorBody::new(
                    ErrorCode::WorktreeNotFound,
                    format!("the worktree {} of {id} is gone", rec.worktree.as_str()),
                ));
            }
            Decision::Stop(plan::STILL_RUNNING) => {
                return Err(ErrorBody::new(
                    ErrorCode::Conflict,
                    format!("the previous program of {id} still runs"),
                ));
            }
            Decision::Stop(reason) => {
                return Err(ErrorBody::bad_request(format!("{id} cannot be resumed: {reason}")));
            }
        };
        lock(&self.sched).cancel(id);
        let agent = matches!(respawn, Respawn::Agent { .. });
        let started = spawn(shared, rec, respawn)?;
        if agent {
            lock(&self.sched).launched(id, self.clock.wall_ms());
        }
        self.publish(shared);
        Ok(started)
    }
}

/// Starts `rec`'s program as `respawn` says, at its stored size.
fn spawn(shared: &Shared, rec: TerminalRec, respawn: Respawn) -> Result<TerminalInfo, ErrorBody> {
    let (settings, display) = shared.prefs_now();
    let (cwd, argv, note) = match respawn {
        Respawn::Shell { cwd } => (cwd, Vec::new(), None),
        Respawn::Command { cwd, command } => (cwd, Vec::new(), Some(command_note(&command))),
        Respawn::Agent { harness, session, cwd } => {
            let kind = session.as_deref().map_or(Kind::Continue, Kind::Resume);
            let launch = shared.agents.plan(&Request {
                harness,
                kind,
                codex_no_daemon: settings.agents.codex_no_daemon,
                settings: None,
                extra: &[],
            })?;
            if session.is_none() {
                shared
                    .projects
                    .update(&rec.id, &mut |stored| stored.session_ambiguous = true)?;
            }
            (cwd, launch.argv, None)
        }
    };
    let params = TerminalNew {
        cwd: Some(cwd),
        argv,
        cols: Some(rec.size.0),
        rows: Some(rec.size.1),
        ..TerminalNew::default()
    };
    shared.terminals.respawn(rec, params, note, &settings, display.as_ref())
}

impl Watch for Resumer {
    fn output(&self, id: &TerminalId) {
        let ready = {
            let mut sched = lock(&self.sched);
            sched.output(id);
            sched.ready()
        };
        if ready {
            self.arm();
        }
    }

    fn exited(&self, id: &TerminalId, exit: (Option<i32>, Option<i32>), retry: Option<&Retry>) -> Option<Retry> {
        let next = lock(&self.sched).exited(id, exit, retry, self.clock.wall_ms());
        self.arm();
        next
    }

    fn cancel(&self, id: &TerminalId) {
        lock(&self.sched).cancel(id);
    }
}
