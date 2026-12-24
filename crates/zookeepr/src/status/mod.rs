//! The agent status machine (M3.A1, D38, D39, PLAN §Status pipeline): OSC 7501 root reports, OSC 133 A and the
//! program's exit change a terminal's [`AgentStatus`]; [`shown`] is what clients draw. Pure: the terminal registry
//! feeds it and persists and publishes what it returns.
//!
//! - Only root records count; a child `id` report changes nothing.
//! - `seq` advances on every accepted change; `completion_gen` only on an actual result: entering `done` or
//!   `error`, or `idle` after a turn from a harness that never reports `done`. From a harness that does, that is
//!   an interruption and shows idle.
//! - Working and blocked end on exit or OSC 133 A; a result stays until it is seen (`seen_gen = completion_gen`).
//! - A shell tab's agent that is gone leaves no status behind ([`forget_agent`]), nor does a program lost with the
//!   terminal that a fresh one replaced ([`lost`]) (Agent decisions 2026-12-20). The counters never go back.

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, BlockKind, Completion, Reason, Shown, StatusView, Word};
use zookeepr_proto::msg::AppView;
use zookeepr_proto::text::{hidden, joiner};
use zookeepr_vt::{ProgramStatus, StatusKind, StatusState};

use crate::agent::harness::Harness;

pub mod attention;

/// The longest stored `msg`, in bytes (PLAN record spec).
pub const MSG_MAX: usize = 2048;

/// One input to the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event<'a> {
    /// An OSC 7501 report.
    Report(Report<'a>),
    /// OSC 133 A: a prompt starts.
    PromptStart,
    /// The terminal's program exited.
    Exited,
    /// The terminal was looked at (focused view, `terminal.update {seen}`).
    Seen,
}

/// One OSC 7501 report, strings decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report<'a> {
    /// `None`: `state=clear`.
    pub word: Option<Word>,
    pub kind: Option<BlockKind>,
    /// Empty for the root record.
    pub id: &'a str,
    pub app: &'a str,
    pub msg: &'a str,
}

impl<'a> Report<'a> {
    /// The report libghostty parsed.
    pub fn from_vt(status: &'a ProgramStatus<'_>) -> Report<'a> {
        Report {
            word: match status.state {
                StatusState::Idle => Some(Word::Idle),
                StatusState::Working => Some(Word::Working),
                StatusState::Done => Some(Word::Done),
                StatusState::Blocked => Some(Word::Blocked),
                StatusState::Error => Some(Word::Error),
                StatusState::Clear => None,
            },
            kind: status.kind.map(|kind| match kind {
                StatusKind::Permission => BlockKind::Permission,
                StatusKind::Question => BlockKind::Question,
                StatusKind::Auth => BlockKind::Auth,
            }),
            id: &status.id,
            app: &status.app,
            msg: &status.message,
        }
    }
}

/// Applies `event` at wall time `now_ms`; `reports_done` is the harness flag (false: `idle` after a turn is its
/// result). Returns whether `status` changed (then it is persisted and published).
pub fn apply(status: &mut AgentStatus, event: Event<'_>, reports_done: bool, now_ms: u64) -> bool {
    match event {
        Event::Report(report) => report_root(status, &report, reports_done, now_ms),
        Event::PromptStart => end_turn(status, Reason::Cleared, now_ms),
        Event::Exited => end_turn(status, Reason::Exited, now_ms),
        Event::Seen => {
            if status.seen_gen == status.completion_gen {
                return false;
            }
            status.seen_gen = status.completion_gen;
            status.seq += 1;
            true
        }
    }
}

fn report_root(status: &mut AgentStatus, report: &Report<'_>, reports_done: bool, now_ms: u64) -> bool {
    if !report.id.is_empty() {
        return false;
    }
    let before = status.word;
    let in_turn = matches!(before, Some(Word::Working | Word::Blocked));
    status.asked_first = match report.word {
        Some(Word::Blocked) => no_turn_yet(status),
        Some(Word::Idle) => status.asked_first,
        _ => false,
    };
    match report.word {
        None => status.last_reason = Some(Reason::Cleared),
        Some(Word::Done) if before != Some(Word::Done) => complete(status, Completion::Done, Reason::Done),
        Some(Word::Error) if before != Some(Word::Error) => complete(status, Completion::Error, Reason::Error),
        Some(Word::Blocked) => status.last_reason = Some(Reason::Blocked),
        Some(Word::Idle) if in_turn && reports_done => status.last_reason = Some(Reason::Interrupted),
        Some(Word::Idle) if in_turn => complete(status, Completion::IdleAfterWorking, Reason::Done),
        Some(_) => {}
    }
    status.word = report.word;
    status.kind = report.kind.filter(|_| report.word == Some(Word::Blocked));
    if !report.app.is_empty() {
        status.app = Some(report.app.to_owned());
    }
    status.msg = Some(sanitize(report.msg)).filter(|msg| !msg.is_empty());
    status.seq += 1;
    // An unseen result stays as old as it is when its program comes back idle.
    let stands = report.word == Some(Word::Idle) && matches!(before, Some(Word::Done | Word::Error)) && unseen(status);
    if before != report.word && !stands {
        status.since_ms = now_ms;
    }
    true
}

/// Whether no turn has begun since the first report: whatever ends one leaves a reason, and so does a question.
fn no_turn_yet(status: &AgentStatus) -> bool {
    status.asked_first || (status.last_reason.is_none() && status.word != Some(Word::Working))
}

/// Whether the agent rests and no turn of it ever began, going by its reports: nobody has written to it yet. It may have
/// asked something first (whether to trust its folder, to log in).
pub fn unwritten(status: &AgentStatus) -> bool {
    status.word == Some(Word::Idle) && no_turn_yet(status)
}

fn complete(status: &mut AgentStatus, completion: Completion, reason: Reason) {
    status.completion_gen = status.completion_gen.wrapping_add(1);
    status.completion = Some(completion);
    status.last_reason = Some(reason);
}

/// Exit and OSC 133 A end a running or blocked turn; a result, an idle record and no record stay.
fn end_turn(status: &mut AgentStatus, reason: Reason, now_ms: u64) -> bool {
    if !matches!(status.word, Some(Word::Working | Word::Blocked)) {
        return false;
    }
    status.word = None;
    status.kind = None;
    status.msg = None;
    status.last_reason = Some(reason);
    status.seq += 1;
    status.since_ms = now_ms;
    true
}

/// Whether a shell tab's agent is gone: its prompt returned (`prompt`, OSC 133 A), or the tab runs no harness
/// (`runs_harness` false) while its status names one from the table (`names_harness`): an unseen result kept past
/// the prompt's return, then seen, or a shell adopted without the hand-typed agent's session.
pub fn agent_gone(prompt: bool, runs_harness: bool, names_harness: bool) -> bool {
    prompt || (!runs_harness && names_harness)
}

/// `agent.mark_unread`: the latest turn's result (done, or failed) is unseen again. `Some(true)` when this changed
/// `status`, `Some(false)` when it was unseen already, `None` while the agent works, is blocked or has finished no
/// turn.
pub fn mark_unread(status: &mut AgentStatus) -> Option<bool> {
    status.result()?;
    if unseen(status) {
        return Some(false);
    }
    status.seen_gen = status.completion_gen.wrapping_sub(1);
    status.seq += 1;
    Some(true)
}

/// A shell tab's agent is gone ([`agent_gone`]): the status it reported leaves the tab at `now_ms` (no word, app
/// or msg; `last_reason="cleared"`), so its icon and the Agents panel drop it. A turn that still runs, or a result
/// not yet seen (D39), stays. Returns whether `status` changed.
pub fn forget_agent(status: &mut AgentStatus, now_ms: u64) -> bool {
    if matches!(status.word, Some(Word::Working | Word::Blocked)) || unseen(status) || !reported(status) {
        return false;
    }
    clear(status, now_ms);
    true
}

/// A terminal comes back after a loss as a fresh program at `now_ms`: what the lost one reported goes, an unseen
/// result too (its screen went with it), so the new program starts with no status. Returns whether `status`
/// changed.
pub fn lost(status: &mut AgentStatus, now_ms: u64) -> bool {
    if !unseen(status) && !reported(status) {
        return false;
    }
    status.seen_gen = status.completion_gen;
    clear(status, now_ms);
    true
}

/// A shell comes back after a loss at `now_ms` with the agent it ran: an unseen result of that agent stays with it (D39);
/// anything else goes, as in [`lost`].
pub fn came_back(status: &mut AgentStatus, now_ms: u64) {
    if unseen_result(status).is_none() {
        lost(status, now_ms);
    }
}

/// Whether `status` still holds anything a program reported (a block kind comes only with `blocked`).
fn reported(status: &AgentStatus) -> bool {
    status.word.is_some() || status.app.is_some() || status.msg.is_some()
}

fn clear(status: &mut AgentStatus, now_ms: u64) {
    status.word = None;
    status.kind = None;
    status.app = None;
    status.msg = None;
    status.asked_first = false;
    status.last_reason = Some(Reason::Cleared);
    status.seq += 1;
    status.since_ms = now_ms;
}

/// Whether the latest result is unseen.
fn unseen(status: &AgentStatus) -> bool {
    status.completion_gen != status.seen_gen
}

/// The latest turn's result while the user has not seen it. A program that comes back in its tab and reports `idle` leaves
/// it.
fn unseen_result(status: &AgentStatus) -> Option<Completion> {
    status.result().filter(|_| unseen(status))
}

/// Whether `after` tells no more than `before` but what the agent says about the turn it is in: its message, counted by
/// `seq`. Everything else says how its turn stands, which a core that crashes has to find again.
pub fn same_turn(before: &AgentStatus, after: &AgentStatus) -> bool {
    let AgentStatus {
        word,
        kind,
        app,
        harness,
        msg: _,
        seq: _,
        completion_gen,
        completion,
        seen_gen,
        last_reason,
        since_ms,
        asked_first,
    } = before;
    (word, kind, app, harness) == (&after.word, &after.kind, &after.app, &after.harness)
        && (completion_gen, completion, seen_gen) == (&after.completion_gen, &after.completion, &after.seen_gen)
        && (last_reason, since_ms, asked_first) == (&after.last_reason, &after.since_ms, &after.asked_first)
}

/// The display state (D39); `None` shows no badge.
pub fn shown(status: &AgentStatus) -> Option<Shown> {
    Some(match status.word? {
        Word::Working => Shown::Working,
        Word::Blocked => Shown::Blocked,
        Word::Error | Word::Done | Word::Idle => match unseen_result(status) {
            Some(Completion::Error) => Shown::Blocked,
            Some(_) => Shown::Done,
            None => Shown::Idle,
        },
        Word::Unknown => return None,
    })
}

/// The `status` event payload and agent row of `status`.
pub fn view(status: &AgentStatus) -> StatusView {
    let harness = status.app.as_deref().and_then(Harness::from_app);
    StatusView {
        status: AgentStatus {
            harness: harness.map(|h| h.key().to_owned()),
            asked_first: false,
            ..status.clone()
        },
        state: shown(status),
        error: unseen_result(status) == Some(Completion::Error),
        seen: !unseen(status),
    }
}

/// The tab `view` shows in its window, focused or not: the one a held "unread" mark waits to be left.
pub fn on_screen(view: &AppView) -> Option<&TerminalId> {
    view.visible_terminal.as_ref().filter(|_| view.visible)
}

/// Whether `view` shows `terminal` in a focused window (D39 "seen").
pub fn watched(view: &AppView, terminal: &TerminalId) -> bool {
    view.focused && on_screen(view) == Some(terminal)
}

/// `msg` without bidi controls, zero-width and other invisible characters or control characters, cut to at most
/// [`MSG_MAX`] bytes on a character boundary.
pub fn sanitize(msg: &str) -> String {
    let mut clean: String = msg
        .chars()
        .filter(|&c| !(c.is_control() || hidden(c) || joiner(c)))
        .collect();
    clean.truncate(clean.floor_char_boundary(MSG_MAX));
    clean
}

#[cfg(test)]
mod tests;
