//! A session's input on its way to the PTY's writer thread: the queue and the writer's wakeup.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use zookeepr_proto::msg::RejectReason;

use crate::term::queue::{Guard, May, Next, Queue};

/// How soon a guarded part is asked for again that could not be told ([`May::Later`]).
const AGAIN: Duration = Duration::from_millis(10);

/// The input queue and the writer's wakeup.
#[derive(Default)]
pub(super) struct Input {
    queue: Mutex<Queue>,
    ready: Condvar,
}

/// The PTY writer's item source: blocks until the next item, ends when the queue closes.
pub(super) struct Writer(pub(super) Arc<Input>);

impl Input {
    pub(super) fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn admit(&self, bytes: Vec<u8>) -> Result<(), RejectReason> {
        self.lock().admit(bytes)?;
        self.ready.notify_one();
        Ok(())
    }

    pub(super) fn admit_then(&self, bytes: Vec<u8>, tail: Vec<u8>, delay: Duration) -> Result<(), RejectReason> {
        self.lock().admit_then(bytes, tail, delay)?;
        self.ready.notify_one();
        Ok(())
    }

    pub(super) fn admit_parts(&self, parts: Vec<Vec<u8>>, delay: Duration) -> Result<(), RejectReason> {
        self.lock().admit_parts(parts, delay)?;
        self.ready.notify_one();
        Ok(())
    }

    pub(super) fn admit_guarded(&self, parts: Vec<Vec<u8>>, delay: Duration, guard: Guard) -> Result<(), RejectReason> {
        self.lock().admit_guarded(parts, delay, guard)?;
        self.ready.notify_one();
        Ok(())
    }

    pub(super) fn reply(&self, bytes: &[u8]) {
        if self.lock().reply(bytes) {
            self.ready.notify_one();
        } else {
            tracing::warn!(
                bytes = bytes.len(),
                "terminal reply dropped: reply reserve full or terminal closed"
            );
        }
    }

    pub(super) fn close(&self) {
        self.lock().close();
        self.ready.notify_all();
    }
}

impl Iterator for Writer {
    type Item = Vec<u8>;

    /// Called once the previous item was written whole: the delay of a send's Enter counts from here.
    fn next(&mut self) -> Option<Vec<u8>> {
        let mut queue = self.0.lock();
        loop {
            let now = Instant::now();
            match queue.take_next(now) {
                Next::Write(item) => return Some(item),
                Next::Ask(guard, part) => {
                    // It looks at the screen, whose lock is taken before the queue's.
                    drop(queue);
                    let may = guard.may(part);
                    queue = self.0.lock();
                    queue.told(may);
                    if may == May::Later {
                        let waited = self.0.ready.wait_timeout(queue, AGAIN);
                        queue = waited.unwrap_or_else(PoisonError::into_inner).0;
                    }
                }
                Next::End => return None,
                Next::Wait => queue = self.0.ready.wait(queue).unwrap_or_else(PoisonError::into_inner),
                Next::Until(at) => {
                    let (woken, _) = self
                        .0
                        .ready
                        .wait_timeout(queue, at.saturating_duration_since(now))
                        .unwrap_or_else(PoisonError::into_inner);
                    queue = woken;
                }
            }
        }
    }
}
