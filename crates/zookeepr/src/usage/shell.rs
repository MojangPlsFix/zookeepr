//! The IO shell of the usage service (M4.Q3, Q13): holds [`UsageState`] behind a lock, answers `usage.show`,
//! ingests statusline posts, performs a manual reload over the registered providers, publishes `usage.changed`
//! and saves `usage.json`. Every decision is made by the pure modules; this sequences them.
//!
//! Lock order: the state lock is never held while publishing (a publish takes the hub lock, and `events.subscribe`
//! holds the hub lock while it reads the readings) or while writing a file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::{EventBody, UsageSwitches};
use zookeepr_proto::usage::{Provider, Reading, RefreshResult, Statusline, UsageRefresh};

use super::manual::{self, Facts, enabled};
use super::provider::{FetchCtx, Providers};
use super::state::{Backoff, Delta, UsageState};
use super::store::{SavePolicy, UsageFile};
use crate::store::to_bytes;

/// What the service needs from the daemon.
pub trait Host: Send + Sync {
    /// Wall-clock unix ms (reading times, `Retry-After`).
    fn wall_ms(&self) -> i64;
    /// Daemon-clock monotonic ms (the save debounce).
    fn mono_ms(&self) -> u64;
    fn publish(&self, body: &EventBody);
    /// Arms (or cancels) the save deadline, in monotonic ms, on the timer thread.
    fn arm_save(&self, at_ms: Option<u64>);
}

/// Where `usage.json` goes: an atomic publication of the full file bytes.
pub trait Committer: Send + Sync {
    fn commit(&self, bytes: &[u8]) -> Result<(), String>;
}

impl Committer for crate::store::Writer {
    fn commit(&self, bytes: &[u8]) -> Result<(), String> {
        crate::store::Writer::commit(self, bytes).map_err(|err| err.to_string())
    }
}

struct Inner {
    state: UsageState,
    save: SavePolicy,
    store: Option<Arc<dyn Committer>>,
    last_manual_ms: BTreeMap<Provider, i64>,
    in_flight: BTreeSet<Provider>,
    /// Reloads parked on a fetch that was already running.
    joiners: usize,
}

/// One daemon's usage service.
pub struct Usage {
    host: Arc<dyn Host>,
    providers: Providers,
    inner: Mutex<Inner>,
    /// Signalled whenever a fetch ends, for the reloads that joined it.
    fetched: Condvar,
}

impl Inner {
    /// Whether some reload is parked waiting for a fetch (test probe: a parked joiner holds no lock, so this
    /// reports the fetch still being in flight).
    #[cfg(test)]
    fn waiting_for_fetch(&self) -> bool {
        !self.in_flight.is_empty() && self.joiners > 0
    }
}

/// An in-flight mark that clears itself, so a panicking provider cannot leave a reload waiting forever.
struct Flight<'a> {
    usage: &'a Usage,
    provider: Provider,
}

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        self.usage.lock().in_flight.remove(&self.provider);
        self.usage.fetched.notify_all();
    }
}

impl Usage {
    /// A service for environment `env` with the providers this build has. Nothing is saved until [`Usage::attach`].
    pub fn new(env: EnvId, host: Arc<dyn Host>, providers: Providers) -> Self {
        Self {
            host,
            providers,
            inner: Mutex::new(Inner {
                state: UsageState::new(env),
                save: SavePolicy::default(),
                store: None,
                last_manual_ms: BTreeMap::new(),
                in_flight: BTreeSet::new(),
                joiners: 0,
            }),
            fetched: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts saving through `store`, first taking what a previous run saved in `file` (no network involved).
    /// `claude_root` is this daemon's Claude credential root: a statusline post from another config dir is not
    /// this environment's account and is ignored.
    pub fn attach(&self, store: Arc<dyn Committer>, file: Option<UsageFile>, claude_root: Option<PathBuf>) {
        let now = self.host.wall_ms();
        let mut inner = self.lock();
        if let Some(file) = file {
            let env = inner.state.env().clone();
            inner.state = file.into_state(&env, now);
        }
        inner.state.set_claude_root(claude_root);
        inner.store = Some(store);
    }

    /// `usage.show`: the cached readings.
    pub fn readings(&self) -> Vec<Reading> {
        self.lock().state.readings()
    }

    /// The readings as the `usage` field of the `events.subscribe` snapshot.
    pub fn snapshot(&self) -> Vec<Value> {
        self.readings()
            .iter()
            .filter_map(|reading| serde_json::to_value(reading).ok())
            .collect()
    }

    /// Records `delta`: arms the save, and tells subscribers when the view changed. Consumes the lock so the
    /// publish happens outside it.
    fn settle(&self, mut inner: MutexGuard<'_, Inner>, delta: Delta) {
        let mut arm = None;
        if delta.dirty && inner.store.is_some() {
            let was_dirty = inner.save.is_dirty();
            inner.save.mark(self.host.mono_ms());
            if !was_dirty {
                arm = inner.save.deadline_ms();
            }
        }
        let event = delta.visible.then(|| EventBody::UsageChanged {
            env: inner.state.env().to_string(),
            readings: serde_json::to_value(inner.state.readings()).unwrap_or(Value::Null),
        });
        drop(inner);
        if let Some(at) = arm {
            self.host.arm_save(Some(at));
        }
        if let Some(event) = event {
            self.host.publish(&event);
        }
    }

    /// `usage.claude_statusline`: ingested at any time (it costs nothing), unless Claude usage is switched off.
    pub fn statusline(&self, post: &Statusline, switches: &UsageSwitches) {
        if !switches.claude.enabled {
            return;
        }
        let now = self.host.wall_ms();
        let mut inner = self.lock();
        let Some(delta) = inner.state.ingest_statusline(post, now) else {
            return;
        };
        self.settle(inner, delta);
    }

    /// `usage.refresh`: the manual reload. Providers that are off or throttled are reported; the others are
    /// fetched now, in parallel; one already being fetched is waited for instead of fetched again, so every
    /// caller gets the same result. `usage_disabled` when every requested provider is off.
    pub fn refresh(&self, request: &UsageRefresh, switches: &UsageSwitches) -> Result<RefreshResult, ErrorBody> {
        let now = self.host.wall_ms();
        let wanted: Vec<Provider> = request.provider.map_or_else(|| Provider::ALL.to_vec(), |p| vec![p]);
        let plan = {
            let mut inner = self.lock();
            let facts: Vec<Facts> = wanted
                .iter()
                .map(|&provider| Facts {
                    provider,
                    enabled: enabled(switches, provider),
                    in_flight: inner.in_flight.contains(&provider),
                    last_manual_ms: inner.last_manual_ms.get(&provider).copied(),
                    retry_at_ms: inner.state.backoff(provider).retry_at_ms,
                })
                .collect();
            let plan = manual::plan(&facts, now);
            for provider in &plan.fetch {
                inner.last_manual_ms.insert(*provider, now);
                inner.in_flight.insert(*provider);
            }
            plan
        };
        if plan.disabled.len() == wanted.len() {
            return Err(ErrorBody::new(
                ErrorCode::UsageDisabled,
                "usage is switched off for the requested provider(s) in config.toml",
            ));
        }
        let flights: Vec<Flight<'_>> = plan
            .fetch
            .iter()
            .map(|&provider| Flight { usage: self, provider })
            .collect();
        thread::scope(|scope| {
            for flight in &flights {
                scope.spawn(|| self.fetch_one(flight.provider, switches, true));
            }
        });
        drop(flights);
        let mut inner = self.lock();
        if plan.join.iter().any(|p| inner.in_flight.contains(p)) {
            inner.joiners += 1;
            tracing::debug!(joiners = inner.joiners, "a reload joins the fetch already running");
            while plan.join.iter().any(|p| inner.in_flight.contains(p)) {
                inner = self.fetched.wait(inner).unwrap_or_else(PoisonError::into_inner);
            }
            inner.joiners -= 1;
        }
        drop(inner);
        Ok(RefreshResult {
            readings: self.readings(),
            throttled: plan.throttled,
            disabled: plan.disabled,
        })
    }

    /// Fetches `provider` with the registered implementation (none: nothing to do) and ingests the outcome.
    pub fn fetch_one(&self, provider: Provider, switches: &UsageSwitches, manual: bool) {
        let Some(implementation) = self.providers.iter().find(|p| p.provider() == provider) else {
            return;
        };
        let env = self.lock().state.env().clone();
        let now = self.host.wall_ms();
        let ctx = FetchCtx {
            env: &env,
            now_ms: now,
            switches,
            manual,
        };
        let outcome = implementation.fetch(&ctx);
        let streak = self.lock().state.backoff(provider).fail_streak;
        let (reading, backoff) = match outcome {
            Ok(reading) => (reading, Backoff::default()),
            Err(err) => {
                let reading = err.into_reading(provider, &env, now);
                let backoff = Backoff {
                    fail_streak: streak.saturating_add(1),
                    retry_at_ms: reading.retry_at_ms,
                };
                (reading, backoff)
            }
        };
        let mut inner = self.lock();
        let delta = inner.state.ingest(reading, now);
        let backoff_delta = inner.state.set_backoff(provider, backoff);
        let delta = Delta {
            dirty: delta.dirty || backoff_delta.dirty,
            ..delta
        };
        self.settle(inner, delta);
    }

    /// The save deadline fired: write when due, else wait for the real deadline.
    pub fn tick(&self) {
        let now = self.host.mono_ms();
        let (due, next) = {
            let inner = self.lock();
            (inner.save.is_due(now), inner.save.deadline_ms())
        };
        if due {
            self.save();
        } else {
            self.host.arm_save(next);
        }
    }

    /// Writes unsaved changes now (clean exit).
    pub fn flush(&self) {
        self.save();
    }

    fn save(&self) {
        let (store, bytes) = {
            let mut inner = self.lock();
            let Some(store) = inner.store.clone() else {
                return;
            };
            if !inner.save.is_dirty() {
                return;
            }
            let bytes = match to_bytes(&UsageFile::of(&inner.state)) {
                Ok(bytes) => bytes,
                Err(err) => {
                    tracing::error!(%err, "cannot serialize usage.json");
                    return;
                }
            };
            inner.save.clear();
            (store, bytes)
        };
        self.host.arm_save(None);
        if let Err(err) = store.commit(&bytes) {
            tracing::warn!(%err, "cannot write usage.json; retrying later");
            let mut inner = self.lock();
            inner.save.mark(self.host.mono_ms());
            let at = inner.save.deadline_ms();
            drop(inner);
            self.host.arm_save(at);
        }
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
