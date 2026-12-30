use zookeepr_proto::model::EnvId;
use zookeepr_proto::usage::{AccountKey, OtherAccount, Source, ThrottleReason, Tone as Level};

use super::*;

/// FIXTURES `[clock] now`: 2026-12-13T14:32:00Z.
const NOW: i64 = 1_797_172_320_000;
/// `fetched_at` of the c3 readings: 14:29, three minutes earlier.
const FETCHED: i64 = 1_797_172_140_000;
const MIN: i64 = 60_000;
const UTC: &dyn Fn(i64) -> i32 = &|_| 0;

fn win(kind: WinKind, used_pct: f32, resets_at_ms: Option<i64>) -> Window {
    Window {
        kind,
        used_pct,
        window_min: 0,
        resets_at_ms,
    }
}

fn reading(provider: Provider, account: &str, windows: Vec<Window>) -> Reading {
    Reading {
        provider,
        env: EnvId::Wsl("Ubuntu".into()),
        account: Some(AccountKey(account.into())),
        account_label: Some(account.into()),
        plan: None,
        windows,
        status: Status::Ok,
        failure: None,
        message: None,
        source: Source::ClaudeOauth,
        observed_at_ms: FETCHED,
        checked_at_ms: FETCHED,
        retry_at_ms: None,
        others: Vec::new(),
    }
}

fn error(provider: Provider, failure: Option<Failure>) -> Reading {
    Reading {
        status: Status::Error,
        failure,
        account: None,
        account_label: None,
        ..reading(provider, "", Vec::new())
    }
}

/// base-c3's `wsl:Ubuntu` readings (FIXTURES §2), as the core reports them.
fn c3() -> Vec<Reading> {
    let sonnet = WinKind::ModelWeekly("sonnet".into());
    vec![
        reading(
            Provider::Copilot,
            "mojangplsfix",
            vec![win(WinKind::Bucket("AIC".into()), 93.0, Some(1_798_761_600_000))],
        ),
        reading(
            Provider::Claude,
            "you@example.com",
            vec![
                win(sonnet, 31.0, Some(1_797_498_000_000)),
                win(WinKind::FiveHour, 42.0, Some(1_797_180_300_000)),
                win(WinKind::Weekly, 18.0, Some(1_797_498_000_000)),
            ],
        ),
        reading(
            Provider::Codex,
            "you@example.com",
            vec![
                win(WinKind::FiveHour, 82.0, Some(1_797_174_600_000)),
                win(WinKind::Weekly, 47.0, Some(1_797_258_000_000)),
            ],
        ),
    ]
}

/// base-c3's `native` readings: Claude 5-hour 12 %, weekly 18 %.
fn native() -> Vec<Reading> {
    vec![reading(
        Provider::Claude,
        "you@example.com",
        vec![
            win(WinKind::FiveHour, 12.0, Some(1_797_184_920_000)),
            win(WinKind::Weekly, 18.0, Some(1_797_498_000_000)),
        ],
    )]
}

fn store_of(readings: &[Reading]) -> UsageStore {
    let mut store = UsageStore::default();
    assert!(store.set(readings.to_vec()));
    store
}

#[test]
fn store_follows_snapshots_and_changes_only_on_new_readings() {
    let mut store = store_of(&c3());
    assert_eq!(store.readings(), c3().as_slice());
    assert!(!store.set(c3()), "same readings: no change");
    assert_eq!(store.readings().len(), 3);
    assert!(store.set(Vec::new()));
    assert!(store.readings().is_empty());
}

#[test]
fn store_counts_answers_and_keeps_the_last_throttle() {
    let mut store = UsageStore::default();
    let throttled = Throttled {
        provider: Provider::Codex,
        until_ms: NOW + 30_000,
        reason: ThrottleReason::MinInterval,
    };
    store.answered(Some(RefreshResult {
        readings: c3(),
        throttled: vec![throttled],
        disabled: Vec::new(),
    }));
    assert_eq!((store.answers(), store.throttled()), (1, [throttled].as_slice()));
    assert_eq!(store.readings(), c3());
    store.answered(None);
    assert_eq!((store.answers(), store.throttled()), (2, [].as_slice()));
}

/// The core sends no `usage.changed` for the same numbers, but a reload says how old they are now.
#[test]
fn a_reload_with_the_same_numbers_makes_them_new() {
    let mut store = store_of(&c3());
    let (mut one, rest) = (c3()[2].clone(), c3()[..2].to_vec());
    one.observed_at_ms += 7_200_000;
    one.checked_at_ms += 7_200_000;
    store.answered(Some(RefreshResult {
        readings: vec![one.clone()],
        throttled: Vec::new(),
        disabled: Vec::new(),
    }));
    assert_eq!(store.readings(), [rest, vec![one]].concat());
}

#[test]
fn ac_rail_08_18_buttons_tooltips_and_short_lines_follow_the_readings() {
    let inputs = rail_inputs(&c3(), None, false);
    let shown: Vec<(Provider, UsageReading, Option<&str>, &str)> = inputs
        .iter()
        .map(|u| (u.provider, u.reading, u.short.as_deref(), u.tooltip.title.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (
                Provider::Claude,
                UsageReading::Percent(42),
                Some("5h 42% · wk 18%"),
                "Claude: 5-hour 42% · weekly 18%"
            ),
            (
                Provider::Codex,
                UsageReading::Percent(82),
                Some("5h 82% · wk 47%"),
                "Codex: 5-hour 82% · weekly 47%"
            ),
            (
                Provider::Copilot,
                UsageReading::Percent(93),
                Some("premium 93%"),
                "Copilot: premium requests 93%"
            ),
        ]
    );
    assert!(inputs.iter().all(|u| !u.open && u.tooltip.note.is_none()));
    let open: Vec<bool> = rail_inputs(&c3(), Some(Provider::Codex), false)
        .iter()
        .map(|u| u.open)
        .collect();
    assert_eq!(open, [false, true, false]);
}

/// AC-TRAY-28: one line with each provider's rail percentage; no line without one.
#[test]
fn ac_tray_28_tightest_limits_in_one_line() {
    let readings = [
        reading(
            Provider::Codex,
            "a",
            vec![win(WinKind::FiveHour, 12.0, None), win(WinKind::Weekly, 81.6, None)],
        ),
        reading(Provider::Claude, "a", vec![win(WinKind::FiveHour, 42.4, None)]),
        error(Provider::Copilot, Some(Failure::Network)),
    ];
    let line = |remaining| tightest_line(&readings, remaining);
    assert_eq!(line(false).as_deref(), Some("Claude 42% · Codex 82%"));
    assert_eq!(line(true).as_deref(), Some("Claude 58% · Codex 18%"));
    assert_eq!(tightest_line(&readings[2..], false), None, "an error has no value");
    assert_eq!(tightest_line(&[], false), None);
}

#[test]
fn ac_usage_11_short_line_formatter() {
    assert_eq!(short_line(&c3()[1], false), "5h 42% · wk 18%");
    assert!(!fits("5h 42% · wk 18%", crate::vm::rail::USAGE_BUTTON_WIDTH));
    assert!(fits("42%", crate::vm::rail::USAGE_BUTTON_WIDTH));
    assert!(fits("abcd", 26.0), "4 × 6.5 px fits 26 px exactly");
    assert!(!fits("abcd", 25.9));
}

#[test]
fn ac_rail_09_each_environment_shows_only_its_own_readings() {
    let (ubuntu, native) = (store_of(&c3()), store_of(&native()));
    let shown = |store: &UsageStore| -> Vec<(Provider, UsageReading)> {
        rail_inputs(store.readings(), None, false)
            .iter()
            .map(|u| (u.provider, u.reading))
            .collect()
    };
    assert_eq!(
        shown(&native),
        [(Provider::Claude, UsageReading::Percent(18))],
        "the most constrained of 12 % and 18 %; no Codex or Copilot"
    );
    assert_eq!(shown(&ubuntu).len(), 3);
}

#[test]
fn ac_rail_10_a_button_needs_a_reading_or_an_actionable_error() {
    assert!(rail_inputs(&[], None, false).is_empty(), "first run: nothing");
    let no_windows = reading(Provider::Claude, "a", Vec::new());
    assert!(rail_inputs(std::slice::from_ref(&no_windows), None, false).is_empty());
    let fetching = Reading {
        status: Status::Fetching,
        ..c3()[1].clone()
    };
    assert_eq!(
        rail_inputs(&[fetching], None, false)[0].reading,
        UsageReading::Percent(42)
    );
    let fetching_empty = Reading {
        status: Status::Fetching,
        ..no_windows
    };
    assert!(rail_inputs(&[fetching_empty], None, false).is_empty());
    let unavailable = Reading {
        status: Status::Unavailable,
        ..c3()[1].clone()
    };
    assert!(rail_inputs(&[unavailable], None, false).is_empty(), "s-usage-none");
    for failure in [
        Failure::MissingCredentials,
        Failure::NoSubscription,
        Failure::CliUnavailable,
        Failure::Unavailable,
    ] {
        assert!(
            rail_inputs(&[error(Provider::Codex, Some(failure))], None, false).is_empty(),
            "{failure:?}"
        );
    }
    for failure in [
        Some(Failure::StaleToken),
        Some(Failure::MissingScope),
        Some(Failure::RateLimited),
        Some(Failure::Network),
        Some(Failure::Server),
        Some(Failure::Parse),
        None,
    ] {
        let inputs = rail_inputs(&[error(Provider::Codex, failure)], None, false);
        assert_eq!(inputs[0].reading, UsageReading::Error, "{failure:?}");
    }
}

#[test]
fn ac_rail_11_an_error_hides_the_value_and_its_tooltip_says_why() {
    let mut stale = error(Provider::Codex, Some(Failure::StaleToken));
    stale.message = Some("token expired".into());
    let mut readings = c3();
    readings[2] = stale;
    let inputs = rail_inputs(&readings, None, false);
    let codex = &inputs[1];
    assert_eq!(
        (codex.provider, codex.reading, codex.short.as_deref()),
        (Provider::Codex, UsageReading::Error, None)
    );
    assert_eq!(codex.tooltip.title, "Codex: updates the next time Codex runs");
    assert_eq!(codex.tooltip.note.as_deref(), Some("token expired"));
    // A second reading of a provider never shows: the first one that shows wins.
    readings.push(c3()[2].clone());
    assert_eq!(rail_inputs(&readings, None, false)[1].reading, UsageReading::Error);
}

/// Only Copilot's core says so of one that is there; without a sentence it is as absent as any other.
#[test]
fn ac_usage_16_copilot_says_what_is_missing() {
    for failure in [
        Failure::MissingCredentials,
        Failure::NoSubscription,
        Failure::CliUnavailable,
    ] {
        let mut lacks = error(Provider::Copilot, Some(failure));
        assert!(rail_inputs(std::slice::from_ref(&lacks), None, false).is_empty());
        lacks.message = Some("not signed in here; run copilot login".into());
        let inputs = rail_inputs(std::slice::from_ref(&lacks), None, false);
        assert_eq!(inputs[0].reading, UsageReading::Error);
        assert_eq!(
            inputs[0].tooltip.title,
            "Copilot: not signed in here; run copilot login"
        );
        assert_eq!(inputs[0].tooltip.note, None, "said once");
        let shown = popover(std::slice::from_ref(&lacks), Provider::Copilot, NOW, UTC, false).unwrap();
        assert_eq!(shown.body, Body::Reason("not signed in here; run copilot login".into()));
        lacks.provider = Provider::Codex;
        assert!(rail_inputs(&[lacks], None, false).is_empty());
    }
    let mut gone = error(Provider::Copilot, Some(Failure::Network));
    gone.message = Some("detail".into());
    let tooltip = &rail_inputs(&[gone], None, false)[0].tooltip;
    assert_eq!(tooltip.title, "Copilot: Copilot could not be reached");
    assert_eq!(tooltip.note.as_deref(), Some("detail"));
}

/// The user, 2026-12-30: "why not show both?" The rail follows the account in use alone.
#[test]
fn ac_usage_17_the_other_accounts_stand_below_the_one_in_use() {
    let mut both = c3()[0].clone();
    both.others = vec![OtherAccount {
        account: AccountKey("github.com:mona".into()),
        account_label: "mona".into(),
        plan: None,
        windows: vec![
            win(WinKind::Bucket("Chat".into()), 95.0, Some(NOW + 90 * MINUTE_MS + 5_000)),
            win(WinKind::Bucket("AIC".into()), 4.0, None),
        ],
        observed_at_ms: NOW - DAY_MS,
    }];
    let alone = rail_inputs(&c3()[..1], None, false);
    assert_eq!(rail_inputs(std::slice::from_ref(&both), None, false), alone);
    assert_eq!(
        tightest_line(std::slice::from_ref(&both), false),
        tightest_line(&c3()[..1], false)
    );
    let shown = of(std::slice::from_ref(&both), Provider::Copilot);
    assert_eq!(shown.account.as_deref(), Some("mojangplsfix"));
    let [other] = &shown.others[..] else {
        panic!("{:?}", shown.others)
    };
    assert_eq!((other.account.as_str(), other.ago.as_str()), ("mona", "1d ago"));
    let lines: Vec<_> = other
        .lines
        .iter()
        .map(|l| (l.label.as_str(), l.fill, l.reset.as_deref()))
        .collect();
    assert_eq!(
        lines,
        [("Premium requests", 4, None), ("Chat", 95, Some("resets in 1h 30m"))]
    );
    // Its texts move on, too.
    assert_eq!(
        next_change_ms(std::slice::from_ref(&both), Provider::Copilot, NOW),
        5_000
    );
    // What the one in use lacks hides nothing of it.
    both.status = Status::Error;
    both.failure = Some(Failure::MissingCredentials);
    both.message = Some("not signed in here; run copilot login".into());
    let shown = of(std::slice::from_ref(&both), Provider::Copilot);
    assert!(matches!(shown.body, Body::Reason(_)) && shown.others.len() == 1);
}

/// Copilot's own copy can be days old when it is read.
#[test]
fn the_age_is_that_of_the_numbers() {
    let mut copy = c3()[0].clone();
    copy.source = Source::CopilotCache;
    copy.checked_at_ms = NOW;
    copy.observed_at_ms = NOW - 2 * DAY_MS;
    copy.windows[0].resets_at_ms = None;
    let of = |copy: &Reading| {
        popover(std::slice::from_ref(copy), Provider::Copilot, NOW, UTC, false)
            .unwrap()
            .ago
    };
    assert_eq!(of(&copy), "2d ago");
    // Its own answer can be a copy too.
    copy.source = Source::CopilotCli;
    copy.observed_at_ms = NOW - 20 * 60_000;
    assert_eq!(of(&copy), "20m ago");
}

#[test]
fn reasons_name_the_provider() {
    let says = |failure| reason(&error(Provider::Codex, failure));
    assert_eq!(says(Some(Failure::StaleToken)), "updates the next time Codex runs");
    assert_eq!(
        says(Some(Failure::MissingScope)),
        "sign in to Codex again to allow usage reads"
    );
    assert_eq!(
        says(Some(Failure::RateLimited)),
        "Codex is rate limiting requests; trying again later"
    );
    assert_eq!(says(Some(Failure::Network)), "Codex could not be reached");
    assert_eq!(says(Some(Failure::Server)), "Codex's server failed to answer");
    assert_eq!(
        says(Some(Failure::Parse)),
        "Codex sent an answer zookeepr does not understand"
    );
    assert_eq!(says(None), "usage is unavailable");
    assert_eq!(says(Some(Failure::Unavailable)), "usage is unavailable");
}

#[test]
fn labels_and_percentages() {
    assert_eq!(window_label(&WinKind::FiveHour), "5-hour");
    assert_eq!(window_label(&WinKind::Weekly), "Weekly");
    assert_eq!(window_label(&WinKind::Monthly), "Monthly");
    assert_eq!(window_label(&WinKind::ModelWeekly("sonnet".into())), "Weekly · Sonnet");
    assert_eq!(window_label(&WinKind::ModelWeekly("".into())), "Weekly · ");
    assert_eq!(window_label(&WinKind::Bucket("AIC".into())), "Premium requests");
    assert_eq!(window_label(&WinKind::Bucket("Chat".into())), "Chat");
    let monthly = reading(
        Provider::Codex,
        "a",
        vec![
            win(WinKind::Bucket("Chat".into()), 5.0, None),
            win(WinKind::Monthly, 7.0, None),
            win(WinKind::ModelWeekly("Opus".into()), 3.0, None),
        ],
    );
    assert_eq!(short_line(&monthly, false), "mo 7%");
    let only_scoped = reading(
        Provider::Claude,
        "a",
        vec![
            win(WinKind::ModelWeekly("Opus".into()), 3.0, None),
            win(WinKind::Bucket("Chat".into()), 9.0, None),
        ],
    );
    assert_eq!(
        short_line(&only_scoped, false),
        "chat 9%",
        "no account-wide window: the headline one"
    );
    let scoped = reading(
        Provider::Claude,
        "a",
        vec![win(WinKind::ModelWeekly("Opus".into()), 3.0, None)],
    );
    assert_eq!(short_line(&scoped, false), "wk opus 3%");
    assert_eq!(percent(&win(WinKind::Weekly, 41.5, None)), 42);
    assert_eq!(percent(&win(WinKind::Weekly, 41.4, None)), 41);
    assert_eq!(percent(&win(WinKind::Weekly, 130.0, None)), 100);
    assert_eq!(percent(&win(WinKind::Weekly, -3.0, None)), 0);
}

fn of(readings: &[Reading], provider: Provider) -> Popover {
    popover(readings, provider, NOW, UTC, false).expect("the provider shows")
}

fn popover_lines(reading: &Reading) -> Vec<Line> {
    match of(std::slice::from_ref(reading), reading.provider).body {
        Body::Lines(lines) => lines,
        Body::Reason(r) => panic!("reason {r}"),
    }
}

#[test]
fn ac_usage_02_06_popover_content_matches_c3_usage() {
    let line = |label: &str, fill: u8, tone, reset: &str| Line {
        label: label.into(),
        value: format!("{fill}%"),
        fill,
        tone,
        reset: Some(reset.into()),
    };
    let account = Some("you@example.com".to_owned());
    let expected = [
        (
            Provider::Claude,
            account.clone(),
            vec![
                line("5-hour", 42, Level::Normal, "resets in 2h 13m"),
                line("Weekly", 18, Level::Normal, "resets Thu 09:00"),
                line("Weekly · Sonnet", 31, Level::Normal, "resets Thu 09:00"),
            ],
        ),
        (
            Provider::Codex,
            account,
            vec![
                line("5-hour", 82, Level::Warn, "resets in 38m"),
                line("Weekly", 47, Level::Normal, "resets Mon 14:20"),
            ],
        ),
        (
            Provider::Copilot,
            Some("mojangplsfix".into()),
            vec![line("Premium requests", 93, Level::Critical, "resets Jan 1")],
        ),
    ];
    for (provider, account, lines) in expected {
        assert_eq!(
            of(&c3(), provider),
            Popover {
                provider,
                account,
                ago: "3m ago".into(),
                body: Body::Lines(lines),
                others: Vec::new(),
            }
        );
    }
    assert!(popover(&[], Provider::Claude, NOW, UTC, false).is_none());
    assert!(popover(&native(), Provider::Codex, NOW, UTC, false).is_none());
}

#[test]
fn ac_usage_14_values_and_bars_show_the_used_or_remaining_share_in_the_used_tone() {
    for (used, shown, left, tone) in [
        (0.0, 0, 100, Level::Normal),
        (79.0, 79, 21, Level::Normal),
        (80.0, 80, 20, Level::Warn),
        (90.0, 90, 10, Level::Critical),
        (100.0, 100, 0, Level::Critical),
        (130.0, 100, 0, Level::Critical),
        (-3.0, 0, 100, Level::Normal),
    ] {
        let readings = [reading(Provider::Claude, "a", vec![win(WinKind::FiveHour, used, None)])];
        for (remaining, want) in [(false, shown), (true, left)] {
            let model = popover(&readings, Provider::Claude, NOW, UTC, remaining).expect("shows");
            let Body::Lines(lines) = model.body else {
                panic!("values")
            };
            assert_eq!(
                (lines[0].value.clone(), lines[0].fill, lines[0].tone),
                (format!("{want}%"), want, tone),
                "{used} % used, remaining {remaining}"
            );
        }
    }
}

#[test]
fn ac_usage_14_the_rail_tooltip_and_short_line_show_what_is_left_too() {
    let inputs = rail_inputs(&c3(), None, true);
    assert_eq!(inputs[1].short.as_deref(), Some("5h 18% · wk 53%"));
    assert_eq!(inputs[1].tooltip.title, "Codex: 5-hour 18% · weekly 53%");
    let button = &crate::vm::rail::RailModel::build(&crate::vm::rail::RailInput {
        usage: inputs,
        ..Default::default()
    })
    .usage[1];
    assert_eq!(
        (button.value.as_deref(), button.value_tone),
        (Some("18%"), crate::vm::rail::Tone::Blocked)
    );
}

#[test]
fn ac_usage_10_an_error_shows_its_reason_instead_of_values() {
    let mut readings = c3();
    readings[2] = Reading {
        account_label: Some("you@example.com".into()),
        checked_at_ms: NOW - 5 * MIN,
        ..error(Provider::Codex, Some(Failure::StaleToken))
    };
    assert_eq!(
        of(&readings, Provider::Codex),
        Popover {
            provider: Provider::Codex,
            account: Some("you@example.com".into()),
            ago: "5m ago".into(),
            body: Body::Reason("updates the next time Codex runs".into()),
            others: Vec::new(),
        }
    );
    let no_reset = reading(Provider::Claude, "a", vec![win(WinKind::FiveHour, 5.0, None)]);
    assert_eq!(popover_lines(&no_reset)[0].reset, None);
}

#[test]
fn ac_usage_15_a_press_on_a_trigger_is_no_outside_click() {
    // Two 40 px buttons, their bottoms 32 and 76 px above the bottom of an 800 px window.
    let on = |x: f32, y: f32| on_trigger((x, y), 800.0, [76.0, 32.0], 40.0);
    assert!(on(22.0, 800.0 - 33.0) && on(22.0, 800.0 - 116.0));
    assert!(on(6.0, 750.0) && on(37.9, 750.0), "the button's width");
    assert!(!on(5.9, 750.0) && !on(38.0, 750.0));
    assert!(!on(22.0, 800.0 - 32.0), "below the lower button");
    assert!(!on(22.0, 800.0 - 74.0), "the gap between them");
    assert!(!on(22.0, 800.0 - 117.0), "above the upper one");
}

#[test]
fn accounts_prefer_the_label_and_copilot_shows_its_login() {
    let mut copilot = c3()[0].clone();
    copilot.account_label = None;
    copilot.account = Some(AccountKey("github.com:mojangplsfix".into()));
    assert_eq!(account(&copilot).as_deref(), Some("mojangplsfix"));
    copilot.account = Some(AccountKey("mojangplsfix".into()));
    assert_eq!(account(&copilot).as_deref(), Some("mojangplsfix"));
    copilot.account = None;
    assert_eq!(account(&copilot), None);
    let mut claude = c3()[1].clone();
    claude.account_label = None;
    assert_eq!(account(&claude), None, "an account uuid is not a name");
}

#[test]
fn ac_copy_13_last_update_reads_an_age() {
    assert_eq!(ago_text(NOW, FETCHED), "3m ago");
    assert_eq!(ago_text(NOW, NOW - MIN + 1), "just now");
    assert_eq!(ago_text(NOW, NOW - MIN), "1m ago");
    assert_eq!(ago_text(NOW, NOW - 2 * 3_600_000), "2h ago");
    assert_eq!(ago_text(NOW, NOW + MIN), "just now", "a check from a clock ahead");
}

/// A moment of today is a time; of another day, by the user's clock, it has its date.
#[test]
fn a_moment_has_its_date_unless_it_is_today() {
    let hour = 60 * MIN;
    // 2026-12-13T14:32Z.
    assert_eq!(moment_text(NOW, NOW, 0), "14:32");
    assert_eq!(moment_text(NOW, NOW - 14 * hour, 0), "00:32");
    assert_eq!(moment_text(NOW, NOW - 15 * hour, 0), "Dec 12 23:32");
    assert_eq!(moment_text(NOW, NOW - 15 * hour, 3600), "00:32", "local time");
    assert_eq!(moment_text(NOW, NOW + 10 * hour, 0), "Dec 14 00:32");
}

#[test]
fn reset_texts_by_distance() {
    let hour = 60 * MIN;
    assert_eq!(reset_text(NOW, NOW, 0), "resets now");
    assert_eq!(reset_text(NOW, NOW - 1, 0), "resets now");
    assert_eq!(reset_text(NOW, NOW + 1, 0), "resets in <1m");
    assert_eq!(reset_text(NOW, NOW + 38 * MIN + 59_999, 0), "resets in 38m");
    assert_eq!(reset_text(NOW, NOW + 3 * hour, 0), "resets in 3h");
    assert_eq!(reset_text(NOW, NOW + 12 * hour - 1, 0), "resets in 11h 59m");
    // 2026-12-14T02:32Z, a Monday.
    assert_eq!(reset_text(NOW, NOW + 12 * hour, 0), "resets Mon 02:32");
    assert_eq!(reset_text(NOW, NOW + 12 * hour, 3600), "resets Mon 03:32", "local time");
    assert_eq!(reset_text(NOW, NOW + 12 * hour, -3 * 3600), "resets Sun 23:32");
    assert_eq!(reset_text(NOW, NOW + 7 * 24 * hour - 1, 0), "resets Sun 14:31");
    assert_eq!(reset_text(NOW, NOW + 7 * 24 * hour, 0), "resets Dec 20");
    // 2026-12-31T23:59Z read an hour ahead is New Year's Day.
    assert_eq!(reset_text(NOW, 1_798_761_540_000, 3600), "resets Jan 1");
    assert_eq!(reset_text(NOW, 1_798_761_540_000, 0), "resets Dec 31");
}

#[test]
fn windows_order_and_errors_follow_the_open_trigger() {
    let copilot = reading(
        Provider::Copilot,
        "mojangplsfix",
        vec![
            win(WinKind::Bucket("Chat".into()), 5.0, None),
            win(WinKind::Bucket("AIC".into()), 7.0, None),
            win(WinKind::Bucket("Completions".into()), 3.0, None),
        ],
    );
    let labels: Vec<String> = popover_lines(&copilot).into_iter().map(|l| l.label).collect();
    assert_eq!(labels, ["Premium requests", "Chat", "Completions"]);
    let failed = [error(Provider::Codex, Some(Failure::Network))];
    assert!(rail_inputs(&failed, Some(Provider::Codex), false)[0].open);
    assert!(!rail_inputs(&failed, Some(Provider::Claude), false)[0].open);
}

#[test]
fn civil_dates_across_centuries() {
    let on = month_day;
    assert_eq!(on(47_540), (2, 28), "2100 is no leap year");
    assert_eq!(on(47_541), (3, 1));
    assert_eq!(on(11_016), (2, 29), "2000 is one");
    assert_eq!(on(11_017), (3, 1));
    assert_eq!(on(-25_508), (3, 1), "1900-03-01");
    assert_eq!(on(11_381), (2, 28));
}

#[test]
fn civil_dates() {
    let day = |ms: i64| month_day(ms.div_euclid(86_400_000));
    assert_eq!(day(0), (1, 1));
    assert_eq!(day(1_709_208_000_000), (2, 29), "leap day");
    assert_eq!(day(1_709_251_200_000), (3, 1));
    assert_eq!(day(1_798_761_540_000), (12, 31));
    assert_eq!(day(1_798_761_600_000), (1, 1));
    assert_eq!(day(-86_400_000), (12, 31), "before the epoch");
}

#[test]
fn ac_usage_08_the_tick_waits_for_the_next_text_change() {
    // Checked 3 min ago on the minute; the nearest reset is 38 min away on the minute: one minute.
    assert_eq!(next_change_ms(&c3(), Provider::Codex, NOW), 60_000);
    assert_eq!(next_change_ms(&c3(), Provider::Codex, NOW + 15_000), 45_000);
    assert_eq!(next_change_ms(&[], Provider::Claude, NOW), 60_000);
    let mut odd = c3()[1].clone();
    odd.checked_at_ms = NOW - 50_000;
    odd.windows = vec![win(WinKind::FiveHour, 5.0, Some(NOW + 90_000 + 7_000))];
    assert_eq!(
        next_change_ms(&[odd.clone()], Provider::Claude, NOW),
        10_000,
        "the age turns 1m in 10 s"
    );
    odd.checked_at_ms = NOW;
    assert_eq!(
        next_change_ms(&[odd.clone()], Provider::Claude, NOW),
        37_000,
        "the countdown turns in 37 s"
    );
    odd.windows = vec![win(WinKind::FiveHour, 5.0, Some(NOW - 1))];
    assert_eq!(
        next_change_ms(&[odd], Provider::Claude, NOW),
        59_999,
        "a passed reset (the core drops it soon) ticks like an age"
    );
    let mut failed = error(Provider::Codex, Some(Failure::Network));
    failed.checked_at_ms = NOW - 20_000;
    failed.windows = vec![win(WinKind::FiveHour, 5.0, Some(NOW + 1_000))];
    assert_eq!(
        next_change_ms(&[failed], Provider::Codex, NOW),
        40_000,
        "an error shows no countdown"
    );
}

#[test]
fn provider_names_ids_and_icons() {
    assert_eq!(Provider::ALL.map(provider_id), ["claude", "codex", "copilot"]);
    assert_eq!(Provider::ALL.map(provider_name), ["Claude", "Codex", "Copilot"]);
    assert_eq!(
        Provider::ALL.map(provider_icon),
        [Icon::ClaudeUsage, Icon::OpenAi, Icon::CopilotUsage]
    );
}

/// A core sends any number it likes as a time.
#[test]
fn times_out_of_range_are_read_as_far_away() {
    for now in [0, 1_800_000_000_000] {
        for at in [i64::MIN, -1, i64::MAX] {
            let ago = ago_text(now, at);
            assert!(ago == "just now" || ago.ends_with(" ago"), "{ago}");
            assert!(reset_text(now, at, 3600).starts_with("resets "));
        }
        assert_eq!(ago_text(now, i64::MAX), "just now");
        assert_eq!(reset_text(now, i64::MIN, 0), "resets now");
    }
}
