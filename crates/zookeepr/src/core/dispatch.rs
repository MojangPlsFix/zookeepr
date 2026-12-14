//! Stream-0 dispatch (PLAN §Handshake, §Requests): one connection's handshake state, the method table and the
//! decision for every decoded client message. Pure: the IO shell (`ipc::conn`) decodes frames, calls
//! [`on_msg`] under the client registry lock, and performs the returned [`Action`].
//!
//! The handlers: the management envelope (`core.status`, `core.stop`, `core.restart`), the wire `status`
//! request, `events.subscribe` and, with the virtual test clock only, `test.clock`. Feature methods join the
//! table as their modules land.

use serde::Serialize;
use serde_json::Value;
use zookeepr_proto::error::{Busy, ErrorBody, ErrorCode};
use zookeepr_proto::handshake::{Caller, ConnState, Handshake, HelloDecision, Role};
use zookeepr_proto::mgmt::{
    CORE_RESTART, CORE_STATUS, CORE_STOP, CoreRestartParams, CoreRestartResult, CoreStatusParams, CoreStopParams,
    CoreStopResult,
};
use zookeepr_proto::msg::{
    BadMessage, ClientMsg, Reply, Request, Response, STATUS, StatusCaller, StatusResult, decode_client_msg,
};

use crate::core::info::{DaemonInfo, Live};

/// `events.subscribe` → [`Snapshot`]; events follow on the connection.
pub const EVENTS_SUBSCRIBE: &str = "events.subscribe";

/// `test.clock {advance_ms}` → `{now_ms}`: advances the virtual clock (`test-hooks` builds with
/// `ZOOKEEPR_TEST_CLOCK=virtual` only; otherwise an unknown method). Answered after every timer due by the new
/// time has fired.
pub const TEST_CLOCK: &str = "test.clock";

/// `test.clock` params.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct TestClockParams {
    pub advance_ms: u64,
}

/// `test.clock` result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TestClockResult {
    pub now_ms: u64,
}

/// Deepest JSON nesting a client message may have. Decoding recurses per level, and client threads run on
/// 128 KiB stacks (PLAN §Threading model); protocol messages nest only a few levels.
pub const MAX_JSON_DEPTH: usize = 32;

/// Whether `json` nests at most `max` arrays/objects deep. A linear scan that skips string contents (`"` and
/// `\` never occur inside a multi-byte UTF-8 sequence); malformed input is left to the decoder.
pub fn within_depth(json: &[u8], max: usize) -> bool {
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    for &byte in json {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                if depth > max {
                    return false;
                }
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    true
}

/// Decodes a client `MSG` payload, refusing nesting deeper than [`MAX_JSON_DEPTH`] before any recursion.
pub fn decode(payload: &[u8]) -> Result<ClientMsg, BadMessage> {
    if !within_depth(payload, MAX_JSON_DEPTH) {
        return Err(BadMessage {
            id: None,
            error: ErrorBody::bad_request(format!("message nests deeper than {MAX_JSON_DEPTH} levels")),
        });
    }
    decode_client_msg(payload)
}

/// A method the daemon handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    CoreStatus,
    CoreStop,
    CoreRestart,
    Status,
    EventsSubscribe,
    TestClock,
}

/// The handler table: wire name → method.
pub const METHODS: [(&str, Method); 6] = [
    (CORE_STATUS, Method::CoreStatus),
    (CORE_STOP, Method::CoreStop),
    (CORE_RESTART, Method::CoreRestart),
    (STATUS, Method::Status),
    (EVENTS_SUBSCRIBE, Method::EventsSubscribe),
    (TEST_CLOCK, Method::TestClock),
];

impl Method {
    pub fn route(name: &str) -> Option<Method> {
        METHODS
            .iter()
            .find(|(wire, _)| *wire == name)
            .map(|&(_, method)| method)
    }
}

/// Why the daemon ends (PLAN §Autostart 5); see `core::lifecycle` for what each does to the records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopKind {
    /// `core.stop`: terminals become `Stopped{user}`.
    Stop,
    /// `core.restart` (also an accepted `if_idle`): terminals become `Lost` and are resumed by the next daemon.
    Restart,
    /// SIGTERM: a planned resumable shutdown, like a restart; not `core.stop`.
    Signal,
    /// 60 s idle: nothing is live.
    Idle,
}

/// One connection's dispatch state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conn {
    state: ConnState,
    caller: Option<Caller>,
}

impl Conn {
    /// The role of an accepted `hello`.
    pub fn role(&self) -> Option<Role> {
        self.state.role()
    }

    pub fn state(&self) -> ConnState {
        self.state
    }
}

/// What a message is decided against.
#[derive(Clone, Copy, Debug)]
pub struct Ctx<'a> {
    pub info: &'a DaemonInfo,
    pub live: Live,
    /// Admission is closed: the daemon is stopping.
    pub draining: bool,
    /// The virtual test clock is active, so `test.clock` is served.
    pub test_clock: bool,
}

/// A message for the client.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Outbound {
    Handshake(Handshake),
    Response(Response),
}

/// What the IO shell does with a decided message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Send(Outbound),
    /// Register the connection for events and answer request `id` with [`snapshot`] at the registry's current
    /// `seq`, atomically, so every later event has a greater `seq`.
    Subscribe {
        id: u64,
    },
    /// Send `reply`, then drain and exit.
    Stop {
        reply: Response,
        kind: StopKind,
    },
    /// Advance the virtual clock by `ms`, wait for the timers due by then, and answer request `id` with
    /// [`clock_reply`].
    AdvanceClock {
        id: u64,
        ms: u64,
    },
    /// A protocol error: close this connection only.
    Close(String),
}

/// `events.subscribe` result: `{seq, projects, worktrees, terminals, agents, usage, core}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub seq: u64,
    pub projects: Vec<Value>,
    pub worktrees: Vec<Value>,
    pub terminals: Vec<Value>,
    pub agents: Vec<Value>,
    pub usage: Vec<Value>,
    pub core: zookeepr_proto::msg::CoreEvent,
}

/// Decides one decoded client message.
pub fn on_msg(conn: &mut Conn, msg: Result<ClientMsg, BadMessage>, ctx: &Ctx<'_>) -> Action {
    match msg {
        Ok(ClientMsg::Hello(hello)) => match conn.state.on_hello(ctx.info.proto, &hello, ctx.live.keeper_connected) {
            Ok(HelloDecision::Welcome(_)) => {
                conn.caller = hello.caller;
                let welcome = ctx.info.welcome(ctx.live);
                Action::Send(Outbound::Handshake(Handshake::Welcome(Box::new(welcome))))
            }
            Ok(HelloDecision::Refuse(code)) => Action::Send(Outbound::Handshake(Handshake::Refused(
                ctx.info.refused(code, ctx.live),
            ))),
            Err(err) => Action::Close(err.message),
        },
        Ok(ClientMsg::Request(req)) => on_request(conn, &req, ctx),
        Err(BadMessage { id: Some(id), error }) => send(id, Err(error)),
        Err(BadMessage { id: None, error }) => Action::Close(error.message),
    }
}

fn on_request(conn: &Conn, req: &Request, ctx: &Ctx<'_>) -> Action {
    if let Err(err) = conn.state.admit(&req.m) {
        return send(req.id, Err(err));
    }
    if ctx.draining {
        return send(
            req.id,
            Err(ErrorBody::new(ErrorCode::Busy, "the core is shutting down")),
        );
    }
    let Some(method) = Method::route(&req.m).filter(|m| *m != Method::TestClock || ctx.test_clock) else {
        return send(req.id, Err(ErrorBody::bad_request(format!("unknown method {}", req.m))));
    };
    let live = ctx.live;
    match method {
        Method::CoreStatus => send(
            req.id,
            req.params::<CoreStatusParams>()
                .and_then(|_| to_value(&ctx.info.core_status(live))),
        ),
        // `status` and `events.subscribe` take no params; unknown ones are ignored (additive protocol).
        Method::Status => send(
            req.id,
            to_value(&StatusResult {
                core: ctx.info.core_status(live),
                caller: StatusCaller {
                    terminal: conn.caller.as_ref().and_then(|c| c.terminal.clone()),
                    worktree: None,
                    project: None,
                },
                app: None,
                ops: Vec::new(),
            }),
        ),
        Method::EventsSubscribe => Action::Subscribe { id: req.id },
        Method::TestClock => match req.params::<TestClockParams>() {
            Ok(params) => Action::AdvanceClock {
                id: req.id,
                ms: params.advance_ms,
            },
            Err(err) => send(req.id, Err(err)),
        },
        Method::CoreStop => match req.params::<CoreStopParams>().and_then(|_| {
            to_value(&CoreStopResult {
                stopped: true,
                terminals: live.live_terminals,
            })
        }) {
            Ok(ok) => stop(req.id, ok, StopKind::Stop),
            Err(err) => send(req.id, Err(err)),
        },
        Method::CoreRestart => match restart(req, live) {
            Ok(ok) => stop(req.id, ok, StopKind::Restart),
            Err(err) => send(req.id, Err(err)),
        },
    }
}

fn restart(req: &Request, live: Live) -> Result<Value, ErrorBody> {
    let params = req.params::<CoreRestartParams>()?;
    if params.if_idle && (live.live_terminals > 0 || live.pending > 0) {
        let mut err = ErrorBody::new(ErrorCode::Busy, "the core has live terminals or pending work");
        err.busy = Some(Busy {
            live_terminals: live.live_terminals,
            pending: live.pending,
        });
        return Err(err);
    }
    to_value(&CoreRestartResult {
        restarted: true,
        terminals: live.live_terminals,
    })
}

/// The `test.clock` answer for request `id` once the clock reads `now_ms`.
pub fn clock_reply(id: u64, now_ms: u64) -> Response {
    response(id, to_value(&TestClockResult { now_ms }))
}

/// The `events.subscribe` answer for request `id` at registry `seq`.
pub fn snapshot(id: u64, seq: u64, info: &DaemonInfo) -> Response {
    let snapshot = Snapshot {
        seq,
        projects: Vec::new(),
        worktrees: Vec::new(),
        terminals: Vec::new(),
        agents: Vec::new(),
        usage: Vec::new(),
        core: info.core_event(),
    };
    response(id, to_value(&snapshot))
}

fn to_value<T: Serialize>(value: &T) -> Result<Value, ErrorBody> {
    serde_json::to_value(value).map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))
}

fn response(id: u64, result: Result<Value, ErrorBody>) -> Response {
    Response {
        id,
        reply: match result {
            Ok(ok) => Reply::Ok(ok),
            Err(err) => Reply::Err(err),
        },
    }
}

fn send(id: u64, result: Result<Value, ErrorBody>) -> Action {
    Action::Send(Outbound::Response(response(id, result)))
}

fn stop(id: u64, ok: Value, kind: StopKind) -> Action {
    Action::Stop {
        reply: response(id, Ok(ok)),
        kind,
    }
}

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;
