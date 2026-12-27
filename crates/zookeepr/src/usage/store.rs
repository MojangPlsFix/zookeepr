//! `usage.json` (M4.Q13; PLAN §State shapes, D49): this daemon's readings and failure backoff, so a restart
//! shows the last values and honours a `Retry-After` without a fetch. Never a token: [`Reading`] has no field
//! that could hold one, and `UsageFile` adds only the environment and the backoff.
//!
//! Pure: the file's shape, its conversion to and from [`UsageState`], and the debounce decision. The IO shell
//! (`shell.rs`) commits the bytes through the store's atomic writer.

use serde::{Deserialize, Serialize};
use zookeepr_proto::model::EnvId;
use zookeepr_proto::statefile::StateFile;
use zookeepr_proto::usage::{Provider, Reading, Window};

use super::state::{Backoff, UsageState};
use crate::store::Schema;

/// The version of the file this build reads and writes.
pub const VERSION: u32 = StateFile::Usage.version();
/// Its versioning contract (no history yet).
pub const SCHEMA: Schema = Schema::new(VERSION);
/// Changes reach the disk this long after the first unsaved one (PLAN §State shapes: `usage.json` 5 min). Clean
/// exit flushes at once, so only a crash loses up to this much.
pub const SAVE_INTERVAL_MS: u64 = 5 * 60_000;

/// One provider's saved backoff.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackoffRec {
    pub provider: Provider,
    #[serde(flatten)]
    pub backoff: Backoff,
}

/// `usage.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsageFile {
    pub version: u32,
    pub env: EnvId,
    #[serde(default)]
    pub readings: Vec<Reading>,
    #[serde(default)]
    pub backoff: Vec<BackoffRec>,
    /// The Claude windows a poll lowered, as they stood before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lowered: Vec<Window>,
}

impl UsageFile {
    /// What `state` saves.
    pub fn of(state: &UsageState) -> Self {
        Self {
            version: VERSION,
            env: state.env().clone(),
            readings: state.readings(),
            lowered: state.lowered().to_vec(),
            backoff: state
                .backoffs()
                .into_iter()
                .map(|(provider, backoff)| BackoffRec { provider, backoff })
                .collect(),
        }
    }

    /// The state this file holds, aged to `now_ms`, for environment `env`. A file written for another
    /// environment (a copied state dir) yields an empty state.
    pub fn into_state(self, env: &EnvId, now_ms: i64) -> UsageState {
        if self.env != *env {
            return UsageState::new(env.clone());
        }
        let backoff = self.backoff.into_iter().map(|r| (r.provider, r.backoff)).collect();
        let mut state = UsageState::restore(env.clone(), self.readings, backoff, now_ms);
        state.set_lowered(self.lowered, now_ms);
        state
    }
}

/// The debounce of `usage.json` writes: the first unsaved change starts the clock and later ones do not extend it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SavePolicy {
    first_change_ms: Option<u64>,
}

impl SavePolicy {
    /// Records an unsaved change at `now_ms` (monotonic).
    pub fn mark(&mut self, now_ms: u64) {
        self.first_change_ms.get_or_insert(now_ms);
    }

    pub fn is_dirty(&self) -> bool {
        self.first_change_ms.is_some()
    }

    /// When the pending save is due, if anything is unsaved.
    pub fn deadline_ms(&self) -> Option<u64> {
        self.first_change_ms.map(|at| at.saturating_add(SAVE_INTERVAL_MS))
    }

    pub fn is_due(&self, now_ms: u64) -> bool {
        self.deadline_ms().is_some_and(|at| now_ms >= at)
    }

    /// The pending changes were written (or abandoned).
    pub fn clear(&mut self) {
        self.first_change_ms = None;
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
