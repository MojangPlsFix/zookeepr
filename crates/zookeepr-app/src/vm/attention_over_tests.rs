//! Which toasts are taken back, and when (AC-NOTIF-22).

use zookeepr_proto::model::{AgentStatus, Completion, Reason};

use super::tests::{UBUNTU, asked, attention, c3, facts, notifier, notify};
use super::*;

const A: &str = "t_updateuiplan";
const B: &str = "t_herdromp";

fn view(word: Word, seen: bool) -> StatusView {
    StatusView {
        status: AgentStatus {
            word: Some(word),
            completion: match word {
                Word::Done => Some(Completion::Done),
                Word::Error => Some(Completion::Error),
                _ => None,
            },
            ..AgentStatus::default()
        },
        state: None,
        error: word == Word::Error,
        seen,
    }
}

/// A notifier with a toast of terminal `t` for `reason`, and the toast's id.
fn raised(t: &str, reason: AttentionReason) -> (Notifier, u64) {
    let mut n = notifier();
    let id = add(&mut n, t, reason);
    (n, id)
}

fn add(n: &mut Notifier, t: &str, reason: AttentionReason) -> u64 {
    let all = c3();
    let session = all.iter().find(|s| s.tab == t).expect("session");
    asked(n, UBUNTU, &attention(t, reason), facts(Some(session), 0))
        .expect("toast")
        .id
}

/// A look at the agent takes its toast back, once; the one of another agent stays, as does that of a tab with the same id
/// in another environment.
#[test]
fn a_look_takes_back_the_toast_of_that_agent_alone() {
    let blocked = view(Word::Blocked, false);
    let now = |_: &str, _: &str| Now::Open(Some(&blocked));
    let (mut n, a) = raised(A, AttentionReason::Blocked);
    let b = add(&mut n, B, AttentionReason::Blocked);
    assert!(n.over(None, now).is_empty());
    assert!(n.over(Some(("native", A)), now).is_empty());
    assert_eq!(n.over(Some((UBUNTU, A)), now), [a]);
    assert!(n.over(Some((UBUNTU, A)), now).is_empty());
    assert!(n.any_stands());
    assert_eq!(n.over(Some((UBUNTU, B)), now), [b]);
    assert!(!n.any_stands());
    // A click that was on its way still leads there.
    assert_eq!(n.clicked(a), Some((UBUNTU, Some(A))));
}

/// Without a look: a toast stands as long as the agent asks for what it says, and no longer.
#[test]
fn an_agent_that_goes_on_takes_its_toast_back() {
    use AttentionReason::{Blocked, Done, Error, Unknown};
    // Idle after a turn, from a program that never reports done.
    let mut idle_done = view(Word::Idle, false);
    idle_done.status.last_reason = Some(Reason::Done);
    idle_done.status.completion = Some(Completion::Done);
    for (reason, status, over) in [
        (Blocked, view(Word::Blocked, false), false),
        (Blocked, view(Word::Working, false), true),
        (Blocked, view(Word::Idle, false), true),
        (Blocked, view(Word::Done, false), true),
        (Done, view(Word::Done, false), false),
        (Done, idle_done, false),
        // Seen on another screen.
        (Done, view(Word::Done, true), true),
        (Done, view(Word::Working, false), true),
        (Done, view(Word::Blocked, false), true),
        (Error, view(Word::Error, false), false),
        (Error, view(Word::Error, true), true),
        (Error, view(Word::Working, false), true),
        // A reason of a newer core: no status ends it.
        (Unknown, view(Word::Working, false), false),
    ] {
        let (mut n, id) = raised(A, reason);
        let gone = n.over(None, |_, _| Now::Open(Some(&status)));
        assert_eq!(gone, if over { vec![id] } else { vec![] }, "{reason:?} {status:?}");
    }
}

/// A closed terminal takes any toast along; a lost connection says nothing about the agent. What a program told by
/// `notify` stands until the user looks, whatever the program does.
#[test]
fn a_closed_terminal_takes_its_toasts_along_and_a_lost_connection_none() {
    let working = view(Word::Working, false);
    let (mut n, a) = raised(A, AttentionReason::Done);
    let told = n
        .on_notify(UBUNTU, &notify(Some(B), None, "tests passed"), facts(None, 0))
        .expect("toast")
        .id;
    assert!(n.over(None, |_, _| Now::Unknown).is_empty());
    assert_eq!(n.over(None, |_, _| Now::Open(Some(&working))), [a]);
    assert!(n.over(None, |_, _| Now::Open(None)).is_empty());
    assert_eq!(n.over(None, |_, _| Now::Gone), [told]);
}

/// A toast so old that a click on it leads nowhere is taken back too.
#[test]
fn the_oldest_goes_when_its_click_is_forgotten() {
    let mut n = notifier();
    for i in 0..=KEPT as u64 {
        // Without a terminal: nothing else ever takes these back.
        n.on_notify(UBUNTU, &notify(None, None, "x"), facts(None, i * RATE_LIMIT_MS))
            .expect("toast");
    }
    assert_eq!(n.clicked(1), None);
    assert_eq!(n.over(None, |_, _| Now::Gone), [1]);
    assert!(n.over(None, |_, _| Now::Gone).is_empty());
}
