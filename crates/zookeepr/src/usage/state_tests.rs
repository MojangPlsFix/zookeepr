use serde_json::json;
use zookeepr_proto::usage::{Failure, Source, WinKind, Window};

use super::*;

const NOW: i64 = 1_700_000_000_000;

fn claude(source: Source, pct: f32, observed: i64) -> Reading {
    Reading {
        provider: Provider::Claude,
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
        source,
        observed_at_ms: observed,
        checked_at_ms: observed,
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

#[test]
fn ingest_reports_visible_and_dirty_separately() {
    let mut state = UsageState::new(EnvId::Native);
    let first = state.ingest(claude(Source::ClaudeOauth, 40.0, NOW), NOW);
    assert_eq!(
        first,
        Delta {
            visible: true,
            dirty: true
        }
    );
    // 0.3 % later: stored (dirty) but not worth an event.
    let mut next = claude(Source::ClaudeOauth, 40.3, NOW + 1);
    next.checked_at_ms = NOW + 1;
    let second = state.ingest(next, NOW + 1);
    assert_eq!(
        second,
        Delta {
            visible: false,
            dirty: true
        }
    );
    let same = state.reading(Provider::Claude).unwrap().clone();
    assert_eq!(state.ingest(same, NOW + 2), Delta::default());
}

#[test]
fn another_environments_reading_is_refused() {
    let mut state = UsageState::new(EnvId::Native);
    let mut foreign = claude(Source::ClaudeOauth, 40.0, NOW);
    foreign.env = EnvId::Wsl("Ubuntu".into());
    assert_eq!(state.ingest(foreign, NOW), Delta::default());
    assert!(state.readings().is_empty());
}

#[test]
fn statusline_posts_merge_repeats_and_skip_empty() {
    let mut state = UsageState::new(EnvId::Native);
    let taken = Delta {
        visible: true,
        dirty: true,
    };
    assert_eq!(state.ingest_statusline(&post(10), NOW, true), Some((taken, false)));
    assert_eq!(
        state.ingest_statusline(&post(10), NOW + 60_000, true),
        None,
        "said before"
    );
    let mut other = post(10);
    other.terminal = serde_json::from_value(json!("t_00000002")).unwrap();
    assert!(
        state.ingest_statusline(&other, NOW + 60_000, true).is_some(),
        "another session's first"
    );
    assert!(state.ingest_statusline(&post(11), NOW + 60_001, true).is_some());
    let empty: Statusline = serde_json::from_value(json!({"terminal": "t_00000001"})).unwrap();
    assert_eq!(state.ingest_statusline(&empty, NOW + 99_000, true), None);
    assert_eq!(state.reading(Provider::Claude).unwrap().windows[0].used_pct, 11.0);
}

#[test]
fn expire_reports_only_what_it_removed() {
    let mut state = UsageState::new(EnvId::Native);
    state.ingest(claude(Source::ClaudeOauth, 40.0, NOW), NOW);
    assert_eq!(state.expire(NOW + 1000), Delta::default());
    let after = state.expire(NOW + 3_600_000);
    assert_eq!(
        after,
        Delta {
            visible: true,
            dirty: true
        }
    );
    assert!(state.reading(Provider::Claude).unwrap().windows.is_empty());
}

#[test]
fn restore_filters_ages_and_repairs() {
    let mut fetching_empty = claude(Source::ClaudeOauth, 1.0, NOW);
    fetching_empty.status = Status::Fetching;
    fetching_empty.windows.clear();
    let mut fetching = claude(Source::ClaudeOauth, 50.0, NOW);
    fetching.status = Status::Fetching;
    let mut foreign = claude(Source::ClaudeOauth, 60.0, NOW);
    foreign.env = EnvId::Wsl("Ubuntu".into());
    let mut codex = claude(Source::CodexHttp, 70.0, NOW);
    codex.provider = Provider::Codex;
    codex.windows[0].resets_at_ms = Some(NOW - 1);
    let backoff = vec![
        (
            Provider::Claude,
            Backoff {
                fail_streak: 2,
                retry_at_ms: Some(NOW + 5),
            },
        ),
        (
            Provider::Codex,
            Backoff {
                fail_streak: 1,
                retry_at_ms: Some(NOW),
            },
        ),
        (Provider::Copilot, Backoff::default()),
    ];
    let state = UsageState::restore(
        EnvId::Native,
        vec![fetching_empty, foreign, fetching, codex],
        backoff,
        NOW,
    );
    let claude = state.reading(Provider::Claude).unwrap();
    assert_eq!(
        claude.status,
        Status::Ok,
        "a reading that was mid-fetch is the one it was"
    );
    assert_eq!(claude.windows[0].used_pct, 50.0);
    assert!(
        state.reading(Provider::Codex).unwrap().windows.is_empty(),
        "reset windows are gone at load"
    );
    assert_eq!(
        state.backoff(Provider::Claude),
        Backoff {
            fail_streak: 2,
            retry_at_ms: Some(NOW + 5)
        }
    );
    assert_eq!(
        state.backoff(Provider::Codex),
        Backoff {
            fail_streak: 1,
            retry_at_ms: None
        },
        "a Retry-After already over is dropped, the streak stays"
    );
    assert_eq!(state.backoffs().len(), 2, "the default backoff is not stored");
}

#[test]
fn backoff_updates_are_dirty_only_on_change() {
    let mut state = UsageState::new(EnvId::Native);
    let b = Backoff {
        fail_streak: 1,
        retry_at_ms: Some(NOW),
    };
    assert_eq!(
        state.set_backoff(Provider::Codex, b),
        Delta {
            visible: false,
            dirty: true
        }
    );
    assert_eq!(state.set_backoff(Provider::Codex, b), Delta::default());
    assert_eq!(
        state.set_backoff(Provider::Codex, Backoff::default()),
        Delta {
            visible: false,
            dirty: true
        }
    );
    assert!(state.backoffs().is_empty());
}

#[test]
fn error_after_ok_keeps_the_value_but_changes_the_view() {
    let mut state = UsageState::new(EnvId::Native);
    state.ingest(claude(Source::ClaudeOauth, 40.0, NOW), NOW);
    let mut err = claude(Source::ClaudeOauth, 0.0, NOW + 1000);
    err.status = Status::Error;
    err.failure = Some(Failure::Network);
    err.windows.clear();
    let delta = state.ingest(err, NOW + 1000);
    assert!(delta.visible);
    assert_eq!(state.reading(Provider::Claude).unwrap().windows[0].used_pct, 40.0);
}

#[test]
fn forget_drops_the_reading_and_the_backoff_of_one_provider() {
    let mut state = UsageState::new(EnvId::Native);
    state.ingest(claude(Source::ClaudeOauth, 40.0, NOW), NOW);
    let b = Backoff {
        fail_streak: 2,
        retry_at_ms: None,
    };
    state.set_backoff(Provider::Claude, b);
    state.set_backoff(Provider::Codex, b);
    assert_eq!(
        state.forget(Provider::Claude),
        Delta {
            visible: true,
            dirty: true
        }
    );
    assert!(state.reading(Provider::Claude).is_none());
    assert_eq!(state.backoff(Provider::Claude), Backoff::default());
    assert_eq!(state.backoff(Provider::Codex), b, "another provider is untouched");
    assert_eq!(state.forget(Provider::Claude), Delta::default(), "nothing left to drop");
    assert_eq!(
        state.forget(Provider::Codex),
        Delta {
            visible: false,
            dirty: true
        },
        "a backoff alone is not visible"
    );
}
