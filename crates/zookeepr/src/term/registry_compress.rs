//! The history of quiet tabs is compressed (libghostty's page compression: reading it restores it, and nothing it
//! holds changes). One full tab holds 6 to 8 MB of history, about a tenth of that compressed.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::{Entry, Terminals};

/// The timer key of the look for quiet terminals; terminals' keys count up from one and the workspace's flush is 0.
pub(super) const QUIET_KEY: u64 = u64::MAX;
/// A terminal that did nothing from one look to the next is quiet.
const PERIOD: Duration = Duration::from_secs(30);

/// What a terminal's history was at the last look.
pub(super) type Seen = AtomicU64;

impl Terminals {
    /// Looks again in a [`PERIOD`].
    pub(super) fn look_for_quiet(&self) {
        self.host.flush_at(QUIET_KEY, Instant::now() + PERIOD);
    }

    /// Compresses the history of every terminal that was quiet since the last look. Without terminals it looks no more:
    /// the next one starts it again, so an empty core is not woken.
    pub(super) fn compress_quiet(&self) {
        let entries: Vec<Arc<Entry>> = self.lock().entries.clone();
        for entry in &entries {
            compress(entry);
        }
        if !entries.is_empty() {
            self.look_for_quiet();
        }
    }
}

/// A bounded step at a time, the VT let go in between, and no further once output is back. A terminal that was only read
/// since (a paint, a search) counts as quiet and is compressed again; with nothing to do a step costs next to nothing.
fn compress(entry: &Entry) {
    let Ok(activity) = entry.session.vt().compression_activity() else {
        return;
    };
    if entry.seen.swap(activity, Ordering::Relaxed) != activity {
        return;
    }
    loop {
        let mut vt = entry.session.vt();
        if vt.compression_activity().ok() != Some(activity) || !vt.compress_step().unwrap_or(false) {
            break;
        }
    }
}
