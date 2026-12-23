//! Attention (M3.A11; D30, PLAN §Attention and notifications): which status changes ask for the user. An agent
//! entering blocked, or a new result (`completion_gen` advanced: error or done, D38), raises an `attention` event
//! for the app, which shows its own notification (M3.U9). Nothing is raised for a terminal the user watches (shown
//! in the focused window, per `app.view`), for a repeated report, an interruption or an exit, or more than once per
//! terminal per [`RATE_MS`]. BEL is no input here at all (scope review). Pure: the terminal's sink keeps the time
//! of the last attention it raised and sends the event.

use zookeepr_proto::model::{AgentStatus, Completion, Word};
use zookeepr_proto::notify::AttentionReason;

use super::Event;

/// At most one attention per terminal within this many ms of the last one raised.
pub const RATE_MS: u64 = 5_000;

/// What the decision compares, taken from a status before a change is applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Before {
    word: Option<Word>,
    completion_gen: u32,
}

impl Before {
    pub fn of(status: &AgentStatus) -> Before {
        Before {
            word: status.word,
            completion_gen: status.completion_gen,
        }
    }
}

/// Why the change from `before` to `after` asks for the user: a new result (by its kind), else entering blocked.
pub fn cause(before: Before, after: &AgentStatus) -> Option<AttentionReason> {
    if after.completion_gen != before.completion_gen {
        return Some(match after.completion {
            Some(Completion::Error) => AttentionReason::Error,
            _ => AttentionReason::Done,
        });
    }
    (after.word == Some(Word::Blocked) && before.word != Some(Word::Blocked)).then_some(AttentionReason::Blocked)
}

/// What a terminal's status steps keep besides the status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// `agent spawn --quiet` (the record's `quiet`): a finished turn raises nothing.
    pub quiet: bool,
    /// The record's `unread_hold`: marked unread on the visible tab, which was not left yet.
    pub unread_hold: bool,
    /// When this terminal last raised attention (the rate limit), on the daemon's wall clock.
    pub attention_ms: Option<u64>,
}

/// The attention to raise at `now_ms` for the change from `before` to `after`: none while the terminal is
/// `watched`, none for a finished turn of a `quiet` agent (a failed or blocked one still asks), nor within
/// [`RATE_MS`] after the last one raised (a clock that went back does not hold it up). Raising one moves
/// `marks.attention_ms` to `now_ms`; a suppressed one does not.
pub fn decide(
    before: Before,
    after: &AgentStatus,
    watched: bool,
    marks: &mut Marks,
    now_ms: u64,
) -> Option<AttentionReason> {
    let reason =
        cause(before, after).filter(|&reason| !watched && !(marks.quiet && reason == AttentionReason::Done))?;
    let last_ms = &mut marks.attention_ms;
    if last_ms
        .and_then(|at| now_ms.checked_sub(at))
        .is_some_and(|ago| ago < RATE_MS)
    {
        return None;
    }
    *last_ms = Some(now_ms);
    Some(reason)
}

/// What [`apply`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Applied {
    /// The status changed: persist and publish it.
    pub changed: bool,
    /// The attention to raise, after the `status` event.
    pub attention: Option<AttentionReason>,
}

/// A terminal's status step: applies `event` ([`super::apply`]); a change in a terminal the user watches now
/// (asked only after a change) is seen at once (D39) and raises nothing, otherwise [`decide`] picks the attention.
/// A held "unread" mark keeps the result unseen while watched; a new turn (working, blocked or a new result) ends
/// the mark.
pub fn apply(
    status: &mut AgentStatus,
    event: Event<'_>,
    reports_done: bool,
    watched: impl FnOnce() -> bool,
    marks: &mut Marks,
    now_ms: u64,
) -> Applied {
    let before = Before::of(status);
    if !super::apply(status, event, reports_done, now_ms) {
        return Applied {
            changed: false,
            attention: None,
        };
    }
    let new_result = status.completion_gen != before.completion_gen;
    if marks.unread_hold && (new_result || matches!(status.word, Some(Word::Working | Word::Blocked))) {
        marks.unread_hold = false;
        if !new_result {
            status.seen_gen = status.completion_gen;
        }
    }
    let watched = watched();
    if watched && !marks.unread_hold {
        super::apply(status, Event::Seen, reports_done, now_ms);
    }
    Applied {
        changed: true,
        attention: decide(before, status, watched, marks, now_ms),
    }
}

#[cfg(test)]
#[path = "attention_tests.rs"]
mod tests;
