//! The plain answers [`super::on_msg`]'s callers build once an action is performed: `test.clock`, the empty `{}`,
//! `core.settings` / `display.set`, `app.activate`, `notify` and the `events.subscribe` snapshot.

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::ActivateResult;
use zookeepr_proto::msg::Response;
use zookeepr_proto::notify::NotifyResult;

use super::{DaemonInfo, Live, Snapshot, TestClockResult, response, to_value};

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

/// The `events.subscribe` answer for request `id` at registry `seq`, with the `live` state, the terminals
/// waiting to be resumed of that moment and the cached `usage` readings.
pub fn snapshot(
    id: u64,
    seq: u64,
    info: &DaemonInfo,
    live: Live,
    resuming: &[TerminalId],
    usage: Vec<Value>,
) -> Response {
    let snapshot = Snapshot {
        seq,
        projects: Vec::new(),
        worktrees: Vec::new(),
        terminals: Vec::new(),
        agents: Vec::new(),
        usage,
        core: info.core_event(live, resuming),
    };
    response(id, to_value(&snapshot))
}
