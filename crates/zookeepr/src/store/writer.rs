//! The write side of one state file: synchronous commits, and changes that may wait for a deadline.
//!
//! The caller keeps the state, and the writer only knows by when the file has to follow it: the bytes are made once
//! they are written, so there is no second copy that could miss a change. Whatever happens to a write, the deadline is
//! gone only once the file holds the state: a failed commit puts it back, and [`Due`] does when it was not published.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::bak_path;
use super::debounce::Debouncer;
use super::io::Env;
use super::load::quarantine;
use super::publish::{PublishError, Stage, publish};

pub struct Writer {
    env: Env,
    file: PathBuf,
    /// Serializes publications; always taken before `debounce`.
    publish_lock: Mutex<()>,
    debounce: Mutex<Debouncer>,
    /// The file holds what this build could not read: it goes aside before the first write.
    unread: AtomicBool,
}

/// The state whose time has come, on its way into the file.
#[must_use = "it is written by `publish`"]
pub struct Due<'a> {
    bytes: Vec<u8>,
    writer: &'a Writer,
    published: bool,
    _publishing: MutexGuard<'a, ()>,
}

impl Due<'_> {
    pub fn publish(mut self) -> Result<(), PublishError> {
        self.writer.publish(&self.bytes)?;
        self.published = true;
        Ok(())
    }
}

/// Not published: it is due again after another window.
impl Drop for Due<'_> {
    fn drop(&mut self) {
        if !self.published {
            self.writer.expect_within(super::DEBOUNCE_MS);
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Writer {
    pub fn new(env: Env, file: impl Into<PathBuf>) -> Arc<Self> {
        Self::over(env, file, false)
    }

    /// The writer of a file that did not load. It stays as it is until something is written; then it is kept beside
    /// ([`quarantine`]), with its `.bak`.
    pub fn over_unread(env: Env, file: impl Into<PathBuf>) -> Arc<Self> {
        Self::over(env, file, true)
    }

    fn over(env: Env, file: impl Into<PathBuf>, unread: bool) -> Arc<Self> {
        Arc::new(Self {
            env,
            file: file.into(),
            publish_lock: Mutex::new(()),
            debounce: Mutex::new(Debouncer::new()),
            unread: AtomicBool::new(unread),
        })
    }

    /// The caller holds `publish_lock`.
    fn publish(&self, bytes: &[u8]) -> Result<(), PublishError> {
        if self.unread.load(Ordering::Acquire) {
            for path in [&self.file, &bak_path(&self.file)] {
                match quarantine(&self.env, path) {
                    Err(source) if source.kind() != ErrorKind::NotFound => {
                        let stage = Stage::Backup;
                        return Err(PublishError { stage, source });
                    }
                    _ => {}
                }
            }
            self.unread.store(false, Ordering::Release);
        }
        publish(&self.env, &self.file, bytes)
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The state changed: the file follows within `wait_ms`, or earlier with another change.
    pub fn expect_within(&self, wait_ms: u64) {
        let now = self.env.clock.mono_ms();
        lock(&self.debounce).mark_within(now, wait_ms);
    }

    /// Publishes `bytes`, the whole state with everything that waits, before returning. When that fails, what waited
    /// still does. So does the state before the change when the file may hold the refused one already.
    pub fn commit(&self, bytes: &[u8]) -> Result<(), PublishError> {
        let _publishing = lock(&self.publish_lock);
        let waited = lock(&self.debounce).take();
        self.publish(bytes).inspect_err(|err| {
            if waited.is_some() || err.committed() {
                let now = self.env.clock.mono_ms();
                let mut debounce = lock(&self.debounce);
                debounce.mark(now);
                if let Some(deadline) = waited {
                    debounce.mark_within(deadline, 0);
                }
            }
        })
    }

    /// The state, from `snapshot`, when its deadline has passed. A change from now on starts a deadline of its own, and
    /// every other publication waits until this one is over. The caller lets no change happen meanwhile.
    pub fn take_due(
        &self,
        snapshot: impl FnOnce() -> serde_json::Result<Vec<u8>>,
    ) -> Option<Result<Due<'_>, PublishError>> {
        let publishing = lock(&self.publish_lock);
        let now = self.env.clock.mono_ms();
        let due = lock(&self.debounce).is_due(now);
        due.then(|| self.take(publishing, snapshot))
    }

    /// Publishes the state, from `snapshot`, if anything waits (clean exit). After a failure it still waits.
    pub fn flush(&self, snapshot: impl FnOnce() -> serde_json::Result<Vec<u8>>) -> Result<(), PublishError> {
        let publishing = lock(&self.publish_lock);
        if self.deadline_ms().is_none() {
            return Ok(());
        }
        self.take(publishing, snapshot)?.publish()
    }

    fn take<'a>(
        &'a self,
        publishing: MutexGuard<'a, ()>,
        snapshot: impl FnOnce() -> serde_json::Result<Vec<u8>>,
    ) -> Result<Due<'a>, PublishError> {
        lock(&self.debounce).take();
        let mut due = Due {
            bytes: Vec::new(),
            writer: self,
            published: false,
            _publishing: publishing,
        };
        due.bytes = snapshot().map_err(|err| PublishError {
            stage: Stage::Temp,
            source: err.into(),
        })?;
        Ok(due)
    }

    /// By when the file has to follow, on the writer's clock; `None` when it holds the state.
    pub fn deadline_ms(&self) -> Option<u64> {
        lock(&self.debounce).deadline_ms()
    }

    /// Milliseconds until then.
    pub fn wait_ms(&self) -> Option<u64> {
        lock(&self.debounce).wait_ms(self.env.clock.mono_ms())
    }
}
