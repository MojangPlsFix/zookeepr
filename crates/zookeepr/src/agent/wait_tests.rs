use zookeepr_proto::model::{AgentStatus, Completion, Reason, TermState, Word};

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

fn with_reason(mut status: AgentStatus, reason: Reason) -> AgentStatus {
    status.last_reason = Some(reason);
    status
}

fn observe(w: &mut Watch, status: &AgentStatus) -> Option<Reason> {
    w.observe(&Change::Status(status.clone()))
}

fn ended(running: bool, state: Option<TermState>) -> Change {
    Change::Record { running, state }
}

fn resume_failed() -> TermState {
    TermState::Stopped {
        reason: "resume_failed".to_owned(),
    }
}

#[test]
fn a_result_ends_the_turn_with_done_or_error() {
    // AC-CLI-28: `working → done` / `working → error`.
    let mut done = status(Some(Word::Done), 2, 1);
    done.completion = Some(Completion::Done);
    assert_eq!(observe(&mut Watch::new(working()), &done), Some(Reason::Done));
    let mut error = status(Some(Word::Error), 2, 1);
    error.completion = Some(Completion::Error);
    assert_eq!(observe(&mut Watch::new(working()), &error), Some(Reason::Error));
    // A no-done harness's idle-after-working is a result too.
    let mut idle = status(Some(Word::Idle), 2, 1);
    idle.completion = Some(Completion::IdleAfterWorking);
    assert_eq!(observe(&mut Watch::new(working()), &idle), Some(Reason::Done));
}

#[test]
fn an_earlier_result_is_not_this_turns() {
    // The generation at call time is the baseline.
    let mut before = status(Some(Word::Done), 5, 3);
    before.completion = Some(Completion::Done);
    let mut w = Watch::new(before.clone());
    let mut seen = before;
    seen.seq = 6;
    seen.seen_gen = 3;
    assert_eq!(observe(&mut w, &seen), None, "seeing the earlier result ends nothing");
    assert_eq!(observe(&mut w, &status(Some(Word::Working), 7, 3)), None);
    let mut after = status(Some(Word::Done), 8, 4);
    after.completion = Some(Completion::Done);
    assert_eq!(observe(&mut w, &after), Some(Reason::Done));
}

#[test]
fn becoming_blocked_ends_the_wait_without_a_result() {
    // AC-CLI-28: `working → blocked` is `blocked` with `completion_gen` unchanged; so is `idle → blocked`.
    let blocked = status(Some(Word::Blocked), 2, 0);
    assert_eq!(observe(&mut Watch::new(working()), &blocked), Some(Reason::Blocked));
    let idle = status(Some(Word::Idle), 1, 0);
    assert_eq!(observe(&mut Watch::new(idle), &blocked), Some(Reason::Blocked));
}

#[test]
fn a_blocked_spell_seen_at_call_time_is_not_reported_again() {
    // Waiting on an agent that sits at a prompt must not return at once, again and again; the next spell does.
    let blocked = status(Some(Word::Blocked), 2, 0);
    let mut w = Watch::new(blocked);
    let mut asked_again = status(Some(Word::Blocked), 3, 0);
    asked_again.msg = Some("still".to_owned());
    assert_eq!(observe(&mut w, &asked_again), None);
    assert_eq!(observe(&mut w, &status(Some(Word::Working), 4, 0)), None);
    assert_eq!(
        observe(&mut w, &status(Some(Word::Blocked), 5, 0)),
        Some(Reason::Blocked)
    );
}

#[test]
fn a_spell_over_before_the_waiter_looks_still_counts() {
    // `working → blocked → working` between two looks: the blocked change is judged on its own, in order.
    let mut w = Watch::new(working());
    let blocked = with_reason(status(Some(Word::Blocked), 2, 0), Reason::Blocked);
    let back = with_reason(status(Some(Word::Working), 3, 0), Reason::Blocked);
    assert_eq!(observe(&mut w, &blocked), Some(Reason::Blocked));
    // The latest snapshot alone shows nothing.
    assert_eq!(observe(&mut Watch::new(working()), &back), None);
}

#[test]
fn changes_at_or_before_the_baseline_are_already_counted() {
    // A change published between the registration and the baseline read is in the baseline.
    let mut w = Watch::new(status(Some(Word::Working), 4, 0));
    assert_eq!(observe(&mut w, &status(Some(Word::Blocked), 3, 0)), None);
    assert_eq!(observe(&mut w, &status(Some(Word::Blocked), 4, 0)), None);
    assert_eq!(w.last().seq, 4, "an old change is not the latest");
    assert_eq!(
        observe(&mut w, &status(Some(Word::Blocked), 5, 0)),
        Some(Reason::Blocked)
    );
    assert_eq!(w.last(), &status(Some(Word::Blocked), 5, 0));
}

#[test]
fn non_results_leave_the_waiter_pending() {
    // AC-CLI-29: a repeated `working`, a `msg`-only change, `blocked → working`.
    let mut w = Watch::new(working());
    let mut msg = working();
    msg.seq = 2;
    msg.msg = Some("thinking".to_owned());
    assert_eq!(observe(&mut w, &msg), None);
    assert_eq!(observe(&mut w, &status(Some(Word::Working), 3, 0)), None);
    let back = with_reason(status(Some(Word::Working), 5, 0), Reason::Blocked);
    assert_eq!(observe(&mut Watch::new(status(Some(Word::Blocked), 4, 0)), &back), None);
    // Going idle from idle or done is no interruption.
    let idle = with_reason(status(Some(Word::Idle), 2, 0), Reason::Interrupted);
    assert_eq!(observe(&mut Watch::new(status(Some(Word::Idle), 1, 0)), &idle), None);
    assert_eq!(observe(&mut Watch::new(status(Some(Word::Done), 1, 0)), &idle), None);
}

#[test]
fn interrupt_clear_and_exit_end_the_turn() {
    // AC-CLI-28: `working → idle` on a done-reporting harness, `state=clear`, process exit.
    let idle = with_reason(status(Some(Word::Idle), 2, 0), Reason::Interrupted);
    assert_eq!(observe(&mut Watch::new(working()), &idle), Some(Reason::Interrupted));
    let blocked = status(Some(Word::Blocked), 1, 0);
    assert_eq!(observe(&mut Watch::new(blocked), &idle), Some(Reason::Interrupted));
    let clear = with_reason(status(None, 2, 0), Reason::Cleared);
    assert_eq!(observe(&mut Watch::new(working()), &clear), Some(Reason::Cleared));
    let done = status(Some(Word::Done), 1, 1);
    assert_eq!(observe(&mut Watch::new(done), &clear_at(2, 1)), Some(Reason::Cleared));
    assert_eq!(
        Watch::new(working()).observe(&ended(false, Some(TermState::Exited { code: Some(0) }))),
        Some(Reason::Exited)
    );
    assert_eq!(Watch::new(working()).observe(&ended(false, None)), Some(Reason::Exited));
    assert_eq!(Watch::new(working()).observe(&Change::Removed), Some(Reason::Exited));
    assert_eq!(Watch::new(working()).observe(&ended(true, None)), None);
}

fn clear_at(seq: u64, gen_: u32) -> AgentStatus {
    with_reason(status(None, seq, gen_), Reason::Cleared)
}

#[test]
fn an_earlier_interrupt_or_clear_is_stale() {
    // The record still names the interrupt (or clear), but a later change is no new one: a `msg`-only idle report,
    // the same report again, a repeated clear.
    let idle = with_reason(status(Some(Word::Idle), 2, 0), Reason::Interrupted);
    let mut w = Watch::new(idle.clone());
    let mut later = idle.clone();
    later.seq = 3;
    later.msg = Some("later".to_owned());
    assert_eq!(observe(&mut w, &later), None);
    let mut again = later.clone();
    again.seq = 4;
    assert_eq!(observe(&mut w, &again), None);
    assert_eq!(observe(&mut Watch::new(idle.clone()), &idle), None);
    let mut w = Watch::new(clear_at(2, 0));
    assert_eq!(observe(&mut w, &clear_at(3, 0)), None);
    // A new turn after the interrupt is no end either; its own interrupt is.
    let mut w = Watch::new(idle);
    assert_eq!(observe(&mut w, &status(Some(Word::Working), 5, 0)), None);
    let next = with_reason(status(Some(Word::Idle), 6, 0), Reason::Interrupted);
    assert_eq!(observe(&mut w, &next), Some(Reason::Interrupted));
}

#[test]
fn a_record_waiting_to_be_resumed_is_not_gone() {
    // A failed resume attempt in `backoff` (or a `pending` one) comes back: the waiter keeps waiting; once the
    // retries run out the agent is gone.
    let mut w = Watch::new(working());
    assert_eq!(w.observe(&ended(false, Some(TermState::Backoff))), None);
    assert_eq!(w.observe(&ended(false, Some(TermState::Pending))), None);
    assert_eq!(w.observe(&ended(true, None)), None);
    assert_eq!(w.observe(&ended(false, Some(resume_failed()))), Some(Reason::Exited));
}

#[test]
fn gone_is_not_running_and_not_resuming() {
    assert!(!gone(true, None));
    assert!(!gone(true, Some(&TermState::Running)));
    assert!(gone(false, None));
    assert!(gone(false, Some(&TermState::Exited { code: None })));
    assert!(gone(false, Some(&TermState::Lost)));
    assert!(gone(false, Some(&resume_failed())));
    assert!(!gone(false, Some(&TermState::Pending)));
    assert!(!gone(false, Some(&TermState::Backoff)));
}
