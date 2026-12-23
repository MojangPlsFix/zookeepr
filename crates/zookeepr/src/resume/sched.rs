//! When resumes launch (D41, PLAN §Persistence and auto-resume order): every queued shell first, then agents in
//! queue order with at most `max_parallel_agents` started but not yet released (released by their first output or
//! [`RELEASE_MS`] after their start) and at least [`SPACING_MS`] apart, and backoff retries once their delay has passed, back through the same
//! queues (a retried agent waits for a slot like any other). An agent resume launch that outlives the early window
//! ([`retry::EARLY_MS`]) has recovered. Times are ms on the daemon's monotonic clock; each window starts when its
//! launch actually started.

use std::collections::VecDeque;

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::Retry;

use super::retry;
use crate::agent::harness::Harness;

/// An agent that has not printed anything frees its slot this long after its start.
pub const RELEASE_MS: u64 = 3_000;

/// Two agent launches are at least this far apart, so agents (and their harnesses' session start) never race each
/// other at the same instant (User decisions 2026-12-19).
pub const SPACING_MS: u64 = 250;

/// Which queue a terminal waits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// Shells and commands: no slot.
    Shell,
    /// Agents: one of `max_parallel_agents` slots.
    Agent,
}

/// The resume schedule of one daemon.
#[derive(Debug, Default)]
pub struct Sched {
    shells: VecDeque<TerminalId>,
    agents: VecDeque<TerminalId>,
    /// At least 1.
    max_agents: usize,
    /// Agents started and not yet released, with their start.
    gated: Vec<(TerminalId, u64)>,
    /// Retries due at the given time, with the queue they go back to.
    backoff: Vec<(TerminalId, u64, Lane)>,
    /// Agents that wait for their harness's update, with when they are due ([`Sched::park`]).
    parked: Vec<(TerminalId, Harness, u64)>,
    /// Handed out by [`Sched::due`], or failed to start, and neither started, rescheduled nor cancelled yet.
    taken: Vec<TerminalId>,
    /// Programs being started ([`Sched::start`]) until they run or failed to start.
    starting: Vec<TerminalId>,
    /// Agent resume launches still inside the early-failure window.
    launched: Vec<Launch>,
    /// Launches that failed early, until their record took the failure ([`Sched::settle`]).
    failed: Vec<(TerminalId, u64)>,
    /// The number of the latest launch.
    launches: u64,
    /// When [`Sched::due`] last handed out an agent.
    last_agent: Option<u64>,
}

/// One agent resume launch inside its early window.
#[derive(Debug)]
struct Launch {
    id: TerminalId,
    started: u64,
    /// Which launch of the daemon this is: callbacks about an earlier one never touch it.
    number: u64,
}

fn drop_id(list: &mut Vec<(TerminalId, u64)>, id: &TerminalId) -> Option<u64> {
    let at = list.iter().position(|(other, _)| other == id)?;
    Some(list.remove(at).1)
}

impl Sched {
    /// A schedule that starts `max_parallel_agents` agents at a time (0 counts as 1).
    pub fn new(max_parallel_agents: u32) -> Sched {
        let mut sched = Sched::default();
        sched.set_max_agents(max_parallel_agents);
        sched
    }

    /// [`Sched::new`]'s limit, on a schedule that may hold queued terminals already.
    pub fn set_max_agents(&mut self, max_parallel_agents: u32) {
        self.max_agents = usize::try_from(max_parallel_agents.max(1)).unwrap_or(usize::MAX);
    }

    /// Queues shells and agents behind the ones already queued.
    pub fn queue(
        &mut self,
        shells: impl IntoIterator<Item = TerminalId>,
        agents: impl IntoIterator<Item = TerminalId>,
    ) {
        self.shells.extend(shells);
        self.agents.extend(agents);
    }

    /// `id` waits until `at` (a retry whose delay has not passed yet), then joins the back of its `lane`'s queue.
    pub fn defer(&mut self, id: TerminalId, at: u64, lane: Lane) {
        self.backoff.retain(|(other, ..)| *other != id);
        self.backoff.push((id, at, lane));
    }

    /// `id`, handed out by [`Sched::due`], cannot start yet through no fault of its own (its harness is being
    /// updated): its slot is free and it joins `lane` again at `at`.
    pub fn postpone(&mut self, id: &TerminalId, at: u64, lane: Lane) {
        self.taken.retain(|other| other != id);
        drop_id(&mut self.gated, id);
        self.defer(id.clone(), at, lane);
    }

    /// Agent `id` waits for [`Sched::unpark`] of `harness`, wherever it was in the schedule, and then for `at`. No timer
    /// runs for it.
    pub fn park(&mut self, id: &TerminalId, harness: Harness, at: u64) {
        self.cancel(id);
        self.parked.push((id.clone(), harness, at));
    }

    /// The parked agents of `harness` join the queue at `now`, in the order they were parked.
    pub fn unpark(&mut self, harness: Harness, now: u64) {
        let (freed, kept): (Vec<_>, Vec<_>) = self.parked.drain(..).partition(|(_, of, _)| *of == harness);
        self.parked = kept;
        for (id, _, at) in freed {
            if at > now {
                self.defer(id, at, Lane::Agent);
            } else {
                self.agents.push_back(id);
            }
        }
    }

    /// How many agents of `harness` are parked.
    pub fn parked(&self, harness: Harness) -> usize {
        self.parked.iter().filter(|(_, of, _)| *of == harness).count()
    }

    /// The terminals to launch at `now`, in order: the retries whose delay has passed join the back of their
    /// queues, then every queued shell, then agents while a slot is free. Each agent returned holds a slot from
    /// `now` (until [`Sched::start`] says when it started); each terminal returned is still resuming until it
    /// started, failed or was cancelled.
    pub fn due(&mut self, now: u64) -> Vec<TerminalId> {
        self.gated
            .retain(|(_, started)| now < started.saturating_add(RELEASE_MS));
        let (due, later): (Vec<_>, Vec<_>) = self.backoff.drain(..).partition(|(_, at, _)| *at <= now);
        self.backoff = later;
        for (id, _, lane) in due {
            match lane {
                Lane::Shell => self.shells.push_back(id),
                Lane::Agent => self.agents.push_back(id),
            }
        }
        let mut out: Vec<TerminalId> = self.shells.drain(..).collect();
        if self.agent_slot(now)
            && let Some(agent) = self.agents.pop_front()
        {
            self.gated.push((agent.clone(), now));
            self.last_agent = Some(now);
            out.push(agent);
        }
        self.taken.extend(out.iter().cloned());
        out
    }

    /// The next time [`Sched::due`] or [`Sched::settled`] has something to do: a retry, a slot release while agents
    /// wait, or the end of a launch's early window.
    pub fn wake(&self) -> Option<u64> {
        let release = (!self.agents.is_empty())
            .then(|| {
                let spaced = self.last_agent.map(|at| at.saturating_add(SPACING_MS));
                let freed = self
                    .gated
                    .iter()
                    .map(|(_, started)| started.saturating_add(RELEASE_MS))
                    .min()
                    .filter(|_| self.gated.len() >= self.max_agents);
                match (freed, spaced) {
                    (Some(freed), Some(spaced)) => Some(freed.max(spaced)),
                    (freed, spaced) => freed.or(spaced),
                }
            })
            .flatten();
        let retry = self.backoff.iter().map(|(_, at, _)| *at);
        let settle = self
            .launched
            .iter()
            .map(|launch| launch.started.saturating_add(retry::EARLY_MS));
        release.into_iter().chain(retry).chain(settle).min()
    }

    /// Whether launches wait now (queued shells, or agents with a free slot), at `now`.
    pub fn ready(&self, now: u64) -> bool {
        !self.shells.is_empty() || (!self.agents.is_empty() && self.agent_slot(now))
    }

    /// Whether an agent may be handed out at `now`: a slot is free and the last one is [`SPACING_MS`] old.
    fn agent_slot(&self, now: u64) -> bool {
        self.gated.len() < self.max_agents && self.last_agent.is_none_or(|at| now >= at.saturating_add(SPACING_MS))
    }

    /// `id`'s program (from its `lane`) starts at `now`, queued or asked for: it is resuming until
    /// [`Sched::started`] or [`Sched::spawn_failed`]. An agent holds its slot from now, and an unsuccessful exit
    /// within its early window is a failure.
    pub fn start(&mut self, id: &TerminalId, lane: Lane, now: u64) {
        self.taken.retain(|other| other != id);
        self.starting.push(id.clone());
        if lane == Lane::Shell {
            return;
        }
        if let Some(slot) = self.gated.iter_mut().find(|(other, _)| other == id) {
            slot.1 = now;
        }
        self.launches += 1;
        self.launched.retain(|launch| launch.id != *id);
        self.launched.push(Launch {
            id: id.clone(),
            started: now,
            number: self.launches,
        });
    }

    /// `id`'s program runs (its live count includes it): it is no longer resuming.
    pub fn started(&mut self, id: &TerminalId) {
        self.taken.retain(|other| other != id);
        self.starting.retain(|other| other != id);
    }

    /// `id` printed output: its slot is free. Returns whether it held one.
    pub fn output(&mut self, id: &TerminalId) -> bool {
        drop_id(&mut self.gated, id).is_some()
    }

    /// `id`'s program did not start: its slot is free; one handed out by [`Sched::due`] or being started is still
    /// resuming until [`Sched::retry`] or [`Sched::cancel`].
    pub fn spawn_failed(&mut self, id: &TerminalId) {
        if let Some(at) = self.starting.iter().position(|other| other == id) {
            self.starting.remove(at);
            self.taken.push(id.clone());
        }
        drop_id(&mut self.gated, id);
        self.launched.retain(|launch| launch.id != *id);
    }

    /// `id`'s program ended at `now` with (`code`, `signal`): its slot is free. Returns the launch when this was a
    /// resume launch that failed early: that one is resuming again from now on, until [`Sched::settle`] (or
    /// [`Sched::cancel`]).
    pub fn exited(&mut self, id: &TerminalId, (code, signal): (Option<i32>, Option<i32>), now: u64) -> Option<u64> {
        drop_id(&mut self.gated, id);
        let at = self.launched.iter().position(|launch| launch.id == *id)?;
        let launch = self.launched.remove(at);
        let early = retry::early_failure(code, signal, launch.started, now);
        early.then(|| {
            self.failed.push((id.clone(), launch.number));
            launch.number
        })
    }

    /// The early failure of `id`'s `launch` was recorded with `retry` (its next attempt, if any, joins `lane` at
    /// the recorded time, see [`Sched::retry`]), or was not (`None`: nothing is retried). Ignored once that failure
    /// is no longer pending (cancelled, or the terminal started anew): it never touches a later launch.
    pub fn settle(&mut self, id: &TerminalId, launch: u64, retry: Option<&Retry>, lane: Lane, now: u64, wall: u64) {
        let Some(at) = self
            .failed
            .iter()
            .position(|(other, number)| other == id && *number == launch)
        else {
            return;
        };
        self.failed.remove(at);
        if let Some(retry) = retry {
            self.reschedule(id, retry, lane, now, wall);
        }
    }

    /// `id`'s launch failed to start and its record took `retry`: its next attempt, if any, joins `lane` at the
    /// recorded time (`retry.next_at_ms` on the wall clock, which reads `wall` now that the monotonic clock reads
    /// `now`).
    pub fn retry(&mut self, id: &TerminalId, retry: &Retry, lane: Lane, now: u64, wall: u64) {
        self.taken.retain(|other| other != id);
        self.reschedule(id, retry, lane, now, wall);
    }

    fn reschedule(&mut self, id: &TerminalId, retry: &Retry, lane: Lane, now: u64, wall: u64) {
        self.backoff.retain(|(other, ..)| other != id);
        if retry.eligible {
            self.defer(
                id.clone(),
                now.saturating_add(retry.next_at_ms.saturating_sub(wall)),
                lane,
            );
        }
    }

    /// The agent launches whose early window has passed at `now`: they recovered.
    pub fn settled(&mut self, now: u64) -> Vec<TerminalId> {
        let (done, open): (Vec<_>, Vec<_>) = self
            .launched
            .drain(..)
            .partition(|launch| now >= launch.started.saturating_add(retry::EARLY_MS));
        self.launched = open;
        done.into_iter().map(|launch| launch.id).collect()
    }

    /// `id` was closed, stopped by the user or its worktree removed: nothing more is launched or retried for it. A
    /// start under way still ends in [`Sched::started`] or [`Sched::spawn_failed`].
    pub fn cancel(&mut self, id: &TerminalId) {
        self.shells.retain(|other| other != id);
        self.agents.retain(|other| other != id);
        self.taken.retain(|other| other != id);
        drop_id(&mut self.gated, id);
        self.backoff.retain(|(other, ..)| other != id);
        self.parked.retain(|(other, ..)| other != id);
        self.launched.retain(|launch| launch.id != *id);
        self.failed.retain(|(other, _)| other != id);
    }

    /// The terminals waiting to come back, each once: queued, being launched, failed and not yet rescheduled, in
    /// backoff or parked (the `core` event's `resuming`, and the daemon's pending work).
    pub fn resuming(&self) -> Vec<TerminalId> {
        let mut out: Vec<TerminalId> = Vec::new();
        let all = self
            .shells
            .iter()
            .chain(&self.agents)
            .chain(&self.taken)
            .chain(&self.starting)
            .chain(self.failed.iter().map(|(id, _)| id))
            .chain(self.backoff.iter().map(|(id, ..)| id))
            .chain(self.parked.iter().map(|(id, ..)| id));
        for id in all {
            if !out.contains(id) {
                out.push(id.clone());
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "sched_tests.rs"]
mod tests;
