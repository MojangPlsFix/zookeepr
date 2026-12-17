use zookeepr_proto::model::{AgentStatus, Completion, Reason, Word};

use super::*;

fn status(word: Option<Word>, seq: u64, gen_: u32) -> AgentStatus {
    AgentStatus {
        word,
        seq,
        completion_gen: gen_,
        ..AgentStatus::default()
    }
}

fn working() -> AgentStatus {
    status(Some(Word::Working), 1, 0)
}

#[test]
fn a_result_ends_the_turn_with_done_or_error() {
    // AC-CLI-28: `working → done` / `working → error`.
    let mut w = Watch::new(&working());
    let mut done = status(Some(Word::Done), 2, 1);
    done.completion = Some(Completion::Done);
    assert_eq!(w.observe(&done, true), Some(Reason::Done));
    let mut error = status(Some(Word::Error), 2, 1);
    error.completion = Some(Completion::Error);
    assert_eq!(Watch::new(&working()).observe(&error, true), Some(Reason::Error));
    // A no-done harness's idle-after-working is a result too.
    let mut idle = status(Some(Word::Idle), 2, 1);
    idle.completion = Some(Completion::IdleAfterWorking);
    assert_eq!(Watch::new(&working()).observe(&idle, true), Some(Reason::Done));
}

#[test]
fn an_earlier_result_is_not_this_turns() {
    // The generation at call time is the baseline.
    let mut before = status(Some(Word::Working), 5, 3);
    before.completion = Some(Completion::Done);
    let mut w = Watch::new(&before);
    assert_eq!(w.observe(&before, true), None);
    let mut after = before.clone();
    after.completion_gen = 4;
    assert_eq!(w.observe(&after, true), Some(Reason::Done));
}

#[test]
fn becoming_blocked_ends_the_wait_without_a_result() {
    // AC-CLI-28: `working → blocked` is `blocked` with `completion_gen` unchanged.
    let mut w = Watch::new(&working());
    let blocked = status(Some(Word::Blocked), 2, 0);
    assert_eq!(w.observe(&blocked, true), Some(Reason::Blocked));
}

#[test]
fn a_blocked_spell_seen_at_call_time_is_not_reported_again() {
    // Waiting on an agent that sits at a prompt must not return at once, again and again; the next spell does.
    let blocked = status(Some(Word::Blocked), 2, 0);
    let mut w = Watch::new(&blocked);
    assert_eq!(w.observe(&blocked, true), None);
    assert_eq!(w.observe(&status(Some(Word::Working), 3, 0), true), None);
    assert_eq!(
        w.observe(&status(Some(Word::Blocked), 4, 0), true),
        Some(Reason::Blocked)
    );
}

#[test]
fn non_results_leave_the_waiter_pending() {
    // AC-CLI-29: a repeated `working`, a `msg`-only change, `blocked → working`.
    let mut w = Watch::new(&working());
    let mut msg = working();
    msg.seq = 2;
    msg.msg = Some("thinking".to_owned());
    assert_eq!(w.observe(&msg, true), None);
    assert_eq!(w.observe(&status(Some(Word::Working), 3, 0), true), None);
    let mut back = status(Some(Word::Working), 5, 0);
    back.last_reason = Some(Reason::Blocked);
    let mut w = Watch::new(&status(Some(Word::Blocked), 4, 0));
    assert_eq!(w.observe(&back, true), None);
}

#[test]
fn interrupt_clear_and_exit_end_the_turn() {
    // AC-CLI-28: `working → idle` on a done-reporting harness, `state=clear`, process exit.
    let mut idle = status(Some(Word::Idle), 2, 0);
    idle.last_reason = Some(Reason::Interrupted);
    assert_eq!(Watch::new(&working()).observe(&idle, true), Some(Reason::Interrupted));
    let mut clear = status(None, 2, 0);
    clear.last_reason = Some(Reason::Cleared);
    assert_eq!(Watch::new(&working()).observe(&clear, true), Some(Reason::Cleared));
    let mut exited = status(None, 2, 0);
    exited.last_reason = Some(Reason::Exited);
    assert_eq!(Watch::new(&working()).observe(&exited, false), Some(Reason::Exited));
}

#[test]
fn an_earlier_interrupt_or_clear_is_stale() {
    // The same record at call time and now: nothing new happened.
    let mut idle = status(Some(Word::Idle), 2, 0);
    idle.last_reason = Some(Reason::Interrupted);
    assert_eq!(Watch::new(&idle).observe(&idle, true), None);
    let mut clear = status(None, 2, 0);
    clear.last_reason = Some(Reason::Cleared);
    assert_eq!(Watch::new(&clear).observe(&clear, true), None);
    // A new turn after the interrupt is no end either.
    let mut w = Watch::new(&idle);
    assert_eq!(w.observe(&status(Some(Word::Working), 3, 0), true), None);
}

#[test]
fn an_agent_that_already_exited_returns_exited() {
    assert_eq!(
        Watch::new(&AgentStatus::default()).observe(&AgentStatus::default(), false),
        Some(Reason::Exited)
    );
}
