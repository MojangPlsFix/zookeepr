//! Queueing and wait decisions of the runner (pure): the permit gate, the poll schedule, request validation.

use std::time::Duration;

/// Longest sleep between two `try_wait` polls of a running child.
pub const TICK: Duration = Duration::from_millis(5);

/// Counting-semaphore state: at most `limit` permits are held at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gate {
    limit: usize,
    in_use: usize,
}

impl Gate {
    #[must_use]
    pub const fn new(limit: usize) -> Self {
        Self { limit, in_use: 0 }
    }

    /// Take a permit when one is free.
    pub fn try_acquire(&mut self) -> bool {
        if self.in_use < self.limit {
            self.in_use += 1;
            true
        } else {
            false
        }
    }

    /// Return a permit. A release without a held permit is ignored.
    pub fn release(&mut self) {
        self.in_use = self.in_use.saturating_sub(1);
    }

    #[must_use]
    pub const fn in_use(&self) -> usize {
        self.in_use
    }
}

/// What to do while a child is still running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Poll {
    Sleep(Duration),
    TimedOut,
}

/// Decide the next step from the time already spent: sleep at most [`TICK`], never past the deadline.
#[must_use]
pub fn poll(elapsed: Duration, timeout: Duration) -> Poll {
    if elapsed >= timeout {
        Poll::TimedOut
    } else {
        Poll::Sleep((timeout - elapsed).min(TICK))
    }
}

/// `true` when `argv` names a program to run.
#[must_use]
pub fn has_program(argv: &[String]) -> bool {
    argv.first().is_some_and(|p| !p.is_empty())
}
