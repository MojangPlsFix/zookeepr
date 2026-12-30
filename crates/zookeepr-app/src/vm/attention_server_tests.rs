//! The notifications of servers: a limit for each server, which is always named.

use super::tests::{UBUNTU, asked, attention, c3, facts, notifier, notify, says, session};
use super::*;
use crate::vm::tabs::Harness;

const SERVER: &str = "ssh:build";
const LABEL: &str = "SSH · Build box";

fn from_server(session: Option<&Session>, now_ms: u64) -> Facts<'_> {
    Facts {
        server: Some(LABEL),
        ..facts(session, now_ms)
    }
}

/// AC-SSH-38: a server can invent terminals, so the limit for each of them is none for it. The other environments,
/// each server on its own, and a click on what they raised do not suffer from it.
#[test]
fn a_server_that_invents_terminals_is_limited_as_a_whole() {
    let mut n = notifier();
    let mine = c3();
    let own = n
        .on_notify(
            UBUNTU,
            &notify(Some("t_updateuiplan"), None, "hi"),
            facts(Some(&mine[0]), 0),
        )
        .expect("a toast");
    let mut flood = |env: &str, now: u64| {
        let raised = (0..1_000).filter(|at| {
            let terminal = format!("t_{now}x{at}");
            if at % 2 == 0 {
                let event = notify(Some(&terminal), None, "x");
                return n.on_notify(env, &event, from_server(None, now)).is_some();
            }
            let listed = session(env, &terminal, Harness::Claude, None, "x", None);
            let event = attention(&terminal, AttentionReason::Done);
            asked(&mut n, env, &event, from_server(Some(&listed), now)).is_some()
        });
        raised.count()
    };
    assert_eq!((flood(SERVER, 0), flood("ssh:other", 0)), (10, 10));
    assert_eq!((flood(SERVER, 4_999), flood(SERVER, 5_000)), (0, 1));
    assert_eq!(flood(SERVER, 60_000), 10);
    assert!(n.last.len() <= 10, "nothing is kept of the terminals it invented");
    assert_eq!(n.clicked(own.id), Some((UBUNTU, Some("t_updateuiplan"))));
    for tab in 0..50 {
        let tab = format!("t_{tab}");
        let event = notify(Some(&tab), None, "x");
        assert!(
            n.on_notify(UBUNTU, &event, facts(None, 60_000)).is_some(),
            "a distro has no such limit"
        );
    }
}

/// AC-SSH-38: whatever a server says, the notification names it: also for a terminal nobody lists, and behind a
/// project name of any length.
#[test]
fn a_servers_notification_always_names_it() {
    let mut n = notifier();
    let toast = n.on_notify(SERVER, &notify(None, None, "Sign in again"), from_server(None, 0));
    let toast = toast.expect("a toast");
    assert_eq!(
        (toast.title.as_str(), toast.attribution.as_deref()),
        (LABEL, Some(LABEL))
    );
    let titled = notify(Some("t_1"), Some("zookeepr"), "Update now");
    let toast = n.on_notify(SERVER, &titled, from_server(None, 0)).expect("a toast");
    assert_eq!(
        (toast.title.as_str(), toast.attribution.as_deref()),
        ("zookeepr", Some(LABEL))
    );

    let mut listed = session(SERVER, "t_2", Harness::Claude, Some(&"p".repeat(3_000)), "x", None);
    listed.env_label = LABEL.into();
    let event = attention("t_2", AttentionReason::Blocked);
    let toast = asked(&mut n, SERVER, &event, from_server(Some(&listed), 0)).expect("a toast");
    let line = toast.attribution.expect("an attribution");
    assert!(line.ends_with(LABEL) && line.chars().count() < 80, "{line}");
    // This computer's own say it as they did.
    let toast = n
        .on_notify("native", &notify(None, None, "x"), facts(None, 0))
        .expect("a toast");
    assert_eq!((toast.title.as_str(), toast.attribution), (APP_NAME, None));
}

/// What a server's unlisted terminals ask for does not push out what another environment's wait for.
#[test]
fn a_server_cannot_push_out_what_waits_for_a_listing() {
    let mut n = notifier();
    let blocked = |tab: &str| attention(tab, AttentionReason::Blocked);
    n.on_attention(UBUNTU, &blocked("t_updateuiplan"), 0);
    for tab in 0..100 {
        n.on_attention(SERVER, &blocked(&format!("t_{tab}")), 0);
    }
    assert_eq!(n.watched.len(), 1 + WATCHED);
    let all = c3();
    let toasts = n.look(
        SETTLE_MS,
        |_, _| (Now::Gone, false),
        |env, tab, _| facts(all.iter().find(|s| s.env == env && s.tab == tab), SETTLE_MS),
    );
    assert_eq!(toasts.len(), 1);
}

/// AC-SSH-38, AC-NOTIF-26: more agents of a server than its limit lets through wait for good: each is told once, as the limit
/// has room again.
#[test]
fn the_agents_of_a_server_that_wait_are_all_told() {
    let mut n = notifier();
    let tabs: Vec<Session> = (0..13)
        .map(|i| session(SERVER, &format!("t_{i}"), Harness::Claude, None, "x", None))
        .collect();
    for tab in &tabs {
        n.on_attention(SERVER, &attention(&tab.tab, AttentionReason::Blocked), 0);
    }
    let waiting = says(Word::Blocked, 0);
    let (mut now, mut told) = (0, Vec::new());
    while let Some(wait) = n.next_due(now) {
        now += wait;
        let toasts = n.look(
            now,
            |_, _| (Now::Open(Some(&waiting)), false),
            |_, tab, _| from_server(tabs.iter().find(|s| s.tab == tab), now),
        );
        told.push((now, toasts.len()));
    }
    assert_eq!(told, [(1_000, 10), (6_000, 1), (11_000, 1), (16_000, 1)]);
}

/// The limit of a terminal holds while others raise theirs.
#[test]
fn another_terminals_notification_does_not_lift_the_limit() {
    let mut n = notifier();
    let mut raised = |tab: &str, now: u64| {
        let event = notify(Some(tab), None, "x");
        n.on_notify(UBUNTU, &event, facts(None, now)).is_some()
    };
    assert!(raised("t_1", 0) && raised("t_2", 1));
    assert!(!raised("t_1", 4_999) && raised("t_1", 5_000));
}
