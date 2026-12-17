use zookeepr_proto::model::EnvId;
use zookeepr_proto::usage::{AccountKey, Provider, Statusline};

use crate::usage::provider::FetchError;
use crate::usage::state::UsageState;

use super::*;

const MIN: i64 = 60_000;
const NOW: i64 = 1_000_000_000_000;

fn win(kind: WinKind, pct: f32, resets_in: Option<i64>) -> Window {
    Window {
        kind,
        used_pct: pct,
        window_min: 300,
        resets_at_ms: resets_in.map(|d| NOW + d),
    }
}

fn five(pct: f32, resets_in: i64) -> Window {
    win(WinKind::FiveHour, pct, Some(resets_in))
}

fn reading(source: Source, observed: i64, windows: Vec<Window>) -> Reading {
    Reading {
        provider: Provider::Claude,
        env: EnvId::Native,
        account: None,
        account_label: None,
        plan: None,
        windows,
        status: Status::Ok,
        failure: None,
        message: None,
        source,
        observed_at_ms: observed,
        checked_at_ms: observed,
        retry_at_ms: None,
    }
}

fn error(failure: Failure, at: i64) -> Reading {
    Reading {
        status: Status::Error,
        failure: Some(failure),
        message: Some("boom".into()),
        ..reading(Source::ClaudeOauth, at, Vec::new())
    }
}

fn pcts(r: &Reading) -> Vec<f32> {
    r.windows.iter().map(|w| w.used_pct).collect()
}

#[test]
fn first_reading_drops_windows_already_reset() {
    let r = reading(
        Source::ClaudeOauth,
        NOW,
        vec![five(10.0, -1), five(20.0, 0), win(WinKind::Weekly, 5.0, None)],
    );
    let merged = merge(None, r, NOW);
    assert_eq!(
        merged.windows.len(),
        1,
        "reset at or before now is gone, no reset time is kept"
    );
    assert_eq!(merged.windows[0].kind, WinKind::Weekly);
}

#[test]
fn same_window_takes_the_larger_percentage_either_way_round() {
    let old = reading(Source::ClaudeStatusline, NOW - MIN, vec![five(40.0, 3_600_000)]);
    let new = reading(Source::ClaudeOauth, NOW, vec![five(35.0, 3_600_000 + 30_000)]);
    let merged = merge(Some(&old), new, NOW);
    assert_eq!(pcts(&merged), [40.0], "a lagging poll cannot lower the window");
    assert_eq!(
        merged.windows[0].resets_at_ms,
        Some(NOW + 3_600_000),
        "the held window won, reset time included"
    );
    assert_eq!(merged.source, Source::ClaudeOauth);
    assert_eq!(merged.observed_at_ms, NOW);

    let higher = reading(Source::ClaudeOauth, NOW, vec![five(41.0, 3_600_000 + 30_000)]);
    let merged = merge(Some(&old), higher, NOW);
    assert_eq!(
        (pcts(&merged), merged.windows[0].resets_at_ms),
        (vec![41.0], Some(NOW + 3_630_000))
    );
    let tie = reading(Source::ClaudeOauth, NOW, vec![five(40.0, 3_600_000 + 30_000)]);
    assert_eq!(
        merge(Some(&old), tie, NOW).windows[0].resets_at_ms,
        Some(NOW + 3_600_000),
        "a tie keeps the held reset time"
    );

    let old = reading(Source::ClaudeOauth, NOW - MIN, vec![five(10.0, 3_600_000)]);
    let new = reading(Source::ClaudeStatusline, NOW, vec![five(15.0, 3_600_000)]);
    assert_eq!(pcts(&merge(Some(&old), new, NOW)), [15.0]);
}

#[test]
fn reset_times_within_a_minute_are_one_window_beyond_are_two() {
    let old = reading(Source::ClaudeStatusline, NOW - MIN, vec![five(60.0, 1_000_000)]);
    let near = reading(
        Source::ClaudeOauth,
        NOW,
        vec![five(10.0, 1_000_000 + RESET_TOLERANCE_MS)],
    );
    assert_eq!(pcts(&merge(Some(&old), near, NOW)), [60.0]);
    let far = reading(
        Source::ClaudeOauth,
        NOW,
        vec![five(10.0, 1_000_000 + RESET_TOLERANCE_MS + 1)],
    );
    let merged = merge(Some(&old), far, NOW);
    assert_eq!(
        pcts(&merged),
        [10.0],
        "a later reset is a new cycle: its value wins, not the max"
    );
}

#[test]
fn later_reset_wins_even_when_observed_earlier() {
    // The held window already reset in the new reading's cycle; an out-of-order older reading of the old cycle
    // does not bring it back.
    let old = reading(Source::ClaudeStatusline, NOW, vec![five(5.0, 5 * 3_600_000)]);
    let late = reading(Source::ClaudeOauth, NOW - 10 * MIN, vec![five(90.0, 3_600_000)]);
    assert_eq!(pcts(&merge(Some(&old), late, NOW)), [5.0]);
}

#[test]
fn reset_on_one_side_only_prefers_the_newer_observation() {
    let old = reading(
        Source::ClaudeStatusline,
        NOW - MIN,
        vec![win(WinKind::Weekly, 70.0, None)],
    );
    let new = reading(
        Source::ClaudeOauth,
        NOW,
        vec![win(WinKind::Weekly, 20.0, Some(100_000))],
    );
    assert_eq!(pcts(&merge(Some(&old), new, NOW)), [20.0]);
}

#[test]
fn sources_union_their_kinds_but_a_source_replaces_itself() {
    let scoped = win(WinKind::ModelWeekly("opus".into()), 9.0, Some(9_000_000));
    let poll = reading(
        Source::ClaudeOauth,
        NOW - MIN,
        vec![five(10.0, 1_000_000), scoped.clone()],
    );
    let line = reading(Source::ClaudeStatusline, NOW, vec![five(12.0, 1_000_000)]);
    let merged = merge(Some(&poll), line, NOW);
    assert_eq!(
        merged.windows.len(),
        2,
        "the poll's model window survives a statusline tick"
    );
    assert!(merged.windows.contains(&scoped));

    let again = reading(Source::ClaudeOauth, NOW, vec![five(11.0, 1_000_000)]);
    let merged = merge(Some(&poll), again, NOW);
    assert_eq!(
        merged.windows.len(),
        1,
        "a poll that no longer lists a window removes it"
    );
}

#[test]
fn older_reading_of_the_same_source_is_ignored() {
    let held = reading(Source::ClaudeOauth, NOW, vec![five(50.0, 1_000_000)]);
    let stale = reading(Source::ClaudeOauth, NOW - 1, vec![five(99.0, 1_000_000)]);
    assert_eq!(merge(Some(&held), stale, NOW), held);
    // An equal observation time is not older.
    let same = reading(Source::ClaudeOauth, NOW, vec![five(51.0, 1_000_000)]);
    assert_eq!(pcts(&merge(Some(&held), same, NOW)), [51.0]);
    // Another source is merged (max), not ignored.
    let other = reading(Source::ClaudeStatusline, NOW - 1, vec![five(99.0, 1_000_000)]);
    assert_eq!(pcts(&merge(Some(&held), other, NOW)), [99.0]);
}

#[test]
fn lapsed_statusline_is_replaced_by_a_poll_fresh_one_is_maxed() {
    let line = reading(
        Source::ClaudeStatusline,
        NOW - STATUSLINE_FRESH_MS,
        vec![five(80.0, 1_000_000)],
    );
    assert!(statusline_fresh(&line, NOW));
    let poll = reading(Source::ClaudeOauth, NOW, vec![five(30.0, 1_000_000)]);
    assert_eq!(pcts(&merge(Some(&line), poll.clone(), NOW)), [80.0]);

    let lapsed = reading(
        Source::ClaudeStatusline,
        NOW - STATUSLINE_FRESH_MS - 1,
        vec![five(80.0, 1_000_000)],
    );
    assert!(!statusline_fresh(&lapsed, NOW));
    let merged = merge(Some(&lapsed), poll, NOW);
    assert_eq!(pcts(&merged), [30.0], "stale statusline values do not outvote the poll");
    assert_eq!(merged.source, Source::ClaudeOauth);
    assert_eq!(merged.observed_at_ms, NOW);
}

#[test]
fn statusline_fresh_needs_the_statusline_source_and_ok() {
    let mut r = reading(Source::ClaudeOauth, NOW, vec![]);
    assert!(!statusline_fresh(&r, NOW));
    r.source = Source::ClaudeStatusline;
    assert!(statusline_fresh(&r, NOW));
    r.status = Status::Error;
    assert!(!statusline_fresh(&r, NOW));
}

#[test]
fn another_account_replaces_instead_of_merging() {
    let mut old = reading(Source::ClaudeOauth, NOW - MIN, vec![five(80.0, 1_000_000)]);
    old.account = Some(AccountKey("a".into()));
    let mut new = reading(Source::ClaudeStatusline, NOW, vec![five(5.0, 1_000_000)]);
    new.account = Some(AccountKey("b".into()));
    let merged = merge(Some(&old), new, NOW);
    assert_eq!(pcts(&merged), [5.0]);
    assert_eq!(merged.account, Some(AccountKey("b".into())));
    // An account-less reading joins the held account and inherits its identity.
    let anon = reading(Source::ClaudeStatusline, NOW, vec![five(85.0, 1_000_000)]);
    let merged = merge(Some(&old), anon, NOW);
    assert_eq!(merged.account, Some(AccountKey("a".into())));
    assert_eq!(pcts(&merged), [85.0]);
}

#[test]
fn metadata_falls_back_to_the_held_values() {
    let mut old = reading(Source::ClaudeOauth, NOW - MIN, vec![five(1.0, 1_000_000)]);
    old.plan = Some("max".into());
    old.account_label = Some("me@x".into());
    let new = reading(Source::ClaudeStatusline, NOW, vec![five(2.0, 1_000_000)]);
    let merged = merge(Some(&old), new, NOW);
    assert_eq!(merged.plan.as_deref(), Some("max"));
    assert_eq!(merged.account_label.as_deref(), Some("me@x"));
}

#[test]
fn merged_ok_clears_error_state_and_drops_reset_windows() {
    let mut old = reading(Source::ClaudeOauth, NOW - MIN, vec![five(80.0, 1_000_000)]);
    old.status = Status::Error;
    old.failure = Some(Failure::Network);
    old.retry_at_ms = Some(NOW + 5);
    let new = reading(
        Source::ClaudeOauth,
        NOW,
        vec![five(81.0, 1_000_000), win(WinKind::Weekly, 3.0, Some(-5))],
    );
    let merged = merge(Some(&old), new, NOW);
    assert_eq!(
        (merged.status, merged.failure, merged.retry_at_ms),
        (Status::Ok, None, None)
    );
    assert_eq!(merged.message, None);
    assert_eq!(merged.windows.len(), 1);
}

#[test]
fn keep_through_error_limits_thirty_minutes() {
    let old = reading(Source::ClaudeOauth, NOW - KEEP_MS, vec![five(50.0, 3_600_000)]);
    let kept = merge(Some(&old), error(Failure::Network, NOW), NOW);
    assert_eq!((kept.status, kept.failure), (Status::Error, Some(Failure::Network)));
    assert_eq!(pcts(&kept), [50.0]);
    assert_eq!(
        kept.observed_at_ms, old.observed_at_ms,
        "the observation time stays the old one"
    );
    assert_eq!(kept.source, Source::ClaudeOauth);

    let old = reading(Source::ClaudeOauth, NOW - KEEP_MS - 1, vec![five(50.0, 3_600_000)]);
    assert!(merge(Some(&old), error(Failure::Network, NOW), NOW).windows.is_empty());
}

#[test]
fn rate_limit_and_stale_token_keep_for_a_day() {
    for failure in [Failure::RateLimited, Failure::StaleToken] {
        let old = reading(Source::ClaudeOauth, NOW - KEEP_LONG_MS, vec![five(50.0, 3_600_000)]);
        assert_eq!(
            pcts(&merge(Some(&old), error(failure, NOW), NOW)),
            [50.0],
            "{failure:?}"
        );
        let old = reading(Source::ClaudeOauth, NOW - KEEP_LONG_MS - 1, vec![five(50.0, 3_600_000)]);
        assert!(
            merge(Some(&old), error(failure, NOW), NOW).windows.is_empty(),
            "{failure:?}"
        );
    }
    assert_eq!(keep_limit_ms(None), KEEP_MS);
    assert_eq!(keep_limit_ms(Some(Failure::Server)), KEEP_MS);
}

#[test]
fn signed_out_unavailable_and_other_account_clear_at_once() {
    let old = reading(Source::ClaudeOauth, NOW - MIN, vec![five(50.0, 3_600_000)]);
    for failure in [Failure::MissingCredentials, Failure::Unavailable] {
        let merged = merge(Some(&old), error(failure, NOW), NOW);
        assert!(merged.windows.is_empty(), "{failure:?}");
        assert_eq!(merged.failure, Some(failure));
    }
    let mut gone = error(Failure::Network, NOW);
    gone.status = Status::Unavailable;
    assert!(merge(Some(&old), gone, NOW).windows.is_empty());

    let mut other = error(Failure::Network, NOW);
    other.account = Some(AccountKey("b".into()));
    let mut held = old;
    held.account = Some(AccountKey("a".into()));
    assert!(merge(Some(&held), other, NOW).windows.is_empty());
}

#[test]
fn kept_windows_still_drop_when_their_reset_passes() {
    let old = reading(
        Source::ClaudeOauth,
        NOW - MIN,
        vec![five(50.0, 1_000), win(WinKind::Weekly, 5.0, Some(-1))],
    );
    let kept = merge(Some(&old), error(Failure::Server, NOW), NOW);
    assert_eq!(kept.windows.len(), 1);
    let nothing_left = reading(Source::ClaudeOauth, NOW - MIN, vec![five(50.0, -1)]);
    let kept = merge(Some(&nothing_left), error(Failure::Server, NOW), NOW);
    assert!(kept.windows.is_empty());
    assert_eq!(kept.status, Status::Error);
}

#[test]
fn error_with_nothing_held_has_no_windows() {
    let mut err = error(Failure::Network, NOW);
    err.windows = vec![five(1.0, 1000)];
    assert!(merge(None, err, NOW).windows.is_empty());
}

#[test]
fn fetching_marks_the_held_reading_without_losing_it() {
    let mut old = reading(Source::ClaudeOauth, NOW - MIN, vec![five(50.0, 1_000_000)]);
    old.status = Status::Error;
    old.failure = Some(Failure::Network);
    old.message = Some("x".into());
    let mut fetching = reading(Source::ClaudeOauth, NOW, Vec::new());
    fetching.status = Status::Fetching;
    let merged = merge(Some(&old), fetching.clone(), NOW);
    assert_eq!(
        (merged.status, merged.failure, merged.message.clone()),
        (Status::Fetching, None, None)
    );
    assert_eq!(pcts(&merged), [50.0]);
    assert_eq!(merge(None, fetching, NOW).status, Status::Fetching);
}

#[test]
fn expire_drops_reset_windows_and_lapsed_errors() {
    let mut ok = reading(
        Source::ClaudeOauth,
        NOW,
        vec![five(1.0, 100), win(WinKind::Weekly, 2.0, Some(-100))],
    );
    assert!(expire(&mut ok, NOW));
    assert_eq!(ok.windows.len(), 1);
    assert!(!expire(&mut ok, NOW), "nothing left to drop");

    let mut kept = reading(Source::ClaudeOauth, NOW - KEEP_MS, vec![five(1.0, 100)]);
    kept.status = Status::Error;
    kept.failure = Some(Failure::Network);
    assert!(!expire(&mut kept, NOW));
    kept.observed_at_ms -= 1;
    assert!(expire(&mut kept, NOW));
    assert!(kept.windows.is_empty());

    // An ok reading is never aged out by time alone.
    let mut old_ok = reading(Source::ClaudeOauth, 0, vec![five(1.0, 100)]);
    assert!(!expire(&mut old_ok, NOW));
}

#[test]
fn changed_only_on_rounded_difference() {
    let a = reading(Source::ClaudeOauth, NOW, vec![five(41.6, 1_000_000)]);
    let mut b = a.clone();
    b.observed_at_ms += 5;
    b.checked_at_ms += 9;
    b.windows[0].used_pct = 42.4;
    assert!(same_view(Some(&a), Some(&b)), "41.6 and 42.4 both show 42 %");
    b.windows[0].used_pct = 42.6;
    assert!(!same_view(Some(&a), Some(&b)));
    assert!(same_view(None, None));
    assert!(!same_view(Some(&a), None));
    assert!(!same_view(None, Some(&a)));

    let mut c = a.clone();
    c.status = Status::Error;
    assert!(!same_view(Some(&a), Some(&c)));
    let mut d = a.clone();
    d.windows[0].resets_at_ms = Some(1);
    assert!(!same_view(Some(&a), Some(&d)));
    let mut e = a.clone();
    e.windows.push(five(1.0, 5));
    assert!(!same_view(Some(&a), Some(&e)));
    let mut f = a.clone();
    f.plan = Some("pro".into());
    assert!(!same_view(Some(&a), Some(&f)));
    let mut g = a.clone();
    g.message = Some("m".into());
    assert!(!same_view(Some(&a), Some(&g)));
}

#[test]
fn keep_through_error_limits() {
    // The acceptance row: 30 min for network/server, 24 h for rate_limited/stale_token, cleared at once for
    // unavailable and signed-out, reset windows dropped, another account never inherits.
    keep_through_error_limits_thirty_minutes();
    rate_limit_and_stale_token_keep_for_a_day();
    signed_out_unavailable_and_other_account_clear_at_once();
    kept_windows_still_drop_when_their_reset_passes();
    for failure in [Failure::Network, Failure::Server] {
        let old = reading(Source::ClaudeOauth, NOW - KEEP_MS, vec![five(50.0, 3_600_000)]);
        assert_eq!(
            pcts(&merge(Some(&old), error(failure, NOW), NOW)),
            [50.0],
            "{failure:?}"
        );
        let old = reading(Source::ClaudeOauth, NOW - KEEP_MS - 1, vec![five(50.0, 3_600_000)]);
        assert!(
            merge(Some(&old), error(failure, NOW), NOW).windows.is_empty(),
            "{failure:?}"
        );
    }
}

#[test]
fn error_reading_has_no_values_and_clean_message() {
    let mut fetch_error = FetchError::new(Failure::Server, Source::ClaudeOauth);
    fetch_error.message = Some(format!("HTTP 500\nAuthorization: Bearer sk-secret-token\n{}", "y".repeat(500)).into());
    let err = fetch_error.into_reading(Provider::Claude, &EnvId::Native, NOW);
    for held in [None, Some(reading(Source::ClaudeOauth, 0, Vec::new()))] {
        let merged = merge(held.as_ref(), err.clone(), NOW);
        assert!(merged.windows.is_empty(), "never a 0 % placeholder");
        assert!(merged.failure.is_some());
        let message = merged.message.as_deref().unwrap();
        assert!(message.chars().count() <= 200);
        for bad in ["sk-secret-token", "Authorization", "Bearer"] {
            assert!(!message.contains(bad), "{bad} in {message:?}");
        }
    }
}

fn post(pct: u32, resets_in_s: i64) -> Statusline {
    serde_json::from_value(serde_json::json!({
        "terminal": "t_00000001",
        "five_hour": {"used_percentage": pct, "resets_at": (NOW + resets_in_s * 1000) / 1000}
    }))
    .unwrap()
}

#[test]
fn statusline_dedupe_and_stale_window() {
    let mut state = UsageState::new(EnvId::Native);
    state.set_claude_root(Some("/home/u/.claude".into()));
    let held = |state: &UsageState| state.reading(Provider::Claude).unwrap().windows[0].clone();
    assert!(state.ingest_statusline(&post(40, 3600), NOW).unwrap().visible);
    let stored = held(&state);

    // Identical within 30 s.
    assert_eq!(state.ingest_statusline(&post(40, 3600), NOW + 1_000), None);
    // An older reset than the stored window.
    let stale = state.ingest_statusline(&post(90, 1800), NOW + 31_000).unwrap();
    assert!(!stale.visible);
    assert_eq!(held(&state), stored);
    // A lower value for the same window (reset within 60 s).
    let lower = state.ingest_statusline(&post(10, 3630), NOW + 32_000).unwrap();
    assert!(!lower.visible);
    assert_eq!(held(&state), stored);
    // Another config dir than the daemon's Claude root.
    let mut elsewhere = post(99, 3600);
    elsewhere.config_dir = Some("/home/u/.claude-work".to_owned());
    assert_eq!(state.ingest_statusline(&elsewhere, NOW + 33_000), None);
    assert_eq!(held(&state), stored);

    // A higher value replaces the stored window; so does a newer reset.
    assert!(state.ingest_statusline(&post(55, 3600), NOW + 34_000).unwrap().visible);
    assert_eq!(held(&state).used_pct, 55.0);
    assert!(
        state
            .ingest_statusline(&post(5, 3600 + 7200), NOW + 35_000)
            .unwrap()
            .visible
    );
    let renewed = held(&state);
    assert_eq!(
        (renewed.used_pct, renewed.resets_at_ms),
        (5.0, Some(NOW + 3_600_000 + 7_200_000))
    );
}

#[test]
fn constants_are_the_documented_durations() {
    assert_eq!(STATUSLINE_FRESH_MS, 600_000);
    assert_eq!(KEEP_MS, 1_800_000);
    assert_eq!(KEEP_LONG_MS, 86_400_000);
    assert_eq!(RESET_TOLERANCE_MS, 60_000);
}

#[test]
fn windows_without_reset_times_take_the_max() {
    let old = reading(
        Source::ClaudeStatusline,
        NOW - MIN,
        vec![win(WinKind::Weekly, 70.0, None)],
    );
    let new = reading(Source::ClaudeOauth, NOW, vec![win(WinKind::Weekly, 20.0, None)]);
    assert_eq!(pcts(&merge(Some(&old), new, NOW)), [70.0]);
}

#[test]
fn a_lagging_source_keeps_the_newest_observations_identity() {
    let mut old = reading(Source::ClaudeStatusline, NOW, vec![five(50.0, 1_000_000)]);
    old.checked_at_ms = NOW + 500;
    let mut new = reading(Source::ClaudeOauth, NOW - MIN, vec![five(10.0, 1_000_000)]);
    new.retry_at_ms = Some(NOW + 9);
    let merged = merge(Some(&old), new, NOW);
    assert_eq!(merged.source, Source::ClaudeStatusline);
    assert_eq!(merged.observed_at_ms, NOW);
    assert_eq!(merged.checked_at_ms, NOW + 500, "the later attempt time");
    assert_eq!(merged.retry_at_ms, None);
}

#[test]
fn an_error_inherits_identity_and_source_from_the_held_reading() {
    let mut old = reading(Source::ClaudeStatusline, NOW - MIN, vec![five(50.0, 1_000_000)]);
    old.account = Some(AccountKey("a".into()));
    old.account_label = Some("me".into());
    old.plan = Some("max".into());
    let kept = merge(Some(&old), error(Failure::Network, NOW), NOW);
    assert_eq!(kept.account, old.account);
    assert_eq!(kept.account_label.as_deref(), Some("me"));
    assert_eq!(kept.plan.as_deref(), Some("max"));
    assert_eq!(
        kept.source,
        Source::ClaudeStatusline,
        "the windows came from the statusline"
    );
}

#[test]
fn an_ok_merge_carries_no_failure_or_message() {
    let old = reading(Source::ClaudeOauth, NOW - MIN, vec![five(1.0, 1_000_000)]);
    let mut new = reading(Source::ClaudeOauth, NOW, vec![five(2.0, 1_000_000)]);
    new.failure = Some(Failure::Parse);
    new.message = Some("stale text".into());
    let merged = merge(Some(&old), new, NOW);
    assert_eq!((merged.failure, merged.message), (None, None));
}
