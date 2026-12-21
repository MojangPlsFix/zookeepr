//! The usage timeline (M4.Q14, D50): the scheduler, the credential watch and the manual reload together over an
//! injected clock and fake providers. The rig does what the scheduler thread does, without sleeping: it moves the
//! clock to the next deadline, wakes the service, waits for the fetch workers, and repeats.

use std::collections::VecDeque;
use std::fs;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Duration;

use zookeepr_proto::usage::{Failure, Source, Status, ThrottleReason, WinKind, Window};

use super::super::provider::{FetchError, UsageProvider};
use super::sys::Msg;
use super::*;

const NOW: i64 = 1_700_000_000_000;
const S: i64 = 1_000;
const MIN: i64 = 60 * S;

#[derive(Default)]
struct FakeHost {
    wall: AtomicI64,
    events: Mutex<Vec<EventBody>>,
}

impl Host for FakeHost {
    fn wall_ms(&self) -> i64 {
        self.wall.load(Ordering::SeqCst)
    }

    fn mono_ms(&self) -> u64 {
        0
    }

    fn publish_with(&self, build: &dyn Fn() -> Option<EventBody>) {
        let mut events = self.events.lock().unwrap();
        events.extend(build());
    }

    fn arm_save(&self, _at_ms: Option<u64>) {}
}

/// A scratch directory for the credential files, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "zk-usage-timeline-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A provider that answers from a script (then `Ok`), logging when it was asked and whether by a manual reload.
struct Fake {
    provider: Provider,
    file: PathBuf,
    script: Mutex<VecDeque<Result<(), FetchError>>>,
    log: Mutex<Vec<(i64, bool)>>,
}

impl Fake {
    fn times(&self) -> Vec<i64> {
        self.log.lock().unwrap().iter().map(|(at, _)| *at - NOW).collect()
    }

    fn calls(&self) -> usize {
        self.log.lock().unwrap().len()
    }

    fn will(&self, results: impl IntoIterator<Item = Result<(), FetchError>>) {
        self.script.lock().unwrap().extend(results);
    }
}

struct Handle(Arc<Fake>);

impl UsageProvider for Handle {
    fn provider(&self) -> Provider {
        self.0.provider
    }

    fn credential_files(&self) -> Vec<PathBuf> {
        vec![self.0.file.clone()]
    }

    fn fetch(&self, ctx: &FetchCtx<'_>) -> Result<Reading, FetchError> {
        let n = {
            let mut log = self.0.log.lock().unwrap();
            log.push((ctx.now_ms, ctx.manual));
            log.len()
        };
        let source = match self.0.provider {
            Provider::Claude => Source::ClaudeOauth,
            Provider::Codex => Source::CodexHttp,
            Provider::Copilot => Source::CopilotGh,
            Provider::Unknown => Source::Unknown,
        };
        match self.0.script.lock().unwrap().pop_front().unwrap_or(Ok(())) {
            Err(err) => Err(err),
            Ok(()) => Ok(Reading {
                provider: self.0.provider,
                env: EnvId::Native,
                account: None,
                account_label: None,
                plan: None,
                windows: vec![Window {
                    kind: WinKind::FiveHour,
                    used_pct: f32::from(u16::try_from(n).unwrap()),
                    window_min: 300,
                    resets_at_ms: Some(ctx.now_ms + 24 * 60 * MIN),
                }],
                status: Status::Ok,
                failure: None,
                message: None,
                source,
                observed_at_ms: ctx.now_ms,
                checked_at_ms: ctx.now_ms,
                retry_at_ms: None,
            }),
        }
    }
}

fn rate_limited(retry_after_ms: i64) -> Result<(), FetchError> {
    let mut err = FetchError::new(Failure::RateLimited, Source::CodexHttp);
    err.retry_after_ms = Some(retry_after_ms);
    Err(err)
}

fn unauthorized() -> Result<(), FetchError> {
    let mut err = FetchError::new(Failure::StaleToken, Source::CodexHttp);
    err.auth = true;
    Err(err)
}

struct Rig {
    usage: Arc<Usage>,
    host: Arc<FakeHost>,
    claude: Arc<Fake>,
    codex: Arc<Fake>,
    copilot: Arc<Fake>,
    _dir: Dir,
}

impl Rig {
    fn new() -> Self {
        let dir = Dir::new();
        let fake = |provider, name: &str| {
            let file = dir.0.join(name);
            fs::write(&file, "v1").unwrap();
            Arc::new(Fake {
                provider,
                file,
                script: Mutex::new(VecDeque::new()),
                log: Mutex::new(Vec::new()),
            })
        };
        let claude = fake(Provider::Claude, "claude.json");
        let codex = fake(Provider::Codex, "codex.json");
        let copilot = fake(Provider::Copilot, "copilot.json");
        let host = Arc::new(FakeHost::default());
        host.wall.store(NOW, Ordering::SeqCst);
        let providers: Providers = [&claude, &codex, &copilot]
            .into_iter()
            .map(|f| Box::new(Handle(Arc::clone(f))) as Box<dyn UsageProvider>)
            .collect();
        let usage = Arc::new(Usage::new(EnvId::Native, Arc::clone(&host) as Arc<dyn Host>, providers));
        let rig = Self {
            usage,
            host,
            claude,
            codex,
            copilot,
            _dir: dir,
        };
        // The first look at the credential files is their baseline.
        rig.send(Msg::Wake);
        rig
    }

    fn now(&self) -> i64 {
        self.host.wall.load(Ordering::SeqCst)
    }

    fn total(&self) -> usize {
        self.claude.calls() + self.codex.calls() + self.copilot.calls()
    }

    fn set_now(&self, at: i64) {
        self.host.wall.store(at, Ordering::SeqCst);
    }

    /// Waits until no fetch worker is running.
    fn idle(&self) {
        let mut inner = self.usage.lock();
        while inner.sched.any_in_flight() {
            inner = self.usage.fetched.wait(inner).unwrap();
        }
    }

    /// Delivers `msg` to the scheduler and waits for the fetches it started.
    fn send(&self, msg: Msg) {
        self.usage.on_msg(msg);
        self.idle();
    }

    fn watch(&self, watched: bool) {
        self.send(Msg::Watch(watched));
    }

    /// Lets `ms` pass, waking the scheduler at each of its deadlines on the way, as its thread would.
    fn advance(&self, ms: i64) {
        let target = self.now() + ms;
        for _ in 0..1_000 {
            let Some(wait) = self.usage.next_wait() else { break };
            let at = self.now() + i64::try_from(wait.as_millis()).unwrap();
            if at > target {
                break;
            }
            self.set_now(at);
            self.send(Msg::Wake);
        }
        self.set_now(target);
    }

    fn changed_events(&self) -> usize {
        self.host
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, EventBody::UsageChanged { .. }))
            .count()
    }

    /// The `usage.changed` events so far show every change: each differs from the one before, and the last
    /// carries the readings held. Fetches that end together may share one event, so there is not one per fetch.
    fn assert_events_show_the_readings(&self) {
        let events = self.host.events.lock().unwrap();
        let changed: Vec<&Value> = events
            .iter()
            .filter_map(|e| match e {
                EventBody::UsageChanged { readings, .. } => Some(readings),
                _ => None,
            })
            .collect();
        for pair in changed.windows(2) {
            assert_ne!(pair[0], pair[1], "a usage.changed without a change");
        }
        let held = serde_json::to_value(self.usage.readings()).unwrap();
        assert_eq!(
            changed.last(),
            Some(&&held),
            "the last usage.changed carries the readings held"
        );
    }

    fn providers_read(&self) -> Vec<Provider> {
        self.usage.readings().iter().map(|r| r.provider).collect()
    }

    /// The credentials of `fake` change on disk: another length.
    fn change_credentials(&self, fake: &Fake) {
        let longer = format!("v{}", "2".repeat(self.total() + 2));
        fs::write(&fake.file, longer).unwrap();
    }

    fn refresh(&self, provider: Option<Provider>) -> Result<RefreshResult, ErrorBody> {
        self.usage
            .refresh(&UsageRefresh { provider }, &UsageSwitches::default())
    }
}

#[test]
fn a_new_install_fetches_nothing_until_watched_and_then_each_provider_once() {
    let rig = Rig::new();
    rig.advance(30 * MIN);
    assert_eq!(rig.total(), 0, "unwatched for 30 min: no request");
    assert_eq!(
        rig.usage.next_wait(),
        None,
        "and no deadline for the thread to sleep to"
    );
    assert!(rig.usage.readings().is_empty());

    rig.watch(true);
    assert_eq!(rig.total(), 0, "nothing at the moment of focus");
    rig.advance(S - 1);
    assert_eq!(rig.total(), 0);
    rig.advance(1);
    let began = 30 * MIN + S;
    for fake in [&rig.claude, &rig.codex, &rig.copilot] {
        assert_eq!(fake.times(), [began]);
    }
    assert_eq!(rig.providers_read(), Provider::ALL);
    rig.assert_events_show_the_readings();

    rig.advance(15 * MIN);
    assert_eq!(rig.total(), 6, "the next fetch is 15 min after the last check");
    assert_eq!(rig.codex.times(), [began, began + 15 * MIN]);
    rig.assert_events_show_the_readings();
}

#[test]
fn unfocusing_stops_the_timer_and_refocusing_refetches_only_old_data() {
    let rig = Rig::new();
    rig.watch(true);
    rig.advance(S);
    assert_eq!(rig.total(), 3);

    // 30 min unfocused: nothing, not even a deadline.
    rig.watch(false);
    rig.advance(30 * MIN);
    assert_eq!((rig.total(), rig.usage.next_wait()), (3, None));

    // Refocused with data 30 min old: one fetch each, a second after the focus.
    rig.watch(true);
    assert_eq!(rig.total(), 3);
    rig.advance(S);
    assert_eq!(rig.total(), 6);
    let checked = rig.now();

    // Ten refocuses inside 5 min add nothing.
    for _ in 0..10 {
        rig.watch(false);
        rig.advance(10 * S);
        rig.watch(true);
        rig.advance(10 * S);
    }
    assert_eq!(rig.total(), 6);
    assert!(rig.now() - checked < 5 * MIN);

    // 4 min 59 s old: not fetched when the watch begins, but by the 15 min cadence.
    rig.watch(false);
    rig.advance(checked + 4 * MIN + 59 * S - rig.now());
    rig.watch(true);
    rig.advance(10 * S);
    assert_eq!(rig.total(), 6);
    rig.advance(checked + 15 * MIN - 1 - rig.now());
    assert_eq!(rig.total(), 6);
    rig.advance(1);
    assert_eq!(rig.total(), 9);
}

#[test]
fn a_credential_change_while_unwatched_drops_the_reading_and_fetches_nothing() {
    let rig = Rig::new();
    rig.watch(true);
    rig.advance(S);
    let fetched = rig.now();
    assert_eq!(rig.total(), 3);
    let events = rig.changed_events();
    rig.watch(false);

    rig.advance(2 * MIN);
    rig.change_credentials(&rig.codex);
    rig.send(Msg::Wake);
    assert_eq!(
        rig.providers_read(),
        [Provider::Claude, Provider::Copilot],
        "Codex's reading is gone"
    );
    assert_eq!(rig.changed_events(), events + 1, "and the view says so");
    assert_eq!(rig.total(), 3, "without a request");
    assert_eq!(rig.usage.next_wait(), None);
    rig.advance(MIN);
    assert_eq!(rig.total(), 3);

    // Watched again with the others 4 min old: only Codex, which has no reading, is fetched.
    rig.advance(fetched + 4 * MIN - rig.now());
    rig.watch(true);
    rig.advance(S);
    assert_eq!((rig.claude.calls(), rig.codex.calls(), rig.copilot.calls()), (1, 2, 1));
    assert_eq!(rig.codex.times()[1], fetched - NOW + 4 * MIN + S);
    assert_eq!(rig.providers_read(), Provider::ALL);
}

#[test]
fn a_credential_change_while_watched_fetches_at_once_and_forgets_the_backoff() {
    let rig = Rig::new();
    rig.codex.will([rate_limited(10 * MIN)]);
    rig.watch(true);
    rig.advance(S);
    let failed = rig.now();
    assert_eq!(rig.codex.calls(), 1);
    assert_eq!(
        rig.usage
            .readings()
            .iter()
            .filter(|r| r.status == Status::Error)
            .count(),
        1
    );

    // Inside the `Retry-After`: nothing goes out until the credentials change.
    rig.advance(2 * MIN);
    assert_eq!(rig.codex.calls(), 1);
    rig.change_credentials(&rig.codex);
    rig.send(Msg::Wake);
    assert_eq!(rig.codex.calls(), 2, "the new credentials are tried at once");
    assert_eq!(rig.codex.times()[1], failed - NOW + 2 * MIN);
    assert!(rig.usage.readings().iter().all(|r| r.status == Status::Ok));
    assert_eq!((rig.claude.calls(), rig.copilot.calls()), (1, 1), "only that provider");
}

#[test]
fn manual_refresh_ignores_the_watch_but_not_the_thirty_second_gap_or_a_switch() {
    let rig = Rig::new();
    let first = rig.refresh(None).unwrap();
    assert_eq!(rig.total(), 3, "unwatched, yet fetched");
    assert_eq!(first.readings.len(), 3);
    assert!(first.throttled.is_empty());
    assert!(rig.claude.log.lock().unwrap()[0].1, "and told it is a manual reload");

    rig.advance(10 * S);
    let second = rig.refresh(None).unwrap();
    assert_eq!(rig.total(), 3);
    assert_eq!(second.throttled.len(), 3);
    assert!(
        second
            .throttled
            .iter()
            .all(|t| t.reason == ThrottleReason::MinInterval && t.until_ms == NOW + 30 * S)
    );
    assert_eq!(second.readings.len(), 3, "the cached readings still come back");

    rig.advance(20 * S);
    rig.refresh(None).unwrap();
    assert_eq!(rig.total(), 6);

    let mut off = UsageSwitches::default();
    off.codex.enabled = false;
    rig.advance(MIN);
    let skipped = rig.usage.refresh(&UsageRefresh::default(), &off).unwrap();
    assert_eq!(skipped.disabled, [Provider::Codex]);
    assert_eq!((rig.claude.calls(), rig.codex.calls(), rig.copilot.calls()), (3, 2, 3));
    let refused = rig.usage.refresh(
        &UsageRefresh {
            provider: Some(Provider::Codex),
        },
        &off,
    );
    assert_eq!(refused.unwrap_err().code, ErrorCode::UsageDisabled);
    assert_eq!(rig.codex.calls(), 2);
}

#[test]
fn retry_after_binds_automatic_and_manual_fetches() {
    let rig = Rig::new();
    rig.codex.will([rate_limited(120 * S)]);
    rig.watch(true);
    rig.advance(S);
    let failed = rig.now() - NOW;
    assert_eq!(rig.codex.times(), [failed]);
    let reading = rig
        .usage
        .readings()
        .into_iter()
        .find(|r| r.provider == Provider::Codex)
        .unwrap();
    assert_eq!(reading.failure, Some(Failure::RateLimited));

    rig.advance(60 * S);
    let refused = rig.refresh(Some(Provider::Codex)).unwrap();
    assert_eq!(rig.codex.calls(), 1);
    assert_eq!(refused.throttled.len(), 1);
    assert_eq!(refused.throttled[0].reason, ThrottleReason::RetryAfter);
    assert_eq!(refused.throttled[0].until_ms, NOW + failed + 120 * S);

    // The 30 s backoff has long passed, yet the automatic retry waits for the full 120 s.
    rig.advance(59 * S);
    assert_eq!(rig.codex.calls(), 1);
    rig.advance(S);
    assert_eq!(rig.codex.times(), [failed, failed + 120 * S]);
    assert!(rig.usage.readings().iter().all(|r| r.status == Status::Ok));
    // The other providers kept their cadence.
    assert_eq!((rig.claude.calls(), rig.copilot.calls()), (1, 1));
}

#[test]
fn three_authentication_strikes_hold_the_token_until_the_credentials_change() {
    let rig = Rig::new();
    rig.codex
        .will([unauthorized(), unauthorized(), unauthorized(), unauthorized()]);
    rig.watch(true);
    rig.advance(2 * 60 * MIN);
    assert_eq!(rig.codex.times(), [S, 31 * S, 91 * S], "30 s, then 60 s, then held");

    // One manual reload may try again; it fails too, so the next is refused.
    let manual = rig.refresh(Some(Provider::Codex)).unwrap();
    assert_eq!((rig.codex.calls(), manual.throttled.len()), (4, 0));
    rig.advance(31 * S);
    let held = rig.refresh(Some(Provider::Codex)).unwrap();
    assert_eq!(rig.codex.calls(), 4);
    assert_eq!(held.throttled[0].reason, ThrottleReason::AuthHold);
    rig.advance(60 * MIN);
    assert_eq!(rig.codex.calls(), 4, "still no automatic request");

    rig.change_credentials(&rig.codex);
    rig.send(Msg::Wake);
    assert_eq!(rig.codex.calls(), 5, "a credential change releases the hold");
    assert!(rig.usage.readings().iter().all(|r| r.status == Status::Ok));
}

#[test]
fn transient_failures_keep_backing_off_and_never_hold() {
    let rig = Rig::new();
    let network = || Err(FetchError::new(Failure::Network, Source::CodexHttp));
    rig.codex.will((0..6).map(|_| network()));
    rig.watch(true);
    rig.advance(31 * MIN);
    let times = rig.codex.times();
    let gaps: Vec<i64> = times.windows(2).map(|w| (w[1] - w[0]) / S).collect();
    assert_eq!(gaps, [30, 60, 120, 240, 480, 900], "capped at 15 min");
    assert_eq!(times.len(), 7, "the seventh try succeeded");
    rig.advance(14 * MIN);
    assert_eq!(rig.codex.calls(), 7, "and the cadence is 15 min again");
}

#[test]
fn a_settings_push_cancels_a_provider_and_brings_it_back() {
    let rig = Rig::new();
    let mut off = UsageSwitches::default();
    off.claude.enabled = false;
    rig.send(Msg::Switches(off));
    rig.watch(true);
    rig.advance(S);
    assert_eq!((rig.claude.calls(), rig.codex.calls(), rig.copilot.calls()), (0, 1, 1));
    rig.advance(20 * MIN);
    assert_eq!(rig.claude.calls(), 0);
    rig.send(Msg::Switches(UsageSwitches::default()));
    assert_eq!(
        rig.claude.calls(),
        1,
        "back on while watched: fetched at once, the watch began long ago"
    );
}

#[test]
fn the_scheduler_thread_wakes_for_messages_and_ends_with_stop() {
    let rig = Rig::new();
    let usage = Arc::clone(&rig.usage);
    usage.start(UsageSwitches::default());
    usage.start(UsageSwitches::default());
    usage.watch(true);
    usage.sync();
    assert_eq!(rig.total(), 0);
    // The deadline is a second ahead; the thread learns of the new time through a message.
    rig.set_now(NOW + S);
    usage.sync();
    rig.idle();
    assert_eq!(rig.total(), 3);
    usage.watch(false);
    usage.sync();
    assert_eq!(usage.next_wait(), None);
    usage.switches(UsageSwitches::default());
    usage.stop();
    usage.sync();
    usage.stop();
    assert_eq!(rig.total(), 3);
}

#[test]
fn dropping_the_service_ends_its_thread() {
    let rig = Rig::new();
    rig.usage.start(UsageSwitches::default());
    let handle = rig.usage.link.lock().unwrap().thread.take().unwrap();
    let Rig { usage, .. } = rig;
    drop(usage);
    handle.join().unwrap();
}

#[test]
fn the_wait_matches_the_deadline() {
    let rig = Rig::new();
    rig.watch(true);
    assert_eq!(rig.usage.next_wait(), Some(Duration::from_millis(1_000)));
    rig.set_now(NOW + 400);
    assert_eq!(rig.usage.next_wait(), Some(Duration::from_millis(600)));
}
