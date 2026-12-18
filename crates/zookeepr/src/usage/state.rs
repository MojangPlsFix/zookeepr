//! The readings a daemon holds (M4.Q5, Q13): one reading per provider for this environment, the per-provider
//! backoff the scheduler keeps, and what changed on each update. Pure: callers pass the time and do the IO.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use zookeepr_proto::model::EnvId;
use zookeepr_proto::usage::{Provider, Reading, Status, Statusline};

use super::merge::{expire, merge, same_view};
use super::statusline::{self, Last};

/// What an update changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Delta {
    /// Something the user sees differs (`usage.changed`; percentages compare at 1 %).
    pub visible: bool,
    /// Something persisted differs (`usage.json`).
    pub dirty: bool,
}

impl Delta {
    fn or(self, other: Delta) -> Delta {
        Delta {
            visible: self.visible || other.visible,
            dirty: self.dirty || other.dirty,
        }
    }
}

/// A provider's failure backoff, kept across restarts so a restart does not skip a `Retry-After`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backoff {
    /// Consecutive failures; 0 after a success.
    pub fail_streak: u32,
    /// Unix ms before which no automatic fetch happens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at_ms: Option<i64>,
}

/// One environment's readings and backoff.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageState {
    env: EnvId,
    readings: BTreeMap<Provider, Reading>,
    backoff: BTreeMap<Provider, Backoff>,
    last_statusline: Last,
    claude_root: Option<PathBuf>,
}

impl UsageState {
    pub fn new(env: EnvId) -> Self {
        Self {
            env,
            readings: BTreeMap::new(),
            backoff: BTreeMap::new(),
            last_statusline: None,
            claude_root: None,
        }
    }

    /// The state a previous run left (`usage.json`), aged to `now_ms`. Readings of another environment never
    /// load; one that was mid-fetch is the reading it was before; a backoff already over is dropped.
    pub fn restore(env: EnvId, readings: Vec<Reading>, backoff: Vec<(Provider, Backoff)>, now_ms: i64) -> Self {
        let mut state = Self::new(env);
        for mut reading in readings.into_iter().filter(|r| r.env == state.env) {
            if reading.status == Status::Fetching {
                if reading.windows.is_empty() {
                    continue;
                }
                reading.status = Status::Ok;
            }
            expire(&mut reading, now_ms);
            state.readings.insert(reading.provider, reading);
        }
        for (provider, mut held) in backoff {
            held.retry_at_ms = held.retry_at_ms.filter(|at| *at > now_ms);
            if held != Backoff::default() {
                state.backoff.insert(provider, held);
            }
        }
        state
    }

    /// The Claude credential root of this environment; statusline posts from another config dir are ignored.
    pub fn set_claude_root(&mut self, root: Option<PathBuf>) {
        self.claude_root = root;
    }

    pub fn env(&self) -> &EnvId {
        &self.env
    }

    pub fn reading(&self, provider: Provider) -> Option<&Reading> {
        self.readings.get(&provider)
    }

    /// Every held reading, in provider order.
    pub fn readings(&self) -> Vec<Reading> {
        self.readings.values().cloned().collect()
    }

    pub fn backoff(&self, provider: Provider) -> Backoff {
        self.backoff.get(&provider).copied().unwrap_or_default()
    }

    pub fn backoffs(&self) -> Vec<(Provider, Backoff)> {
        self.backoff.iter().map(|(p, b)| (*p, *b)).collect()
    }

    /// Replaces a provider's backoff; the default value removes it.
    pub fn set_backoff(&mut self, provider: Provider, backoff: Backoff) -> Delta {
        let held = self.backoff(provider);
        if held == backoff {
            return Delta::default();
        }
        if backoff == Backoff::default() {
            self.backoff.remove(&provider);
        } else {
            self.backoff.insert(provider, backoff);
        }
        Delta {
            visible: false,
            dirty: true,
        }
    }

    /// Drops a provider's reading and backoff: its credentials changed, so neither describes the new account.
    pub fn forget(&mut self, provider: Provider) -> Delta {
        let reading = self.readings.remove(&provider).is_some();
        let backoff = self.backoff.remove(&provider).is_some();
        Delta {
            visible: reading,
            dirty: reading || backoff,
        }
    }

    /// Merges `incoming` into its provider's reading. Another environment's reading is refused.
    pub fn ingest(&mut self, incoming: Reading, now_ms: i64) -> Delta {
        if incoming.env != self.env {
            return Delta::default();
        }
        let provider = incoming.provider;
        let held = self.readings.get(&provider);
        let merged = merge(held, incoming, now_ms);
        let delta = Delta {
            visible: !same_view(held, Some(&merged)),
            dirty: held != Some(&merged),
        };
        self.readings.insert(provider, merged);
        delta
    }

    /// Ingests a statusline post; `None` when it is from another Claude config dir, carried no usable window or
    /// repeats the last one inside 30 s.
    pub fn ingest_statusline(&mut self, post: &Statusline, now_ms: i64) -> Option<Delta> {
        let windows = statusline::windows(post);
        if !statusline::from_root(self.claude_root.as_deref(), post) {
            return None;
        }
        if windows.is_empty() || statusline::is_duplicate(&self.last_statusline, &windows, now_ms) {
            return None;
        }
        let reading = statusline::reading(windows.clone(), &self.env, now_ms)?;
        self.last_statusline = Some((windows, now_ms));
        Some(self.ingest(reading, now_ms))
    }

    /// Ages every reading to `now_ms`.
    pub fn expire(&mut self, now_ms: i64) -> Delta {
        let mut delta = Delta::default();
        for reading in self.readings.values_mut() {
            let before = reading.clone();
            if expire(reading, now_ms) {
                delta = delta.or(Delta {
                    visible: !same_view(Some(&before), Some(reading)),
                    dirty: true,
                });
            }
        }
        delta
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
