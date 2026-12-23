//! The write side of one state file: synchronous commits, debounced cosmetic writes, flush on exit.
//!
//! Callers hand over the full serialized state (`to_bytes`), at the change or once it is due; the latest bytes win. `Debouncer` decides *when*;
//! `publish` does the IO. `poll` is the single time-driven entry point, so a test with a manual clock can drive it
//! without a thread; `run_flusher` is a thin loop that sleeps until the deadline and calls it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::debounce::Debouncer;
use super::io::Env;
use super::publish::{PublishError, publish};

#[derive(Default)]
struct State {
    /// Latest cosmetic bytes not yet published.
    pending: Option<Vec<u8>>,
    debounce: Debouncer,
    shutdown: bool,
    /// The last failure of a background publication (it is retried after another debounce window).
    background_error: Option<PublishError>,
}

pub struct Writer {
    env: Env,
    file: PathBuf,
    /// Serializes publications; always taken before `state`.
    publish_lock: Mutex<()>,
    state: Mutex<State>,
    wake: Condvar,
}

/// Bytes whose time has come.
#[must_use = "bytes that are not published are lost"]
pub struct Due<'a> {
    bytes: Vec<u8>,
    writer: &'a Writer,
    _publishing: MutexGuard<'a, ()>,
}

impl Due<'_> {
    /// Returns whether they were published. A failure is kept for `take_background_error` and retried after another
    /// window.
    pub fn publish(self) -> bool {
        match publish(&self.writer.env, &self.writer.file, &self.bytes) {
            Ok(()) => true,
            Err(e) => {
                self.writer.restore(self.bytes);
                lock(&self.writer.state).background_error = Some(e);
                false
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Writer {
    pub fn new(env: Env, file: impl Into<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            env,
            file: file.into(),
            publish_lock: Mutex::new(()),
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
        })
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Cosmetic change: remember `bytes` and publish them `DEBOUNCE_MS` after the first unpublished change.
    pub fn schedule(&self, bytes: Vec<u8>) {
        let now = self.env.clock.mono_ms();
        let mut st = lock(&self.state);
        st.pending = Some(bytes);
        st.debounce.mark(now);
        drop(st);
        self.wake.notify_one();
    }

    /// A change whose bytes the caller still has and hands over once they are due: `wait_ms` from now, or earlier with
    /// another change.
    pub fn expect_within(&self, wait_ms: u64) {
        let now = self.env.clock.mono_ms();
        lock(&self.state).debounce.mark_within(now, wait_ms);
        self.wake.notify_one();
    }

    /// Whether a publication is due.
    pub fn is_due(&self) -> bool {
        lock(&self.state).debounce.is_due(self.env.clock.mono_ms())
    }

    /// Resume-relevant change: publish `bytes` before returning. They supersede any pending cosmetic bytes.
    pub fn commit(&self, bytes: &[u8]) -> Result<(), PublishError> {
        let _publishing = lock(&self.publish_lock);
        {
            let mut st = lock(&self.state);
            st.pending = None;
            st.debounce.clear();
        }
        publish(&self.env, &self.file, bytes)
    }

    /// Publishes pending cosmetic bytes now (clean exit). `Ok` when nothing was pending. On failure the bytes stay
    /// pending so the flush can be retried.
    pub fn flush(&self) -> Result<(), PublishError> {
        let _publishing = lock(&self.publish_lock);
        let bytes = {
            let mut st = lock(&self.state);
            st.debounce.clear();
            st.pending.take()
        };
        let Some(bytes) = bytes else { return Ok(()) };
        publish(&self.env, &self.file, &bytes).inspect_err(|_| self.restore(bytes))
    }

    /// Takes the pending cosmetic bytes if their debounce deadline has passed. A change from now on starts a deadline
    /// of its own, and every other publication waits until these are published.
    pub fn take_due(&self) -> Option<Due<'_>> {
        let publishing = lock(&self.publish_lock);
        let mut st = lock(&self.state);
        if !st.debounce.is_due(self.env.clock.mono_ms()) {
            return None;
        }
        st.debounce.clear();
        Some(Due {
            bytes: st.pending.take()?,
            writer: self,
            _publishing: publishing,
        })
    }

    /// Publishes what [`Writer::take_due`] takes. Returns whether it published.
    pub fn poll(&self) -> bool {
        self.take_due().is_some_and(Due::publish)
    }

    /// Puts unpublished bytes back (unless newer ones arrived) and restarts the debounce window.
    fn restore(&self, bytes: Vec<u8>) {
        let now = self.env.clock.mono_ms();
        let mut st = lock(&self.state);
        if st.pending.is_none() {
            st.pending = Some(bytes);
        }
        st.debounce.mark(now);
    }

    /// Milliseconds until the next debounced publication is due; `None` when nothing is pending.
    pub fn wait_ms(&self) -> Option<u64> {
        lock(&self.state).debounce.wait_ms(self.env.clock.mono_ms())
    }

    pub fn take_background_error(&self) -> Option<PublishError> {
        lock(&self.state).background_error.take()
    }

    /// Spawns the thread that calls `poll` when a deadline passes. It exits after `shutdown`.
    pub fn run_flusher(self: &Arc<Self>) -> std::io::Result<JoinHandle<()>> {
        let me = Arc::clone(self);
        thread::Builder::new()
            .name("store-flush".to_owned())
            .spawn(move || me.flusher_loop())
    }

    fn flusher_loop(&self) {
        loop {
            let mut st = lock(&self.state);
            loop {
                if st.shutdown {
                    return;
                }
                match st.debounce.wait_ms(self.env.clock.mono_ms()) {
                    Some(0) => break,
                    None => st = self.wake.wait(st).unwrap_or_else(PoisonError::into_inner),
                    Some(ms) => {
                        st = self
                            .wake
                            .wait_timeout(st, Duration::from_millis(ms))
                            .unwrap_or_else(PoisonError::into_inner)
                            .0;
                    }
                }
            }
            drop(st);
            self.poll();
        }
    }

    /// Stops the flusher (join its handle separately) and synchronously publishes what is pending.
    pub fn shutdown(&self) -> Result<(), PublishError> {
        lock(&self.state).shutdown = true;
        self.wake.notify_all();
        self.flush()
    }
}
