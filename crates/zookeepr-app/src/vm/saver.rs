//! Writing a state file off the UI thread: the UI hands over the newest document ([`Saver::put`]) and any thread
//! writes it ([`Saver::write`]). A file has one writer at a time and never gets an older document after a newer one,
//! since the writer takes what waits only once the write before it ended. The last write before the process ends runs on
//! the calling thread and so waits for one still under way.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::vm::ui_state::{Document, SaveError, Stage, Store};

/// One state file and the document that waits to be written to it; clones share both.
pub struct Saver<D>(Arc<Shared<D>>);

struct Shared<D> {
    store: Store<D>,
    /// Held during a write.
    writing: Mutex<()>,
    waiting: Mutex<Option<Waiting<D>>>,
}

/// The newest document not written yet.
struct Waiting<D> {
    doc: D,
    /// The time of its save.
    unix_secs: u64,
    /// Its write was tried and failed.
    failed: bool,
}

impl<D> Clone for Saver<D> {
    fn clone(&self) -> Self {
        Saver(self.0.clone())
    }
}

/// No writer leaves half a change behind a panic: the document is moved in or out whole.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<D: Document> Saver<D> {
    /// `store` was loaded: what it refuses to overwrite stays refused.
    pub fn new(store: Store<D>) -> Self {
        Saver(Arc::new(Shared {
            store,
            writing: Mutex::default(),
            waiting: Mutex::default(),
        }))
    }

    pub fn store(&self) -> &Store<D> {
        &self.0.store
    }

    /// `doc` is to be written, in place of one that still waits.
    pub fn put(&self, doc: D, unix_secs: u64) {
        *lock(&self.0.waiting) = Some(Waiting {
            doc,
            unix_secs,
            failed: false,
        });
    }

    /// Whether the newest document could not be written.
    pub fn failed(&self) -> bool {
        lock(&self.0.waiting).as_ref().is_some_and(|waiting| waiting.failed)
    }

    /// Deletes the file, after a write under way on another thread, and drops what waits.
    pub fn delete(&self) -> std::io::Result<()> {
        let _writing = lock(&self.0.writing);
        lock(&self.0.waiting).take();
        self.0.store.delete()
    }

    /// Writes the document that waits, after a write under way on another thread. One that could not be written waits
    /// again unless a newer one does; one the store refuses is dropped.
    pub fn write(&self) -> Result<(), SaveError> {
        let _writing = lock(&self.0.writing);
        let Some(mut waiting) = lock(&self.0.waiting).take() else {
            return Ok(());
        };
        let result = self.0.store.save(&waiting.doc, waiting.unix_secs);
        if result.as_ref().is_err_and(|e| e.stage != Stage::Blocked) {
            waiting.failed = true;
            lock(&self.0.waiting).get_or_insert(waiting);
        }
        result
    }
}

#[cfg(test)]
#[path = "saver_tests.rs"]
mod tests;
