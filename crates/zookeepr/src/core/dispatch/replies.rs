//! The plain answers [`super::on_msg`]'s callers build once an action is performed: `test.clock`, the empty `{}`,
//! `core.settings` / `display.set`, `app.activate`, `notify`, the `events.subscribe` snapshot and the worktree rows.

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{TermKind, TerminalRec, Worktree};
use zookeepr_proto::msg::ActivateResult;
use zookeepr_proto::msg::Response;
use zookeepr_proto::notify::NotifyResult;

use super::{DaemonInfo, Live, Snapshot, response, to_value};
use crate::core::info::Waiting;

/// `test.clock` params.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct TestClockParams {
    pub advance_ms: u64,
}

/// `test.clock` result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TestClockResult {
    pub now_ms: u64,
}

/// The `test.clock` answer for request `id` once the clock reads `now_ms`.
pub fn clock_reply(id: u64, now_ms: u64) -> Response {
    response(id, to_value(&TestClockResult { now_ms }))
}

/// The empty `ok` (`{}`) of a request that returns nothing.
pub fn done(id: u64) -> Response {
    response(id, Ok(Value::Object(serde_json::Map::new())))
}

/// The answer to a `core.settings` / `display.set` once applied: `{}`, or `internal` when `core.json` could not
/// be written (the values still apply to this run).
pub fn prefs_reply(id: u64, persisted: Result<(), String>) -> Response {
    match persisted {
        Ok(()) => done(id),
        Err(message) => response(id, Err(ErrorBody::new(ErrorCode::Internal, message))),
    }
}

/// The `app.activate` answer: whether the attached app was sent the event.
pub fn activate_reply(id: u64, shown: bool) -> Response {
    response(id, to_value(&ActivateResult { shown }))
}

/// The `notify` answer: whether the attached app was sent the event.
pub fn notify_reply(id: u64, shown: bool) -> Response {
    response(id, to_value(&NotifyResult { shown }))
}

/// A `worktree.current` answer: as one row of [`aged`].
pub fn aged_one(worktree: &Worktree, terminals: &[TerminalRec], now_ms: u64) -> Value {
    let mut rows = aged(std::slice::from_ref(worktree), terminals, now_ms);
    rows.as_array_mut().and_then(Vec::pop).unwrap_or(Value::Null)
}

/// `{id, kind, harness?}` of a terminal in a worktree row.
fn terminal_row(t: &TerminalRec) -> Value {
    match &t.kind {
        TermKind::Shell => serde_json::json!({"id": t.id, "kind": "shell"}),
        TermKind::Command { .. } => serde_json::json!({"id": t.id, "kind": "command"}),
        TermKind::Agent { harness, .. } => serde_json::json!({"id": t.id, "kind": "agent", "harness": harness}),
        TermKind::Unknown => serde_json::json!({"id": t.id, "kind": "unknown"}),
    }
}

/// A `worktree.list` answer: each status also carries its `age_ms` at `now_ms`, and each row the `terminals` of
/// that worktree (PLAN §Command table).
pub fn aged(list: &[Worktree], terminals: &[TerminalRec], now_ms: u64) -> Value {
    let mut value = serde_json::to_value(list).unwrap_or(Value::Null);
    if let Some(rows) = value.as_array_mut() {
        for (row, worktree) in rows.iter_mut().zip(list) {
            if let Some(status) = &worktree.status {
                row["status"]["age_ms"] = now_ms.saturating_sub(status.checked_at_ms).into();
            }
            let inside: Vec<Value> = terminals
                .iter()
                .filter(|t| t.worktree == worktree.path)
                .map(terminal_row)
                .collect();
            row["terminals"] = Value::Array(inside);
        }
    }
    value
}

/// The `events.subscribe` answer for request `id` at registry `seq`, with the `live` state, the sessions
/// `waiting` to come back at that moment and the cached `usage` readings.
pub fn snapshot(id: u64, seq: u64, info: &DaemonInfo, live: Live, waiting: &Waiting, usage: Vec<Value>) -> Response {
    let snapshot = Snapshot {
        seq,
        projects: Vec::new(),
        worktrees: Vec::new(),
        terminals: Vec::new(),
        agents: Vec::new(),
        usage,
        core: info.core_event(live, waiting),
    };
    response(id, to_value(&snapshot))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zookeepr_proto::ids::TerminalId;
    use zookeepr_proto::model::{Creator, EnvPath, GitStatus, TermState};

    use super::*;

    fn terminal(n: u32, worktree: &str, kind: TermKind) -> TerminalRec {
        TerminalRec {
            input_left: None,
            id: TerminalId::from_u32(n),
            worktree: EnvPath(worktree.to_owned()),
            kind,
            argv: Vec::new(),
            start_cwd: EnvPath(worktree.to_owned()),
            last_cwd: None,
            title_user: None,
            size: (80, 24),
            state: TermState::Running,
            status: Default::default(),
            created_by: Creator::App,
            pid_start: None,
            retry: None,
            session_ambiguous: false,
            quiet: false,
            unread_hold: false,
            typed_agent: None,
            pinned: false,
            pinned_here: false,
            program: None,
            folders: Default::default(),
            style: Default::default(),
        }
    }

    #[test]
    fn a_worktree_row_carries_its_status_age_and_its_terminals() {
        let worktree: Worktree = serde_json::from_value(json!({
            "id": "w_0000000a", "project": "p_00000001", "env": "native", "name": "app", "path": "/w",
            "main": true, "order": 0,
        }))
        .unwrap();
        let worktree = Worktree {
            status: Some(GitStatus {
                checked_at_ms: 1_000,
                ..GitStatus::default()
            }),
            ..worktree
        };
        let agent = TermKind::Agent {
            harness: "claude".to_owned(),
            session_id: "s".into(),
        };
        let command = TermKind::Command { argv: Vec::new() };
        let terminals = [
            terminal(1, "/w", TermKind::Shell),
            terminal(2, "/other", TermKind::Shell),
            terminal(3, "/w", command),
            terminal(4, "/w", agent),
        ];
        let row = aged_one(&worktree, &terminals, 1_500);
        assert_eq!(row["status"]["age_ms"], 500);
        assert_eq!(
            row["terminals"],
            json!([
                {"id": "t_00000001", "kind": "shell"},
                {"id": "t_00000003", "kind": "command"},
                {"id": "t_00000004", "kind": "agent", "harness": "claude"},
            ])
        );
    }
}
