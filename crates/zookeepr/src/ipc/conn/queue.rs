//! What waits for one client: its outbound queue and the socket it goes to. A queue past its cap shuts the socket down,
//! which also unblocks a writer stuck on a full socket buffer.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use zookeepr_proto::frame::encode_msg;

use crate::core::app::silent;
use crate::core::queue::{OutQueue, Pop, Push};
use crate::ipc::clock::DaemonClock;
use crate::ipc::platform::{self, Stream};
use crate::term::attach::Outlet;

/// Encodes one `MSG` frame. Fails only for a message over the 16 MiB payload cap.
pub(crate) fn encode<T: Serialize>(msg: &T) -> Option<Arc<[u8]>> {
    let mut out = Vec::new();
    match encode_msg(&mut out, msg) {
        Ok(()) => Some(out.into()),
        Err(err) => {
            tracing::error!(%err, "cannot encode a stream-0 message");
            None
        }
    }
}

/// One item for the writer.
pub(crate) enum Out {
    /// A stream-0 frame, counted toward the cap.
    Msg(Arc<[u8]>),
    /// Attach-stream frames.
    Frames(Vec<u8>),
    /// Runs once everything before it is written and flushed.
    Written(Box<dyn FnOnce() + Send>),
}

impl AsRef<[u8]> for Out {
    fn as_ref(&self) -> &[u8] {
        match self {
            Out::Msg(frame) => frame,
            Out::Frames(frames) => frames,
            Out::Written(_) => &[],
        }
    }
}

/// The outbound queue of one client plus the socket handle used to shut it down.
pub(crate) struct ClientQueue {
    queue: Mutex<OutQueue<Out>>,
    ready: Condvar,
    sock: Stream,
    clock: Arc<DaemonClock>,
    /// Since when (monotonic ms, plus 1) the client owes the credit of live output; 0 while it owes none.
    owed: AtomicU64,
}

impl ClientQueue {
    pub(crate) fn new(cap: usize, sock: Stream, clock: Arc<DaemonClock>) -> Self {
        Self {
            queue: Mutex::new(OutQueue::new(cap)),
            ready: Condvar::new(),
            sock,
            clock,
            owed: AtomicU64::new(0),
        }
    }

    /// Whether the client left live output unanswered for so long that nobody can be looking at it.
    pub(crate) fn silent(&self) -> bool {
        silent(self.owed.load(Ordering::Relaxed).checked_sub(1), self.clock.mono_ms())
    }

    /// Something came from the client. Whether it was silent until now.
    pub(crate) fn heard(&self) -> bool {
        let was = self.silent();
        self.owed.store(0, Ordering::Relaxed);
        was
    }

    fn lock(&self) -> MutexGuard<'_, OutQueue<Out>> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues one encoded stream-0 frame; `false` when the client is gone or was just shut down for passing the
    /// cap.
    pub(crate) fn push(&self, frame: Arc<[u8]>) -> bool {
        let pushed = self.lock().push(Out::Msg(frame));
        self.queued(pushed)
    }

    /// Queues an item outside the cap; `false` when the client is gone.
    fn push_free(&self, item: Out) -> bool {
        let pushed = self.lock().push_free(item);
        self.queued(pushed)
    }

    fn queued(&self, pushed: Push) -> bool {
        match pushed {
            Push::Queued => {
                self.ready.notify_one();
                true
            }
            Push::Overflow => {
                tracing::warn!("client outbound queue passed its cap; shutting the client down");
                self.shut();
                false
            }
            Push::Closed => false,
        }
    }

    /// The next item to write; blocks while the queue is open and empty when `block` is set.
    pub(crate) fn next(&self, block: bool) -> Pop<Out> {
        let mut queue = self.lock();
        loop {
            match queue.pop() {
                Pop::Empty if block => queue = self.ready.wait(queue).unwrap_or_else(PoisonError::into_inner),
                pop => return pop,
            }
        }
    }

    /// Graceful close: the writer flushes what is queued, then shuts the socket down.
    pub(crate) fn close(&self) {
        self.lock().close();
        self.ready.notify_all();
    }

    /// Drops what is queued and shuts the socket down now.
    pub(crate) fn kill(&self) {
        self.lock().kill();
        self.shut();
    }

    fn shut(&self) {
        self.ready.notify_all();
        // An already shut-down or reset socket is the state we want.
        let _ = platform::sys_shutdown(&self.sock);
    }
}

impl Outlet for ClientQueue {
    fn send(&self, frames: Vec<u8>) -> bool {
        self.push_free(Out::Frames(frames))
    }

    fn after_written(&self, done: Box<dyn FnOnce() + Send>) -> bool {
        self.push_free(Out::Written(done))
    }

    fn owes_credit(&self) {
        // The oldest debt counts.
        let since = self.clock.mono_ms() + 1;
        let _ = self
            .owed
            .compare_exchange(0, since, Ordering::Relaxed, Ordering::Relaxed);
    }

    fn owes_nothing(&self) {
        self.owed.store(0, Ordering::Relaxed);
    }
}
