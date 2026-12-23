use std::collections::HashMap;

use zookeepr_proto::notify::{Attention, AttentionReason, Notify};

use super::*;
use crate::vm::tabs::{Harness, TabStatus};

const UBUNTU: &str = "wsl:Ubuntu";
const NATIVE: &str = "native";

fn ui_spec() -> toml::Table {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    toml::from_str(&std::fs::read_to_string(path).expect("ui-spec")).expect("toml")
}

fn spec_copy(key: &str) -> String {
    ui_spec()["copy"][key].as_str().expect("copy string").to_owned()
}

/// Scenario fixture `id` (`tests/ui/fixtures/scenarios`) with its scenario bases' keys underneath: a key of the
/// fixture itself replaces the base's whole (`s-notify-no-toasts` adds `[app]` and its own `[expect]` to
/// `s-notify`'s timeline).
fn fixture(id: &str) -> toml::Table {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/ui/fixtures/scenarios")
        .join(format!("{id}.toml"));
    let own: toml::Table = toml::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{id}: {e}")))
        .unwrap_or_else(|e| panic!("{id}: {e}"));
    let base = own.get("base").and_then(toml::Value::as_str).unwrap_or_default();
    let mut merged = if path.with_file_name(format!("{base}.toml")).is_file() {
        fixture(base)
    } else {
        toml::Table::new()
    };
    merged.extend(own);
    merged
}

/// A fixture terminal id (`t_update_ui_plan`) as the daemon spells it in these tests (`t_updateuiplan`).
fn tab_id(fixture: &str) -> String {
    format!("t_{}", fixture.trim_start_matches("t_").replace('_', ""))
}

/// A session of `env` in project `project` (by name) labelled `label`.
fn session(env: &str, tab: &str, harness: Harness, project: Option<&str>, label: &str, msg: Option<&str>) -> Session {
    Session {
        env: env.into(),
        env_label: if env == UBUNTU {
            "WSL · Ubuntu".into()
        } else {
            "Linux".into()
        },
        stale: false,
        project: project.map(|p| format!("p_{p}")),
        project_name: project.map(str::to_owned),
        worktree: Some(format!("w_{label}")),
        worktree_name: label.into(),
        label: label.into(),
        tab: tab.into(),
        title: format!("{} tab", harness.name()),
        harness,
        agent: true,
        status: Some(TabStatus::Blocked),
        markable: false,
        msg: msg.map(str::to_owned),
        since_ms: Some(0),
    }
}

/// base-c3's three agents (FIXTURES §2, §7.11).
fn c3() -> Vec<Session> {
    vec![
        session(
            UBUNTU,
            "t_updateuiplan",
            Harness::Claude,
            Some("zookeepr"),
            "ui-mockups",
            Some("Allow edit to docs/PLAN.md?"),
        ),
        session(UBUNTU, "t_herdromp", Harness::Omp, Some("herdr-app"), "herdr-app", None),
        session(
            UBUNTU,
            "t_logincodex",
            Harness::Codex,
            Some("zookeepr"),
            "Login rework",
            None,
        ),
    ]
}

fn attention(terminal: &str, reason: AttentionReason) -> Attention {
    Attention {
        terminal: terminal.parse().expect("terminal id"),
        reason,
    }
}

fn notify(terminal: Option<&str>, title: Option<&str>, body: &str) -> Notify {
    Notify {
        terminal: terminal.map(|t| t.parse().expect("terminal id")),
        title: title.map(str::to_owned),
        body: body.into(),
    }
}

fn facts(session: Option<&Session>, now_ms: u64) -> Facts<'_> {
    Facts {
        enabled: true,
        watched: false,
        now_ms,
        session,
    }
}

fn notifier() -> Notifier {
    Notifier::new(Route::FdoAppIcon)
}

/// AC-NOTIF-01: a blocked `attention` raises one toast while the tab is not watched (window unfocused, absent or
/// showing another tab: the app's view says not watched in all three).
#[test]
fn blocked_raises_toast_when_not_watched() {
    let all = c3();
    let mut n = notifier();
    let toast = n
        .on_attention(
            UBUNTU,
            &attention("t_updateuiplan", AttentionReason::Blocked),
            facts(Some(&all[0]), 0),
        )
        .expect("a toast");
    assert_eq!(toast.kind, Kind::Blocked);
    assert_eq!(toast.title, "ui-mockups needs input");
    assert_eq!(
        (toast.env.as_str(), toast.terminal.as_deref()),
        (UBUNTU, Some("t_updateuiplan"))
    );
    assert_eq!(toast.id, 1);
}

/// AC-NOTIF-02: an error `attention` raises one toast with the error title.
#[test]
fn error_raises_toast() {
    let all = c3();
    let mut n = notifier();
    let toast = n
        .on_attention(
            UBUNTU,
            &attention("t_logincodex", AttentionReason::Error),
            facts(Some(&all[2]), 0),
        )
        .expect("a toast");
    assert_eq!(
        (toast.kind, toast.title.as_str()),
        (Kind::Error, "Login rework hit an error")
    );
}

/// AC-NOTIF-04: the terminal shown in the focused window raises nothing, for every reason and for `notify`.
#[test]
fn watched_terminal_never_notifies() {
    let all = c3();
    let mut n = notifier();
    let watched = Facts {
        watched: true,
        ..facts(Some(&all[0]), 0)
    };
    for reason in [AttentionReason::Blocked, AttentionReason::Error, AttentionReason::Done] {
        assert_eq!(
            n.on_attention(UBUNTU, &attention("t_updateuiplan", reason), watched),
            None
        );
    }
    assert_eq!(
        n.on_notify(UBUNTU, &notify(Some("t_updateuiplan"), None, "hi"), watched),
        None
    );
    // Nothing raised, nothing to limit: the next unwatched one shows at once.
    assert!(
        n.on_notify(
            UBUNTU,
            &notify(Some("t_updateuiplan"), None, "hi"),
            facts(Some(&all[0]), 0)
        )
        .is_some()
    );
}

/// What the app does with the `s-notify` timeline (FIXTURES §7.11) of fixture `id`: for each step, its time, the
/// toast its `attention` raised (`None`: no `attention` was due, or the app raised none) and whether one was due.
/// The daemon's transitions are the steps that move a terminal into blocked or error, or into done; a terminal
/// is watched while the window is focused and shows that tab (`w_ui_mockups` is current: `t_update_ui_plan`).
/// `os_toasts` is the fixture's `[app]`.
fn replay(id: &str) -> Vec<(u64, Option<Toast>, bool, String)> {
    let fx = fixture(id);
    let enabled = fx
        .get("app")
        .and_then(|a| a.get("os_toasts"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);
    let mut focused = fx
        .get("window")
        .and_then(|w| w.get("focused"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);
    let mut sessions: HashMap<String, Session> = c3().into_iter().map(|s| (s.tab.clone(), s)).collect();
    let mut state: HashMap<String, String> = sessions.keys().map(|t| (t.clone(), "working".into())).collect();
    let mut n = notifier();
    let mut steps = Vec::new();
    for step in fx["timeline"].as_array().expect("[[timeline]]") {
        let at = step["t_ms"].as_integer().expect("t_ms") as u64;
        let want = step
            .get("expect")
            .and_then(|e| e.get("toast"))
            .and_then(toml::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let (mut toast, mut due) = (None, false);
        if let Some(platform) = step.get("platform")
            && platform["kind"].as_str() == Some("window_focus")
        {
            focused = platform["focused"].as_bool().expect("focused");
        }
        if let Some(event) = step.get("event") {
            let tab = tab_id(event["terminal"].as_str().expect("terminal"));
            let now = event["status"].as_str().expect("status");
            let session = sessions.get_mut(&tab).expect("a base-c3 agent");
            session.msg = event.get("msg").and_then(toml::Value::as_str).map(str::to_owned);
            let before = state.insert(tab.clone(), now.to_owned());
            let reason = match now {
                "blocked" => Some(AttentionReason::Blocked),
                "error" => Some(AttentionReason::Error),
                "done" => Some(AttentionReason::Done),
                _ => None,
            };
            if let (Some(reason), true) = (reason, before.as_deref() != Some(now)) {
                due = true;
                let facts = Facts {
                    enabled,
                    watched: focused && tab == tab_id("t_update_ui_plan"),
                    now_ms: at,
                    session: Some(&*session),
                };
                toast = n.on_attention(UBUNTU, &attention(&tab, reason), facts);
            }
        }
        steps.push((at, toast, due, want));
    }
    steps
}

/// AC-TRAY-14 (`s-notify`, fixed clock): the timeline raises exactly the toasts its steps name (#1–#5) and nothing
/// for the transition that comes 2 s after #1 on the same terminal ("suppressed"), though another terminal's
/// 1.5 s after #2 is raised: the limit is `limits.notify_rate_limit_s`, per terminal, counted from the last toast
/// actually raised (+6.5 s is 5.5 s after #1 and only 3.5 s after the suppressed +3 s).
#[test]
fn ac_tray_14_s_notify_timeline_is_limited_per_terminal() {
    assert_eq!(
        ui_spec()["limits"]["notify_rate_limit_s"]
            .as_integer()
            .map(|s| s as u64 * 1000),
        Some(RATE_LIMIT_MS)
    );
    let steps = replay("s-notify");
    let mut raised = Vec::new();
    for (at, toast, due, want) in &steps {
        match want.strip_prefix('#') {
            Some(id) => assert_eq!(
                toast.as_ref().map(|t| t.id.to_string()),
                Some(id.to_owned()),
                "+{at} ms raises toast #{id}"
            ),
            None => {
                assert_eq!(toast, &None, "+{at} ms raises nothing");
                // A step the fixture calls suppressed is a transition the limit refused.
                assert!(*due || want != "suppressed", "+{at} ms: no transition to suppress");
            }
        }
        raised.extend(toast.iter().map(|t| (*at, t.terminal.clone().unwrap_or_default())));
    }
    assert_eq!(
        raised.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
        [1_000, 6_500, 8_000, 9_000, 13_500]
    );
    assert_eq!(
        raised.len() as i64,
        fixture("s-notify")["expect"]["toasts"].as_integer().unwrap_or(-1)
    );
    // Two toasts of one terminal are at least the limit apart; different terminals are not held to it.
    for (i, (at, terminal)) in raised.iter().enumerate() {
        for (later, other) in &raised[i + 1..] {
            if other == terminal {
                assert!(later - at >= RATE_LIMIT_MS, "{terminal}: toasts at {at} and {later} ms");
            }
        }
    }
    assert!(raised[2].0 - raised[1].0 < RATE_LIMIT_MS && raised[1].1 != raised[2].1);
}

/// AC-TRAY-16 (`s-notify-no-toasts`): with `[app] os_toasts = false` the same timeline raises no toast at any
/// step, though every transition of `s-notify` still reaches the app; with it on, `s-notify` raises its five.
#[test]
fn ac_tray_16_s_notify_no_toasts_raises_none_at_any_step() {
    let on = replay("s-notify");
    let off = replay("s-notify-no-toasts");
    assert_eq!(fixture("s-notify-no-toasts")["app"]["os_toasts"].as_bool(), Some(false));
    assert_eq!(fixture("s-notify-no-toasts")["expect"]["toasts"].as_integer(), Some(0));
    assert_eq!(on.iter().filter(|s| s.1.is_some()).count(), 5);
    assert_eq!(off.iter().filter(|s| s.1.is_some()).count(), 0);
    assert_eq!(
        on.iter().map(|s| (s.0, s.2)).collect::<Vec<_>>(),
        off.iter().map(|s| (s.0, s.2)).collect::<Vec<_>>(),
        "the same transitions arrive"
    );
}

/// AC-NOTIF-05 for `notify` (the daemon limits `attention` itself): triggers at 0, 1 and 4.9 s raise one, one at
/// 5.0 s is allowed; another terminal and another environment are limited on their own. An `attention` toast
/// counts as the terminal's last toast.
#[test]
fn ac_tray_14_one_toast_per_terminal_per_5s() {
    let all = c3();
    let mut n = notifier();
    let t1 = notify(Some("t_updateuiplan"), None, "build done");
    let raised: Vec<u64> = [0, 1_000, 4_900, 5_000]
        .into_iter()
        .filter(|&at| n.on_notify(UBUNTU, &t1, facts(Some(&all[0]), at)).is_some())
        .collect();
    assert_eq!(raised, [0, 5_000]);
    assert!(
        n.on_notify(
            UBUNTU,
            &notify(Some("t_herdromp"), None, "x"),
            facts(Some(&all[1]), 5_100)
        )
        .is_some()
    );
    assert!(n.on_notify(NATIVE, &t1, facts(None, 5_100)).is_some());
    // An unmanaged caller (no terminal) is limited too.
    let anon = notify(None, Some("CI"), "green");
    assert!(n.on_notify(UBUNTU, &anon, facts(None, 0)).is_some());
    assert!(n.on_notify(UBUNTU, &anon, facts(None, 4_999)).is_none());
    // An `attention` limits the terminal's `notify`, and a `notify` its `attention`: both orders.
    let blocked = attention("t_logincodex", AttentionReason::Blocked);
    assert!(n.on_attention(UBUNTU, &blocked, facts(Some(&all[2]), 10_000)).is_some());
    assert!(n.on_attention(UBUNTU, &blocked, facts(Some(&all[2]), 14_999)).is_none());
    let after = notify(Some("t_logincodex"), None, "x");
    assert!(n.on_notify(UBUNTU, &after, facts(Some(&all[2]), 14_999)).is_none());
    assert!(n.on_notify(UBUNTU, &after, facts(Some(&all[2]), 15_000)).is_some());
    assert!(n.on_attention(UBUNTU, &blocked, facts(Some(&all[2]), 19_999)).is_none());
    assert!(n.on_attention(UBUNTU, &blocked, facts(Some(&all[2]), 20_000)).is_some());
}

/// AC-NOTIF-07, AC-TRAY-16: `notify.os_toasts = false` raises no toast for any trigger and records nothing.
#[test]
fn os_toasts_off_suppresses_toasts_only() {
    let all = c3();
    let mut n = notifier();
    let off = Facts {
        enabled: false,
        ..facts(Some(&all[0]), 0)
    };
    for reason in [AttentionReason::Blocked, AttentionReason::Error, AttentionReason::Done] {
        assert_eq!(n.on_attention(UBUNTU, &attention("t_updateuiplan", reason), off), None);
    }
    assert_eq!(
        n.on_notify(UBUNTU, &notify(Some("t_updateuiplan"), None, "x"), off),
        None
    );
    assert_eq!(n.clicked(1), None);
    // Back on, the first toast is #1 and is not limited by the suppressed ones.
    let on = n.on_notify(
        UBUNTU,
        &notify(Some("t_updateuiplan"), None, "x"),
        facts(Some(&all[0]), 1),
    );
    assert_eq!(on.map(|t| t.id), Some(1));
}

/// AC-NOTIF-08, AC-TRAY-15: tray-only nothing is watched, so blocked, error, done and `notify` all toast.
#[test]
fn tray_only_still_toasts() {
    let all = c3();
    let mut n = notifier();
    let kinds: Vec<Kind> = [
        (0, AttentionReason::Blocked),
        (2, AttentionReason::Error),
        (1, AttentionReason::Done),
    ]
    .into_iter()
    .filter_map(|(i, reason)| n.on_attention(UBUNTU, &attention(&all[i].tab, reason), facts(Some(&all[i]), 0)))
    .map(|t| t.kind)
    .collect();
    assert_eq!(kinds, [Kind::Blocked, Kind::Error, Kind::Done]);
    let notified = n.on_notify(UBUNTU, &notify(Some("t_unlisted"), None, "tests added"), facts(None, 0));
    assert_eq!(notified.map(|t| (t.kind, t.id)), Some((Kind::Notify, 4)));
}

/// AC-NOTIF-09, AC-TRAY-18: a click resolves the toast's terminal id, never a tab index, to its environment,
/// project, worktree and tab in the lists as they are now.
#[test]
fn toast_click_selects_exact_tab() {
    let mut all = c3();
    let mut n = notifier();
    let toast = n
        .on_attention(
            UBUNTU,
            &attention("t_herdromp", AttentionReason::Blocked),
            facts(Some(&all[1]), 0),
        )
        .expect("a toast");
    // The tabs were reordered since: the id still finds the right one.
    all.reverse();
    let (env, terminal) = n.clicked(toast.id).expect("a recent toast");
    assert_eq!(
        click_target(env, terminal, &all),
        Some(Target {
            env: UBUNTU.into(),
            project: Some("p_herdr-app".into()),
            worktree: Some("w_herdr-app".into()),
            tab: Some("t_herdromp".into()),
        })
    );
    // A closed terminal, an unmanaged `notify` and an unknown toast have no tab to open.
    assert_eq!(click_target(UBUNTU, Some("t_gone"), &all), None);
    assert_eq!(click_target(UBUNTU, None, &all), None);
    assert_eq!(n.clicked(toast.id + 1), None);
}

/// Clicks resolve for the last [`KEPT`] toasts only.
#[test]
fn clicks_resolve_for_recent_toasts() {
    let mut n = notifier();
    for at in 0..=KEPT as u64 {
        let t = format!("t_{at}");
        assert!(
            n.on_notify(NATIVE, &notify(Some(&t), None, "x"), facts(None, 0))
                .is_some()
        );
    }
    assert_eq!(n.clicked(1), None);
    assert_eq!(n.clicked(2), Some((NATIVE, Some("t_1"))));
    assert_eq!(
        n.clicked(KEPT as u64 + 1),
        Some((NATIVE, Some(format!("t_{KEPT}").as_str())))
    );
}

/// AC-NOTIF-13: a blocked agent in another (non-selected) environment toasts, and its click targets that
/// environment.
#[test]
fn other_env_toasts_and_switches() {
    let mut all = c3();
    all.push(session(
        NATIVE,
        "t_native",
        Harness::Pi,
        Some("dotfiles"),
        "main",
        Some("Run tests?"),
    ));
    let mut n = notifier();
    let toast = n
        .on_attention(
            NATIVE,
            &attention("t_native", AttentionReason::Blocked),
            facts(Some(&all[3]), 0),
        )
        .expect("a toast");
    assert_eq!(toast.attribution.as_deref(), Some("Pi · dotfiles · Linux"));
    let (env, terminal) = n.clicked(toast.id).expect("recent");
    assert_eq!(
        click_target(env, terminal, &all).map(|t| t.env),
        Some(NATIVE.to_owned())
    );
    // The same tab id in another environment is another terminal.
    assert_eq!(click_target(UBUNTU, Some("t_native"), &all), None);
}

/// AC-NOTIF-14: titles, bodies and attributions carry no bidi override or C0 control, whatever the label, message,
/// title or `notify` text held; a missing message falls back to the tab title, then the program's name.
#[test]
fn toast_text_sanitised() {
    let mut s = session(
        UBUNTU,
        "t_1",
        Harness::Codex,
        Some("zoo\u{202E}keepr"),
        "ui\u{7}-mockups",
        None,
    );
    s.title = "Fix\u{202E} tests\n".into();
    s.env_label = "WSL\u{1b} · Ubuntu".into();
    let mut n = notifier();
    let blocked = n.on_attention(UBUNTU, &attention("t_1", AttentionReason::Blocked), facts(Some(&s), 0));
    let blocked = blocked.expect("a toast");
    assert_eq!(blocked.title, "ui -mockups needs input");
    assert_eq!(blocked.body, "Fix tests");
    assert_eq!(blocked.attribution.as_deref(), Some("Codex · zookeepr · WSL  · Ubuntu"));
    let n2 = n.on_notify(
        UBUNTU,
        &notify(Some("t_2"), Some("C\u{202E}I\u{0}"), "build\u{202E} done\r\n"),
        facts(None, 0),
    );
    let n2 = n2.expect("a toast");
    assert_eq!(
        (n2.title.as_str(), n2.body.as_str(), n2.attribution.as_deref()),
        ("CI", "build done", None)
    );
    for toast in [&blocked, &n2] {
        let text = format!(
            "{}{}{}",
            toast.title,
            toast.body,
            toast.attribution.as_deref().unwrap_or("")
        );
        assert!(
            !text.contains('\u{202E}') && !text.chars().any(|c| c.is_ascii_control()),
            "{text:?}"
        );
    }
    s.title = "\u{202E}".into();
    let bare = n.on_attention(UBUNTU, &attention("t_1", AttentionReason::Done), facts(Some(&s), 5_000));
    assert_eq!(
        bare.map(|t| (t.title, t.body)),
        Some(("ui -mockups is done".into(), "Codex".into()))
    );
}

/// `notify` titles: the given title, else the terminal's label, else the app name; the body is the text.
#[test]
fn notify_title_falls_back_to_label_then_app_name() {
    let all = c3();
    let mut n = notifier();
    let titled = n.on_notify(
        UBUNTU,
        &notify(Some("t_herdromp"), Some("CI"), "build done"),
        facts(Some(&all[1]), 0),
    );
    let titled = titled.expect("a toast");
    assert_eq!((titled.title.as_str(), titled.body.as_str()), ("CI", "build done"));
    assert_eq!(titled.attribution.as_deref(), Some("omp · herdr-app · WSL · Ubuntu"));
    let blank = n.on_notify(
        UBUNTU,
        &notify(Some("t_logincodex"), Some(" \u{200B}"), "x"),
        facts(Some(&all[2]), 0),
    );
    assert_eq!(blank.map(|t| t.title), Some("Login rework".into()));
    let anon = n.on_notify(UBUNTU, &notify(None, None, "x"), facts(None, 0));
    assert_eq!(anon.map(|t| t.title), Some("zookeepr".into()));
}

/// A terminal the app does not list (yet) raises no `attention` toast at once (nothing to name or open); the
/// event waits and raises its toast when the terminal is listed, unless that takes `DEFER_MS` or more.
#[test]
fn attention_before_the_tab_is_listed_waits_for_it() {
    let all = c3();
    let mut n = notifier();
    let blocked = attention("t_logincodex", AttentionReason::Blocked);
    assert_eq!(n.on_attention(UBUNTU, &blocked, facts(None, 1_000)), None);
    assert!(n.has_deferred());
    // Still unlisted: it keeps waiting from its first arrival, not from this check.
    assert!(n.retry_deferred(|_, _| facts(None, 5_000)).is_empty());
    assert!(n.has_deferred());
    let toasts = n.retry_deferred(|_, _| facts(Some(&all[2]), 10_999));
    assert_eq!(toasts.len(), 1);
    assert_eq!(toasts[0].title, "Login rework needs input");
    assert!(!n.has_deferred());
    // Too late: dropped.
    assert_eq!(n.on_attention(UBUNTU, &blocked, facts(None, 20_000)), None);
    assert!(n.retry_deferred(|_, _| facts(Some(&all[2]), 30_000)).is_empty());
    assert!(!n.has_deferred());
    // A watched or disabled one is never kept; a second one of the terminal replaces the first.
    let quiet = Facts {
        watched: true,
        ..facts(None, 0)
    };
    assert_eq!(n.on_attention(UBUNTU, &blocked, quiet), None);
    assert!(!n.has_deferred());
    assert_eq!(n.on_attention(UBUNTU, &blocked, facts(None, 40_000)), None);
    assert_eq!(n.on_attention(UBUNTU, &blocked, facts(None, 40_100)), None);
    assert_eq!(n.retry_deferred(|_, _| facts(Some(&all[2]), 40_200)).len(), 1);
}

/// The same terminal id in two environments waits twice; two events of one terminal and environment wait once.
#[test]
fn deferred_attention_is_kept_per_environment_and_terminal() {
    let all = c3();
    let mut n = notifier();
    let blocked = attention("t_logincodex", AttentionReason::Blocked);
    assert_eq!(n.on_attention(UBUNTU, &blocked, facts(None, 0)), None);
    assert_eq!(n.on_attention(NATIVE, &blocked, facts(None, 0)), None);
    assert_eq!(n.on_attention(NATIVE, &blocked, facts(None, 1)), None);
    let mut seen = Vec::new();
    let toasts = n.retry_deferred(|env, _| {
        seen.push(env.to_owned());
        facts(Some(&all[2]), 2)
    });
    assert_eq!(toasts.len(), 2);
    assert_eq!(seen, [UBUNTU, NATIVE]);
}

/// The wait for an unlisted terminal holds a bounded number of events: the oldest goes first.
#[test]
fn deferred_attention_is_bounded() {
    let all = c3();
    let mut n = notifier();
    for i in 0..20 {
        let ev = attention(&format!("t_x{i}"), AttentionReason::Blocked);
        assert_eq!(n.on_attention(UBUNTU, &ev, facts(None, 0)), None);
    }
    let mut seen = Vec::new();
    let toasts = n.retry_deferred(|_, a| {
        seen.push(a.terminal.as_str().to_owned());
        facts(Some(&all[2]), 1)
    });
    assert_eq!(toasts.len(), 16);
    assert_eq!(seen.first().map(String::as_str), Some("t_x4"));
}

/// AC-TRAY-17: the templates are ui-spec's `[copy]` strings, and the `s-notify` toasts #1–#5 (the `attention`
/// events the daemon sends for that timeline, AC-TRAY-13) carry exactly the payloads of FIXTURES §7.11; #1 is the
/// `f3-tray-toast` toast.
#[test]
fn ac_tray_17_payloads_follow_the_copy_templates() {
    let mut t = session(
        UBUNTU,
        "t_t",
        Harness::Claude,
        Some("{project}"),
        "{worktree}",
        Some("{msg}"),
    );
    t.env_label = "{env}".into();
    let mut n = notifier();
    let mut templates = Vec::new();
    for (at, reason) in [
        (0, AttentionReason::Blocked),
        (5_000, AttentionReason::Error),
        (10_000, AttentionReason::Done),
    ] {
        let toast = n
            .on_attention(UBUNTU, &attention("t_t", reason), facts(Some(&t), at))
            .expect("toast");
        templates.push(toast.title);
        assert_eq!(toast.body, spec_copy("toast_body"));
        assert_eq!(
            toast
                .attribution
                .as_deref()
                .map(|a| a.replacen("Claude Code", "{harness}", 1)),
            Some(spec_copy("toast_attribution"))
        );
    }
    assert_eq!(
        templates,
        ["toast_title_blocked", "toast_title_error", "toast_title_done"].map(spec_copy)
    );

    // The first is the `f3-tray-toast` toast: the fixture's expected payload, raised in its environment for its tab.
    let f3_fixture = fixture("f3-tray-toast");
    let f3 = &f3_fixture["timeline"][0]["expect"];
    let first = {
        let mut n = notifier();
        let s = c3().remove(0);
        n.on_attention(
            UBUNTU,
            &attention(&s.tab, AttentionReason::Blocked),
            facts(Some(&s), 1_000),
        )
        .expect("toast")
    };
    assert_eq!(f3["app_name"].as_str(), Some(APP_NAME));
    assert_eq!(f3["title"].as_str(), Some(first.title.as_str()));
    assert_eq!(f3["body"].as_str(), Some(first.body.as_str()));
    assert_eq!(f3["attribution"].as_str(), first.attribution.as_deref());
    assert_eq!(f3["click"]["env"].as_str(), Some(first.env.as_str()));
    assert_eq!(
        first.terminal,
        Some(tab_id(f3["click"]["tab"].as_str().expect("click tab")))
    );

    let all = c3();
    let mut herdr_blocked = all[1].clone();
    herdr_blocked.msg = Some("Write the plan to PLAN.md?".into());
    let mut herdr_done = all[1].clone();
    herdr_done.msg = Some("Split-pane layout plan written to PLAN.md".into());
    let mut codex = all[2].clone();
    codex.msg = Some("Tool call failed: cargo test exited 101".into());
    let mut n = notifier();
    let steps = [
        (1_000, &all[0], AttentionReason::Blocked),
        (6_500, &all[0], AttentionReason::Blocked),
        (8_000, &herdr_done, AttentionReason::Done),
        (9_000, &codex, AttentionReason::Error),
        (13_500, &herdr_blocked, AttentionReason::Blocked),
    ];
    let got: Vec<(String, String, String)> = steps
        .iter()
        .filter_map(|&(at, s, reason)| n.on_attention(UBUNTU, &attention(&s.tab, reason), facts(Some(s), at)))
        .map(|t| (t.title, t.body, t.attribution.unwrap_or_default()))
        .collect();
    let want = [
        (
            "ui-mockups needs input",
            "Allow edit to docs/PLAN.md?",
            "Claude Code · zookeepr · WSL · Ubuntu",
        ),
        (
            "ui-mockups needs input",
            "Allow edit to docs/PLAN.md?",
            "Claude Code · zookeepr · WSL · Ubuntu",
        ),
        (
            "herdr-app is done",
            "Split-pane layout plan written to PLAN.md",
            "omp · herdr-app · WSL · Ubuntu",
        ),
        (
            "Login rework hit an error",
            "Tool call failed: cargo test exited 101",
            "Codex · zookeepr · WSL · Ubuntu",
        ),
        (
            "herdr-app needs input",
            "Write the plan to PLAN.md?",
            "omp · herdr-app · WSL · Ubuntu",
        ),
    ]
    .map(|(a, b, c)| (a.to_owned(), b.to_owned(), c.to_owned()));
    assert_eq!(got, want);
    for (title, ..) in &got {
        assert!(!title.contains('!'));
    }
}

/// AC-TRAY-19, AC-PKG-10: Windows takes the registry `IconUri` when it reads back as the Huddle image that exists,
/// else `appLogoOverride`; every toast records its notifier's route by name.
#[test]
fn ac_tray_19_windows_toast_route_iconuri_then_override() {
    let icon = r"C:\Users\zk\AppData\Local\zookeepr\state\zookeepr-toast.png";
    assert!(icon_uri_verified(Some(icon), icon, true));
    assert!(!icon_uri_verified(Some(icon), icon, false));
    assert!(!icon_uri_verified(Some(r"C:\other.png"), icon, true));
    assert!(!icon_uri_verified(None, icon, true));
    // The installed app always registers its icon; an instance with its own home only where there is none.
    assert!(registers_aumid(false, Some(r"C:\other.png")) && registers_aumid(false, None));
    assert!(!registers_aumid(true, Some(r"C:\other.png")) && registers_aumid(true, None));
    assert_eq!(windows_route(true), Route::AumidIconUri);
    assert_eq!(windows_route(false), Route::AppLogoOverride);
    let names = [Route::AumidIconUri, Route::AppLogoOverride, Route::FdoAppIcon].map(Route::name);
    assert_eq!(names, ["aumid_icon_uri", "app_logo_override", "fdo_app_icon"]);
    // `f3-tray-toast`'s three platform states and the route each takes.
    let routes = fixture("f3-tray-toast")["route"]
        .as_array()
        .cloned()
        .expect("[[route]]");
    let got: Vec<&str> = routes
        .iter()
        .map(|r| {
            match (
                r["os"].as_str(),
                r.get("aumid_icon_uri_verified").and_then(toml::Value::as_bool),
            ) {
                (Some("windows"), Some(verified)) => windows_route(verified).name(),
                (Some("linux"), None) => Route::FdoAppIcon.name(),
                other => panic!("unexpected platform state {other:?}"),
            }
        })
        .collect();
    let want: Vec<&str> = routes.iter().map(|r| r["route"].as_str().expect("route")).collect();
    assert_eq!(got, want);
    for route in [Route::AumidIconUri, Route::AppLogoOverride, Route::FdoAppIcon] {
        let mut n = Notifier::new(route);
        let toast = n
            .on_notify(NATIVE, &notify(None, None, "x"), facts(None, 0))
            .expect("toast");
        assert_eq!(toast.route, route);
    }
    assert!(AUMID_KEY.ends_with(&format!(r"\{AUMID}")));
    assert_eq!(APP_NAME, "zookeepr");
}

#[test]
fn kind_names() {
    let names = [Kind::Blocked, Kind::Error, Kind::Done, Kind::Notify].map(Kind::name);
    assert_eq!(names, ["blocked", "error", "done", "notify"]);
}

#[test]
fn only_a_seen_finished_turn_can_be_marked_unread() {
    // AC-PANEL-47.
    use zookeepr_proto::model::{AgentStatus, Completion, StatusView, Word};
    let markable = |word, completion, seen| {
        can_mark_unread(&StatusView {
            status: AgentStatus {
                word,
                completion,
                ..AgentStatus::default()
            },
            state: None,
            error: false,
            seen,
        })
    };
    assert!(markable(Some(Word::Done), Some(Completion::Done), true));
    assert!(markable(Some(Word::Error), Some(Completion::Error), true));
    assert!(markable(Some(Word::Idle), Some(Completion::IdleAfterWorking), true));
    assert!(
        !markable(Some(Word::Done), Some(Completion::Done), false),
        "unseen already"
    );
    assert!(
        !markable(Some(Word::Idle), Some(Completion::Done), true),
        "interrupted later"
    );
    for word in [None, Some(Word::Working), Some(Word::Blocked)] {
        assert!(!markable(word, Some(Completion::Done), true), "{word:?}");
    }
}

#[test]
fn marking_acts_on_the_focused_row_else_the_visible_tab() {
    // AC-PANEL-47.
    let mark = |env, tab, markable, stale| Session {
        markable,
        stale,
        ..session(env, tab, Harness::Claude, None, "l", None)
    };
    let all = [
        mark(NATIVE, "t_1", true, false),
        mark(UBUNTU, "t_2", true, false),
        mark(NATIVE, "t_3", false, false),
        mark(UBUNTU, "t_4", true, true),
    ];
    let tab = |row, visible| mark_target(&all, row, visible).map(|s| s.tab.as_str());
    assert_eq!(tab(None, Some((NATIVE, "t_1"))), Some("t_1"));
    assert_eq!(
        tab(Some("t_2"), Some((NATIVE, "t_1"))),
        Some("t_2"),
        "the row, of any environment"
    );
    assert_eq!(
        tab(Some("t_3"), Some((NATIVE, "t_1"))),
        None,
        "not the visible tab instead of the row"
    );
    assert_eq!(tab(None, Some((UBUNTU, "t_1"))), None, "another environment's tab");
    assert_eq!(tab(Some("t_4"), None), None, "a snapshot's row");
    assert_eq!(tab(None, None), None);
}
