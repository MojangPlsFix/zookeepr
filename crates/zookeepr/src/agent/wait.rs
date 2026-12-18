//! `agent wait --until turn-end` (M3.C3, D38, D44, PLAN §Status pipeline): when a watched agent's turn has ended.
//! Pure: the daemon feeds [`Watch::observe`] every change published for the agent's terminal since the wait began,
//! in order, and answers the waiter with the first reason it returns. Each change is judged against the one
//! before it, never against the latest snapshot alone, so a spell that is over by the time the waiter looks still
//! counts, and an earlier event the record still mentions never does.
//!
//! A turn ends when `completion_gen` advanced past its value at call time (`done`, or `error` for a failed turn);
//! the agent *became* blocked (`blocked`: no result, `completion_gen` unchanged); a turn in progress went idle
//! without a result (`interrupted`); the root was cleared (`cleared`); or the program exited (`exited`, also when
//! it already had), unless its record waits to be resumed (`pending`, `backoff`). Repeated identical reports,
//! child-`id` reports, `msg`-only changes, a result being seen and `blocked → working` end nothing.

use zookeepr_proto::model::{AgentStatus, Completion, Reason, TermState, Word};

/// One published change to a watched agent's terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// A `status` event.
    Status(AgentStatus),
    /// An `upsert` of its record: whether its program runs, and the record's state (when it does not).
    Record { running: bool, state: Option<TermState> },
    /// Its tab was closed.
    Removed,
}

/// Whether an agent whose program runs (`running`) or whose record is in `state` is gone for a waiter: its
/// program does not run and its record does not wait to be resumed.
pub fn gone(running: bool, state: Option<&TermState>) -> bool {
    !running && !matches!(state, Some(TermState::Pending | TermState::Backoff))
}

/// One agent being waited on, from its status at call time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Watch {
    base_gen: u32,
    /// The latest status seen: a `status` event at or before its `seq` is already counted.
    last: AgentStatus,
}

impl Watch {
    /// Watches from `status` as it is now.
    pub fn new(status: AgentStatus) -> Watch {
        Watch {
            base_gen: status.completion_gen,
            last: status,
        }
    }

    /// The latest status seen.
    pub fn last(&self) -> &AgentStatus {
        &self.last
    }

    /// Why `change` ended the turn; `None` while it goes on.
    pub fn observe(&mut self, change: &Change) -> Option<Reason> {
        match change {
            Change::Status(status) => self.status(status),
            Change::Record { running, state } => gone(*running, state.as_ref()).then_some(Reason::Exited),
            Change::Removed => Some(Reason::Exited),
        }
    }

    fn status(&mut self, status: &AgentStatus) -> Option<Reason> {
        if status.seq <= self.last.seq {
            return None;
        }
        let before = std::mem::replace(&mut self.last, status.clone()).word;
        if status.completion_gen != self.base_gen {
            return Some(match status.completion {
                Some(Completion::Error) => Reason::Error,
                _ => Reason::Done,
            });
        }
        let in_turn = matches!(before, Some(Word::Working | Word::Blocked));
        match (status.word, status.last_reason) {
            (Some(Word::Blocked), _) if before != Some(Word::Blocked) => Some(Reason::Blocked),
            (Some(Word::Idle), Some(Reason::Interrupted)) if in_turn => Some(Reason::Interrupted),
            (None, Some(Reason::Cleared)) if before.is_some() => Some(Reason::Cleared),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "wait_tests.rs"]
mod tests;
