//! What waits before it is told: for its tab to be listed, and for an agent that may go on by itself.

use super::*;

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
    assert!(n.retry_deferred(5_000, |_, _| Some(facts(None, 5_000))).is_empty());
    assert!(n.has_deferred());
    let toasts = n.retry_deferred(10_999, |_, _| Some(facts(Some(&all[2]), 10_999)));
    assert_eq!(toasts.len(), 1);
    assert_eq!(toasts[0].title, "Login rework waits for you");
    assert!(!n.has_deferred());
    // Too late: dropped.
    assert_eq!(n.on_attention(UBUNTU, &blocked, facts(None, 20_000)), None);
    assert!(
        n.retry_deferred(30_000, |_, _| Some(facts(Some(&all[2]), 30_000)))
            .is_empty()
    );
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
    assert_eq!(
        n.retry_deferred(40_200, |_, _| Some(facts(Some(&all[2]), 40_200)))
            .len(),
        1
    );
}

/// AC-NOTIF-26: what an agent asks or has done is told a second later, if that still stands: not when it went on by itself
/// or its result was seen. An error is told at once; one of a tab not listed yet waits as before.
#[test]
fn an_agent_that_goes_on_within_a_second_is_not_told_of() {
    use zookeepr_proto::model::AgentStatus;
    let all = c3();
    let view = |word, seen| StatusView {
        status: AgentStatus {
            word: Some(word),
            completion: (word == Word::Done).then_some(zookeepr_proto::model::Completion::Done),
            ..AgentStatus::default()
        },
        state: None,
        error: false,
        seen,
    };
    let told = |reason, now: Now<'_>| {
        let mut n = notifier();
        let event = attention("t_updateuiplan", reason);
        assert!(n.hold(UBUNTU, &event, 5_000) && n.has_deferred());
        let mut look = |at| {
            n.retry_deferred(at, |_, a| (!passed(a, now)).then(|| facts(Some(&all[0]), at)))
                .len()
        };
        assert_eq!(look(5_000 + SETTLE_MS - 1), 0, "too early");
        look(5_000 + SETTLE_MS)
    };
    use AttentionReason::{Blocked, Done, Error, Unknown};
    let (working, blocked) = (view(Word::Working, false), view(Word::Blocked, false));
    let (done, seen) = (view(Word::Done, false), view(Word::Done, true));
    for (reason, now, count) in [
        (Blocked, Now::Open(Some(&blocked)), 1),
        (Blocked, Now::Open(Some(&working)), 0),
        (Done, Now::Open(Some(&done)), 1),
        (Done, Now::Open(Some(&seen)), 0),
        (Done, Now::Open(Some(&working)), 0),
        (Unknown, Now::Open(Some(&working)), 1),
        (Blocked, Now::Unknown, 1),
        (Blocked, Now::Gone, 1),
    ] {
        assert_eq!(told(reason, now), count, "{reason:?} {now:?}");
    }
    let mut n = notifier();
    assert!(!n.hold(UBUNTU, &attention("t_1", Error), 0) && !n.has_deferred());
}

/// AC-NOTIF-26: the next look comes when the first one has stood for its moment, also after a look that came a moment early;
/// one that is due and only waits for its tab needs none.
#[test]
fn a_look_follows_while_one_is_held() {
    let mut n = notifier();
    assert_eq!(n.next_due(0), None);
    n.hold(UBUNTU, &attention("t_1", AttentionReason::Blocked), 0);
    n.hold(UBUNTU, &attention("t_2", AttentionReason::Done), 400);
    assert_eq!(n.next_due(400), Some(SETTLE_MS - 400));
    let look = |n: &mut Notifier, at| assert!(n.retry_deferred(at, |_, _| Some(facts(None, at))).is_empty());
    look(&mut n, SETTLE_MS - 1);
    assert_eq!(n.next_due(SETTLE_MS - 1), Some(1));
    look(&mut n, SETTLE_MS);
    assert_eq!(n.next_due(SETTLE_MS), Some(400));
    look(&mut n, SETTLE_MS + 400);
    assert_eq!(n.next_due(SETTLE_MS + 400), None);
    assert!(n.has_deferred(), "both wait for their tabs");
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
    let toasts = n.retry_deferred(2, |env, _| {
        seen.push(env.to_owned());
        Some(facts(Some(&all[2]), 2))
    });
    assert_eq!(toasts.len(), 2);
    assert_eq!(seen, [UBUNTU, NATIVE]);
}

/// The wait for an unlisted terminal holds a bounded number of events: the oldest goes first.
#[test]
fn deferred_attention_is_bounded() {
    let all = c3();
    let mut n = notifier();
    for i in 0..DEFERRED + 4 {
        let ev = attention(&format!("t_x{i}"), AttentionReason::Blocked);
        assert_eq!(n.on_attention(UBUNTU, &ev, facts(None, 0)), None);
    }
    let mut seen = Vec::new();
    let toasts = n.retry_deferred(1, |_, a| {
        seen.push(a.terminal.as_str().to_owned());
        Some(facts(Some(&all[2]), 1))
    });
    assert_eq!(toasts.len(), DEFERRED);
    assert_eq!(seen.first().map(String::as_str), Some("t_x4"));
}
