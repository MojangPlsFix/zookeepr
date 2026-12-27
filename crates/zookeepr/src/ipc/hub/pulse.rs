//! What wakes the `agent wait`ers.

use std::sync::{Condvar, Mutex, PoisonError};

/// A counter that moves whenever a terminal's record or status changes, a timeout falls due or a waiter's client
/// leaves, and wakes the `agent wait`ers: each reads it before it takes its inbox, so a change delivered between
/// the take and the wait is not slept through.
#[derive(Default)]
pub(crate) struct Pulse {
    count: Mutex<u64>,
    moved: Condvar,
}

impl Pulse {
    pub(crate) fn now(&self) -> u64 {
        *self.count.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn bump(&self) {
        *self.count.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.moved.notify_all();
    }

    /// Blocks until the count is past `seen`, or `limit` has passed (`None`: no limit).
    pub(crate) fn wait_past(&self, seen: u64, limit: Option<std::time::Duration>) {
        let guard = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        match limit {
            Some(limit) => drop(
                self.moved
                    .wait_timeout_while(guard, limit, |count| *count <= seen)
                    .unwrap_or_else(PoisonError::into_inner),
            ),
            None => drop(
                self.moved
                    .wait_while(guard, |count| *count <= seen)
                    .unwrap_or_else(PoisonError::into_inner),
            ),
        }
    }
}
