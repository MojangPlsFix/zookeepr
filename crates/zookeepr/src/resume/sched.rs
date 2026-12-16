//! When resumes launch (D41, PLAN §Persistence and auto-resume order): every queued shell first, then agents in
//! queue order with at most `max_parallel_agents` started but not yet released (released by their first output or
//! [`RELEASE_MS`] after their start), and backoff retries when their delay has passed. Times are wall ms on the
//! daemon clock.

use std::collections::VecDeque;

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::Retry;

use super::retry;

/// An agent that has not printed anything frees its slot this long after its start.
pub const RELEASE_MS: u64 = 3_000;

/// The resume schedule of one daemon.
#[derive(Debug, Default)]
pub struct Sched {
    shells: VecDeque<TerminalId>,
    agents: VecDeque<TerminalId>,
    /// At least 1.
    max_agents: usize,
    /// Agents started and not yet released, with their start.
    gated: Vec<(TerminalId, u64)>,
    /// Retries due at the given time.
    backoff: Vec<(TerminalId, u64)>,
    /// Agent resume launches still inside the early-failure window, with their launch.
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

    /// The terminals to launch at `now`, in order: every queued shell, then agents while a slot is free, then the
    /// retries whose delay has passed. Each agent returned holds a slot from `now`.
    pub fn due(&mut self, now: u64) -> Vec<TerminalId> {
        self.gated
            .retain(|(_, started)| now < started.saturating_add(RELEASE_MS));
        let mut out: Vec<TerminalId> = self.shells.drain(..).collect();
        while self.gated.len() < self.max_agents
            && let Some(agent) = self.agents.pop_front()
        {
            self.gated.push((agent.clone(), now));
            out.push(agent);
        }
        let (due, later): (Vec<_>, Vec<_>) = self.backoff.drain(..).partition(|(_, at)| *at <= now);
        self.backoff = later;
        out.extend(due.into_iter().map(|(id, _)| id));
        out
    }

    /// The next time [`Sched::due`] has something to do: a retry, or a slot release while agents wait.
    pub fn wake(&self) -> Option<u64> {
        let release = (!self.agents.is_empty())
            .then(|| {
                self.gated
                    .iter()
                    .map(|(_, started)| started.saturating_add(RELEASE_MS))
                    .min()
            })
            .flatten();
        let retry = self.backoff.iter().map(|(_, at)| *at).min();
        match (release, retry) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Whether launches wait now (queued shells, or agents with a free slot).
    pub fn ready(&self) -> bool {
        !self.shells.is_empty() || (!self.agents.is_empty() && self.gated.len() < self.max_agents)
    }

    /// Agent `id`'s resume was launched at `now`: an unsuccessful exit within the early window is a failure.
    pub fn launched(&mut self, id: &TerminalId, now: u64) {
        drop_id(&mut self.launched, id);
        self.launched.push((id.clone(), now));
    }

    /// `id` printed output: its slot is free.
    pub fn output(&mut self, id: &TerminalId) {
        drop_id(&mut self.gated, id);
    }

    /// `id`'s launch failed at `now` after `prev`: its slot is free, and the returned retry state is armed when
    /// another attempt is due.
    pub fn spawn_failed(&mut self, id: &TerminalId, prev: Option<&Retry>, now: u64) -> Retry {
        drop_id(&mut self.gated, id);
        drop_id(&mut self.launched, id);
        self.fail(id, prev, now)
    }

    /// `id`'s program ended at `now` with (`code`, `signal`). A resume launch that failed early returns its new
    /// retry state (armed when another attempt is due); any other end returns `None` and nothing is retried.
    pub fn exited(
        &mut self,
        id: &TerminalId,
        (code, signal): (Option<i32>, Option<i32>),
        prev: Option<&Retry>,
        now: u64,
    ) -> Option<Retry> {
        drop_id(&mut self.gated, id);
        let launched = drop_id(&mut self.launched, id)?;
        retry::early_failure(code, signal, launched, now).then(|| self.fail(id, prev, now))
    }

    fn fail(&mut self, id: &TerminalId, prev: Option<&Retry>, now: u64) -> Retry {
        let next = retry::failed(prev, now);
        drop_id(&mut self.backoff, id);
        if next.eligible {
            self.backoff.push((id.clone(), next.next_at_ms));
        }
        next
    }

    /// `id` was closed, stopped by the user or its worktree removed: nothing more is launched or retried for it.
    pub fn cancel(&mut self, id: &TerminalId) {
        self.shells.retain(|other| other != id);
        self.agents.retain(|other| other != id);
        drop_id(&mut self.gated, id);
        drop_id(&mut self.backoff, id);
        drop_id(&mut self.launched, id);
    }

    /// The terminals waiting to come back: queued, or in backoff (the `core` event's `resuming`).
    pub fn resuming(&self) -> Vec<TerminalId> {
        self.shells
            .iter()
            .chain(&self.agents)
            .chain(self.backoff.iter().map(|(id, _)| id))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
#[path = "sched_tests.rs"]
mod tests;
