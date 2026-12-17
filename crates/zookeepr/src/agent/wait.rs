//! `agent wait --until turn-end` (M3.C3, D38, D44, PLAN §Status pipeline): when a watched agent's turn has ended.
//! Pure: the daemon feeds [`Watch::observe`] the agent's status after every change and answers the waiter when it
//! returns a reason.
//!
//! A turn ends when `completion_gen` advanced past its value at call time (`done`, or `error` for a failed turn);
//! the agent *became* blocked (`blocked`: no result, `completion_gen` unchanged); an interrupted turn went idle
//! (`interrupted`); the root was cleared (`cleared`); or the program exited (`exited`, also when it already had).
//! Repeated identical reports, child-`id` reports, `msg`-only changes and `blocked → working` end nothing.

use zookeepr_proto::model::{AgentStatus, Completion, Reason, Word};

/// One agent being waited on, from its status at call time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Watch {
    base_gen: u32,
    base_seq: u64,
    /// Whether the agent is in a blocked spell already counted: a spell is reported once, when it begins.
    blocked: bool,
}

impl Watch {
    /// Watches from `status` as it is now.
    pub fn new(status: &AgentStatus) -> Watch {
        Watch {
            base_gen: status.completion_gen,
            base_seq: status.seq,
            blocked: status.word == Some(Word::Blocked),
        }
    }

    /// Why the turn ended in `status`, `running` being whether the program still runs; `None` while it goes on.
    pub fn observe(&mut self, status: &AgentStatus, running: bool) -> Option<Reason> {
        if status.completion_gen != self.base_gen {
            return Some(match status.completion {
                Some(Completion::Error) => Reason::Error,
                _ => Reason::Done,
            });
        }
        if status.word == Some(Word::Blocked) {
            if !self.blocked {
                self.blocked = true;
                return Some(Reason::Blocked);
            }
        } else {
            self.blocked = false;
        }
        if !running {
            return Some(Reason::Exited);
        }
        if status.seq == self.base_seq {
            return None;
        }
        match (status.word, status.last_reason) {
            (Some(Word::Idle), Some(Reason::Interrupted)) => Some(Reason::Interrupted),
            (None, Some(Reason::Cleared)) => Some(Reason::Cleared),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "wait_tests.rs"]
mod tests;
