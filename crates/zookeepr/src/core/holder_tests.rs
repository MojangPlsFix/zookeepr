use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{Creator, EnvPath, Retry, TermKind, TypedAgent};

use super::*;

fn rec(state: TermState) -> TerminalRec {
    TerminalRec {
        id: TerminalId::from_u32(1),
        worktree: EnvPath("/w".to_owned()),
        kind: TermKind::Shell,
        argv: Vec::new(),
        start_cwd: EnvPath("/w".to_owned()),
        last_cwd: None,
        title_user: None,
        size: (80, 24),
        state,
        status: Default::default(),
        created_by: Creator::App,
        pid_start: None,
        retry: None,
        session_ambiguous: false,
        quiet: false,
        unread_hold: false,
        typed_agent: None,
    }
}

fn typed(resumed: bool) -> TypedAgent {
    TypedAgent {
        harness: "claude".to_owned(),
        session_id: "s".to_owned(),
        path: None,
        seq: 3,
        resumed,
    }
}

#[test]
fn a_spawn_of_a_known_id_gets_the_pid_only_for_the_same_started_launch() {
    assert_eq!(spawned_again(true, true, 42), Some(42));
    // A dead controller's spawn still holds the id: a new controller never gets that program.
    assert_eq!(spawned_again(true, false, 42), None);
    assert_eq!(spawned_again(false, true, 42), None);
    assert_eq!(spawned_again(false, false, 42), None);
    // Still starting: no pid to give.
    assert_eq!(spawned_again(true, true, 0), None);
}

#[test]
fn the_first_id_passes_the_high_water_mark_and_every_listed_id() {
    assert_eq!(first_id(0, []), 1);
    assert_eq!(first_id(1, []), 1);
    // An id still starting for a dead controller is not listed, but the mark covers it.
    assert_eq!(first_id(8, [3, 5]), 8);
    assert_eq!(first_id(2, [3, 5]), 6);
    // A holder that predates the mark (0) is counted by what it lists.
    assert_eq!(first_id(0, [7]), 8);
    assert_eq!(first_id(0, [u32::MAX]), u32::MAX);
}

#[test]
fn ends_are_released_by_the_holder_only_after_a_foreign_hello_without_a_controller() {
    assert!(released_on_exit(true, false));
    assert!(!released_on_exit(true, true));
    assert!(!released_on_exit(false, false));
    assert!(!released_on_exit(false, true));
}

#[test]
fn an_old_holders_running_terminals_stop_instead_of_resuming() {
    assert_eq!(
        old_holder_state(&rec(TermState::Running)),
        Some(TermState::Stopped {
            reason: "old_holder".to_owned()
        })
    );
    for state in [TermState::Lost, TermState::Pending, TermState::Exited { code: Some(0) }] {
        assert_eq!(old_holder_state(&rec(state.clone())), None, "{state:?}");
    }
}

#[test]
fn adoption_settles_a_resume_whose_early_window_timer_died_with_its_core() {
    let mut r = rec(TermState::Running);
    r.typed_agent = Some(typed(true));
    assert!(settle_adopted(&mut r));
    assert_eq!(r.typed_agent, Some(typed(false)));

    let mut r = rec(TermState::Running);
    r.retry = Some(Retry {
        failures: 1,
        next_at_ms: 5,
        eligible: true,
    });
    r.typed_agent = Some(typed(false));
    assert!(settle_adopted(&mut r));
    assert_eq!((r.retry, r.typed_agent), (None, Some(typed(false))));

    let mut r = rec(TermState::Running);
    r.typed_agent = Some(typed(false));
    assert!(!settle_adopted(&mut r), "nothing to settle");
    let mut r = rec(TermState::Running);
    assert!(!settle_adopted(&mut r));
    assert_eq!(r, rec(TermState::Running));
}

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
    // Any part of it is copied by its output position, across the seam too.
    for from in 4..=7 {
        for to in from..=7 {
            let mut out = b"-".to_vec();
            tail.copy(from, (to - from) as usize, &mut out);
            assert_eq!(out[1..], b"abcdefg"[from as usize..to as usize]);
        }
    }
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
fn a_holder_no_core_can_reach_ends_only_without_a_controller() {
    assert!(unreachable_ends(false, false));
    assert!(!unreachable_ends(false, true), "a connected core still runs it");
    assert!(
        !unreachable_ends(true, false),
        "a reachable holder waits for the next core"
    );
    assert!(!unreachable_ends(true, true));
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
fn only_running_records_and_lost_ones_that_run_are_adopted() {
    for ended in [false, true] {
        assert_eq!(adopt(Some(&TermState::Running), ended), Adopt::Adopt);
    }
    assert_eq!(adopt(Some(&TermState::Lost), false), Adopt::Adopt);
    assert_eq!(adopt(Some(&TermState::Lost), true), Adopt::Kill, "it resumes");
    for state in [
        TermState::Pending,
        TermState::Backoff,
        TermState::Exited { code: Some(0) },
        TermState::Stopped {
            reason: "user".to_owned(),
        },
    ] {
        assert_eq!(adopt(Some(&state), false), Adopt::Kill, "{state:?}");
    }
    assert_eq!(adopt(None, false), Adopt::Kill);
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
    // The screen covers more than the tail holds: clamped.
    assert_eq!(
        replay(Previous::Handover, true, 100, 500, 50, false),
        Replay::Exact { from: 50 }
    );
    // The tail starts right where the screen ends: still contiguous.
    assert_eq!(
        replay(Previous::Handover, true, 100, 100, 50, false),
        Replay::Exact { from: 0 }
    );
    // Over a tail's worth of output came after the screen: the tail starts past it, a gap nothing can repaint.
    assert_eq!(replay(Previous::Handover, true, 100, 40, 50, false), Replay::Inexact);
    assert_eq!(replay(Previous::Handover, true, 100, 99, 50, true), Replay::Blank);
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

#[test]
fn only_a_lost_connection_means_a_holder_may_be_dying() {
    for kind in [
        ErrorKind::ConnectionReset,
        ErrorKind::ConnectionAborted,
        ErrorKind::BrokenPipe,
        ErrorKind::UnexpectedEof,
        ErrorKind::InvalidInput,
    ] {
        assert!(broke_off(kind), "{kind:?}");
    }
    for kind in [ErrorKind::InvalidData, ErrorKind::PermissionDenied, ErrorKind::Other] {
        assert!(!broke_off(kind), "{kind:?}");
    }
}
