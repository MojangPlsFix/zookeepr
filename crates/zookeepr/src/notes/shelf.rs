//! `notes.json` in the state directory, the [`Book`] behind a lock: every change is on disk before it is answered.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::notes::Note;
use zookeepr_proto::statefile::to_bytes;

use super::book::{Book, SCHEMA};
use crate::store::{self, Writer};

pub const FILE: &str = "notes.json";

#[derive(Default)]
struct Inner {
    book: Book,
    /// None without a state directory, and for a file that did not load: it stays as it is, the notes in memory.
    file: Option<Arc<Writer>>,
}

#[derive(Default)]
pub struct Shelf {
    inner: Mutex<Inner>,
    /// Held while a message is on its way, so that two clicks do not send one draft twice.
    sending: Mutex<()>,
}

impl Shelf {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the notes `path` holds and keeps them there.
    pub fn open(&self, env: &store::Env, path: &Path) {
        let mut inner = self.inner();
        match store::load::<Book>(env, path, &SCHEMA) {
            Ok(loaded) => {
                inner.book = loaded.value.unwrap_or_default();
                inner.file = Some(Writer::new(env.clone(), path));
            }
            Err(err) => tracing::warn!(file = %path.display(), %err, "starting without notes; the file stays as it is"),
        }
    }

    pub fn sending(&self) -> MutexGuard<'_, ()> {
        self.sending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn of(&self, worktree: &str) -> Vec<Note> {
        self.inner().book.of(worktree).to_vec()
    }

    /// Makes `change` and writes the file.
    ///
    /// # Errors
    /// The change's own; `internal` when the file cannot be written (the change holds until the core stops).
    pub fn change<T>(&self, change: impl FnOnce(&mut Book) -> Result<T, ErrorBody>) -> Result<T, ErrorBody> {
        let mut inner = self.inner();
        let done = change(&mut inner.book)?;
        if let Some(file) = &inner.file {
            let failed = |what: String| ErrorBody::new(ErrorCode::Internal, format!("cannot save the notes: {what}"));
            let bytes = to_bytes(&inner.book).map_err(|err| failed(err.to_string()))?;
            file.commit(&bytes).map_err(|err| failed(err.to_string()))?;
        }
        Ok(done)
    }

    /// Drops the notes of a worktree that is gone; whether it had any.
    pub fn forget(&self, worktree: &str) -> bool {
        if self.inner().book.of(worktree).is_empty() {
            return false;
        }
        self.change(|book| Ok(book.forget(worktree)))
            .inspect_err(|err| tracing::warn!(error = %err.message, "a removed worktree's notes stay on disk"))
            .unwrap_or(true)
    }
}
