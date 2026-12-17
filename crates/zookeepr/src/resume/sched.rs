//! When resumes launch (D41, PLAN §Persistence and auto-resume order): every queued shell first, then agents in
//! queue order with at most `max_parallel_agents` started but not yet released (released by their first output or
//! [`RELEASE_MS`] after their start), and backoff retries once their delay has passed, back through the same
//! queues (a retried agent waits for a slot like any other). An agent resume launch that outlives the early window
//! ([`retry::EARLY_MS`]) has recovered. Times are ms on the daemon's monotonic clock; each window starts when its
//! launch actually started.

use std::collections::VecDeque;

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::Retry;

use super::retry;

/// An agent that has not printed anything frees its slot this long after its start.
pub const RELEASE_MS: u64 = 3_000;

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
    /// Handed out by [`Sched::due`], or failed, and neither started, rescheduled nor cancelled yet.
    taken: Vec<TerminalId>,
    /// Agent resume launches still inside the early-failure window, with their start.
    launched: Vec<(TerminalId, u64)>,
}

fn drop_id(list: &mut Vec<(TerminalId, u64)>, id: &TerminalId) -> Option<u64> {
    let at = list.iter().position(|(other, _)| other == id)?;
    Some(list.remove(at).1)
}

impl Sched {
    /// A schedule that starts `max_parallel_agents` agents at a time (0 counts as 1).
    pub fn new(max_parallel_agents: u32) -> Sched {
        Sched {
            max_agents: usize::try_from(max_parallel_agents.max(1)).unwrap_or(usize::MAX),
            ..Sched::default()
        }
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

    /// The terminals to launch at `now`, in order: the retries whose delay has passed join the back of their
    /// queues, then every queued shell, then agents while a slot is free. Each agent returned holds a slot from
    /// `now` (until [`Sched::launched`] says when it started); each terminal returned is still resuming until it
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
        while self.gated.len() < self.max_agents
            && let Some(agent) = self.agents.pop_front()
        {
            self.gated.push((agent.clone(), now));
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
                self.gated
                    .iter()
                    .map(|(_, started)| started.saturating_add(RELEASE_MS))
                    .min()
            })
            .flatten();
        let retry = self.backoff.iter().map(|(_, at, _)| *at);
        let settle = self
            .launched
            .iter()
            .map(|(_, started)| started.saturating_add(retry::EARLY_MS));
        release.into_iter().chain(retry).chain(settle).min()
    }

    /// Whether launches wait now (queued shells, or agents with a free slot).
    pub fn ready(&self) -> bool {
        !self.shells.is_empty() || (!self.agents.is_empty() && self.gated.len() < self.max_agents)
    }

    /// Agent `id`'s resume started at `now`: its slot is held from then, and an unsuccessful exit within the early
    /// window is a failure.
    pub fn launched(&mut self, id: &TerminalId, now: u64) {
        self.taken.retain(|other| other != id);
        if let Some(slot) = self.gated.iter_mut().find(|(other, _)| other == id) {
            slot.1 = now;
        }
        drop_id(&mut self.launched, id);
        self.launched.push((id.clone(), now));
    }

    /// Shell `id`'s resume started.
    pub fn started(&mut self, id: &TerminalId) {
        self.taken.retain(|other| other != id);
    }

    /// `id` printed output: its slot is free.
    pub fn output(&mut self, id: &TerminalId) {
        drop_id(&mut self.gated, id);
    }

    /// `id`'s launch failed: its slot is free; one handed out by [`Sched::due`] is still resuming until
    /// [`Sched::retry`] or [`Sched::cancel`].
    pub fn spawn_failed(&mut self, id: &TerminalId) {
        drop_id(&mut self.gated, id);
        drop_id(&mut self.launched, id);
    }

    /// `id`'s program ended at `now` with (`code`, `signal`): its slot is free; whether this was a resume launch
    /// that failed early. Such a one is resuming again from now on, its retry scheduled by [`Sched::retry`] once
    /// recorded (or dropped by [`Sched::cancel`]).
    pub fn exited(&mut self, id: &TerminalId, (code, signal): (Option<i32>, Option<i32>), now: u64) -> bool {
        drop_id(&mut self.gated, id);
        let early =
            drop_id(&mut self.launched, id).is_some_and(|launched| retry::early_failure(code, signal, launched, now));
        if early {
            self.taken.push(id.clone());
        }
        early
    }

    /// `id` failed and its record took `retry`: its next attempt, if any, joins `lane` at the recorded time
    /// (`retry.next_at_ms` on the wall clock, which reads `wall` now that the monotonic clock reads `now`).
    pub fn retry(&mut self, id: &TerminalId, retry: &Retry, lane: Lane, now: u64, wall: u64) {
        self.taken.retain(|other| other != id);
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
            .partition(|(_, started)| now >= started.saturating_add(retry::EARLY_MS));
        self.launched = open;
        done.into_iter().map(|(id, _)| id).collect()
    }

    /// `id` was closed, stopped by the user or its worktree removed: nothing more is launched or retried for it.
    pub fn cancel(&mut self, id: &TerminalId) {
        self.shells.retain(|other| other != id);
        self.agents.retain(|other| other != id);
        self.taken.retain(|other| other != id);
        drop_id(&mut self.gated, id);
        self.backoff.retain(|(other, ..)| other != id);
        drop_id(&mut self.launched, id);
    }

    /// The terminals waiting to come back: queued, being launched, or in backoff (the `core` event's `resuming`,
    /// and the daemon's pending work).
    pub fn resuming(&self) -> Vec<TerminalId> {
        self.shells
            .iter()
            .chain(&self.agents)
            .chain(&self.taken)
            .chain(self.backoff.iter().map(|(id, ..)| id))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
#[path = "sched_tests.rs"]
mod tests;
