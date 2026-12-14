//! `core.json` while the daemon runs (PLAN §State shapes): the record committed at start, changed in place and
//! committed again when the app pushes a changed setting or display fact, and at the clean-exit mark. One lock
//! orders every change, so no commit drops another's keys.

use std::sync::{Arc, Mutex, PoisonError};

use crate::core::settings::Prefs;
use crate::core::startup::CoreRecord;
use crate::store::{Writer, to_bytes};

pub struct CoreFile {
    record: Mutex<CoreRecord>,
    writer: Arc<Writer>,
}

impl CoreFile {
    /// The running daemon's `core.json`: `record` as committed at start, published through `writer`.
    pub fn new(record: CoreRecord, writer: Arc<Writer>) -> CoreFile {
        CoreFile {
            record: Mutex::new(record),
            writer,
        }
    }

    /// The pushed values the record carries over from previous runs, with warnings for unreadable ones.
    pub fn prefs(&self) -> (Prefs, Vec<String>) {
        Prefs::from_record(&self.record.lock().unwrap_or_else(PoisonError::into_inner).rest)
    }

    /// Applies `change` to the record and publishes it before returning (directory fsync included). On a
    /// publication error the change stays in the record and goes out with the next commit.
    pub fn update(&self, change: impl FnOnce(&mut CoreRecord) -> Result<(), String>) -> Result<(), String> {
        let mut record = self.record.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut record)?;
        let bytes = to_bytes(&*record).map_err(|err| err.to_string())?;
        self.writer.commit(&bytes).map_err(|err| err.to_string())
    }
}
