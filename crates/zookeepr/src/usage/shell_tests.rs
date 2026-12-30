use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;

use serde_json::json;
use zookeepr_proto::usage::{Failure, Source, Status, ThrottleReason, WinKind, Window};

use super::super::provider::{FetchError, UsageProvider};
use super::super::store::SAVE_INTERVAL_MS;
use super::*;

const NOW: i64 = 1_700_000_000_000;

#[derive(Default)]
struct FakeHost {
    wall: AtomicI64,
    mono: AtomicU64,
    events: Mutex<Vec<EventBody>>,
    arms: Mutex<Vec<Option<u64>>>,
    /// Runs once as the next publish begins: what another thread does meanwhile.
    before_publish: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl FakeHost {
    fn new() -> Arc<Self> {
        let host = Self::default();
        host.wall.store(NOW, Ordering::SeqCst);
        Arc::new(host)
    }

    fn events(&self) -> Vec<EventBody> {
        self.events.lock().unwrap().clone()
    }

    fn arms(&self) -> Vec<Option<u64>> {
        self.arms.lock().unwrap().clone()
    }
}

impl Host for FakeHost {
    fn wall_ms(&self) -> i64 {
        self.wall.load(Ordering::SeqCst)
    }

    fn mono_ms(&self) -> u64 {
        self.mono.load(Ordering::SeqCst)
    }

    fn publish_with(&self, build: &dyn Fn() -> Option<EventBody>) {
        let meanwhile = self.before_publish.lock().unwrap().take();
        if let Some(meanwhile) = meanwhile {
            meanwhile();
        }
        let mut events = self.events.lock().unwrap();
        events.extend(build());
    }

    fn arm_save(&self, at_ms: Option<u64>) {
        self.arms.lock().unwrap().push(at_ms);
    }
}

#[derive(Default)]
struct FakeStore {
    writes: Mutex<Vec<Vec<u8>>>,
    fail: AtomicBool,
}

impl Committer for FakeStore {
    fn commit(&self, bytes: &[u8]) -> Result<(), String> {
        if self.fail.load(Ordering::SeqCst) {
            return Err("disk full".to_owned());
        }
        self.writes.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }
}

/// Returns what its script says, counting calls.
struct Script {
    provider: Provider,
    calls: AtomicU64,
    result: Mutex<Result<Reading, FetchError>>,
    /// Runs inside `fetch`, to probe in-flight behaviour.
    during: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Script {
    fn new(provider: Provider, result: Result<Reading, FetchError>) -> Arc<Self> {
        Arc::new(Self {
            provider,
            calls: AtomicU64::new(0),
            result: Mutex::new(result),
            during: Mutex::new(None),
        })
    }
}

struct Handle(Arc<Script>);

impl UsageProvider for Handle {
    fn provider(&self) -> Provider {
        self.0.provider
    }

    fn credential_files(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn fetch(&self, _ctx: &FetchCtx<'_>) -> Result<Reading, FetchError> {
        self.0.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(probe) = self.0.during.lock().unwrap().as_ref() {
            probe();
        }
        self.0.result.lock().unwrap().clone()
    }
}

fn ok(provider: Provider, pct: f32) -> Reading {
    Reading {
        provider,
        env: EnvId::Native,
        account: None,
        account_label: None,
        plan: None,
        windows: vec![Window {
            kind: WinKind::FiveHour,
            used_pct: pct,
            window_min: 300,
            resets_at_ms: Some(NOW + 3_600_000),
        }],
        status: Status::Ok,
        failure: None,
        message: None,
        source: Source::CodexHttp,
        observed_at_ms: NOW,
        checked_at_ms: NOW,
        retry_at_ms: None,
        others: Vec::new(),
    }
}

fn post(pct: u32) -> Statusline {
    serde_json::from_value(json!({
        "terminal": "t_00000001",
        "five_hour": {"used_percentage": pct, "resets_at": (NOW + 3_600_000) / 1000}
    }))
    .unwrap()
}

fn service(providers: Providers) -> (Usage, Arc<FakeHost>) {
    let host = FakeHost::new();
    (
        Usage::new(EnvId::Native, Arc::clone(&host) as Arc<dyn Host>, providers),
        host,
    )
}

fn off(claude: bool, codex: bool, copilot: bool) -> UsageSwitches {
    let mut s = UsageSwitches::default();
    s.claude.enabled = claude;
    s.codex.enabled = codex;
    s.copilot.enabled = copilot;
    s
}

#[test]
fn statusline_publishes_once_per_visible_change_and_honours_the_switch() {
    let (usage, host) = service(Vec::new());
    let on = UsageSwitches::default();
    usage.statusline(&post(10), &off(false, true, true));
    assert!(usage.readings().is_empty(), "Claude switched off: the post is dropped");
    usage.statusline(&post(10), &on);
    usage.statusline(&post(10), &on);
    let events = host.events();
    assert_eq!(events.len(), 1, "an identical post is not another event");
    let [EventBody::UsageChanged { env, readings }] = events.as_slice() else {
        panic!("one usage.changed expected");
    };
    assert_eq!(env, "native");
    assert_eq!(readings[0]["provider"], "claude");
    assert_eq!(readings[0]["windows"][0]["used_pct"], 10.0);
    assert_eq!(usage.snapshot(), *readings.as_array().unwrap());
}

#[test]
fn a_fetch_ending_meanwhile_never_leaves_older_readings_last() {
    let claude = Script::new(Provider::Claude, Ok(ok(Provider::Claude, 42.0)));
    let codex = Script::new(Provider::Codex, Ok(ok(Provider::Codex, 10.0)));
    let (usage, host) = service(vec![Box::new(Handle(claude)), Box::new(Handle(codex))]);
    let usage = Arc::new(usage);
    let other = Arc::clone(&usage);
    // Codex's fetch ends while Claude's change is on its way to the hub (CI: the app kept a stale reading set).
    *host.before_publish.lock().unwrap() = Some(Box::new(move || {
        other.fetch_one(Provider::Codex, &UsageSwitches::default(), false);
    }));
    usage.fetch_one(Provider::Claude, &UsageSwitches::default(), false);
    let events = host.events();
    let [EventBody::UsageChanged { readings, .. }] = events.as_slice() else {
        panic!("one usage.changed for both, nothing older after it: {events:?}");
    };
    let mut providers: Vec<&str> = readings
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["provider"].as_str())
        .collect();
    providers.sort_unstable();
    assert_eq!(providers, ["claude", "codex"]);
}

#[test]
fn saves_five_minutes_after_the_first_change_and_arms_the_timer_once() {
    let (usage, host) = service(Vec::new());
    let store = Arc::new(FakeStore::default());
    usage.attach(store.clone(), None, None);
    host.mono.store(1_000, Ordering::SeqCst);
    usage.statusline(&post(10), &UsageSwitches::default());
    host.wall.fetch_add(40_000, Ordering::SeqCst);
    usage.statusline(&post(20), &UsageSwitches::default());
    assert_eq!(
        host.arms(),
        [Some(1_000 + SAVE_INTERVAL_MS)],
        "armed by the first change only"
    );

    host.mono.store(1_000 + SAVE_INTERVAL_MS - 1, Ordering::SeqCst);
    usage.tick();
    assert!(store.writes.lock().unwrap().is_empty());
    assert_eq!(
        host.arms().last(),
        Some(&Some(1_000 + SAVE_INTERVAL_MS)),
        "not due: wait for the real deadline"
    );

    host.mono.store(1_000 + SAVE_INTERVAL_MS, Ordering::SeqCst);
    usage.tick();
    let writes = store.writes.lock().unwrap().clone();
    assert_eq!(writes.len(), 1);
    let file: UsageFile = serde_json::from_slice(&writes[0]).unwrap();
    assert_eq!(file.readings[0].windows[0].used_pct, 20.0);
    assert_eq!(host.arms().last(), Some(&None));
    usage.tick();
    usage.flush();
    assert_eq!(
        store.writes.lock().unwrap().len(),
        1,
        "nothing unsaved: nothing written"
    );
}

#[test]
fn flush_writes_pending_changes_now_and_without_a_store_does_nothing() {
    let (usage, host) = service(Vec::new());
    usage.statusline(&post(10), &UsageSwitches::default());
    usage.flush();
    assert!(host.arms().is_empty(), "no store, no timer");

    let store = Arc::new(FakeStore::default());
    usage.attach(store.clone(), None, None);
    usage.statusline(&post(30), &UsageSwitches::default());
    usage.flush();
    assert_eq!(store.writes.lock().unwrap().len(), 1);
}

#[test]
fn a_failed_write_is_retried_after_another_interval() {
    let (usage, host) = service(Vec::new());
    let store = Arc::new(FakeStore::default());
    store.fail.store(true, Ordering::SeqCst);
    usage.attach(store.clone(), None, None);
    usage.statusline(&post(10), &UsageSwitches::default());
    host.mono.store(SAVE_INTERVAL_MS, Ordering::SeqCst);
    usage.tick();
    assert_eq!(host.arms().last(), Some(&Some(2 * SAVE_INTERVAL_MS)));
    store.fail.store(false, Ordering::SeqCst);
    host.mono.store(2 * SAVE_INTERVAL_MS, Ordering::SeqCst);
    usage.tick();
    assert_eq!(store.writes.lock().unwrap().len(), 1);
}

#[test]
fn attach_loads_the_saved_state_without_publishing() {
    let (first, _) = service(Vec::new());
    let store = Arc::new(FakeStore::default());
    first.attach(store.clone(), None, None);
    first.statusline(&post(55), &UsageSwitches::default());
    first.flush();
    let bytes = store.writes.lock().unwrap()[0].clone();

    let (second, host) = service(Vec::new());
    second.attach(
        Arc::new(FakeStore::default()),
        serde_json::from_slice(&bytes).ok(),
        None,
    );
    assert_eq!(second.readings()[0].windows[0].used_pct, 55.0);
    assert!(host.events().is_empty());
}

#[test]
fn refresh_fetches_enabled_providers_and_ingests_them() {
    let codex = Script::new(Provider::Codex, Ok(ok(Provider::Codex, 33.0)));
    let (usage, host) = service(vec![Box::new(Handle(Arc::clone(&codex)))]);
    let result = usage
        .refresh(
            &UsageRefresh {
                provider: Some(Provider::Codex),
            },
            &UsageSwitches::default(),
        )
        .unwrap();
    assert_eq!(codex.calls.load(Ordering::SeqCst), 1);
    assert_eq!(result.readings.len(), 1);
    assert!(result.throttled.is_empty() && result.disabled.is_empty());
    assert_eq!(host.events().len(), 1, "usage.changed went out");
}

#[test]
fn refresh_of_only_disabled_providers_is_usage_disabled_and_makes_no_call() {
    let codex = Script::new(Provider::Codex, Ok(ok(Provider::Codex, 33.0)));
    let (usage, _) = service(vec![Box::new(Handle(Arc::clone(&codex)))]);
    let err = usage
        .refresh(
            &UsageRefresh {
                provider: Some(Provider::Codex),
            },
            &off(true, false, true),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::UsageDisabled);
    let err = usage
        .refresh(&UsageRefresh::default(), &off(false, false, false))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::UsageDisabled);
    assert_eq!(codex.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn refresh_of_all_skips_disabled_ones_and_reports_them() {
    let codex = Script::new(Provider::Codex, Ok(ok(Provider::Codex, 1.0)));
    let claude = Script::new(Provider::Claude, Ok(ok(Provider::Claude, 1.0)));
    let (usage, _) = service(vec![
        Box::new(Handle(Arc::clone(&codex))),
        Box::new(Handle(Arc::clone(&claude))),
    ]);
    let result = usage
        .refresh(&UsageRefresh::default(), &off(true, true, false))
        .unwrap();
    assert_eq!(result.disabled, [Provider::Copilot]);
    assert_eq!(
        (codex.calls.load(Ordering::SeqCst), claude.calls.load(Ordering::SeqCst)),
        (1, 1)
    );
}

#[test]
fn second_manual_refresh_inside_thirty_seconds_is_throttled_not_sent() {
    let codex = Script::new(Provider::Codex, Ok(ok(Provider::Codex, 1.0)));
    let (usage, host) = service(vec![Box::new(Handle(Arc::clone(&codex)))]);
    let req = UsageRefresh {
        provider: Some(Provider::Codex),
    };
    usage.refresh(&req, &UsageSwitches::default()).unwrap();
    host.wall.fetch_add(10_000, Ordering::SeqCst);
    let second = usage.refresh(&req, &UsageSwitches::default()).unwrap();
    assert_eq!(codex.calls.load(Ordering::SeqCst), 1);
    assert_eq!(second.throttled.len(), 1);
    assert_eq!(second.throttled[0].reason, ThrottleReason::MinInterval);
    assert_eq!(second.throttled[0].until_ms, NOW + 30_000);
    assert_eq!(second.readings.len(), 1, "the cached reading still comes back");
    host.wall.fetch_add(20_000, Ordering::SeqCst);
    usage.refresh(&req, &UsageSwitches::default()).unwrap();
    assert_eq!(codex.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn retry_after_blocks_the_next_manual_reload() {
    let mut err = FetchError::new(Failure::RateLimited, Source::CodexHttp);
    err.retry_after_ms = Some(120_000);
    let codex = Script::new(Provider::Codex, Err(err));
    let (usage, host) = service(vec![Box::new(Handle(Arc::clone(&codex)))]);
    let req = UsageRefresh {
        provider: Some(Provider::Codex),
    };
    let first = usage.refresh(&req, &UsageSwitches::default()).unwrap();
    assert_eq!(first.readings[0].failure, Some(Failure::RateLimited));
    host.wall.fetch_add(60_000, Ordering::SeqCst);
    let second = usage.refresh(&req, &UsageSwitches::default()).unwrap();
    assert_eq!(second.throttled[0].reason, ThrottleReason::RetryAfter);
    assert_eq!(second.throttled[0].until_ms, NOW + 120_000);
    host.wall.fetch_add(60_000, Ordering::SeqCst);
    usage.refresh(&req, &UsageSwitches::default()).unwrap();
    assert_eq!(codex.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn a_reload_during_a_fetch_waits_for_it_and_gets_the_same_readings() {
    let codex = Script::new(Provider::Codex, Ok(ok(Provider::Codex, 1.0)));
    let (usage, _) = service(vec![Box::new(Handle(Arc::clone(&codex)))]);
    let usage = Arc::new(usage);
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    *codex.during.lock().unwrap() = Some(Box::new(move || {
        started_tx.send(()).unwrap();
        release_rx.lock().unwrap().recv().unwrap();
    }));
    let req = UsageRefresh {
        provider: Some(Provider::Codex),
    };
    let first = {
        let usage = Arc::clone(&usage);
        thread::spawn(move || usage.refresh(&req, &UsageSwitches::default()).unwrap())
    };
    started_rx.recv().unwrap();
    let second = {
        let usage = Arc::clone(&usage);
        thread::spawn(move || usage.refresh(&req, &UsageSwitches::default()).unwrap())
    };
    // The joiner must be parked on the fetch, not finished with the cached (empty) readings.
    while !usage.lock().waiting_for_fetch() {
        thread::yield_now();
    }
    release_tx.send(()).unwrap();
    let (first, second) = (first.join().unwrap(), second.join().unwrap());
    assert_eq!(codex.calls.load(Ordering::SeqCst), 1);
    assert_eq!(first, second);
    assert_eq!(first.readings.len(), 1);
    assert!(first.throttled.is_empty());
    assert!(!usage.lock().sched.any_in_flight());
}

#[test]
fn providers_are_fetched_in_parallel() {
    let both = Arc::new(std::sync::Barrier::new(2));
    let codex = Script::new(Provider::Codex, Ok(ok(Provider::Codex, 1.0)));
    let claude = Script::new(Provider::Claude, Ok(ok(Provider::Claude, 1.0)));
    for script in [&codex, &claude] {
        let both = Arc::clone(&both);
        *script.during.lock().unwrap() = Some(Box::new(move || {
            both.wait();
        }));
    }
    let (usage, _) = service(vec![
        Box::new(Handle(Arc::clone(&codex))),
        Box::new(Handle(Arc::clone(&claude))),
    ]);
    // A sequential reload would block forever on the barrier of the first provider.
    let result = usage
        .refresh(&UsageRefresh::default(), &off(true, true, false))
        .unwrap();
    assert_eq!(result.readings.len(), 2);
}

#[test]
fn errors_keep_the_last_good_values_and_persist_the_backoff() {
    let codex = Script::new(Provider::Codex, Ok(ok(Provider::Codex, 40.0)));
    let (usage, host) = service(vec![Box::new(Handle(Arc::clone(&codex)))]);
    let store = Arc::new(FakeStore::default());
    usage.attach(store.clone(), None, None);
    let req = UsageRefresh {
        provider: Some(Provider::Codex),
    };
    usage.refresh(&req, &UsageSwitches::default()).unwrap();
    let mut err = FetchError::new(Failure::Network, Source::CodexHttp);
    err.retry_after_ms = Some(500_000);
    *codex.result.lock().unwrap() = Err(err);
    host.wall.fetch_add(31_000, Ordering::SeqCst);
    let after = usage.refresh(&req, &UsageSwitches::default()).unwrap();
    assert_eq!(after.readings[0].status, Status::Error);
    assert_eq!(after.readings[0].windows[0].used_pct, 40.0);
    usage.flush();
    let file: UsageFile = serde_json::from_slice(store.writes.lock().unwrap().last().unwrap()).unwrap();
    assert_eq!(file.backoff.len(), 1);
    assert_eq!(file.backoff[0].backoff.fail_streak, 1);
}

#[test]
fn statusline_from_another_claude_config_dir_is_ignored() {
    let (usage, host) = service(Vec::new());
    usage.attach(
        Arc::new(FakeStore::default()),
        None,
        Some(PathBuf::from("/home/u/.claude")),
    );
    let mut other = post(10);
    other.config_dir = Some("/home/u/.claude-work".to_owned());
    usage.statusline(&other, &UsageSwitches::default());
    assert!(usage.readings().is_empty() && host.events().is_empty());
    let mut ours = post(10);
    ours.config_dir = Some("/home/u/.claude".to_owned());
    usage.statusline(&ours, &UsageSwitches::default());
    assert_eq!(usage.readings().len(), 1);
}
