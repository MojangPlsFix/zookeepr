//! Collects errors where they are logged and hands them to a writer off that thread, which may be the UI's. No thread
//! waits while there is nothing to write, and a burst of one error is one write with its count.

use std::mem;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::{KeptError, add};

/// How often [`Recorder::flush`] looks whether a write under way is over.
const POLL: Duration = Duration::from_millis(5);

#[derive(Default)]
struct Pending {
    errors: Vec<KeptError>,
    /// A thread is writing and will look again.
    draining: bool,
}

struct Inner {
    pending: Mutex<Pending>,
    /// Held from taking the pending errors until they are written.
    writing: Mutex<()>,
    write: Box<dyn Fn(Vec<KeptError>) + Send + Sync>,
    pause: Duration,
}

/// The errors on their way to the file.
#[derive(Clone)]
pub struct Recorder(Arc<Inner>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Inner {
    /// Writes what is pending; the caller holds `writing`.
    fn write_pending(&self) {
        let errors = mem::take(&mut lock(&self.pending).errors);
        if !errors.is_empty() {
            (self.write)(errors);
        }
    }

    fn drain(&self) {
        loop {
            {
                let _writing = lock(&self.writing);
                self.write_pending();
            }
            thread::sleep(self.pause);
            let mut pending = lock(&self.pending);
            if pending.errors.is_empty() {
                pending.draining = false;
                return;
            }
        }
    }
}

impl Recorder {
    /// `write` adds a batch to the file; it runs at most once per `pause`, never twice at a time.
    pub fn new(pause: Duration, write: impl Fn(Vec<KeptError>) + Send + Sync + 'static) -> Recorder {
        Recorder(Arc::new(Inner {
            pending: Mutex::default(),
            writing: Mutex::default(),
            write: Box::new(write),
            pause,
        }))
    }

    /// Takes `error`; it is written soon, on another thread.
    pub fn record(&self, error: KeptError) {
        {
            let mut pending = lock(&self.0.pending);
            add(&mut pending.errors, error);
            if mem::replace(&mut pending.draining, true) {
                return;
            }
        }
        let inner = Arc::clone(&self.0);
        let spawned = thread::Builder::new()
            .name("zk-errors".to_owned())
            .spawn(move || inner.drain());
        if spawned.is_err() {
            // The next error, or the flush at the end, tries again.
            lock(&self.0.pending).draining = false;
        }
    }

    /// Writes what is pending on this thread, waiting at most `patience` for a write under way: before the process
    /// ends, and in the panic hook, where the panicking thread may be the one that writes.
    pub fn flush(&self, patience: Duration) {
        let start = Instant::now();
        loop {
            if let Ok(_writing) = self.0.writing.try_lock() {
                return self.0.write_pending();
            }
            if start.elapsed() >= patience {
                return;
            }
            thread::sleep(POLL);
        }
    }
}
