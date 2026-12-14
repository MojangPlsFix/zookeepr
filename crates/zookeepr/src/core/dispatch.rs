//! Stream-0 dispatch (PLAN §Handshake, §Requests): one connection's handshake state, the method table and the
//! decision for every decoded client message. Pure: the IO shell (`ipc::conn`) decodes frames, calls
//! [`on_msg`] under the client registry lock, and performs the returned [`Action`].
//!
//! The handlers: the management envelope (`core.status`, `core.stop`, `core.restart`), the wire `status`
//! request, `events.subscribe`, the app's `core.settings`, `display.set`, `app.view` and `app.activate` (D9) and,
//! with the virtual test clock only, `test.clock`; the terminal methods
//! (`terminal.new|list|read|kill|close|attach|update`, M1.T9, M1.D7) are decoded here and performed by the terminal
//! registry; the project methods
//! (`project.add|list|remove|update`, M1.D11) are decoded here and performed by the workspace model. Feature
//! methods join the table as their modules land.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use zookeepr_proto::error::{Busy, ErrorBody, ErrorCode};
use zookeepr_proto::handshake::{Caller, ConnState, Handshake, HelloDecision, Role};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::mgmt::{
    CORE_RESTART, CORE_STATUS, CORE_STOP, CoreRestartParams, CoreRestartResult, CoreStatusParams, CoreStopParams,
    CoreStopResult,
};
use zookeepr_proto::model::Creator;
use zookeepr_proto::msg::{
    APP_ACTIVATE, APP_VIEW, Activate, ActivateResult, AppView, BadMessage, CORE_SETTINGS, ClientMsg, DISPLAY_SET,
    Display, Reply, Request, Response, STATUS, Settings, StatusCaller, StatusResult, TERMINAL_ATTACH, TERMINAL_CLOSE,
    TERMINAL_KILL, TERMINAL_LIST, TERMINAL_NEW, TERMINAL_READ, TerminalAttach, TerminalNew, TerminalRead,
    TerminalTarget, decode_client_msg,
};

use crate::core::app::{self, AppConn};
use crate::core::info::{DaemonInfo, Live};
use crate::core::settings::Push;

/// `events.subscribe` → [`Snapshot`]; events follow on the connection.
pub const EVENTS_SUBSCRIBE: &str = "events.subscribe";

/// `test.clock {advance_ms}` → `{now_ms}`: advances the virtual clock (`test-hooks` builds with
/// `ZOOKEEPR_TEST_CLOCK=virtual` only; otherwise an unknown method). Answered after every timer due by the new
/// time has fired. Absent from other builds, so the name never reaches a release binary (`just no-test-hooks`).
#[cfg(feature = "test-hooks")]
pub const TEST_CLOCK: &str = "test.clock";

/// `project.add` [`ProjectAdd`] → the project view plus `focused`.
pub const PROJECT_ADD: &str = "project.add";
/// `project.list {}` → `[ProjectView]` in user order.
pub const PROJECT_LIST: &str = "project.list";
/// `project.remove` [`ProjectRemove`] → [`ProjectRemoved`]; forgets only, nothing on disk changes.
pub const PROJECT_REMOVE: &str = "project.remove";
/// `project.update` [`ProjectUpdate`] → `{}`: moves the project in the user order.
pub const PROJECT_UPDATE: &str = "project.update";

/// `terminal.update` [`TerminalUpdate`] → `{}`: moves and/or renames a tab; both persist (debounced).
pub const TERMINAL_UPDATE: &str = "terminal.update";

/// `terminal.update` params: `order` is the tab's new index among its worktree's tabs (clamped); `title` is the
/// user's name for the tab, and an empty one clears it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct TerminalUpdate {
    pub id: TerminalId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// `project.add` params. Without `folder` the path must be a git repository (M2); M1 refuses it `not_a_repo`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ProjectAdd {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub folder: bool,
    #[serde(default)]
    pub focus: bool,
}

/// `project.remove` params: `id` is a project id or name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ProjectRemove {
    pub id: String,
    /// Remove even with working agents (the `busy` guard arrives with agent states, M3).
    #[serde(default)]
    pub force: bool,
}

/// `project.remove` result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ProjectRemoved {
    pub removed: bool,
    pub terminals_closed: Vec<zookeepr_proto::ids::TerminalId>,
}

/// `project.update` params: `id` is a project id or name; `order` is the new (clamped) position.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct ProjectUpdate {
    pub id: String,
    pub order: u32,
}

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
    CoreSettings,
    DisplaySet,
    AppView,
    AppActivate,
    TestClock,
    TerminalNew,
    TerminalList,
    TerminalRead,
    TerminalKill,
    TerminalClose,
    TerminalAttach,
    TerminalUpdate,
    ProjectAdd,
    ProjectList,
    ProjectRemove,
    ProjectUpdate,
}

/// The handler table: wire name → method. `test.clock` joins it in `test-hooks` builds only ([`Method::route`]).
pub const METHODS: [(&str, Method); 20] = [
    (CORE_STATUS, Method::CoreStatus),
    (CORE_STOP, Method::CoreStop),
    (CORE_RESTART, Method::CoreRestart),
    (STATUS, Method::Status),
    (EVENTS_SUBSCRIBE, Method::EventsSubscribe),
    (CORE_SETTINGS, Method::CoreSettings),
    (DISPLAY_SET, Method::DisplaySet),
    (APP_VIEW, Method::AppView),
    (APP_ACTIVATE, Method::AppActivate),
    (TERMINAL_NEW, Method::TerminalNew),
    (TERMINAL_LIST, Method::TerminalList),
    (TERMINAL_READ, Method::TerminalRead),
    (TERMINAL_KILL, Method::TerminalKill),
    (TERMINAL_CLOSE, Method::TerminalClose),
    (TERMINAL_ATTACH, Method::TerminalAttach),
    (TERMINAL_UPDATE, Method::TerminalUpdate),
    (PROJECT_ADD, Method::ProjectAdd),
    (PROJECT_LIST, Method::ProjectList),
    (PROJECT_REMOVE, Method::ProjectRemove),
    (PROJECT_UPDATE, Method::ProjectUpdate),
];

/// Wire methods that exist only in `test-hooks` builds (never in a release binary, `just no-test-hooks`).
#[cfg(feature = "test-hooks")]
fn test_hook_route(name: &str) -> Option<Method> {
    (name == TEST_CLOCK).then_some(Method::TestClock)
}

impl Method {
    pub fn route(name: &str) -> Option<Method> {
        #[cfg(feature = "test-hooks")]
        if let Some(method) = test_hook_route(name) {
            return Some(method);
        }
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

    /// Who the terminals this connection creates are recorded as created by: the app, or a CLI (with the
    /// terminal it runs in, from its `hello`).
    pub fn creator(&self) -> Creator {
        match self.role() {
            Some(Role::App) => Creator::App,
            _ => Creator::Cli {
                caller: self.caller.as_ref().and_then(|c| c.terminal.clone()),
            },
        }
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
    /// The current app connection ([`app::current`]), if an app is attached.
    pub app: Option<AppConn<'a>>,
}

/// A message for the client.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Outbound {
    Handshake(Handshake),
    Response(Response),
}

/// A decoded `terminal.*` request for the terminal registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermOp {
    New { params: TerminalNew, by: Creator },
    List,
    Read(TerminalRead),
    Kill(TerminalTarget),
    Close(TerminalTarget),
    Attach(TerminalAttach),
    Update(TerminalUpdate),
}

/// A decoded `project.*` request for the workspace model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectOp {
    Add(ProjectAdd),
    List,
    Remove(ProjectRemove),
    Update(ProjectUpdate),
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
    /// Apply the push (persisting a change to `core.json`), then answer request `id` with [`prefs_reply`].
    Prefs {
        id: u64,
        push: Push,
    },
    /// Keep `view` as this connection's `app.view` and answer request `id` with [`done`].
    View {
        id: u64,
        view: AppView,
    },
    /// Route an `app.activate` event to the attached app ([`app::target`]) and answer request `id` with
    /// [`activate_reply`].
    Activate {
        id: u64,
        target: Activate,
    },
    /// Perform `op` on the terminal registry and answer request `id` with its [`result`] (`terminal.attach`:
    /// the answer goes out before the stream's first frame).
    Terminal {
        id: u64,
        op: TermOp,
    },
    /// Perform `op` on the workspace model, broadcast its events, and answer request `id` with its [`result`].
    Project {
        id: u64,
        op: ProjectOp,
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
                app: app::status(ctx.app.as_ref()),
                ops: Vec::new(),
            }),
        ),
        Method::EventsSubscribe => Action::Subscribe { id: req.id },
        Method::CoreSettings => match req.params::<Settings>() {
            Ok(settings) => Action::Prefs {
                id: req.id,
                push: Push::Settings(Box::new(settings)),
            },
            Err(err) => send(req.id, Err(err)),
        },
        Method::DisplaySet => match req.params::<Display>() {
            Ok(display) => Action::Prefs {
                id: req.id,
                push: Push::Display(Box::new(display)),
            },
            Err(err) => send(req.id, Err(err)),
        },
        Method::AppView if !app::may_view(conn.role()) => send(
            req.id,
            Err(ErrorBody::bad_request("app.view is accepted only on an app connection")),
        ),
        Method::AppView => match req.params::<AppView>() {
            Ok(view) => Action::View { id: req.id, view },
            Err(err) => send(req.id, Err(err)),
        },
        Method::AppActivate => match req.params::<Activate>() {
            Ok(target) => Action::Activate { id: req.id, target },
            Err(err) => send(req.id, Err(err)),
        },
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
        Method::TerminalNew => {
            let by = conn.creator();
            match req.params::<TerminalNew>() {
                Ok(params) => Action::Terminal {
                    id: req.id,
                    op: TermOp::New { params, by },
                },
                Err(err) => send(req.id, Err(err)),
            }
        }
        Method::TerminalList => Action::Terminal {
            id: req.id,
            op: TermOp::List,
        },
        Method::TerminalRead => terminal(req, TermOp::Read),
        Method::TerminalKill => terminal(req, TermOp::Kill),
        Method::TerminalClose => terminal(req, TermOp::Close),
        Method::TerminalAttach => terminal(req, TermOp::Attach),
        Method::TerminalUpdate => terminal(req, TermOp::Update),
        Method::ProjectAdd => project(req, ProjectOp::Add),
        Method::ProjectList => Action::Project {
            id: req.id,
            op: ProjectOp::List,
        },
        Method::ProjectRemove => project(req, ProjectOp::Remove),
        Method::ProjectUpdate => project(req, ProjectOp::Update),
    }
}

/// A `terminal.*` request whose params decode as `P`.
fn terminal<P: DeserializeOwned>(req: &Request, op: fn(P) -> TermOp) -> Action {
    match req.params::<P>() {
        Ok(params) => Action::Terminal {
            id: req.id,
            op: op(params),
        },
        Err(err) => send(req.id, Err(err)),
    }
}

fn project<P: DeserializeOwned>(req: &Request, op: fn(P) -> ProjectOp) -> Action {
    match req.params::<P>() {
        Ok(params) => Action::Project {
            id: req.id,
            op: op(params),
        },
        Err(err) => send(req.id, Err(err)),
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

/// The answer to request `id` from a performed operation's result.
pub fn result<T: Serialize>(id: u64, result: Result<T, ErrorBody>) -> Response {
    response(id, result.and_then(|ok| to_value(&ok)))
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
