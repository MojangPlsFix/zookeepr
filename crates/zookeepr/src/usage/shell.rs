//! The IO shell of the usage service (M4.Q3, Q13): holds [`UsageState`] behind a lock, answers `usage.show`,
//! ingests statusline posts, performs a manual reload over the registered providers, publishes `usage.changed`
//! and saves `usage.json`. Every decision is made by the pure modules; this sequences them.
//!
//! Lock order: a credential check's `checks`, then the hub lock, then the state lock (`events.subscribe` reads the
//! readings under the hub lock, and a `usage.changed` is built under it); the state lock is never held while
//! publishing or while writing a file.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::{EventBody, UsageSwitches};
use zookeepr_proto::usage::{Provider, Reading, RefreshResult, Statusline, UsageRefresh};

use super::provider::{FetchCtx, Providers};
use super::scheduler::Scheduler;
use super::state::{Delta, UsageState};
use super::store::{SCHEMA, SavePolicy, UsageFile};
use crate::store::{self, Loaded, Writer, to_bytes};

/// What the service needs from the daemon.
pub trait Host: Send + Sync {
    /// Wall-clock unix ms (reading times, `Retry-After`).
    fn wall_ms(&self) -> i64;
    /// Daemon-clock monotonic ms (the save debounce).
    fn mono_ms(&self) -> u64;
    /// Publishes the event `build` returns, if any, building it under the hub's lock: events then carry readings
    /// in the order they were read, never older than the event (or subscription snapshot) before them.
    fn publish_with(&self, build: &dyn Fn() -> Option<EventBody>);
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

/// Where the readings of a `usage.json` that did not load go: nowhere. A newer build wrote it (or it cannot be
/// read), so it is left as it is.
struct Untouched;

impl Committer for Untouched {
    fn commit(&self, _: &[u8]) -> Result<(), String> {
        Ok(())
    }
}

/// Loads `usage.json` at `path`: where later readings are saved, and what it holds (`None`: it did not load).
pub fn open_file(env: &store::Env, path: &Path) -> (Arc<dyn Committer>, Option<Loaded<UsageFile>>) {
    match store::load::<UsageFile>(env, path, &SCHEMA) {
        Ok(loaded) => (Writer::new(env.clone(), path), Some(loaded)),
        Err(err) => {
            tracing::warn!(file = %path.display(), %err, "starting without readings; usage.json stays as it is");
            (Arc::new(Untouched), None)
        }
    }
}

struct Inner {
    state: UsageState,
    save: SavePolicy,
    store: Option<Arc<dyn Committer>>,
    /// What to fetch and when; knows which fetches are running.
    sched: Scheduler,
    /// Reloads parked on a fetch that was already running.
    joiners: usize,
    /// The readings changed since the last `usage.changed` was built.
    unpublished: bool,
}

/// One daemon's usage service.
pub struct Usage {
    host: Arc<dyn Host>,
    providers: OnceLock<Providers>,
    inner: Mutex<Inner>,
    /// Signalled whenever a fetch ends, for the reloads that joined it.
    fetched: Condvar,
    /// Held through a credential check, from the first stat to the last observation.
    checks: Mutex<()>,
    /// The scheduler thread (`scheduler_sys`).
    link: Mutex<sys::Link>,
}

impl Inner {
    /// Whether some reload is parked waiting for a fetch (test probe: a parked joiner holds no lock, so this
    /// reports the fetch still being in flight).
    #[cfg(test)]
    fn waiting_for_fetch(&self) -> bool {
        self.sched.any_in_flight() && self.joiners > 0
    }
}

/// An in-flight mark that clears itself, so a panicking provider cannot leave a reload waiting forever.
struct Flight<'a> {
    usage: &'a Usage,
    provider: Provider,
}

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        self.usage.lock().sched.end_flight(self.provider);
        self.usage.fetched.notify_all();
    }
}

impl Usage {
    /// A service for environment `env` with the providers this build has. Nothing is saved until [`Usage::attach`].
    pub fn new(env: EnvId, host: Arc<dyn Host>, providers: Providers) -> Self {
        let registered: Vec<Provider> = providers.iter().map(|p| p.provider()).collect();
        let cell = OnceLock::new();
        if !providers.is_empty() {
            // A new cell cannot be full.
            let _ = cell.set(providers);
        }
        Self {
            host,
            providers: cell,
            inner: Mutex::new(Inner {
                state: UsageState::new(env),
                save: SavePolicy::default(),
                store: None,
                sched: Scheduler::new(&registered, UsageSwitches::default()),
                joiners: 0,
                unpublished: false,
            }),
            fetched: Condvar::new(),
            checks: Mutex::new(()),
            link: Mutex::new(sys::Link::default()),
        }
    }

    /// The registered providers (none until [`Usage::register`] when the service was built without).
    fn providers(&self) -> &[Box<dyn super::provider::UsageProvider>] {
        self.providers.get().map_or(&[], Vec::as_slice)
    }

    /// Registers the providers of a service built without any (the daemon, once its credential roots are known):
    /// the scheduler then fetches them while watched. Only the first registration counts.
    pub fn register(&self, providers: Providers) {
        let kinds: Vec<Provider> = providers.iter().map(|p| p.provider()).collect();
        if self.providers.set(providers).is_err() {
            tracing::warn!("usage providers are already registered");
            return;
        }
        let mut inner = self.lock();
        for kind in kinds {
            inner.sched.register(kind);
        }
        drop(inner);
        self.send(sys::Msg::Wake);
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
        for (provider, backoff) in inner.state.backoffs() {
            inner.sched.restore(provider, backoff);
        }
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
        inner.unpublished |= delta.visible;
        drop(inner);
        if let Some(at) = arm {
            self.host.arm_save(Some(at));
        }
        if delta.visible {
            self.host.publish_with(&|| self.change());
        }
    }

    /// The `usage.changed` of the readings held now, unless an event already carries them. Built under the hub's
    /// lock: two fetches ending together each publish the latest readings or nothing, never an older reading set
    /// after a newer one (each event replaces the app's readings).
    fn change(&self) -> Option<EventBody> {
        let mut inner = self.lock();
        if !std::mem::take(&mut inner.unpublished) {
            return None;
        }
        Some(EventBody::UsageChanged {
            env: inner.state.env().to_string(),
            readings: serde_json::to_value(inner.state.readings()).unwrap_or(Value::Null),
        })
    }

    /// `usage.claude_statusline`: ingested at any time (it costs nothing), unless Claude usage is switched off.
    pub fn statusline(&self, post: &Statusline, switches: &UsageSwitches) {
        if !switches.claude.enabled {
            return;
        }
        let now = self.host.wall_ms();
        let mut inner = self.lock();
        let polls = inner.sched.claude_polls(switches);
        let Some((delta, ask)) = inner.state.ingest_statusline(post, now, polls) else {
            return;
        };
        if ask {
            inner.sched.hint(Provider::Claude);
        }
        self.settle(inner, delta);
        if ask {
            self.send(sys::Msg::Wake);
        }
    }

    /// `usage.refresh`: the manual reload. Providers that are off or throttled are reported; the others are
    /// fetched now, in parallel; one already being fetched is waited for instead of fetched again, so every
    /// caller gets the same result. `usage_disabled` when every requested provider is off.
    pub fn refresh(&self, request: &UsageRefresh, switches: &UsageSwitches) -> Result<RefreshResult, ErrorBody> {
        let now = self.host.wall_ms();
        let wanted: Vec<Provider> = request.provider.map_or_else(|| Provider::ALL.to_vec(), |p| vec![p]);
        self.check_credentials();
        let plan = self.lock().sched.manual(&wanted, switches, now);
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
        if plan.join.iter().any(|&p| inner.sched.in_flight(p)) {
            inner.joiners += 1;
            let joiners = inner.joiners;
            drop(inner);
            // Tests wait for this line before they release a held fetch (E2E-10).
            tracing::info!(joiners, "a reload joins the fetch already running");
            inner = self.lock();
            while plan.join.iter().any(|&p| inner.sched.in_flight(p)) {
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
        let Some(implementation) = self.providers().iter().find(|p| p.provider() == provider) else {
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
        let mut inner = self.lock();
        let backoff = inner.sched.finish(provider, outcome.as_ref().map(|_| ()), now);
        let reading = match outcome {
            Ok(reading) => reading,
            Err(err) => err.into_reading(provider, &env, now),
        };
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

#[path = "scheduler_sys.rs"]
mod sys;

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "timeline_tests.rs"]
mod timeline;
