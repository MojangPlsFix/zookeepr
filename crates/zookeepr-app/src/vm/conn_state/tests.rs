use super::*;

const S: u64 = 1_000;

/// AC-CORE-22: every attempt fails at once; attempts land at 0, 1, 3, 8, 18, 60 s and no 60 s window ever
/// holds more than 5; a `welcome` resets the waits.
#[test]
fn backoff_sequence_and_cap() {
    let mut b = Backoff::default();
    let mut at = 0;
    let mut times = Vec::new();
    for _ in 0..12 {
        b.attempted(at);
        times.push(at);
        b.failed();
        at = b.next_at(at);
    }
    assert_eq!(&times[..6], &[0, S, 3 * S, 8 * S, 18 * S, 60 * S]);
    assert_eq!(&times[6..8], &[90 * S, 120 * S]);
    for (i, &start) in times.iter().enumerate() {
        let inside = times[i..].iter().filter(|&&t| t < start + CAP_WINDOW_MS).count();
        assert!(inside <= CAP_ATTEMPTS, "window from {start} holds {inside}");
    }
    b.succeeded();
    assert_eq!(b.next_at(500 * S), 500 * S);
    b.failed();
    assert_eq!(b.next_at(500 * S), 501 * S);
}

#[test]
fn the_cap_holds_even_after_a_welcome() {
    let mut b = Backoff::default();
    for t in 0..5 {
        b.attempted(t * S);
        b.succeeded();
    }
    assert_eq!(b.next_at(5 * S), 60 * S);
    b.attempted(60 * S);
    assert_eq!(b.next_at(61 * S), 61 * S);
}

#[test]
fn four_attempts_do_not_reach_the_cap() {
    let mut b = Backoff::default();
    for t in 0..4 {
        b.attempted(t);
    }
    assert_eq!(b.next_at(10), 10);
}

/// AC-STATE-08, AC-STATE-09, AC-STATE-10: loss freezes and gates; the banner falls back after 30 s; a welcome
/// clears it.
#[test]
fn disconnect_banner_fallback_and_recovery() {
    let mut c = ConnState::new(true);
    assert_eq!(c.phase(), Phase::Starting);
    assert!(!c.frozen() && !c.accepts_input());
    assert_eq!(c.banner(0, "Linux"), None);
    assert_eq!(c.retry_at(0), None);
    c.attempt(0);
    c.welcomed(false);
    assert!(c.accepts_input() && !c.frozen());
    assert_eq!(c.title(0), WINDOW_TITLE);
    assert_eq!(c.banner(5, "Linux"), None);
    assert!(!c.given_up(1_000 * S));

    c.lost(100 * S);
    assert!(c.frozen() && !c.accepts_input());
    assert_eq!(c.title(3), WINDOW_TITLE_RECONNECTING);
    assert_eq!(c.retry_at(100 * S), Some(100 * S), "the first reconnect is immediate");
    assert_eq!(c.banner(100 * S, "Linux"), Some(Banner::Disconnected));
    assert_eq!(c.banner_changes_at(100 * S), Some(130 * S));
    c.attempt(100 * S);
    c.lost(101 * S);
    assert_eq!(
        c.phase(),
        Phase::Disconnected { since: 100 * S },
        "a failed retry keeps the loss time"
    );
    assert_eq!(c.retry_at(101 * S), Some(102 * S));
    assert_eq!(c.banner(130 * S - 1, "Linux"), Some(Banner::Disconnected));
    assert_eq!(c.banner(130 * S, "Linux"), Some(Banner::NotRunning));
    assert_eq!(c.banner_changes_at(130 * S), None);
    assert_eq!(
        [130 * S - 1, 130 * S].map(|now| c.given_up(now)),
        [false, true],
        "as the banner says"
    );

    c.restart();
    assert_eq!(c.retry_at(131 * S), Some(131 * S), "Restart core retries at once");
    c.welcomed(false);
    assert_eq!(c.banner(140 * S, "Linux"), None);
    assert!(!c.frozen());
}

/// The connection state records its attempts, so the rolling cap holds the sixth failing attempt.
#[test]
fn conn_state_attempts_feed_the_cap() {
    let mut c = ConnState::new(true);
    let mut at = 0;
    let mut times = Vec::new();
    for _ in 0..6 {
        c.attempt(at);
        times.push(at);
        c.lost(at);
        at = c.retry_at(at).expect("retrying");
    }
    assert_eq!(times, [0, S, 3 * S, 8 * S, 18 * S, 60 * S]);
}

/// M1.W3: an attempt without `welcome` within `limits.wsl_connect_timeout_s` (45 s) ends and backs off; a
/// retry gets a fresh deadline.
#[test]
fn no_welcome_within_45s_ends_attempt() {
    let mut c = ConnState::new(true);
    assert_eq!(c.welcome_deadline(), None, "no attempt yet");
    assert!(!c.timed_out(u64::MAX));
    c.attempt(2 * S);
    assert_eq!(c.welcome_deadline(), Some(47 * S));
    assert!(!c.timed_out(47 * S - 1));
    assert!(c.timed_out(47 * S));
    c.lost(47 * S);
    assert_eq!(c.phase(), Phase::Disconnected { since: 47 * S });
    assert_eq!(c.welcome_deadline(), None, "the ended attempt no longer waits");
    assert!(!c.timed_out(u64::MAX));
    assert_eq!(c.retry_at(47 * S), Some(48 * S), "a timed-out attempt is a failed one");

    c.attempt(48 * S);
    assert_eq!(c.welcome_deadline(), Some(93 * S));
    c.refused(0);
    assert_eq!(c.welcome_deadline(), None, "a refusal answers the attempt");
}

/// AC-STATE-07: the first attempt reports `Starting` until its `welcome`, or until its deadline ends it.
#[test]
fn phase_is_starting_until_welcome_or_deadline() {
    let mut c = ConnState::new(true);
    c.attempt(0);
    for now in [0, 44 * S, CONNECT_TIMEOUT_MS - 1] {
        assert!(!c.timed_out(now));
        assert_eq!(c.phase(), Phase::Starting);
        assert_eq!(c.banner(now, "Arch"), None);
        assert!(!c.frozen() && !c.accepts_input());
    }
    c.welcomed(false);
    assert_eq!(c.phase(), Phase::Connected);
    assert!(!c.timed_out(u64::MAX), "a welcomed attempt never times out");

    let mut c = ConnState::new(true);
    c.attempt(0);
    assert!(c.timed_out(CONNECT_TIMEOUT_MS));
    c.lost(CONNECT_TIMEOUT_MS);
    assert_eq!(
        c.phase(),
        Phase::Disconnected {
            since: CONNECT_TIMEOUT_MS
        }
    );
}

#[test]
fn a_failed_first_attempt_is_a_disconnect() {
    let mut c = ConnState::new(true);
    c.attempt(7);
    c.lost(9);
    assert_eq!(c.phase(), Phase::Disconnected { since: 9 });
    assert_eq!(c.retry_at(9), Some(9 + S));
}

#[test]
fn not_deployed_never_retries_or_banners() {
    let mut c = ConnState::new(false);
    assert_eq!(c.phase(), Phase::NotDeployed);
    c.lost(5);
    assert_eq!(c.phase(), Phase::NotDeployed);
    assert_eq!(c.retry_at(5), None);
    assert_eq!(c.banner(FALLBACK_MS * 2, "Ubuntu"), None);
    assert!(!c.frozen() && !c.accepts_input());
}

/// AC-STATE-11, AC-STATE-13.
#[test]
fn degraded_and_refused_banners() {
    let mut c = ConnState::new(true);
    c.welcomed(true);
    let banner = c.banner(0, "Ubuntu").expect("degraded banner");
    assert_eq!(banner.key(), "degraded");
    assert_eq!(banner.text(), "Terminals in Ubuntu end when its WSL windows close.");
    assert!(banner.actions().is_empty());
    c.set_degraded(false);
    assert_eq!(c.banner(0, "Ubuntu"), None);

    c.set_features(&[PTY_HOLDER.to_owned()]);
    c.refused(4);
    assert_eq!(c.retry_at(0), None);
    c.lost(3);
    assert_eq!(c.phase(), Phase::Refused { live_terminals: 4 });
    let banner = c.banner(0, "Ubuntu").expect("update banner");
    assert_eq!(banner.key(), "update");
    assert_eq!(banner.text(), "Core update pending.");
    assert_eq!(
        banner.actions(),
        vec!["Restart core (4 terminals keep running)".to_owned()]
    );
    c.refused(1);
    assert_eq!(
        c.banner(0, "Ubuntu").expect("update banner").actions(),
        ["Restart core (1 terminal keeps running)"]
    );
    assert_eq!(restart_core_ends_action(1), "Restart core (ends 1 terminal)");
}

/// DECISIONS "PTY holder now" (amended 2026-12-19): a core that does not advertise `pty_holder` (older than the
/// holder) owns its PTYs, so restarting it ends its terminals, and the update banner's action says so.
#[test]
fn a_core_without_the_holder_warns_that_its_restart_ends_the_terminals() {
    let mut c = ConnState::new(true);
    c.attempt(0);
    c.welcomed(false);
    c.set_features(&["terminal.put_file".to_owned()]);
    c.set_update(Some(3));
    let banner = c.banner(0, "Linux").expect("a banner");
    assert_eq!(
        banner,
        Banner::Update {
            live_terminals: 3,
            holder: false
        }
    );
    assert_eq!(banner.actions(), ["Restart core (ends 3 terminals)"]);
    c.set_features(&["terminal.put_file".to_owned(), PTY_HOLDER.to_owned()]);
    assert_eq!(
        c.banner(0, "Linux").expect("a banner").actions(),
        ["Restart core (3 terminals keep running)"]
    );
    // A refusing core says it in `refused`; the last word counts.
    c.lost(1);
    c.attempt(1);
    c.set_features(&[]);
    c.refused(2);
    assert_eq!(
        c.banner(1, "Linux").expect("a banner").actions(),
        ["Restart core (ends 2 terminals)"]
    );
}

/// AC-UPG-11: "Restart core" on the update banner; once the old core exits, the app reconnects at once (spawn-
/// if-absent autostarts its own build) and a refusal by the still-draining core retries with the backoff.
#[test]
fn restart_on_the_update_banner_reconnects_once_the_old_core_exits() {
    let mut c = ConnState::new(true);
    c.attempt(0);
    c.refused(3);
    c.restart();
    assert_eq!(
        c.phase(),
        Phase::Refused { live_terminals: 3 },
        "the banner stays until the core exits"
    );
    assert_eq!(c.retry_at(S), None);
    c.lost(2 * S);
    assert_eq!(c.phase(), Phase::Disconnected { since: 2 * S });
    assert_eq!(c.retry_at(2 * S), Some(2 * S), "the expected end reconnects at once");
    assert_eq!(c.banner(2 * S, "Linux"), Some(Banner::Disconnected));

    c.attempt(2 * S);
    c.refused(3);
    c.lost(3 * S);
    assert_eq!(
        c.phase(),
        Phase::Disconnected { since: 3 * S },
        "the restart is still pending"
    );
    assert_eq!(c.retry_at(3 * S), Some(4 * S), "a refusal after the restart backs off");
    c.attempt(4 * S);
    c.refused(3);
    c.lost(5 * S);
    assert_eq!(c.retry_at(5 * S), Some(7 * S), "and further");

    c.attempt(7 * S);
    c.welcomed(false);
    c.refused(1);
    c.lost(8 * S);
    assert_eq!(
        c.phase(),
        Phase::Refused { live_terminals: 1 },
        "a welcome completes the restart: a later mismatch stays refused"
    );
}

/// Without "Restart core", a refusing core that exits leaves the update banner; restarting elsewhere does not
/// arm a later restart.
#[test]
fn a_refusal_without_restart_stays_refused() {
    let mut c = ConnState::new(true);
    c.restart();
    c.attempt(0);
    c.refused(2);
    c.lost(S);
    assert_eq!(c.phase(), Phase::Refused { live_terminals: 2 });
    assert_eq!(c.retry_at(S), None);
    assert_eq!(c.banner(S, "Linux").map(|b| b.key()), Some("update"));
}

#[test]
fn a_refused_restart_of_a_refusing_core_is_over() {
    let mut c = ConnState::new(true);
    c.attempt(0);
    c.refused(2);
    c.restart();
    c.restart_refused();
    c.lost(S);
    assert_eq!(c.phase(), Phase::Refused { live_terminals: 2 });
}

/// AC-STATE-11, AC-STATE-17, AC-STATE-18: the tooltip note per degraded marker and core `warnings`.
#[test]
fn note_per_degraded_marker_and_warnings() {
    let warnings = |codes: &[&str]| codes.iter().map(|c| (*c).to_owned()).collect::<Vec<String>>();
    let degraded = degraded_text("Ubuntu");
    let mut c = ConnState::new(true);
    c.welcomed(false);
    assert_eq!(c.note(0, "Ubuntu"), None, "nothing to note");
    c.set_warnings(&warnings(&["other"]));
    assert_eq!(c.note(0, "Ubuntu"), None, "unknown codes add nothing");

    c.set_warnings(&warnings(&["other", CONPTY_INBOX]));
    assert_eq!(c.note(0, "Ubuntu").as_deref(), Some(CONPTY_INBOX_NOTE));
    c.set_degraded(true);
    assert_eq!(c.note(0, "Ubuntu"), Some(format!("{degraded}\n{CONPTY_INBOX_NOTE}")));

    c.set_warnings(&[]);
    assert_eq!(c.note(0, "Ubuntu"), Some(degraded));
    c.set_warnings(&warnings(&[OUTER_KILL_JOB]));
    assert_eq!(c.note(0, "Ubuntu").as_deref(), Some(OUTER_KILL_JOB_TEXT));
    assert_eq!(
        c.banner(0, "Ubuntu"),
        Some(Banner::Degraded {
            text: OUTER_KILL_JOB_TEXT.to_owned()
        })
    );
    c.set_warnings(&warnings(&[OUTER_KILL_JOB, CONPTY_INBOX]));
    assert_eq!(
        c.note(0, "Ubuntu"),
        Some(format!("{OUTER_KILL_JOB_TEXT}\n{CONPTY_INBOX_NOTE}"))
    );

    c.lost(S);
    assert_eq!(c.note(S, "Ubuntu"), None, "only a live connection notes its warnings");
}

#[test]
fn banner_keys_texts_and_actions() {
    assert_eq!(Banner::Disconnected.key(), "disconnected");
    assert_eq!(Banner::Disconnected.text(), "Core disconnected, reconnecting…");
    assert!(Banner::Disconnected.actions().is_empty());
    assert_eq!(Banner::NotRunning.key(), "reconnect_failed");
    assert_eq!(Banner::NotRunning.text(), "Core not running.");
    assert_eq!(
        Banner::NotRunning.actions(),
        vec!["Restart core".to_owned(), "Open logs folder".to_owned()]
    );
}

/// AC-STATE-38: the plug is a lost connection alone; work that goes on and what only informs do not look like one.
#[test]
fn a_banner_has_the_sign_of_what_it_says() {
    for lost in [Banner::Disconnected, Banner::NotRunning] {
        assert_eq!(lost.sign(), Some(Sign::Lost), "{lost:?}");
    }
    assert_eq!(Banner::SafeMode.sign(), Some(Sign::Failed));
    let degraded = Banner::Degraded { text: "Ubuntu".into() };
    assert_eq!(degraded.sign(), None);
}

/// AC-PROTO-38: two connections A and B.
#[test]
fn visible_only_on_selected_env() {
    let mut input = ViewInput {
        shown: true,
        focused: true,
        selected_env: "wsl:B",
        selected_project: Some("p_1"),
        selected_worktree: Some("w_1"),
        visible_terminal: Some("t_1"),
    };
    let b = view_for("wsl:B", &input);
    assert_eq!(
        b,
        EnvView {
            visible: true,
            focused: true,
            selected_project: Some("p_1".into()),
            selected_worktree: Some("w_1".into()),
            visible_terminal: Some("t_1".into()),
        }
    );
    assert_eq!(view_for("native", &input), EnvView::default());
    input.shown = false;
    assert_eq!(view_for("wsl:B", &input), EnvView::default());
    assert_eq!(view_for("native", &input), EnvView::default());
}

/// AC-TABS-18: the daemon marks a result seen only for the `visible_terminal` of a `focused` view, so the app's
/// view names the tab as focused only while the window is focused and the tab is the visible one.
#[test]
fn ac_tabs_18_done_clears_only_with_tab_and_window_focused() {
    let seen_by = |view: &EnvView, t: &str| view.focused && view.visible_terminal.as_deref() == Some(t);
    let base = ViewInput {
        shown: true,
        focused: true,
        selected_env: "wsl:Ubuntu",
        selected_project: Some("p_1"),
        selected_worktree: Some("w_1"),
        visible_terminal: Some("t_done"),
    };
    assert!(
        seen_by(&view_for("wsl:Ubuntu", &base), "t_done"),
        "tab and window focused"
    );
    let unfocused = ViewInput { focused: false, ..base };
    assert!(
        !seen_by(&view_for("wsl:Ubuntu", &unfocused), "t_done"),
        "window unfocused"
    );
    let other_tab = ViewInput {
        visible_terminal: Some("t_shell"),
        ..base
    };
    assert!(
        !seen_by(&view_for("wsl:Ubuntu", &other_tab), "t_done"),
        "another tab shown"
    );
    let hidden = ViewInput { shown: false, ..base };
    assert!(!seen_by(&view_for("wsl:Ubuntu", &hidden), "t_done"), "tray-only");
    assert!(!seen_by(&view_for("native", &base), "t_done"), "another environment");
}

#[test]
fn view_pushes_only_changes_on_a_live_connection() {
    let mut c = ConnState::new(true);
    let view = EnvView {
        visible: true,
        ..EnvView::default()
    };
    assert_eq!(c.view_push(view.clone()), None, "not connected");
    c.welcomed(false);
    assert_eq!(c.view_push(view.clone()), Some(view.clone()));
    assert_eq!(c.sent_view(), Some(&view));
    assert_eq!(c.view_push(view.clone()), None, "unchanged");
    c.lost(1);
    assert_eq!(c.sent_view(), None, "a lost connection forgets it");
    c.welcomed(false);
    assert_eq!(c.view_push(view.clone()), Some(view), "a new connection starts empty");
    c.refused(0);
    assert_eq!(c.view_push(EnvView::default()), None);
}

/// AC-TRAY-23: the title carries the blocked count, none for zero.
#[test]
fn window_title_counts_blocked_agents() {
    assert_eq!(window_title(0), "zookeepr");
    assert_eq!(window_title(1), "(1) zookeepr");
    assert_eq!(window_title(12), "(12) zookeepr");
    let mut c = ConnState::new(true);
    c.attempt(0);
    c.welcomed(false);
    assert_eq!(c.title(2), "(2) zookeepr");
}

/// AC-STATE-14: safe mode shows its banner with `Resume all` on a connected core, behind a lost connection's.
#[test]
fn safe_mode_banner_with_resume_all() {
    let mut c = ConnState::new(true);
    c.attempt(0);
    c.welcomed(true);
    c.set_safe_mode(true);
    let banner = c.banner(0, "Linux").expect("a banner");
    assert_eq!(banner, Banner::SafeMode);
    assert_eq!(
        (banner.key(), banner.text().as_str()),
        ("safe_mode", "Core crashed repeatedly.")
    );
    assert_eq!(banner.actions(), ["Resume all"]);
    assert_eq!(
        c.note(0, "Linux"),
        Some(degraded_text("Linux")),
        "the tooltip keeps the degraded line under the safe-mode banner"
    );
    c.set_safe_mode(false);
    assert!(matches!(c.banner(0, "Linux"), Some(Banner::Degraded { .. })));
    let mut durable = ConnState::new(true);
    durable.attempt(0);
    durable.welcomed(false);
    durable.set_safe_mode(true);
    assert_eq!(durable.note(0, "Linux"), None, "safe mode alone adds no tooltip line");
    c.set_safe_mode(true);
    c.lost(5);
    assert_eq!(c.banner(5, "Linux"), Some(Banner::Disconnected));
}

/// AC-STATE-12: a welcomed core of another build that refused the silent restart shows the update banner with its
/// live terminals, under safe mode's and over the degraded one, until confirmed; a new connection starts without it.
#[test]
fn update_pending_banner_until_confirmed() {
    let mut c = ConnState::new(true);
    c.attempt(0);
    c.welcomed(true);
    c.set_features(&[PTY_HOLDER.to_owned()]);
    c.set_update(Some(0));
    assert_eq!(
        c.banner(0, "Linux"),
        Some(Banner::Update {
            live_terminals: 0,
            holder: true
        })
    );
    c.set_update(Some(7));
    let banner = c.banner(0, "Linux").expect("a banner");
    assert_eq!(banner.actions(), ["Restart core (7 terminals keep running)"]);
    assert_eq!(
        c.note(0, "Linux"),
        Some(degraded_text("Linux")),
        "the update banner takes the degraded banner's place, not the tooltip's"
    );
    c.set_safe_mode(true);
    assert_eq!(c.banner(0, "Linux"), Some(Banner::SafeMode));
    c.set_safe_mode(false);
    c.set_update(None);
    assert!(matches!(c.banner(0, "Linux"), Some(Banner::Degraded { .. })));
    c.set_update(Some(2));
    c.lost(5);
    assert_eq!(c.banner(5, "Linux"), Some(Banner::Disconnected));
    c.attempt(5);
    c.welcomed(false);
    assert_eq!(c.banner(6, "Linux"), None, "a new connection starts without it");
    // A refusing core's update banner says nothing about the last connection's persistence.
    c.lost(7);
    c.attempt(7);
    c.welcomed(true);
    c.lost(8);
    c.attempt(8);
    c.refused(4);
    assert_eq!(
        c.banner(9, "Linux"),
        Some(Banner::Update {
            live_terminals: 4,
            holder: true
        })
    );
    assert_eq!(c.note(9, "Linux"), None);
}

/// A server that refused the sign-in is not asked again by itself, whatever the backoff says; a cut connection is, and an
/// attempt the user made starts afresh.
#[test]
fn a_server_that_waits_for_the_user_is_not_tried_again() {
    let mut c = ConnState::new(true);
    c.attempt(0);
    c.ended_by(End::SignIn);
    c.lost(10);
    assert_eq!((c.end(), c.retry_at(10)), (Some(&End::SignIn), None));
    c.attempt(20);
    assert_eq!(c.end(), None);
    c.ended_by(End::Unreachable(String::new()));
    c.lost(30);
    assert_eq!(c.end(), Some(&End::Unreachable(String::new())));
    assert!(c.retry_at(30).is_some());
    c.ended_by(End::ChangedHost(Default::default()));
    assert_eq!(c.retry_at(40), None);
    c.restart();
    assert_eq!((c.end(), c.retry_at(40)), (None, Some(40)));
}

/// The waits between attempts of a server that never answers, each attempt taking a second, for `hours`.
fn waits(c: &mut ConnState, hours: u64) -> Vec<u64> {
    let (mut now, mut waits) = (0, Vec::new());
    while now < hours * 3_600 * S {
        c.attempt(now);
        c.ended_by(End::Unreachable("Connection timed out".into()));
        c.lost(now + S);
        let at = c.retry_at(now + S).expect("tried again");
        waits.push((at - now - S) / S);
        now = at;
    }
    waits
}

/// AC-SSH-49: a server that stays away is tried soon, then every 30 s, and after ten minutes every five.
#[test]
fn a_server_that_stays_away_costs_little() {
    let mut c = ConnState::new(true);
    let waits = waits(&mut c, 24);
    assert_eq!(waits[..4], [1, 2, 5, 10]);
    let slow = waits
        .iter()
        .position(|&w| w == SERVER_SLOW_MS / S)
        .expect("the slow part");
    assert!((15..=25).contains(&slow), "{waits:?}");
    assert!(waits[slow..].iter().all(|&w| w == SERVER_SLOW_MS / S));
    assert!(waits.len() < 320, "{} attempts in a day", waits.len());
    // An environment on this computer keeps its 30 s.
    let mut native = ConnState::new(true);
    native.lost(0);
    assert_eq!(native.retry_at(3_600 * S), Some(3_600 * S + BACKOFF_MS[1]));
}

/// AC-SSH-49: the user comes back after a sleep or to a network: now, not when the five minutes are over.
#[test]
fn a_user_who_is_back_does_not_wait_for_the_slow_part() {
    let mut c = ConnState::new(true);
    waits(&mut c, 1);
    let now = 3_700 * S;
    assert!(c.hurry(now));
    // The network may need a moment: the first waits are short again.
    c.attempt(now);
    c.ended_by(End::Unreachable(String::new()));
    c.lost(now + S);
    assert_eq!(c.retry_at(now + S), Some(now + 2 * S));
    assert!(!c.hurry(now + S), "it is about to try anyway");

    // Never more attempts than the window holds, however often the focus changes.
    let (mut due, mut tried) = (c.retry_at(now + S).unwrap(), Vec::new());
    for second in 2..130 {
        let now = now + second * S;
        if now >= due || c.hurry(now) {
            c.attempt(now);
            c.ended_by(End::Unreachable(String::new()));
            c.lost(now);
            due = c.retry_at(now).unwrap();
            tried.push(second);
        }
    }
    let after = |from: u64| tried.iter().filter(|&&at| (from..from + 60).contains(&at)).count();
    assert!((0..130).all(|from| after(from) <= CAP_ATTEMPTS), "{tried:?}");
    // Four of its own, one for the user, and the next one when the first of the five is a minute old.
    assert_eq!(tried[..5], [2, 4, 9, 10, 60]);
    let mut full = ConnState::new(true);
    for second in 0..5 {
        full.attempt(second * S);
        full.ended_by(End::Lost);
        full.lost(second * S);
    }
    assert!(!full.hurry(CAP_WINDOW_MS - 1) && full.hurry(CAP_WINDOW_MS));

    // What waits for the user's answer, and an environment on this computer, are none of it.
    let mut asks = ConnState::new(true);
    asks.ended_by(End::SignIn);
    asks.lost(0);
    let mut native = ConnState::new(true);
    native.lost(0);
    assert!(!asks.hurry(9_000 * S) && !native.hurry(9_000 * S));
}

/// AC-STATE-34: how long the core was away before the user's click does not count after it.
#[test]
fn a_click_is_answered_by_the_banner() {
    let lost = |c: &mut ConnState| {
        c.welcomed(false);
        c.lost(0);
    };
    let long = FALLBACK_MS * 3;
    let mut c = ConnState::new(true);
    lost(&mut c);
    assert_eq!(c.banner(long, "Arch"), Some(Banner::NotRunning));
    c.again(long);
    assert_eq!(c.banner(long, "Arch"), Some(Banner::Disconnected));
    assert_eq!(c.banner_changes_at(long), Some(long + FALLBACK_MS));

    // A distro that starts says so for the whole attempt, whatever its core was before; what follows is told as ever.
    let starting = Some(Banner::DistroStarting {
        name: "Arch".into(),
        setting_up: false,
    });
    type Before = fn(&mut ConnState);
    let states: [Before; 3] = [
        |_| {},
        |c| {
            c.stop_elsewhere(false);
            c.lost(0);
        },
        |c| c.refused(4),
    ];
    for before in states {
        let mut c = ConnState::new(true);
        c.welcomed(false);
        before(&mut c);
        c.lost(0);
        c.start(long);
        c.attempt(long);
        assert_eq!(c.banner(long + FALLBACK_MS * 2, "Arch"), starting);
        assert_eq!(c.banner_changes_at(long), None);
        let mut failed = c.clone();
        failed.lost(long + 1);
        assert_eq!(failed.banner(long + 2, "Arch"), Some(Banner::Disconnected));
        assert!(failed.retry_at(long + 2).is_some(), "it is tried again");
        c.welcomed(false);
        assert_eq!(c.banner(long + 3, "Arch"), None);
        c.start(long);
        c.refused(2);
        assert_eq!(c.banner(long + 4, "Arch").map(|b| b.key()), Some("update"));
    }
}

#[test]
fn a_reason_stays_until_the_server_is_connected() {
    let mut c = ConnState::new(true);
    c.ended_by(End::Lost);
    c.lost(0);
    c.attempt(1);
    assert_eq!((c.end(), c.reason()), (None, Some(&End::Lost)));
    assert_eq!(c.banner_changes_at(2), None, "its banner changes by what happens");
    c.welcomed(false);
    assert_eq!(c.reason(), None);
    c.ended_by(End::Lost);
    c.refused(0);
    assert_eq!(c.reason(), None);
}

#[test]
fn copy_about_another_app_matches_the_spec() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for (key, ours) in [
        ("stopped_elsewhere", toml::Value::from(STOPPED_TEXT)),
        ("stopped_elsewhere_action", toml::Value::from(START_AGAIN)),
        ("tab_taken", toml::Value::from(TAKEN_TEXT.to_vec())),
        ("tab_taken_action", toml::Value::from(SHOW_HERE)),
    ] {
        assert_eq!(spec["copy"][key], ours, "copy.{key}");
    }
}

/// A core that another app stopped, one of another build and one that was never there are not waited for.
#[test]
fn a_core_that_is_not_tried_again_is_given_up_at_once() {
    let mut stopped = ConnState::new(true);
    stopped.attempt(0);
    stopped.welcomed(false);
    stopped.stop_elsewhere(false);
    assert!(!stopped.given_up(S));
    stopped.lost(S);
    assert!(stopped.given_up(S));
    let mut refused = ConnState::new(true);
    refused.attempt(0);
    assert!(!refused.given_up(S), "it may answer yet");
    refused.refused(0);
    assert!(refused.given_up(S) && ConnState::new(false).given_up(S));
}

/// A distro that was connected before and is started again is waited for as long as it starts.
#[test]
fn a_distro_that_starts_is_not_given_up() {
    let mut distro = ConnState::new(true);
    distro.attempt(0);
    distro.welcomed(false);
    distro.lost(S);
    assert!(distro.given_up(S + FALLBACK_MS));
    distro.start(S + FALLBACK_MS);
    distro.attempt(S + FALLBACK_MS);
    assert!(!distro.given_up(S + FALLBACK_MS * 3));
    distro.lost(S + FALLBACK_MS * 3);
    assert!(distro.given_up(S + FALLBACK_MS * 5), "it did not come");
}
