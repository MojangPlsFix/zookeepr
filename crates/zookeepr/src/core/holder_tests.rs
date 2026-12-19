use super::*;

#[test]
fn the_tail_keeps_the_newest_bytes_and_counts_the_dropped_ones() {
    let mut tail = Tail::with_cap(4);
    assert_eq!((tail.start(), tail.end()), (0, 0));
    tail.push(b"ab");
    assert_eq!((tail.start(), tail.end(), tail.to_vec()), (0, 2, b"ab".to_vec()));
    tail.push(b"cd");
    assert_eq!((tail.start(), tail.end(), tail.to_vec()), (0, 4, b"abcd".to_vec()));
    tail.push(b"e");
    assert_eq!((tail.start(), tail.end(), tail.to_vec()), (1, 5, b"bcde".to_vec()));
    // A chunk over the cap keeps only its last `cap` bytes.
    tail.push(b"123456");
    assert_eq!((tail.start(), tail.end(), tail.to_vec()), (7, 11, b"3456".to_vec()));
    tail.push(b"");
    assert_eq!((tail.start(), tail.end()), (7, 11));
    // Exactly the cap replaces everything.
    tail.push(b"wxyz");
    assert_eq!((tail.start(), tail.end(), tail.to_vec()), (11, 15, b"wxyz".to_vec()));
    assert_eq!(Tail::default().cap, TAIL_BYTES);
    assert_eq!(TAIL_BYTES, 1_048_576);
}

#[test]
fn the_tail_survives_a_wrapped_ring() {
    let mut tail = Tail::with_cap(3);
    for b in b"abcdefg" {
        tail.push(&[*b]);
    }
    assert_eq!(tail.to_vec(), b"efg");
    assert_eq!(tail.start(), 4);
}

#[test]
fn a_leave_is_a_handover_only_once_stored() {
    assert_eq!(left(true), Previous::Handover);
    assert_eq!(left(false), Previous::Crash);
}

#[test]
fn a_holder_exits_only_when_empty_and_draining_or_alone() {
    assert!(exits(true, true, 0));
    assert!(exits(false, false, 0));
    assert!(exits(true, false, 0));
    assert!(!exits(false, true, 0), "a core with no terminals yet keeps it");
    for (draining, controller) in [(true, true), (false, false), (true, false), (false, true)] {
        assert!(!exits(draining, controller, 1), "{draining} {controller}");
    }
}

#[test]
fn spawns_are_refused_while_stopping_or_draining() {
    assert_eq!(spawn_refusal(false, false), None);
    assert!(spawn_refusal(true, false).unwrap().contains("draining"));
    assert!(spawn_refusal(false, true).unwrap().contains("stopping"));
    assert!(spawn_refusal(true, true).unwrap().contains("stopping"));
}

#[test]
fn only_the_first_holder_of_the_own_build_is_current() {
    assert_eq!(holder_use("b1", "b1", false, false), Use::Current);
    assert_eq!(holder_use("b0", "b1", false, false), Use::Drain, "another build drains");
    assert_eq!(holder_use("b1", "b1", true, false), Use::Drain, "already draining");
    assert_eq!(holder_use("b1", "b1", false, true), Use::Drain, "a second one");
}

#[test]
fn only_running_records_are_adopted() {
    assert_eq!(adopt(Some(&TermState::Running)), Adopt::Adopt);
    for state in [
        TermState::Pending,
        TermState::Backoff,
        TermState::Lost,
        TermState::Exited { code: Some(0) },
        TermState::Stopped {
            reason: "user".to_owned(),
        },
    ] {
        assert_eq!(adopt(Some(&state)), Adopt::Kill, "{state:?}");
    }
    assert_eq!(adopt(None), Adopt::Kill);
}

#[test]
fn replay_is_exact_only_after_a_stored_handover() {
    assert_eq!(
        replay(Previous::Handover, true, 100, 130, 50, false),
        Replay::Exact { from: 30 }
    );
    assert_eq!(
        replay(Previous::Handover, true, 100, 130, 50, true),
        Replay::Exact { from: 30 }
    );
    // The screen covers more than the tail holds, or less than its start: clamped.
    assert_eq!(
        replay(Previous::Handover, true, 100, 500, 50, false),
        Replay::Exact { from: 50 }
    );
    assert_eq!(
        replay(Previous::Handover, true, 100, 40, 50, false),
        Replay::Exact { from: 0 }
    );
    assert_eq!(replay(Previous::Handover, false, 0, 0, 5, false), Replay::Inexact);
    assert_eq!(replay(Previous::Crash, true, 0, 0, 5, false), Replay::Inexact);
    assert_eq!(replay(Previous::None, false, 0, 0, 5, false), Replay::Inexact);
    assert_eq!(replay(Previous::Crash, false, 0, 0, 5, true), Replay::Blank);
    assert_eq!(replay(Previous::Handover, false, 0, 0, 5, true), Replay::Blank);
}

#[test]
fn the_handover_runs_in_order_and_any_other_step_fails_it() {
    let order = [Step::Goodbye, Step::Bye, Step::Sent, Step::Stored];
    let mut state = Handover::Open;
    assert!(!state.leaving());
    for step in order {
        state = state.on(step);
        assert!(state.leaving(), "{step:?}");
    }
    assert_eq!(state, Handover::Stored);
    assert_eq!(state.on(Step::Lost), Handover::Stored, "the link ends after stored");
    assert_eq!(Handover::Open.on(Step::Goodbye), Handover::Leaving);
    assert_eq!(Handover::Leaving.on(Step::Bye), Handover::Bye);
    assert_eq!(Handover::Bye.on(Step::Sent), Handover::Sent);
    for (from, step) in [
        (Handover::Open, Step::Bye),
        (Handover::Leaving, Step::Lost),
        (Handover::Leaving, Step::Sent),
        (Handover::Bye, Step::Lost),
        (Handover::Bye, Step::Stored),
        (Handover::Sent, Step::Lost),
        (Handover::Sent, Step::Bye),
        (Handover::Stored, Step::Goodbye),
        (Handover::Failed, Step::Stored),
    ] {
        assert_eq!(from.on(step), Handover::Failed, "{from:?} {step:?}");
    }
    assert!(Handover::Failed.leaving());
}

#[test]
fn tokens_match_only_exactly() {
    assert!(token_matches("abc", "abc"));
    assert!(!token_matches("abd", "abc"));
    assert!(!token_matches("ab", "abc"));
    assert!(!token_matches("abcd", "abc"));
    assert!(!token_matches("", ""), "an unset token never matches");
    assert!(!token_matches("xbc", "abc"));
}
