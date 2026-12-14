//! Stream-0 JSON messages (PLAN §Requests, §Events): request/response/event envelopes, long-operation ids, the
//! wire `status` request and message classification.
//!
//! Request `{"id":7,"m":"terminal.list","p":{}}` → `{"id":7,"ok":…}` | `{"id":7,"err":{code,message,hint?}}` |
//! `{"id":7,"op":"op_…"}` (long-operation progress; the final result follows on the same `id`). Events carry no
//! `id` and a per-connection, strictly increasing `seq`: `{"ev":"input_rejected","seq":12,…}`. Within a `proto`
//! changes are additive: unknown fields are ignored, never rejected.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::ErrorBody;
use crate::handshake::{Hello, Persistence, Refused, Welcome};
use crate::ids::{OpId, ProjectId, TerminalId, WorktreeId};
use crate::mgmt::CoreStatus;

/// The wire `status` request: `{}` → [`StatusResult`]. Distinct from `core.status` and outside the management
/// envelope, so a client of a mismatched `proto` cannot use it.
pub const STATUS: &str = "status";
/// `op.result {op}` → [`OpPoll`]; an expired or unknown op is an `err`.
pub const OP_RESULT: &str = "op.result";

fn empty_params() -> Value {
    Value::Object(Map::new())
}

/// Client → daemon request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    /// Method, e.g. `worktree.create`.
    pub m: String,
    /// Params; `{}` when absent.
    #[serde(default = "empty_params")]
    pub p: Value,
}

impl Request {
    /// The params as `T`, ignoring unknown fields; a mismatch is a `bad_request`.
    pub fn params<T: DeserializeOwned>(&self) -> Result<T, ErrorBody> {
        T::deserialize(&self.p).map_err(|err| ErrorBody::bad_request(format!("{}: {err}", self.m)))
    }
}

/// Daemon → client reply to the request with the same `id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    #[serde(flatten)]
    pub reply: Reply,
}

/// The body of a [`Response`]: exactly one of `ok`, `err` or `op`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ok(Value),
    Err(ErrorBody),
    /// A long operation started; its final `ok`/`err` follows on the same `id`.
    Op(OpId),
}

/// Daemon → client event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Strictly increasing per connection, and greater than the `events.subscribe` snapshot `seq`.
    pub seq: u64,
    #[serde(flatten)]
    pub body: EventBody,
}

/// Event name (`ev`) and data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ev")]
pub enum EventBody {
    /// A full record; never implies focus.
    #[serde(rename = "upsert")]
    Upsert { kind: RecordKind, value: Value },
    #[serde(rename = "remove")]
    Remove { kind: RecordKind, id: String },
    /// An agent status record (OSC 7501 root record, display state, generations).
    #[serde(rename = "status")]
    Status { terminal: TerminalId, status: Value },
    /// Unseen output.
    #[serde(rename = "activity")]
    Activity { terminal: TerminalId },
    #[serde(rename = "notify")]
    Notify(Notify),
    /// Sent only to the current app connection; dropped when none is attached, never queued.
    #[serde(rename = "focus_requested")]
    FocusRequested(FocusRequested),
    /// Native core → attached app: raise and focus the window.
    #[serde(rename = "app.activate")]
    AppActivate(Activate),
    #[serde(rename = "input_rejected")]
    InputRejected(InputRejected),
    #[serde(rename = "op.done")]
    OpDone(OpDone),
    #[serde(rename = "usage.changed")]
    UsageChanged { env: String, readings: Value },
    /// Banner state.
    #[serde(rename = "core")]
    Core(CoreEvent),
    /// An event this build does not know (additive within a `proto`); receivers ignore it. Never sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// The kind of record in `upsert` / `remove`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    Project,
    Worktree,
    Terminal,
}

/// `notify` (OSC 9/777, `zookeepr notify`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notify {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub body: String,
}

/// `focus_requested`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusRequested {
    pub env: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<WorktreeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalId>,
}

/// `app.activate` params and event.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<WorktreeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalId>,
}

/// Why a raw input was refused whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectReason {
    /// The terminal's input queue cannot take the whole input.
    Overflow,
    /// The input is over [`crate::frame::MAX_INPUT`].
    TooLarge,
    /// The terminal's program is not running.
    NotRunning,
}

/// `input_rejected`: an app→daemon `DATA` input refused whole; the PTY received none of its bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputRejected {
    pub terminal: TerminalId,
    pub stream: u32,
    pub bytes: u64,
    pub reason: RejectReason,
}

/// The final result of a long operation: `{"ok":…}` or `{"err":…}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpOutcome {
    Ok(Value),
    Err(ErrorBody),
}

/// An [`OpOutcome`] as an object of its own, the `result` of [`OpPoll::Done`]; unknown keys are ignored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpResult {
    #[serde(flatten)]
    pub outcome: OpOutcome,
}

/// `op.done {op, ok|err}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpDone {
    pub op: OpId,
    #[serde(flatten)]
    pub outcome: OpOutcome,
}

/// `op.result` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpResultParams {
    pub op: OpId,
}

/// A long operation's state: `{"state":"pending"}` or `{"state":"done","result":{"ok"|"err":…}}`. The
/// `op.result` result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum OpPoll {
    Pending,
    Done { result: OpResult },
}

/// One long operation of the last 10 min in [`StatusResult::ops`]: `{op, method, state, result?}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpSummary {
    pub op: OpId,
    pub method: String,
    #[serde(flatten)]
    pub poll: OpPoll,
}

/// `core` event: banner state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreEvent {
    pub safe_mode: bool,
    #[serde(default)]
    pub resuming: Vec<TerminalId>,
    pub persistence: Persistence,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// The caller resolved from the handshake.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusCaller {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<WorktreeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
}

/// The attached app's `app.view`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_terminal: Option<TerminalId>,
    pub focused: bool,
}

/// The wire `status` result, which is the CLI `status` shape: `{core, caller, app?, ops}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusResult {
    /// The `core.status` result.
    pub core: CoreStatus,
    #[serde(default)]
    pub caller: StatusCaller,
    /// Absent when no app is attached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppStatus>,
    #[serde(default)]
    pub ops: Vec<OpSummary>,
}

/// A message on stream 0 sent by a client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientMsg {
    Hello(Hello),
    Request(Request),
}

/// A message on stream 0 sent by the daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaemonMsg {
    Welcome(Box<Welcome>),
    Refused(Refused),
    Response(Response),
    Event(Event),
}

/// A `MSG` payload that is not a valid message. The daemon answers it with `err` (`bad_request`) on `id` when
/// the payload had a numeric `id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadMessage {
    pub id: Option<u64>,
    pub error: ErrorBody,
}

fn bad(id: Option<u64>, err: impl std::fmt::Display) -> BadMessage {
    BadMessage {
        id,
        error: ErrorBody::bad_request(err.to_string()),
    }
}

fn parse_object(bytes: &[u8]) -> Result<Map<String, Value>, BadMessage> {
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(obj)) => Ok(obj),
        Ok(_) => Err(bad(None, "a message must be a JSON object")),
        Err(err) => Err(bad(None, err)),
    }
}

fn take<T: DeserializeOwned>(value: Value, id: Option<u64>) -> Result<T, BadMessage> {
    T::deserialize(value).map_err(|err| bad(id, err))
}

/// Classifies a client's `MSG` payload: `{"hello":…}` or a request.
pub fn decode_client_msg(bytes: &[u8]) -> Result<ClientMsg, BadMessage> {
    let mut obj = parse_object(bytes)?;
    if let Some(hello) = obj.remove("hello") {
        return take(hello, None).map(ClientMsg::Hello);
    }
    let id = obj.get("id").and_then(Value::as_u64);
    take(Value::Object(obj), id).map(ClientMsg::Request)
}

/// Classifies the daemon's `MSG` payload: `{"welcome":…}`, `{"refused":…}`, an event (`ev`) or a response.
pub fn decode_daemon_msg(bytes: &[u8]) -> Result<DaemonMsg, BadMessage> {
    let mut obj = parse_object(bytes)?;
    if let Some(welcome) = obj.remove("welcome") {
        return take(welcome, None).map(|w| DaemonMsg::Welcome(Box::new(w)));
    }
    if let Some(refused) = obj.remove("refused") {
        return take(refused, None).map(DaemonMsg::Refused);
    }
    if obj.contains_key("ev") {
        return take(Value::Object(obj), None).map(DaemonMsg::Event);
    }
    let id = obj.get("id").and_then(Value::as_u64);
    take(Value::Object(obj), id).map(DaemonMsg::Response)
}
