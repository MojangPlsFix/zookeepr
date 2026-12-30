use zookeepr_proto::model::EnvId;
use zookeepr_proto::usage::{AccountKey, OtherAccount, Provider, Statusline, WinKind};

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
        others: Vec::new(),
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
fn a_poll_replaces_what_is_held_lower_or_not() {
    let scoped = win(WinKind::ModelWeekly("fable".into()), 99.0, Some(9_000_000));
    for held in [Source::ClaudeOauth, Source::ClaudeStatusline] {
        let old = reading(held, NOW - MIN, vec![five(40.0, 3_600_000), scoped.clone()]);
        let new = reading(Source::ClaudeOauth, NOW, vec![five(35.0, 3_600_000 + 30_000)]);
        let merged = merge(Some(&old), new, NOW);
        assert_eq!(
            pcts(&merged),
            [35.0],
            "{held:?}: the answer is the usage, and the limit it no longer names is gone"
        );
        assert_eq!(
            merged.windows[0].resets_at_ms,
            Some(NOW + 3_600_000),
            "a jittering reset time is no new one"
        );
        assert_eq!((merged.source, merged.observed_at_ms), (Source::ClaudeOauth, NOW));
    }
    let old = reading(Source::ClaudeOauth, NOW - MIN, vec![five(60.0, 1_000_000)]);
    let far = reading(Source::ClaudeOauth, NOW, vec![five(10.0, 1_000_000 + MIN + 1)]);
    assert_eq!(
        merge(Some(&old), far, NOW).windows[0].resets_at_ms,
        Some(NOW + 1_000_000 + MIN + 1),
        "beyond a minute it is another window"
    );
}

#[test]
fn a_status_line_only_raises_and_asks_about_a_lower_value() {
    let held = reading(Source::ClaudeOauth, NOW - MIN, vec![five(50.0, 1_000_000)]);
    let posted = |w: Window, last: &[Window], polls: bool| {
        status_line(
            Some(&held),
            reading(Source::ClaudeStatusline, NOW, vec![w]),
            last,
            &[],
            polls,
            NOW,
        )
    };
    let up = posted(five(51.0, 1_000_000 + MIN), &[], true).unwrap();
    assert_eq!((pcts(&up.reading), up.ask), (vec![51.0], false));
    assert_eq!(up.reading.source, Source::ClaudeStatusline);
    let down = posted(five(49.0, 1_000_000), &[], true).unwrap();
    assert_eq!((&down.reading, down.ask), (&held, true), "held as it was, and asked");
    let rounding = posted(five(49.6, 1_000_000), &[], true).unwrap();
    assert!(!rounding.ask, "49.6 and 50 both show 50 %");
    // What the same terminal only repeats is nothing new.
    assert_eq!(posted(five(40.0, 1_000_000), &[five(40.0, 1_000_000)], true), None);
    // An earlier window than the held one is an old one.
    assert_eq!(posted(five(90.0, 500_000), &[], true), None);
    // A later one is a new one, taken and, being lower, asked about.
    let next = posted(five(5.0, 2_000_000), &[], true).unwrap();
    assert_eq!((pcts(&next.reading), next.ask), (vec![5.0], true));
    // With nobody to ask, the status line is all there is.
    let alone = posted(five(5.0, 1_000_000), &[], false).unwrap();
    assert_eq!((pcts(&alone.reading), alone.ask), (vec![5.0], false));
}

#[test]
fn a_window_a_poll_lowered_is_not_raised_to_what_it_was() {
    let before = [five(99.0, 1_000_000)];
    let held = reading(Source::ClaudeOauth, NOW, vec![five(3.0, 1_000_000)]);
    let posted = |pct: f32| {
        let post = reading(Source::ClaudeStatusline, NOW, vec![five(pct, 1_000_000)]);
        status_line(Some(&held), post, &[], &before, true, NOW).unwrap()
    };
    assert_eq!((pcts(&posted(99.0).reading), posted(99.0).ask), (vec![3.0], true));
    assert_eq!((pcts(&posted(8.0).reading), posted(8.0).ask), (vec![8.0], false));
}

#[test]
fn lowered_windows_are_kept_until_a_poll_shows_as_much_again() {
    let at = |pct| reading(Source::ClaudeOauth, NOW, vec![five(pct, 1_000_000)]);
    let one = lowered(&[], &at(99.0), &at(0.0), NOW);
    assert_eq!(one, [five(99.0, 1_000_000)]);
    assert_eq!(lowered(&one, &at(20.0), &at(5.0), NOW), one, "the higher one stands");
    assert_eq!(lowered(&one, &at(5.0), &at(40.0), NOW), one);
    assert!(lowered(&one, &at(5.0), &at(99.0), NOW).is_empty());
    assert!(
        lowered(&one, &at(5.0), &at(5.0), NOW + 1_000_000).is_empty(),
        "its reset passed"
    );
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
    // A status line has no observation order: what says more is taken.
    let other = reading(Source::ClaudeStatusline, NOW - 1, vec![five(99.0, 1_000_000)]);
    assert_eq!(pcts(&merge(Some(&held), other, NOW)), [99.0]);
}

#[test]
fn another_account_replaces_instead_of_merging() {
    let mut old = reading(Source::ClaudeOauth, NOW - MIN, vec![five(80.0, 1_000_000)]);
    old.account = Some(AccountKey("a".into()));
    let mut new = reading(Source::ClaudeOauth, NOW, vec![five(5.0, 1_000_000)]);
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
    let old = reading(Source::ClaudeOauth, NOW - 30 * MIN, vec![five(50.0, 3_600_000)]);
    let kept = merge(Some(&old), error(Failure::Network, NOW), NOW);
    assert_eq!((kept.status, kept.failure), (Status::Error, Some(Failure::Network)));
    assert_eq!(pcts(&kept), [50.0]);
    assert_eq!(
        kept.observed_at_ms, old.observed_at_ms,
        "the observation time stays the old one"
    );
    assert_eq!(kept.source, Source::ClaudeOauth);

    let old = reading(Source::ClaudeOauth, NOW - 30 * MIN - 1, vec![five(50.0, 3_600_000)]);
    assert!(merge(Some(&old), error(Failure::Network, NOW), NOW).windows.is_empty());
}

#[test]
fn rate_limit_and_stale_token_keep_for_a_day() {
    for failure in [Failure::RateLimited, Failure::StaleToken] {
        let old = reading(Source::ClaudeOauth, NOW - 24 * 60 * MIN, vec![five(50.0, 3_600_000)]);
        assert_eq!(
            pcts(&merge(Some(&old), error(failure, NOW), NOW)),
            [50.0],
            "{failure:?}"
        );
        let old = reading(
            Source::ClaudeOauth,
            NOW - 24 * 60 * MIN - 1,
            vec![five(50.0, 3_600_000)],
        );
        assert!(
            merge(Some(&old), error(failure, NOW), NOW).windows.is_empty(),
            "{failure:?}"
        );
    }
    assert_eq!(keep_limit_ms(None), 30 * MIN);
    assert_eq!(keep_limit_ms(Some(Failure::Server)), 30 * MIN);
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

    let mut kept = reading(Source::ClaudeOauth, NOW - 30 * MIN, vec![five(1.0, 100)]);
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

    // The app shows the age of Copilot's numbers, not of their check.
    let mut old = reading(Source::CopilotCli, NOW, vec![five(41.6, 1_000_000)]);
    old.provider = Provider::Copilot;
    let mut new = old.clone();
    new.checked_at_ms += 9;
    assert!(same_view(Some(&old), Some(&new)));
    new.observed_at_ms += 5;
    assert!(!same_view(Some(&old), Some(&new)));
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
        let old = reading(Source::ClaudeOauth, NOW - 30 * MIN, vec![five(50.0, 3_600_000)]);
        assert_eq!(
            pcts(&merge(Some(&old), error(failure, NOW), NOW)),
            [50.0],
            "{failure:?}"
        );
        let old = reading(Source::ClaudeOauth, NOW - 30 * MIN - 1, vec![five(50.0, 3_600_000)]);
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
    assert!(state.ingest_statusline(&post(40, 3600), NOW, true).unwrap().0.visible);
    let stored = held(&state);

    // The same as this terminal posted before, however long ago.
    assert_eq!(state.ingest_statusline(&post(40, 3600), NOW + 31_000, true), None);
    // An older reset than the stored window.
    assert_eq!(state.ingest_statusline(&post(90, 1800), NOW + 31_000, true), None);
    // A lower value for the same window (reset within 60 s).
    let (lower, ask) = state.ingest_statusline(&post(10, 3630), NOW + 32_000, true).unwrap();
    assert!(!lower.visible && ask);
    assert_eq!(held(&state), stored);
    // Another config dir than the daemon's Claude root.
    let mut elsewhere = post(99, 3600);
    elsewhere.config_dir = Some("/home/u/.claude-work".to_owned());
    assert_eq!(state.ingest_statusline(&elsewhere, NOW + 33_000, true), None);
    assert_eq!(held(&state), stored);

    // A higher value replaces the stored window; so does a newer reset.
    assert!(
        state
            .ingest_statusline(&post(55, 3600), NOW + 34_000, true)
            .unwrap()
            .0
            .visible
    );
    assert_eq!(held(&state).used_pct, 55.0);
    assert!(
        state
            .ingest_statusline(&post(5, 3600 + 7200), NOW + 35_000, true)
            .unwrap()
            .0
            .visible
    );
    let renewed = held(&state);
    assert_eq!(
        (renewed.used_pct, renewed.resets_at_ms),
        (5.0, Some(NOW + 3_600_000 + 7_200_000))
    );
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

/// The other accounts come with each answer, also with one that is an error, and lose what was reset.
#[test]
fn the_other_accounts_are_those_of_the_last_answer() {
    let other = |name: &str, observed_at_ms: i64, resets_in: i64| OtherAccount {
        account: AccountKey(name.into()),
        account_label: name.into(),
        plan: None,
        windows: vec![five(5.0, resets_in)],
        observed_at_ms,
    };
    let names = |r: &Reading| r.others.iter().map(|o| o.account.0.to_string()).collect::<Vec<_>>();
    let mut old = reading(Source::CopilotCli, NOW - MIN, vec![five(1.0, MIN)]);
    old.others = vec![other("gone", NOW, 9 * MIN)];
    let mut new = reading(Source::CopilotCli, NOW, vec![five(1.0, 9 * MIN)]);
    new.others = vec![other("a", NOW, MIN), other("reset", NOW, 0)];
    let mut merged = merge(Some(&old), new, NOW);
    assert_eq!(names(&merged), ["a"]);
    let mut failed = error(Failure::NoSubscription, NOW);
    failed.others = vec![other("a", NOW, MIN)];
    assert_eq!(names(&merge(Some(&old), failed.clone(), NOW)), ["a"]);
    assert_eq!(names(&merge(None, failed, NOW)), ["a"]);
    // The age of their numbers is shown.
    let mut later = merged.clone();
    later.others[0].observed_at_ms += MIN;
    assert!(!same_view(Some(&merged), Some(&later)));
    assert!(!expire(&mut merged, NOW + MIN - 1));
    assert!(expire(&mut merged, NOW + MIN));
    assert_eq!((names(&merged), merged.windows.len()), (vec![], 1));
}
