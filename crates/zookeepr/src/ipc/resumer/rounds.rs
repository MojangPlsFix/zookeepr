//! Performs the updates of harnesses together with their sessions ([`crate::agent::update::rounds`]): at the start the
//! lost sessions of an outdated harness are parked in the schedule until the user has answered and the update is over;
//! in a running core the idle ones are ended first. Every step runs on a thread of its own and tells its end, also when it
//! cannot start or panics, so the sessions come back whatever happens.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;
use std::sync::{Arc, MutexGuard};
use std::thread;
use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::Shown;
use zookeepr_proto::msg::{Settings, UpdateBeforeResume};
use zookeepr_proto::update::{RunningIn, SessionUpdateOp};

use super::returns::returns_now;
use super::{Resumer, lock};
use crate::agent::harness::Harness;
use crate::agent::update::rounds::{Do, Rounds, SETTLE_MS, Seen, Versions};
use crate::agent::update::sessions;
use crate::agent::update::sys::Left;
use crate::ipc::agent_update::{self, Ready};
use crate::ipc::server::Shared;
use crate::resume::plan::Plan;
use crate::status;
use crate::term::control::Ends;

/// How long the ended sessions' programs get: the hangup's grace is over long before.
pub(super) const END_WAIT: Duration = Duration::from_secs(10);

/// The agents that hold an update up are looked at this often at most, however much they print.
const WATCH_GAP: Duration = Duration::from_millis(250);

/// How often an updater the core before left is looked at.
const LEFT_POLL: Duration = Duration::from_millis(250);

/// Whether outdated agents are updated before their sessions come back. An app that cannot ask pushes no word.
fn policy(settings: &Settings) -> UpdateBeforeResume {
    let agents = &settings.agents;
    agents
        .update_before_resume
        .filter(|_| agents.check_updates)
        .unwrap_or_default()
}

/// Where a core's round numbers begin. Random, so that no word given to an earlier core fits, whatever the clock says.
pub(super) fn first_number() -> u64 {
    let mut bytes = [0; 8];
    // Without a random number the clock's order is all there is.
    match getrandom::fill(&mut bytes) {
        Ok(()) => u64::from_le_bytes(bytes) >> 12,
        Err(_) => crate::ipc::clock::real_wall_ms(),
    }
}

fn internal(message: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::Internal, message)
}

/// Runs `step` on a thread of its own, or `failed` when it cannot start or panics.
fn spawn(
    shared: &Arc<Shared>,
    step: impl FnOnce(&Arc<Shared>) + Send + 'static,
    failed: fn(&Arc<Shared>, Harness),
    harness: Harness,
) {
    let shared_too = Arc::clone(shared);
    let spawned = thread::Builder::new().name("zk-agent-round".to_owned()).spawn(move || {
        if catch_unwind(AssertUnwindSafe(|| step(&shared_too))).is_err() {
            tracing::error!(harness = harness.key(), "an update with its sessions broke off");
            failed(&shared_too, harness);
        }
    });
    if let Err(err) = spawned {
        tracing::error!(harness = harness.key(), %err, "cannot update a harness with its sessions");
        failed(shared, harness);
    }
}

impl Resumer {
    /// Whether the sessions of `harness` wait for its update.
    pub(super) fn holds(&self, harness: Harness) -> bool {
        lock(&self.rounds).holds(harness)
    }

    /// Applies `change` to the rounds at the clock's now and performs what follows from it.
    fn round<I: IntoIterator<Item = Do>>(&self, shared: &Arc<Shared>, change: impl FnOnce(&mut Rounds, u64) -> I) {
        let does: Vec<Do> = change(&mut self.rounds_now(), self.clock.mono_ms())
            .into_iter()
            .collect();
        self.perform(shared, does);
    }

    /// The rounds, which know whether an app is attached now: one that left a moment ago is not followed yet.
    fn rounds_now(&self) -> MutexGuard<'_, Rounds> {
        let mut rounds = lock(&self.rounds);
        rounds.app(self.hub.live().app_attached, self.clock.mono_ms());
        rounds
    }

    pub(super) fn perform(&self, shared: &Arc<Shared>, does: Vec<Do>) {
        for one in does {
            match one {
                Do::Resume(harness) => {
                    tracing::info!(harness = harness.key(), "its sessions come back");
                    self.change(|sched| sched.unpark(harness));
                }
                Do::Look(harness) => spawn(shared, move |shared| look(shared, harness), not_looked, harness),
                Do::Watch(harness) => spawn(shared, move |shared| watch(shared, harness), broke, harness),
                Do::Update(harness) => spawn(shared, move |shared| update(shared, harness), broke, harness),
            }
        }
        self.change(|_| ());
    }

    /// Before the start's plan: every harness whose updater the core before left running is being updated until that one
    /// ends.
    pub(super) fn wait_for_left(&self, shared: &Arc<Shared>) {
        for left in shared.updates.left() {
            let harness = left.harness;
            let Ok(updating) = shared.updates.gate.update(harness) else {
                continue;
            };
            tracing::warn!(
                harness = harness.key(),
                "an updater of the core before still runs; its agents wait for its end"
            );
            lock(&self.rounds).left(harness);
            let wait = move |shared: &Arc<Shared>| {
                if !ended(shared, left) {
                    return;
                }
                shared.updates.forget_updater(harness);
                drop(updating);
                shared.resumer.round(shared, |rounds, _| rounds.left_ended(harness));
            };
            spawn(
                shared,
                wait,
                |shared, harness| shared.resumer.round(shared, |rounds, _| rounds.left_ended(harness)),
                harness,
            );
        }
    }

    /// The start's `plan` was committed: its outdated harnesses are updated first, if the user wants that.
    pub(super) fn ask_first(&self, shared: &Arc<Shared>, plan: &Plan) -> Vec<Do> {
        let mut outdated: Vec<(Harness, Versions)> = Vec::new();
        for &(_, harness) in &plan.harnesses {
            if !outdated.iter().any(|(other, _)| *other == harness)
                && let Some((from, to)) = shared.updates.outdated(harness)
            {
                outdated.push((harness, (from.to_string(), to.to_string())));
            }
        }
        let policy = policy(&shared.prefs_now().0);
        lock(&self.rounds).start(outdated, policy, self.clock.mono_ms())
    }

    /// The timer: what the rounds waited for is due.
    pub(super) fn tick_rounds(&self, shared: &Arc<Shared>) {
        if lock(&self.rounds).wake().is_some_and(|at| at <= self.clock.mono_ms()) {
            self.round(shared, |rounds, now| rounds.tick(now));
            // Agents that have been idle for long enough are looked at once more.
            self.hub.pulse.bump();
        }
    }

    /// Whether an app is attached, or a setting, may have changed.
    pub(crate) fn follow(&self, shared: &Arc<Shared>) {
        let policy = policy(&shared.prefs_now().0);
        let mut does = None;
        {
            let mut rounds = self.rounds_now();
            let follows = rounds.follow(policy);
            if !rounds.is_empty() || !follows.is_empty() {
                does = Some(follows);
            }
        }
        if let Some(does) = does {
            self.perform(shared, does);
        }
    }

    /// `agent.session_update`.
    pub(crate) fn word(&self, shared: &Arc<Shared>, op: SessionUpdateOp, about: &[(Harness, u64)]) {
        tracing::info!(?op, ?about, "the user's word on updates with sessions");
        self.round(shared, |rounds, now| {
            let does = about
                .iter()
                .filter_map(|&(harness, round)| rounds.word(harness, op, round, now));
            does.collect::<Vec<Do>>()
        });
        // One that waits for its agents may have been cancelled.
        self.hub.pulse.bump();
    }

    /// The user wants every session back now (`core.resume_all`).
    pub(super) fn stop_asking(&self, shared: &Arc<Shared>) {
        self.round(shared, |rounds, _| rounds.resume_all());
    }

    /// Terminal `id`, whose harness is updated first, waits for that until `at` at the earliest.
    pub(super) fn park(&self, id: &TerminalId, harness: Harness, at: u64) {
        self.change(|sched| sched.park(id, harness, at));
        // It may have been over between the look and the parking.
        if !self.holds(harness) {
            self.change(|sched| sched.unpark(harness));
        }
    }
}

/// Waits until the updater `left` by the core before has ended; its time is that core's, then it is stopped, and is over
/// once nothing of it runs. False when this core stops first: the next one goes on waiting.
fn ended(shared: &Shared, left: Left) -> bool {
    let mut told = false;
    while left.runs() {
        if shared.updates.stop.load(Ordering::Acquire) {
            return false;
        }
        if shared.clock.wall_ms() >= left.until_ms {
            if !std::mem::replace(&mut told, true) {
                tracing::warn!(
                    harness = left.harness.key(),
                    "the updater of the core before did not end in time; it is stopped"
                );
            }
            if left.end() {
                return true;
            }
        }
        thread::sleep(LEFT_POLL);
    }
    true
}

fn not_looked(shared: &Arc<Shared>, harness: Harness) {
    shared.resumer.round(shared, |rounds, _| rounds.looked(harness, None));
}

/// A step ended without a word: whatever phase it left, the sessions come back.
fn broke(shared: &Arc<Shared>, harness: Harness) {
    shared.resumer.round(shared, |rounds, _| {
        rounds.broke(harness, internal("the update broke off; core.log says why"))
    });
}

fn look(shared: &Arc<Shared>, harness: Harness) {
    let found =
        agent_update::outdated(shared, harness).filter(|_| agent_update::in_terminals(shared, harness).is_empty());
    shared.resumer.round(shared, |rounds, _| rounds.looked(harness, found));
}

/// Whether one of the agents an update waits for still works or is blocked, going by its status alone.
fn held_up(shared: &Shared, by: &[RunningIn]) -> bool {
    by.iter().any(|at| {
        let state = shared.terminals.agent_state(&at.terminal);
        state.is_ok_and(|agent| {
            agent.running && matches!(status::shown(&agent.status), Some(Shown::Working | Shown::Blocked))
        })
    })
}

/// The agents of `harness` that run, and what they let an update do.
fn look_at(shared: &Shared, harness: Harness) -> (Vec<RunningIn>, Seen) {
    let running = agent_update::in_terminals(shared, harness);
    let now = shared.clock.wall_ms();
    let rested = running.iter().filter_map(|at| {
        let agent = shared.terminals.agent_state(&at.terminal).ok()?;
        Some(now.saturating_sub(agent.status.since_ms))
    });
    let rested = rested.min().unwrap_or(u64::MAX);
    let empty = lock(&shared.resumer.rounds).empty(harness, &running);
    let seen = sessions::seen(&running, rested, &empty);
    (running, seen)
}

/// Follows the agents of `harness` while its update waits for them, woken by every change of a terminal.
fn watch(shared: &Arc<Shared>, harness: Harness) {
    let resumer = &shared.resumer;
    let Some(number) = lock(&resumer.rounds).waits(harness) else {
        return;
    };
    let mut busy = Vec::new();
    loop {
        let seen = shared.hub.pulse.now();
        if lock(&resumer.rounds).waits(harness) != Some(number) || shared.updates.stop.load(Ordering::Acquire) {
            return;
        }
        if !held_up(shared, &busy) {
            let agents = look_at(shared, harness).1;
            busy = match &agents {
                Seen::Busy(busy) => busy.clone(),
                Seen::Idle(_) | Seen::Stuck(_) => Vec::new(),
            };
            resumer.round(shared, |rounds, now| match rounds.waits(harness) {
                Some(now_waits) if now_waits == number => rounds.seen(harness, agents, now),
                _ => None,
            });
        }
        shared.hub.pulse.wait_past(seen, None);
        thread::sleep(WATCH_GAP);
    }
}

/// Ends the sessions of `harness` and runs its updater. No agent of it starts from before the first one ends until the
/// new version was read.
fn update(shared: &Arc<Shared>, harness: Harness) {
    let ended = |result| {
        shared
            .resumer
            .round(shared, |rounds, now| rounds.ended(harness, result, now))
    };
    let ends_none = lock(&shared.resumer.rounds).ends_none(harness);
    let ready = match agent_update::ready(shared, harness) {
        Ok(Some(ready)) => ready,
        Ok(None) => return shared.resumer.round(shared, |rounds, _| rounds.moot(harness)),
        Err(err) => return ended(Err(err)),
    };
    shared.holds.before_session_end();
    let may_end = || {
        let resumer = &shared.resumer;
        resumer.rounds_now().may_end(harness, resumer.clock.mono_ms())
    };
    if let Err(err) = may_end().and_then(|()| end(shared, &ready, ends_none)) {
        drop(ready);
        return ended(Err(err));
    }
    ended(Ok(()));
    let result = ready.run(shared);
    shared
        .resumer
        .round(shared, |rounds, _| rounds.updated(harness, result));
}

/// Ends every session of the harness that is `ready` to be updated; an error when one stays. With `ends_none` one that
/// runs is such an error: the user was asked about the lost ones alone.
fn end(shared: &Shared, ready: &Ready<'_>, ends_none: bool) -> Result<(), ErrorBody> {
    let harness = ready.harness();
    let (running, seen) = look_at(shared, harness);
    if ends_none && let Some(at) = running.first() {
        return Err(ErrorBody::new(
            ErrorCode::Conflict,
            format!("{} was started again in “{}”", harness.name(), at.title),
        ));
    }
    match seen {
        Seen::Idle(rested) if rested >= SETTLE_MS => {}
        Seen::Idle(_) | Seen::Busy(_) => {
            return Err(ErrorBody::new(
                ErrorCode::Busy,
                format!("an agent of {} works", harness.name()),
            ));
        }
        Seen::Stuck(err) => return Err(err),
    }
    let mut ids = Vec::with_capacity(running.len());
    for at in running {
        let parked = || shared.resumer.change(|sched| sched.park(&at.terminal, harness, 0));
        let returns = || returns_now(shared, &at.terminal, harness, shared.resumer.gate(shared));
        match shared
            .terminals
            .suspend(&at.terminal, Ends::Rested(SETTLE_MS), returns, parked)
        {
            Ok(()) => ids.push(at.terminal),
            // It ended by itself, or the user stopped it: nothing of it comes back.
            Err(err) if err.code == ErrorCode::NotRunning || err.code == ErrorCode::TerminalNotFound => {}
            Err(err) => return Err(err),
        }
    }
    tracing::info!(
        harness = harness.key(),
        sessions = ids.len(),
        "ended the sessions of a harness for its update"
    );
    shared.holds.before_session_update();
    if shared.terminals.wait_ended(&ids, END_WAIT) {
        Ok(())
    } else {
        Err(ErrorBody::new(
            ErrorCode::Timeout,
            format!("an agent of {} did not end", harness.name()),
        ))
    }
}
