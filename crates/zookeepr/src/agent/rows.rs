//! `agent list` rows (M3.C3, PLAN §Command table): an agent terminal's record, status and session as one row.
//! Pure: the daemon gathers the facts, this decides what a row says and which rows a filter keeps.

use zookeepr_proto::agent::Agent;
use zookeepr_proto::model::Shown;
use zookeepr_proto::msg::TerminalInfo;

/// Where an agent's worktree is in the workspace: the project and worktree ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Home<'a> {
    pub project: &'a str,
    pub worktree: &'a str,
}

/// The row of `info` when it is an agent (it has a harness), with its stored `session_id` (empty until a Codex
/// registration binds one), whether that session is a guess (`session_ambiguous` marks only an agent that has no
/// id) and the workspace `home` of its worktree, if it has one.
pub fn row(info: &TerminalInfo, session_id: &str, ambiguous: bool, home: Option<Home<'_>>) -> Option<Agent> {
    let harness = info.harness.clone()?;
    let (state, app, kind, msg, since_ms, seen) = match &info.status {
        Some(view) => (
            view.state,
            view.status.app.clone(),
            view.status.kind,
            view.status.msg.clone(),
            view.status.since_ms,
            view.seen,
        ),
        None => (None, None, None, None, 0, true),
    };
    Some(Agent {
        terminal: info.id.clone(),
        harness,
        app,
        state,
        kind,
        msg,
        since_ms,
        seen,
        session_id: Some(session_id.to_owned()).filter(|id| !id.is_empty()),
        session_ambiguous: ambiguous && session_id.is_empty(),
        running: info.running,
        project: home.map(|h| h.project.to_owned()),
        worktree: home.map_or_else(|| info.worktree.clone(), |h| h.worktree.to_owned()),
    })
}

/// Whether `agent` shows `state`; with no filter every row stays.
pub fn in_state(agent: &Agent, state: Option<Shown>) -> bool {
    state.is_none_or(|want| agent.state == Some(want))
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
