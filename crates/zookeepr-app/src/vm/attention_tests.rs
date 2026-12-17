use zookeepr_proto::notify::{Attention, AttentionReason, Notify};

use super::*;
use crate::vm::tabs::{Harness, TabStatus};

const UBUNTU: &str = "wsl:Ubuntu";
const NATIVE: &str = "native";

fn spec_copy(key: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table = toml::from_str(&std::fs::read_to_string(path).expect("ui-spec")).expect("toml");
    spec["copy"][key].as_str().expect("copy string").to_owned()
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

/// AC-NOTIF-05 for `notify` (the daemon limits `attention` itself): triggers at 0, 1 and 4.9 s raise one, one at
/// 5.0 s is allowed; another terminal and another environment are limited on their own. An `attention` toast
/// counts as the terminal's last toast.
#[test]
fn one_toast_per_terminal_per_5s() {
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
            tab: "t_herdromp".into(),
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
    assert_eq!(windows_route(true), Route::AumidIconUri);
    assert_eq!(windows_route(false), Route::AppLogoOverride);
    let names = [Route::AumidIconUri, Route::AppLogoOverride, Route::FdoAppIcon].map(Route::name);
    assert_eq!(names, ["aumid_icon_uri", "app_logo_override", "fdo_app_icon"]);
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
