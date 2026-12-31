//! `notes.json` in the state directory, the [`Book`] behind a lock: every change is on disk before it is answered.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::{TerminalId, WorktreeId};
use zookeepr_proto::notes::Note;
use zookeepr_proto::statefile::to_bytes;

use super::book::{Book, SCHEMA};
use crate::store::{self, Writer};

pub const FILE: &str = "notes.json";

#[derive(Default)]
struct Inner {
    book: Book,
    /// None without a state directory.
    file: Option<Arc<Writer>>,
}

#[derive(Default)]
pub struct Shelf {
    inner: Mutex<Inner>,
    /// Held while a message is on its way, so that two clicks do not send one draft twice.
    sending: Mutex<()>,
    /// The messages that wait for the end of a turn, each kind of a worktree once per terminal, and by which number.
    waiting: Mutex<HashMap<Waits, u64>>,
}

/// The terminal, the worktree, and whether it is the request to explain.
pub type Waits = (TerminalId, WorktreeId, bool);

/// A message that waits; it does no longer once this is dropped.
pub struct Waiting<'a> {
    shelf: &'a Shelf,
    of: Waits,
    number: u64,
}

impl Waiting<'_> {
    /// Whether it is still to be sent: the user may have sent it at once meanwhile.
    #[must_use]
    pub fn wanted(&self) -> bool {
        self.shelf.waiting().get(&self.of) == Some(&self.number)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut waiting = self.shelf.waiting();
        if waiting.get(&self.of) == Some(&self.number) {
            waiting.remove(&self.of);
        }
    }
}

impl Shelf {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the notes `path` holds and keeps them there. A file that does not load is kept ([`Writer::over_unread`]).
    pub fn open(&self, env: &store::Env, path: &Path) {
        let mut inner = self.inner();
        match store::load::<Book>(env, path, &SCHEMA) {
            Ok(loaded) => {
                loaded.report.log(path);
                inner.book = loaded.value.unwrap_or_default();
                inner.file = Some(Writer::new(env.clone(), path));
            }
            Err(err) => {
                tracing::error!(%err, "{FILE} cannot be read, so zookeepr starts without its comments; the file is kept");
                inner.file = Some(Writer::over_unread(env.clone(), path));
            }
        }
    }

    fn waiting(&self) -> MutexGuard<'_, HashMap<Waits, u64>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `of` begins to wait; `None` when it does already.
    pub fn wait(&self, of: Waits) -> Option<Waiting<'_>> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut waiting = self.waiting();
        let Entry::Vacant(place) = waiting.entry(of.clone()) else {
            return None;
        };
        let number = *place.insert(NEXT.fetch_add(1, Ordering::Relaxed));
        drop(waiting);
        Some(Waiting {
            shelf: self,
            of,
            number,
        })
    }

    /// `of` is sent at once: the one that waits is not needed any more.
    pub fn overtake(&self, of: &Waits) {
        self.waiting().remove(of);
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
            let failed =
                |what: String| ErrorBody::new(ErrorCode::Internal, format!("cannot save the comments: {what}"));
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
