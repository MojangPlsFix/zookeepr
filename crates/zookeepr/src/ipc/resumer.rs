//! The daemon side of auto-resume (M3.A8) and safe mode (M3.A9): at start the lost terminals are planned
//! ([`crate::resume::plan`]) and durably `stopped{reason}`, `pending`, or `backoff` (a retry whose recorded delay
//! has not passed), then launched by the schedule ([`crate::resume::sched`]) on a launch thread the timer wakes;
//! exits, output and user ends come back through [`Watch`]. `core.resume_all` leaves safe mode and resumes what it
//! held back; `terminal.resume` starts one agent now. Every planner and launch round runs under one lock, and a
//! plan commits in one write, only the records still in the version it read them in.
//!
//! The terminals waiting to come back are kept in the hub: they are the daemon's pending work (idle exit,
//! `restart_if_idle`; until the plan, the lost records are) and the `core` banner's `resuming` in every snapshot and
//! event. The drain closes the engine (no launch round runs after [`Resumer::close`]); the terminals refuse every
//! start from then on (`Terminals::close_starts`).
//!
//! The agents of an outdated harness may wait for its update first (`rounds`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::TypedAgent;
use zookeepr_proto::model::{Retry, TermKind, TermState, TerminalRec};
use zookeepr_proto::msg::{TerminalInfo, TerminalNew};
use zookeepr_proto::terminal::{command_note, restriction_note, unsupported_note};

use super::clock::DaemonClock;
use super::hub::Hub;
use super::server::Shared;
use crate::agent::harness::{Harness, Unrecorded, name_of, no_longer};
use crate::agent::launch::{Kind, start_flags};
use crate::agent::options;
use crate::agent::sys::{Request, launch_settings};
use crate::agent::update::gate::Starting;
use crate::agent::update::rounds::Rounds;
use crate::core::info::{DaemonInfo, Waiting};
use crate::core::startup::Run;
use crate::resume::plan::{self, AgentSession, Decision, Gate, Respawn};
use crate::resume::retry;
use crate::resume::returns::{there, typed_there};
use crate::resume::sched::{Lane, Sched};
use crate::term::registry::Resumed;
use crate::term::{Records, Watch};

mod reopen;
mod restart;
use restart::kept_options;
mod returns;
pub(crate) use returns::returning;
mod rounds;
mod world;
use world::Real;

/// The resume engine of one daemon.
pub(crate) struct Resumer {
    hub: Arc<Hub>,
    clock: Arc<DaemonClock>,
    /// What the `core` banner says besides `resuming`.
    info: DaemonInfo,
    sched: Mutex<Sched>,
    /// The updates of harnesses with their sessions. Lock order: `sched`, then this.
    rounds: Mutex<Rounds>,
    /// Serialises the plans (start, `core.resume_all`), launch rounds and `terminal.resume`.
    launching: Mutex<()>,
    /// The drain closed the engine: no launch round runs any more.
    closed: AtomicBool,
    /// The runs that ended with the boot before this core's start. Pids and start times begin again with a boot, so a
    /// process that has both of one of these is another program.
    ended: OnceLock<Vec<Run>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How often a terminal waiting to come back looks whether its harness's update is done.
const UPDATE_POLL_MS: u64 = 1_000;

/// How [`Resumer::launch`] ended, with its last attempt and that one's lane.
struct Launched {
    started: Result<TerminalInfo, ErrorBody>,
    lane: Lane,
    /// `started` is the refusal of the update gate: that attempt's harness is being updated.
    updating: bool,
    /// The harness of that attempt.
    harness: Option<Harness>,
}

/// What a shell says that comes back without the agent `typed`: its harness is no longer supported, or a restriction
/// would be gone.
fn left_out(typed: Option<TypedAgent>) -> Option<String> {
    let typed = typed?;
    match Harness::from_key(&typed.harness) {
        None => Some(unsupported_note(&no_longer(&typed.harness))),
        Some(harness) => options::restriction_lost(&typed.options).then(|| restriction_note(harness.name())),
    }
}

/// Why `rec` stays stopped, for `reason` of [`plan`].
fn told(rec: &TerminalRec, reason: &str) -> String {
    match &rec.kind {
        TermKind::Agent { harness, .. } if reason == plan::HARNESS_UNSUPPORTED => no_longer(harness),
        _ => reason.to_owned(),
    }
}

/// What a plan is made for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    /// The daemon's start: it may ask whether to update first.
    Start,
    /// A holder died while the daemon runs.
    Loss,
    /// `core.resume_all`.
    User,
}

fn no_terminal(id: &TerminalId) -> ErrorBody {
    ErrorBody::new(ErrorCode::TerminalNotFound, format!("no terminal {id}"))
}

/// Whether a failed start means the terminal is no longer to be launched (stopped, closed or started meanwhile, or
/// the daemon drains) rather than a failed attempt.
fn superseded(err: &ErrorBody) -> bool {
    matches!(
        err.code,
        ErrorCode::Conflict | ErrorCode::TerminalNotFound | ErrorCode::Busy
    )
}

impl Resumer {
    pub(crate) fn new(hub: Arc<Hub>, clock: Arc<DaemonClock>, info: DaemonInfo) -> Resumer {
        Resumer {
            hub,
            rounds: Mutex::new(Rounds::numbered(rounds::first_number())),
            clock,
            info,
            sched: Mutex::new(Sched::new(zookeepr_proto::msg::DEFAULT_MAX_PARALLEL_AGENTS)),
            launching: Mutex::new(()),
            closed: AtomicBool::new(false),
            ended: OnceLock::new(),
        }
    }

    /// Under the schedule lock, so concurrent changes reach the timer and the hub in the order they were made:
    /// arms the timer for the schedule's next wake (now when launches wait, never once closed) and hands the hub
    /// the terminals waiting to come back, publishing the `core` banner when they changed (or `announce`).
    fn sync(&self, sched: &Sched, announce: bool) {
        let mut rounds = lock(&self.rounds);
        rounds.keep(|harness| sched.parked(harness));
        let at = if self.closed.load(Ordering::Acquire) {
            None
        } else if sched.ready(self.clock.mono_ms()) {
            Some(self.clock.mono_ms())
        } else {
            sched.wake().into_iter().chain(rounds.wake()).min()
        };
        self.hub.arm_resume(at);
        let waiting = Waiting {
            resuming: sched.resuming(),
            updates: rounds.shown(|harness| sched.parked(harness)),
            // Told by others.
            ..Waiting::default()
        };
        if self.hub.set_waiting(waiting) || announce {
            self.hub.publish_core(&self.info);
        }
    }

    /// Applies `change` to the schedule, then [`Resumer::sync`]s it.
    fn change<R>(&self, change: impl FnOnce(&mut Sched) -> R) -> R {
        let mut sched = lock(&self.sched);
        let out = change(&mut sched);
        self.sync(&sched, false);
        out
    }

    /// The daemon start, once bound and before it serves: a `safe_mode` start (crash loop) stops every lost terminal
    /// `stopped{safe_mode}`, `[resume] enabled = false` stops them `stopped{resume_disabled}`; otherwise they are
    /// queued (shells first, then agents `[resume] max_parallel_agents` at a time), the agents of an outdated harness once
    /// the user has answered whether it is updated first.
    /// `ended` are the runs a boot since the core before ended.
    pub(crate) fn start(&self, shared: &Arc<Shared>, safe_mode: bool, ended: Vec<Run>) {
        // A core starts once.
        let _ = self.ended.set(ended);
        self.wait_for_left(shared);
        let (settings, _) = shared.prefs_now();
        // Not a new schedule: an adopted agent that had quit cleanly may wait for its shell in this one already.
        lock(&self.sched).set_max_agents(settings.resume.max_parallel_agents);
        self.hub.set_safe_mode(safe_mode);
        let gate = self.gate(shared);
        match self.begin(shared, gate, By::Start) {
            Ok(queued) => tracing::info!(?gate, queued = queued.len(), "auto-resume planned"),
            Err(err) => tracing::error!(error = %err.message, "cannot record the resume plan; nothing is resumed"),
        }
    }

    /// The gate in force.
    fn gate(&self, shared: &Shared) -> Gate {
        if self.hub.safe_mode() {
            Gate::SafeMode
        } else if shared.prefs_now().0.resume.enabled {
            Gate::Resume
        } else {
            Gate::Disabled
        }
    }

    /// Terminals were lost with their PTY holder while the daemon runs (PLAN §PTY holder): they are planned like the
    /// lost terminals of a start, under the gate in force (nothing in safe mode).
    pub(crate) fn lost(&self, shared: &Arc<Shared>) {
        let gate = self.gate(shared);
        match self.begin(shared, gate, By::Loss) {
            Ok(queued) => tracing::info!(?gate, queued = queued.len(), "terminals lost with their holder planned"),
            Err(err) => tracing::error!(error = %err.message, "cannot record the resume plan of a lost holder"),
        }
    }

    /// `core.resume_all`: leaves safe mode and resumes every `lost` and `stopped{safe_mode}` terminal now, and those that
    /// wait for an answer; returns the ones queued. When the plan cannot be recorded, nothing changes: the error, and
    /// still in safe mode.
    pub(crate) fn resume_all(&self, shared: &Arc<Shared>) -> Result<Vec<TerminalId>, ErrorBody> {
        self.stop_asking(shared);
        self.begin(shared, Gate::Resume, By::User)
    }

    /// Plans the records under `gate`, commits every stop, `pending` and forgotten hand-typed agent in one durable
    /// write ([`plan::Plan::commit`]), then queues, arms and publishes the banner. At the daemon start a retry whose recorded delay has not passed is `backoff` until
    /// then; [`By::User`] also takes `stopped{safe_mode}` terminals, starts every one now and,
    /// once the plan is committed, leaves safe mode. A record that changed since it was read (a `terminal.resume`,
    /// a stop or a close came first) keeps its newer version and is not queued.
    fn begin(&self, shared: &Arc<Shared>, gate: Gate, by: By) -> Result<Vec<TerminalId>, ErrorBody> {
        let by_user = by == By::User;
        let _round = lock(&self.launching);
        let records = shared.projects.terminals();
        let plan = plan::plan(&records, gate, by_user, &Real::of(shared));
        // One reading of both clocks: a deferred retry is due at its recorded time, however late it is scheduled.
        let (wall, mono) = (self.clock.wall_ms(), self.clock.mono_ms());
        let wait = |id: &TerminalId| {
            records
                .iter()
                .find(|rec| rec.id == *id)
                .and_then(|rec| retry::remaining_ms(rec.retry.as_ref(), wall))
                .filter(|_| !by_user)
        };
        let mut taken = Vec::new();
        let committed = shared.projects.update_all(|rec| {
            let committed = plan.commit(&records, rec, |id| wait(id).is_some());
            if committed && matches!(rec.state, TermState::Pending | TermState::Backoff) {
                taken.push(rec.id.clone());
            }
            committed
        });
        if let Err(err) = committed {
            self.sync(&lock(&self.sched), true);
            return Err(err);
        }
        if by_user {
            self.hub.set_safe_mode(false);
        }
        let first = if by == By::Start {
            self.ask_first(shared, &plan)
        } else {
            Vec::new()
        };
        let held = |id: &TerminalId| {
            let (_, harness) = plan.harnesses.iter().find(|(other, _)| other == id)?;
            Some(*harness).filter(|&harness| self.holds(harness))
        };
        let mut sched = lock(&self.sched);
        let mut queued = Vec::new();
        for (ids, lane) in [(&plan.shells, Lane::Shell), (&plan.agents, Lane::Agent)] {
            for id in ids.iter().filter(|id| taken.contains(id)) {
                queued.push(id.clone());
                if let Some(harness) = held(id) {
                    sched.park(id, harness, mono.saturating_add(wait(id).unwrap_or(0)));
                    continue;
                }
                match (wait(id), lane) {
                    (Some(ms), _) => sched.defer(id.clone(), mono.saturating_add(ms), lane),
                    (None, Lane::Shell) => sched.queue([id.clone()], []),
                    (None, Lane::Agent) => sched.queue([], [id.clone()]),
                }
            }
        }
        self.sync(&sched, true);
        drop(sched);
        self.perform(shared, first);
        Ok(queued)
    }

    /// The timer: launches what is due on a thread of its own (an agent plan may wait for the login shell).
    pub(crate) fn wake(shared: &Arc<Shared>) {
        if shared.resumer.closed.load(Ordering::Acquire) {
            return;
        }
        let shared = Arc::clone(shared);
        let spawned = thread::Builder::new()
            .name("zk-resume".to_owned())
            .spawn(move || shared.resumer.launch_due(&shared));
        if let Err(err) = spawned {
            tracing::error!(%err, "cannot start the resume launcher");
        }
    }

    /// Launches everything due now and records the launches that recovered, until nothing is due, then re-arms.
    fn launch_due(&self, shared: &Arc<Shared>) {
        self.tick_rounds(shared);
        let _round = lock(&self.launching);
        while !self.closed.load(Ordering::Acquire) {
            let now = self.clock.mono_ms();
            let (due, settled) = {
                let mut sched = lock(&self.sched);
                (sched.due(now), sched.settled(now))
            };
            for id in &settled {
                recovered(shared, id);
            }
            if due.is_empty() {
                break;
            }
            for id in due {
                self.launch_queued(shared, &id);
            }
        }
        self.sync(&lock(&self.sched), false);
    }

    /// Launches queued terminal `id`, unless it was closed, stopped or started meanwhile. A failed launch backs off
    /// (durably).
    fn launch_queued(&self, shared: &Shared, id: &TerminalId) {
        let terminals = &shared.terminals;
        let waits = |rec: &TerminalRec| matches!(rec.state, TermState::Pending | TermState::Backoff);
        let Some(rec) = terminals.rec(id).filter(waits) else {
            self.change(|sched| sched.cancel(id));
            return;
        };
        if terminals.is_live(id) {
            // Its program was told to end and has not yet ([`Terminals::suspend`]).
            let at = self.clock.mono_ms().saturating_add(UPDATE_POLL_MS);
            self.change(|sched| sched.postpone(id, at, Lane::Agent));
            return;
        }
        let respawn = match plan::decide_among(&shared.projects.terminals(), &rec, &Real::of(shared)) {
            Decision::Respawn(respawn) => respawn,
            Decision::Stop(reason) => {
                self.change(|sched| sched.cancel(id));
                let stopped = shared.projects.update(id, &mut |stored| {
                    if stored.state == rec.state {
                        stored.state = TermState::Stopped {
                            reason: reason.to_owned(),
                        };
                        stored.retry = None;
                    }
                });
                match stopped {
                    Ok(()) => terminals.state_changed(id),
                    Err(err) => tracing::error!(terminal = %id, error = %err.message, "cannot record a stopped resume"),
                }
                return;
            }
        };
        let free = |respawn: &Respawn| match respawn.harness().filter(|&harness| self.holds(harness)) {
            Some(_) => Err(ErrorBody::new(ErrorCode::Busy, "its harness is updated first")),
            None => Ok(()),
        };
        let launched = self.launch(shared, &rec, respawn, &free);
        self.settle_launch(shared, &rec, &launched);
    }

    /// The schedule and the record after `launched`, an attempt to bring `rec` back.
    fn settle_launch(&self, shared: &Shared, rec: &TerminalRec, launched: &Launched) {
        let id = &rec.id;
        let waits = matches!(rec.state, TermState::Pending | TermState::Backoff);
        match &launched.started {
            Ok(_) => {}
            Err(_) if waits && let Some(harness) = launched.harness.filter(|&harness| self.holds(harness)) => {
                self.park(id, harness, 0);
            }
            // No failed attempt: one that waits to come back does so once the update is done.
            Err(_) if launched.updating && waits => {
                tracing::debug!(terminal = %id, "a resume waits for its harness's update");
                let at = self.clock.mono_ms().saturating_add(UPDATE_POLL_MS);
                self.change(|sched| sched.postpone(id, at, launched.lane));
            }
            Err(err) if launched.updating || superseded(err) => self.change(|sched| sched.cancel(id)),
            Err(err) => self.failed(shared, rec, launched.lane, err),
        }
    }

    /// Starts `rec` as `respawn`, once `vet` lets it. An agent terminal's reported program that cannot start (its
    /// executable is gone) loses its OSC 7577 record, and `rec` is decided again without it (its harness's resume),
    /// so a later attempt never picks it again. Each attempt holds its own harness's update off, or does not start.
    fn launch(
        &self,
        shared: &Shared,
        rec: &TerminalRec,
        mut respawn: Respawn,
        vet: &dyn Fn(&Respawn) -> Result<(), ErrorBody>,
    ) -> Launched {
        loop {
            let (lane, harness) = match respawn.is_agent() {
                true => (Lane::Agent, respawn.harness()),
                false => (Lane::Shell, None),
            };
            let ended = |started, updating| Launched {
                started,
                lane,
                updating,
                harness,
            };
            if let Err(err) = vet(&respawn) {
                return ended(Err(err), false);
            }
            let _starting = match starting(shared, &respawn) {
                Ok(starting) => starting,
                Err(err) => return ended(Err(err), true),
            };
            let owner = match &respawn {
                Respawn::Reported {
                    owner, in_shell: false, ..
                } => Some(*owner),
                _ => None,
            };
            let started = self.spawn(shared, rec.clone(), respawn);
            let (Err(err), Some(owner)) = (&started, owner) else {
                return ended(started, false);
            };
            if superseded(err) || !shared.terminals.invalidate_program(&rec.id, owner) {
                return ended(started, false);
            }
            tracing::warn!(terminal = %rec.id, error = %err.message, "the reported program cannot start; resuming without its record");
            respawn = match plan::decide_among(&shared.projects.terminals(), rec, &Real::of(shared)) {
                Decision::Respawn(respawn) => respawn,
                Decision::Stop(_) => return ended(started, false),
            };
        }
    }

    /// `rec`'s launch failed with `err`: one more failure is recorded (unless it was stopped or closed meanwhile),
    /// then its retry is scheduled, or it ended `stopped{resume_failed}`. It counts as resuming throughout.
    fn failed(&self, shared: &Shared, rec: &TerminalRec, lane: Lane, err: &ErrorBody) {
        let id = &rec.id;
        self.change(|sched| sched.spawn_failed(id));
        let next = retry::failed(rec.retry.as_ref(), self.clock.wall_ms());
        tracing::warn!(terminal = %id, error = %err.message, failures = next.failures, "resume launch failed");
        let state = retry::state(&next);
        let mut took = false;
        let backed = shared.projects.update(id, &mut |stored| {
            took = stored.state == rec.state;
            if took {
                stored.state = state.clone();
                stored.retry = Some(next.clone());
            }
        });
        match backed {
            Ok(()) if took => {
                shared.terminals.state_changed(id);
                self.reschedule(id, &next, lane);
            }
            Ok(()) => self.change(|sched| sched.cancel(id)),
            Err(err) => {
                tracing::error!(terminal = %id, error = %err.message, "cannot record a resume failure");
                self.change(|sched| sched.cancel(id));
            }
        }
    }

    /// `id`'s record took `retry`: its next attempt, if any, is scheduled at the recorded time.
    fn reschedule(&self, id: &TerminalId, retry: &Retry, lane: Lane) {
        self.change(|sched| sched.retry(id, retry, lane, self.clock.mono_ms(), self.clock.wall_ms()));
    }

    /// `terminal.resume`: starts agent `id` now through its harness's resume argv (its queue place or backoff timer
    /// is dropped, and earlier failed attempts no longer count). `not_an_agent` for a shell or a command, `conflict`
    /// while it runs, while another tab has its conversation open or another Codex pane of its worktree holds the guess it would make,
    /// `worktree_not_found` when its worktree is gone, `busy` while its harness is being updated. A failed launch is a failed attempt like any other: recorded,
    /// and retried after its backoff.
    pub(crate) fn resume_one(&self, shared: &Shared, id: &TerminalId) -> Result<TerminalInfo, ErrorBody> {
        let rec = shared.terminals.rec(id).ok_or_else(|| no_terminal(id))?;
        if !matches!(rec.kind, TermKind::Agent { .. }) {
            return Err(ErrorBody::new(
                ErrorCode::NotAnAgent,
                format!("terminal {id} is not an agent"),
            ));
        }
        self.bring_back(shared, id)
    }

    /// Starts terminal `id` again now, the shell of a hand-typed agent too.
    fn bring_back(&self, shared: &Shared, id: &TerminalId) -> Result<TerminalInfo, ErrorBody> {
        let _round = lock(&self.launching);
        let records = shared.projects.terminals();
        let mut rec = records
            .iter()
            .find(|rec| rec.id == *id)
            .cloned()
            .ok_or_else(|| no_terminal(id))?;
        if shared.terminals.is_live(id) {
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
                let why = told(&rec, reason);
                return Err(ErrorBody::bad_request(format!("{id} cannot be resumed: {why}")));
            }
        };
        let taken = match &rec.kind {
            TermKind::Agent { harness, .. } if plan::guess_taken(&records, &rec) => Some(format!(
                "another {} terminal in {} already resumes its latest session",
                name_of(harness),
                rec.worktree.as_str()
            )),
            _ => None,
        };
        let stored = rec.clone();
        let vet = |respawn: &Respawn| match &taken {
            Some(why) if matches!(respawn, Respawn::Agent { session: None, .. }) => {
                Err(ErrorBody::new(ErrorCode::Conflict, why.clone()))
            }
            _ => match plan::open_elsewhere(&records, &stored, respawn) {
                Some(open) => Err(ErrorBody::new(
                    ErrorCode::Conflict,
                    format!("the conversation of {} is open in terminal {}", stored.id, open.id),
                )),
                None => Ok(()),
            },
        };
        vet(&respawn)?;
        // Refused before its place in the schedule goes.
        let _starting = starting(shared, &respawn)?;
        self.change(|sched| sched.cancel(id));
        rec.retry = None;
        let launched = self.launch(shared, &rec, respawn, &vet);
        self.settle_launch(shared, &rec, &launched);
        launched.started
    }

    /// Starts `rec`'s program as `respawn` says, at its stored size. From just before its program starts until
    /// the live count holds it (or its failure is in the schedule), the launch is resuming: pending work is never
    /// zero in between, so `restart_if_idle` cannot slip into the hand-over. An agent's launch counts from then too
    /// (its early window and slot); once the drain closed the terminals' starts nothing starts (`busy`). A shell's
    /// hand-typed agent whose harness is no longer installed leaves the shell alone.
    fn spawn(&self, shared: &Shared, mut rec: TerminalRec, respawn: Respawn) -> Result<TerminalInfo, ErrorBody> {
        let (settings, display) = shared.prefs_now();
        let agent = respawn.is_agent();
        let mut run = Resumed::default();
        let (cwd, argv, note) = match respawn {
            Respawn::Shell { cwd } => (cwd, Vec::new(), left_out(rec.typed_agent.take())),
            Respawn::Command { cwd, command } => (cwd, Vec::new(), Some(command_note(&command))),
            Respawn::Typed { harness, argv, cwd } => {
                // A session whose transcript is gone has nothing to resume: the shell forgets it.
                let on_disk = |harness, cwd: &str, id: &str| returns::on_disk(shared, harness, cwd, id);
                let available = typed_there(harness, &rec, &cwd, &Real::of(shared), &on_disk);
                run.inside = available
                    .then(|| shared.agents.typed_resume(harness, argv))
                    .flatten()
                    .map(|argv| (Some(harness), argv));
                if !available {
                    rec.typed_agent = None;
                }
                match rec.typed_agent.as_mut() {
                    // Until its early window has passed (`recovered`): a loss before that drops it.
                    Some(typed) if run.inside.is_some() => typed.resumed = true,
                    _ => {
                        tracing::warn!(terminal = %rec.id, harness = harness.key(), "harness not found; the shell resumes without its agent")
                    }
                }
                (cwd, Vec::new(), None)
            }
            Respawn::Reported {
                harness,
                argv,
                cwd,
                in_shell,
                ..
            } => {
                // Until its early window has passed (`recovered`), a loss resumes neither its new records nor the
                // hand-typed agent the record may also hold. An agent tab falls back to the session it showed.
                run.reported = true;
                if let Some(typed) = rec.typed_agent.as_mut().filter(|_| in_shell) {
                    typed.resumed = true;
                }
                if in_shell {
                    run.inside = Some((harness, argv));
                    (cwd, Vec::new(), None)
                } else {
                    (cwd, shared.agents.reported(argv), None)
                }
            }
            Respawn::Agent { harness, session, cwd } => {
                let on_disk = |harness, cwd: &str, id: &str| returns::on_disk(shared, harness, cwd, id);
                let there = session
                    .as_ref()
                    .and_then(|session| there(harness, session, &cwd, &Real::of(shared), &on_disk));
                let kind = if harness.unrecorded() == Unrecorded::Fresh && session.is_none() {
                    Kind::New { prompt: None }
                } else {
                    plan::agent_start(harness, session.as_ref(), there)
                };
                let fresh = matches!(kind, Kind::New { .. });
                let injected = launch_settings(harness, &settings.usage.claude, Some(cwd.as_str()));
                let flags = if fresh {
                    start_flags(harness, &rec.argv).unwrap_or_default().to_vec()
                } else {
                    kept_options(harness, &rec.argv, &cwd)
                };
                let launch = shared.agents.plan(&Request {
                    harness,
                    kind,
                    codex_no_daemon: settings.agents.codex_no_daemon,
                    settings: injected.as_deref(),
                    extra: &flags,
                })?;
                if fresh || !matches!(session, Some(AgentSession::Shown { .. })) {
                    rec.typed_agent = None;
                }
                if session.is_none() && harness.unrecorded() == Unrecorded::Latest {
                    rec.session_ambiguous = true;
                }
                if fresh {
                    rec.session_ambiguous = false;
                    tracing::info!(terminal = %rec.id, harness = harness.key(), "no resumable session; the agent starts a fresh session");
                    rec.kind = TermKind::Agent {
                        harness: harness.key().to_owned(),
                        // Codex names its new one itself.
                        session_id: launch.session_id.clone().unwrap_or_default(),
                    };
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
        let id = rec.id.clone();
        let lane = if agent { Lane::Agent } else { Lane::Shell };
        self.change(|sched| sched.start(&id, lane, self.clock.mono_ms()));
        shared.holds.before_resume_launch();
        let started = shared
            .terminals
            .respawn(rec, params, note, run, &settings, display.as_ref());
        self.change(|sched| match &started {
            Ok(_) => sched.started(&id),
            Err(_) => sched.spawn_failed(&id),
        });
        started
    }

    /// The drain: no launch round runs from now on, and the timer is no longer armed.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.sync(&lock(&self.sched), false);
    }
}

/// Holds updates of the harness `respawn` starts off until its program is listed as running; `busy` during one.
fn starting(shared: &Shared, respawn: &Respawn) -> Result<Option<Starting>, ErrorBody> {
    let harness = respawn.harness();
    harness.map(|harness| shared.updates.gate.start(harness)).transpose()
}

/// Agent `id`'s resume outlived its early window: its consecutive failures are over, and a hand-typed agent it
/// brought back is no longer one that was just relaunched.
fn recovered(shared: &Shared, id: &TerminalId) {
    shared.terminals.typed_recovered(id);
    let cleared = shared.projects.update(id, &mut |stored| {
        if stored.state == TermState::Running {
            stored.retry = None;
        }
    });
    if let Err(err) = cleared {
        tracing::error!(terminal = %id, error = %err.message, "cannot record a recovered resume");
    }
}

impl Watch for Resumer {
    fn output(&self, id: &TerminalId) {
        let mut sched = lock(&self.sched);
        if sched.output(id) {
            self.sync(&sched, false);
        }
    }

    fn exited(&self, id: &TerminalId, exit: (Option<i32>, Option<i32>), retry: Option<&Retry>) -> Option<(Retry, u64)> {
        let launch = self.change(|sched| sched.exited(id, exit, self.clock.mono_ms()));
        launch.map(|launch| (retry::failed(retry, self.clock.wall_ms()), launch))
    }

    fn settle(&self, id: &TerminalId, launch: u64, retry: Option<&Retry>) {
        let (now, wall) = (self.clock.mono_ms(), self.clock.wall_ms());
        self.change(|sched| sched.settle(id, launch, retry, Lane::Agent, now, wall));
    }

    fn cancel(&self, id: &TerminalId) {
        self.change(|sched| sched.cancel(id));
    }

    fn requeue(&self, id: &TerminalId) {
        self.change(|sched| sched.queue([id.clone()], []));
    }
}

#[cfg(test)]
#[path = "resumer_tests.rs"]
mod tests;
