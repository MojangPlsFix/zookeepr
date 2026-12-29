//! Stream-0 dispatch (PLAN §Handshake, §Requests): one connection's handshake state, the method table and the
//! decision for every decoded client message. Pure: the IO shell (`ipc::conn`) decodes frames, calls
//! [`on_msg`] under the client registry lock, and performs the returned [`Action`].
//!
//! The handlers: the management envelope (`core.status`, `core.stop`, `core.restart`), the wire `status`
//! request, `events.subscribe`, the app's `core.settings`, `display.set`, `app.view` and `app.activate` (D9) and,
//! with the virtual test clock only, `test.clock`; the terminal methods
//! (`terminal.new|list|read|kill|close|attach|update|send|put_file|put_part`, M1.T9, M1.D7, M3.C2) are decoded here and
//! performed by the terminal registry; the project methods
//! (`project.add|list|remove|update`, M1.D11), worktree methods (`worktree.list|update|current`, M2.D1, M2.C1) and
//! the metadata methods (`project.rename`, `worktree.rename|move`, `group.create|rename|remove`, M2.P8) are decoded
//! here and performed by the workspace model; `worktree.branches` (M2.P9) is answered by the git service. The long
//! operations `worktree.create`, `worktree.remove` (M2.P1, P6) and `agent.update` are decoded into a [`LongOp`] the IO shell runs
//! off the connection, and `op.result` reads their state. The wire `status` and `notify` (M3.C1) are completed and
//! routed by the IO shell, as are `files.*` and `changes.*` ([`FilesOp`]). Feature methods join the table as their modules land.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use zookeepr_proto::agent::{
    AGENT_LIST, AGENT_MARK_UNREAD, AGENT_OUTPUT, AGENT_REPORT_SESSION, AGENT_RESTART, AGENT_SEND, AGENT_SPAWN,
    AGENT_WAIT, AgentList, AgentSpawn, AgentWait, SessionReport,
};
use zookeepr_proto::app_ask::{APP_ANSWER, APP_ASK};
use zookeepr_proto::clone::{PROJECT_CLONE, PROJECT_CLONE_CANCEL, PROJECT_CLONE_PLAN};
use zookeepr_proto::closed::{TERMINAL_CLOSED, TERMINAL_REOPEN};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::errors::{ERRORS_APP, ERRORS_CLEAR, ERRORS_LIST};
use zookeepr_proto::files::{
    CHANGES_BASES, CHANGES_DIFF, CHANGES_FILE, CHANGES_LIST, CHANGES_STAGE, FILES_FIND, FILES_LIST, FILES_PART,
    FILES_READ,
};
use zookeepr_proto::handshake::{Caller, ConnState, Handshake, HelloDecision, Role};
use zookeepr_proto::linger::CORE_LINGER;
use zookeepr_proto::mgmt::{CORE_RESTART, CORE_STATUS, CORE_STOP, CoreStatusParams};
use zookeepr_proto::model::Creator;
use zookeepr_proto::msg::{
    APP_ACTIVATE, APP_VIEW, Activate, AppView, BadMessage, CORE_RESUME_ALL, CORE_SETTINGS, ClientMsg, DISPLAY_SET,
    Display, EVENTS_SUBSCRIBE, OP_RESULT, OpResultParams, Reply, Request, Response, STATUS, Settings, StatusCaller,
    StatusResult, TERMINAL_ATTACH, TERMINAL_CLOSE, TERMINAL_KILL, TERMINAL_LIST, TERMINAL_NEW, TERMINAL_READ,
    TERMINAL_RESUME, decode_client_msg,
};
use zookeepr_proto::notes;
use zookeepr_proto::notify::{NOTIFY, Notify};
use zookeepr_proto::picture::TERMINAL_PICTURE;
use zookeepr_proto::setup::{SETUP_ANSWER, SETUP_INSTALL, SETUP_REMOVE, SETUP_STATUS};
use zookeepr_proto::skill::{SKILL_INSTALL, SKILL_REMOVE, SKILL_STATUS};
use zookeepr_proto::terminal::{
    TERMINAL_DETACHED, TERMINAL_LINE_EMPTY, TERMINAL_PUT_FILE, TERMINAL_PUT_PART, TERMINAL_SEND, TERMINAL_SEND_KEY,
    TERMINAL_UPDATE, TERMINAL_WAIT, TerminalNewAt, TerminalScope,
};
use zookeepr_proto::update::{AGENT_SESSION_UPDATE, AGENT_UPDATE, AGENT_VERSIONS, SessionUpdateOp, VersionsParams};
use zookeepr_proto::usage::{USAGE_CLAUDE_STATUSLINE, USAGE_REFRESH, USAGE_SHOW};
use zookeepr_proto::workspace::{
    FS_COMPLETE, FsComplete, GROUP_CREATE, GROUP_REMOVE, GROUP_RENAME, PROJECT_ADD, PROJECT_LIST, PROJECT_REMOVE,
    PROJECT_RENAME, PROJECT_UPDATE, WORKTREE_CURRENT, WORKTREE_HIDE, WORKTREE_LIST, WORKTREE_MOVE, WORKTREE_RENAME,
    WORKTREE_UPDATE,
};
use zookeepr_proto::worktree::{WORKTREE_BRANCHES, WORKTREE_CREATE, WORKTREE_REMOVE};

use crate::agent::harness::Harness;
use crate::core::app::{self, AppConn};
use crate::core::info::{DaemonInfo, Live};
use crate::core::settings::Push;
use crate::skill::Op as SkillOp;

/// `test.clock {advance_ms}` → `{now_ms}`: advances the virtual clock (`test-hooks` builds with
/// `ZOOKEEPR_TEST_CLOCK=virtual` only; otherwise an unknown method). Answered after every timer due by the new
/// time has fired. Absent from other builds, so the name never reaches a release binary (`just no-test-hooks`).
#[cfg(feature = "test-hooks")]
pub const TEST_CLOCK: &str = "test.clock";

mod admission;
mod ask;
mod errors;
mod files;
mod known;
mod long;
mod replies;
mod report;
mod setup;
mod stop;
mod term_op;
mod usage;
mod workspace;
pub use admission::Admission;
pub use ask::AskOp;
pub use errors::ErrorsOp;
pub use files::{FilesOp, NoteOp};
pub use long::LongOp;
pub use replies::*;
pub use setup::SetupOp;
pub use stop::StopKind;
pub use term_op::TermOp;
pub use usage::UsageOp;
pub use workspace::ProjectOp;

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
    AppAsk,
    AppAnswer,
    TestClock,
    TestRelease,
    TerminalNew,
    TerminalList,
    TerminalRead,
    TerminalDetached,
    TerminalKill,
    TerminalClose,
    TerminalClosed,
    TerminalReopen,
    TerminalAttach,
    TerminalUpdate,
    TerminalSend,
    TerminalSendKey,
    TerminalLineEmpty,
    TerminalWait,
    TerminalPutFile,
    TerminalPutPart,
    TerminalPicture,
    ProjectAdd,
    ProjectList,
    ProjectRemove,
    ProjectUpdate,
    WorktreeList,
    WorktreeUpdate,
    FsComplete,
    ProjectRename,
    WorktreeRename,
    WorktreeMove,
    WorktreeHide,
    WorktreeCurrent,
    GroupCreate,
    GroupRename,
    GroupRemove,
    WorktreeCreate,
    WorktreeRemove,
    WorktreeBranches,
    OpResult,
    SkillStatus,
    SkillInstall,
    SkillRemove,
    SetupStatus,
    SetupInstall,
    SetupRemove,
    SetupAnswer,
    AgentSpawn,
    AgentMarkUnread,
    AgentRestart,
    AgentList,
    AgentSend,
    AgentOutput,
    AgentWait,
    Notify,
    TerminalResume,
    CoreResumeAll,
    CoreLinger,
    UsageShow,
    UsageRefresh,
    UsageClaudeStatusline,
    AgentReportSession,
    ErrorsList,
    ErrorsClear,
    ErrorsApp,
    AgentVersions,
    AgentUpdate,
    AgentSessionUpdate,
    /// Every `files.*` and `changes.*`.
    Files,
    /// Every `project.clone*`.
    Clone,
}

/// The handler table: wire name → method. `test.clock` joins it in `test-hooks` builds only ([`Method::route`]).
pub const METHODS: [(&str, Method); 94] = [
    (CORE_STATUS, Method::CoreStatus),
    (CORE_STOP, Method::CoreStop),
    (CORE_RESTART, Method::CoreRestart),
    (STATUS, Method::Status),
    (EVENTS_SUBSCRIBE, Method::EventsSubscribe),
    (CORE_SETTINGS, Method::CoreSettings),
    (DISPLAY_SET, Method::DisplaySet),
    (APP_VIEW, Method::AppView),
    (APP_ACTIVATE, Method::AppActivate),
    (APP_ASK, Method::AppAsk),
    (APP_ANSWER, Method::AppAnswer),
    (TERMINAL_NEW, Method::TerminalNew),
    (TERMINAL_LIST, Method::TerminalList),
    (TERMINAL_READ, Method::TerminalRead),
    (TERMINAL_DETACHED, Method::TerminalDetached),
    (TERMINAL_KILL, Method::TerminalKill),
    (TERMINAL_CLOSE, Method::TerminalClose),
    (TERMINAL_CLOSED, Method::TerminalClosed),
    (TERMINAL_REOPEN, Method::TerminalReopen),
    (TERMINAL_ATTACH, Method::TerminalAttach),
    (TERMINAL_UPDATE, Method::TerminalUpdate),
    (TERMINAL_SEND, Method::TerminalSend),
    (TERMINAL_SEND_KEY, Method::TerminalSendKey),
    (TERMINAL_LINE_EMPTY, Method::TerminalLineEmpty),
    (TERMINAL_WAIT, Method::TerminalWait),
    (TERMINAL_PUT_FILE, Method::TerminalPutFile),
    (TERMINAL_PUT_PART, Method::TerminalPutPart),
    (TERMINAL_PICTURE, Method::TerminalPicture),
    (PROJECT_ADD, Method::ProjectAdd),
    (PROJECT_LIST, Method::ProjectList),
    (PROJECT_REMOVE, Method::ProjectRemove),
    (PROJECT_UPDATE, Method::ProjectUpdate),
    (WORKTREE_LIST, Method::WorktreeList),
    (WORKTREE_UPDATE, Method::WorktreeUpdate),
    (FS_COMPLETE, Method::FsComplete),
    (PROJECT_RENAME, Method::ProjectRename),
    (WORKTREE_RENAME, Method::WorktreeRename),
    (WORKTREE_MOVE, Method::WorktreeMove),
    (WORKTREE_HIDE, Method::WorktreeHide),
    (WORKTREE_CURRENT, Method::WorktreeCurrent),
    (GROUP_CREATE, Method::GroupCreate),
    (GROUP_RENAME, Method::GroupRename),
    (GROUP_REMOVE, Method::GroupRemove),
    (WORKTREE_CREATE, Method::WorktreeCreate),
    (WORKTREE_REMOVE, Method::WorktreeRemove),
    (WORKTREE_BRANCHES, Method::WorktreeBranches),
    (OP_RESULT, Method::OpResult),
    (SKILL_STATUS, Method::SkillStatus),
    (SKILL_INSTALL, Method::SkillInstall),
    (SKILL_REMOVE, Method::SkillRemove),
    (SETUP_STATUS, Method::SetupStatus),
    (SETUP_INSTALL, Method::SetupInstall),
    (SETUP_REMOVE, Method::SetupRemove),
    (SETUP_ANSWER, Method::SetupAnswer),
    (AGENT_SPAWN, Method::AgentSpawn),
    (AGENT_MARK_UNREAD, Method::AgentMarkUnread),
    (AGENT_RESTART, Method::AgentRestart),
    (AGENT_LIST, Method::AgentList),
    (AGENT_SEND, Method::AgentSend),
    (AGENT_OUTPUT, Method::AgentOutput),
    (AGENT_WAIT, Method::AgentWait),
    (NOTIFY, Method::Notify),
    (TERMINAL_RESUME, Method::TerminalResume),
    (CORE_RESUME_ALL, Method::CoreResumeAll),
    (CORE_LINGER, Method::CoreLinger),
    (USAGE_SHOW, Method::UsageShow),
    (USAGE_REFRESH, Method::UsageRefresh),
    (USAGE_CLAUDE_STATUSLINE, Method::UsageClaudeStatusline),
    (AGENT_REPORT_SESSION, Method::AgentReportSession),
    (ERRORS_LIST, Method::ErrorsList),
    (ERRORS_CLEAR, Method::ErrorsClear),
    (ERRORS_APP, Method::ErrorsApp),
    (AGENT_VERSIONS, Method::AgentVersions),
    (AGENT_UPDATE, Method::AgentUpdate),
    (AGENT_SESSION_UPDATE, Method::AgentSessionUpdate),
    (FILES_LIST, Method::Files),
    (FILES_READ, Method::Files),
    (FILES_PART, Method::Files),
    (FILES_FIND, Method::Files),
    (CHANGES_LIST, Method::Files),
    (CHANGES_DIFF, Method::Files),
    (CHANGES_FILE, Method::Files),
    (CHANGES_BASES, Method::Files),
    (CHANGES_STAGE, Method::Files),
    (notes::CHANGES_NOTES, Method::Files),
    (notes::CHANGES_NOTE_ADD, Method::Files),
    (notes::CHANGES_NOTE_EDIT, Method::Files),
    (notes::CHANGES_NOTE_REMOVE, Method::Files),
    (notes::CHANGES_NOTE_MARK, Method::Files),
    (notes::CHANGES_SEND_NOTES, Method::Files),
    (notes::CHANGES_EXPLAIN, Method::Files),
    (PROJECT_CLONE, Method::Clone),
    (PROJECT_CLONE_PLAN, Method::Clone),
    (PROJECT_CLONE_CANCEL, Method::Clone),
];

/// Wire methods that exist only in `test-hooks` builds (never in a release binary, `just no-test-hooks`).
#[cfg(feature = "test-hooks")]
fn test_hook_route(name: &str) -> Option<Method> {
    match name {
        TEST_CLOCK => Some(Method::TestClock),
        crate::ipc::hold::TEST_RELEASE => Some(Method::TestRelease),
        _ => None,
    }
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
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    pub info: &'a DaemonInfo,
    pub live: Live,
    /// The daemon's monotonic clock.
    pub now_ms: u64,
    /// The harness lookup of `welcome` / `core.status` `harnesses` (`agent::sys::Agents::harnesses`), run per use.
    pub harnesses: &'a dyn Fn() -> Vec<String>,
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

/// What the IO shell does with a decided message.
#[derive(Clone, Debug, PartialEq)]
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
    /// `test.release`: id, point.
    Release(u64, String),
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
    /// Carry a question to the app and answer the request with its answer, or take that answer (`{}`).
    Ask(u64, AskOp),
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
    /// Plan `prefix` against the environment's home ([`crate::core::fs_complete::plan`]), list its directory and answer request
    /// `id` with [`crate::core::fs_complete::select`]'s paths.
    Complete {
        id: u64,
        prefix: String,
    },
    /// Perform the request about a worktree's files off the connection; its selector resolves against the caller.
    Files(u64, Box<FilesOp>, Caller),
    /// Start `op` as a long operation: answer request `id` with its op id now and with its result when it ends.
    Long {
        id: u64,
        op: LongOp,
    },
    /// Answer request `id` with the state of long operation `op` (`op.result`).
    OpResult {
        id: u64,
        op: zookeepr_proto::ids::OpId,
    },
    /// Read the installed harnesses' versions off the connection and answer request `id` (`agent.versions`).
    Versions {
        id: u64,
        params: VersionsParams,
    },
    /// `agent.session_update`: id, what the user wants, the rounds it is about.
    SessionUpdate(u64, SessionUpdateOp, Vec<(Harness, u64)>),
    /// Perform `op` on the skill stub off the connection and answer request `id` with its result (M3.A14).
    Skill {
        id: u64,
        op: SkillOp,
    },
    /// The same for an agent's whole setup.
    Setup {
        id: u64,
        op: SetupOp,
    },
    /// Answer request `id` with the wire `status`: `status` with `caller.worktree`/`caller.project` resolved from
    /// `caller` (its terminal's worktree, else its cwd) and `ops` listed.
    Status {
        id: u64,
        status: Box<StatusResult>,
        caller: Caller,
    },
    /// Route `notify` (tagged with the caller's terminal) to the attached app and answer request `id` with
    /// [`notify_reply`].
    Notify {
        id: u64,
        notify: Notify,
    },
    /// Perform `op` on the usage service and answer request `id` (`usage.refresh`: an op id now, the result when
    /// the reload ends).
    Usage {
        id: u64,
        op: UsageOp,
    },
    /// Hand the hand-typed agent's session `report` to the terminals and answer request `id`.
    SessionReport {
        id: u64,
        report: SessionReport,
    },
    /// Perform `op` on the kept errors off the connection and answer request `id`.
    Errors {
        id: u64,
        op: ErrorsOp,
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

/// `core.status` with the harnesses installed now.
fn core_status(ctx: &Ctx<'_>) -> zookeepr_proto::mgmt::CoreStatus {
    let mut status = ctx.info.core_status(ctx.live);
    status.harnesses = (ctx.harnesses)();
    status
}

/// Decides one decoded client message.
pub fn on_msg(conn: &mut Conn, msg: Result<ClientMsg, BadMessage>, ctx: &Ctx<'_>) -> Action {
    match msg {
        Ok(ClientMsg::Hello(hello)) => match conn.state.on_hello(ctx.info.proto, &hello, ctx.live.keeper_connected) {
            Ok(HelloDecision::Welcome(_)) => {
                conn.caller = hello.caller;
                let mut welcome = ctx.info.welcome(ctx.live);
                welcome.harnesses = (ctx.harnesses)();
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

/// The answer of a core that ends to whatever it no longer does.
pub fn shutting_down() -> ErrorBody {
    ErrorBody::new(ErrorCode::Busy, "the core is shutting down")
}

fn on_request(conn: &mut Conn, req: &Request, ctx: &Ctx<'_>) -> Action {
    if let Err(err) = conn.state.admit(&req.m) {
        return send(req.id, Err(err));
    }
    if ctx.draining {
        return send(req.id, Err(shutting_down()));
    }
    let Some(method) = Method::route(&req.m).filter(|m| *m != Method::TestClock || ctx.test_clock) else {
        return send(req.id, Err(ErrorBody::bad_request(format!("unknown method {}", req.m))));
    };
    let live = ctx.live;
    match method {
        Method::CoreStatus => send(
            req.id,
            req.params::<CoreStatusParams>()
                .and_then(|_| to_value(&core_status(ctx))),
        ),
        // `status` and `events.subscribe` take no params; unknown ones are ignored (additive protocol).
        Method::Status => Action::Status {
            id: req.id,
            status: Box::new(StatusResult {
                core: core_status(ctx),
                caller: StatusCaller {
                    terminal: conn.caller.as_ref().and_then(|c| c.terminal.clone()),
                    worktree: None,
                    project: None,
                },
                app: app::status(ctx.app.as_ref()),
                ops: Vec::new(),
            }),
            caller: caller(conn),
        },
        Method::Notify => match req.params::<Notify>() {
            Ok(notify) => Action::Notify {
                id: req.id,
                notify: Notify {
                    terminal: conn.caller.as_ref().and_then(|c| c.terminal.clone()),
                    ..notify
                },
            },
            Err(err) => send(req.id, Err(err)),
        },
        Method::EventsSubscribe => Action::Subscribe { id: req.id },
        Method::CoreSettings | Method::DisplaySet | Method::AppView if !app::may_view(conn.role()) => send(
            req.id,
            Err(ErrorBody::bad_request(format!(
                "{} is accepted only on an app connection",
                req.m
            ))),
        ),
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
        Method::AppView => match req.params::<AppView>() {
            Ok(view) => Action::View { id: req.id, view },
            Err(err) => send(req.id, Err(err)),
        },
        Method::AppActivate => match req.params::<Activate>() {
            Ok(target) => Action::Activate { id: req.id, target },
            Err(err) => send(req.id, Err(err)),
        },
        Method::AppAsk | Method::AppAnswer => ask::on_request(method, conn, req),
        Method::TestClock => match req.params::<TestClockParams>() {
            Ok(params) => Action::AdvanceClock {
                id: req.id,
                ms: params.advance_ms,
            },
            Err(err) => send(req.id, Err(err)),
        },
        Method::TestRelease => match req.params::<crate::ipc::hold::ReleaseParams>() {
            Ok(p) => Action::Release(req.id, p.point),
            Err(err) => send(req.id, Err(err)),
        },
        Method::CoreStop => stop::on_stop(req, live),
        Method::CoreRestart => stop::on_restart(req, live),
        Method::TerminalNew => {
            let by = conn.creator();
            match req.params::<TerminalNewAt>() {
                Ok(TerminalNewAt { params, worktree }) => Action::Terminal {
                    id: req.id,
                    op: TermOp::New {
                        params,
                        by,
                        worktree,
                        caller: caller(conn),
                    },
                },
                Err(err) => send(req.id, Err(err)),
            }
        }
        Method::TerminalList => match req.params::<TerminalScope>() {
            Ok(scope) => Action::Terminal {
                id: req.id,
                op: TermOp::List(scope, caller(conn)),
            },
            Err(err) => send(req.id, Err(err)),
        },
        Method::TerminalSend => terminal(req, |p| TermOp::Send(p, caller(conn).terminal)),
        Method::TerminalSendKey => terminal(req, |p| TermOp::SendKey(p, caller(conn).terminal)),
        Method::TerminalLineEmpty if conn.role() != Some(Role::App) => send(
            req.id,
            Err(ErrorBody::bad_request("only the user can say that his line is empty")),
        ),
        Method::TerminalLineEmpty => terminal(req, TermOp::LineEmpty),
        Method::TerminalWait => terminal(req, TermOp::Wait),
        Method::TerminalPutFile => terminal(req, TermOp::PutFile),
        Method::TerminalPutPart => terminal(req, TermOp::PutPart),
        Method::TerminalPicture => terminal(req, TermOp::Picture),
        Method::AgentSpawn => match req.params::<AgentSpawn>() {
            Ok(params) => Action::Terminal {
                id: req.id,
                op: TermOp::Spawn {
                    params,
                    by: conn.creator(),
                    caller: caller(conn),
                },
            },
            Err(err) => send(req.id, Err(err)),
        },
        Method::AgentList => match req.params::<AgentList>().and_then(known::agent_list) {
            Ok(params) => Action::Terminal {
                id: req.id,
                op: TermOp::AgentList(params, caller(conn)),
            },
            Err(err) => send(req.id, Err(err)),
        },
        Method::AgentSend => terminal(req, |p| TermOp::AgentSend(p, caller(conn).terminal)),
        Method::AgentMarkUnread => terminal(req, TermOp::MarkUnread),
        Method::AgentRestart => terminal(req, TermOp::Restart),
        Method::AgentOutput => terminal(req, TermOp::AgentOutput),
        Method::AgentWait => match req.params::<AgentWait>().and_then(known::agent_wait) {
            Ok(params) => Action::Terminal {
                id: req.id,
                op: TermOp::AgentWait(params),
            },
            Err(err) => send(req.id, Err(err)),
        },
        Method::TerminalRead => terminal(req, TermOp::Read),
        Method::TerminalDetached => Action::Terminal {
            id: req.id,
            op: TermOp::Detached,
        },
        Method::TerminalKill => terminal(req, TermOp::Kill),
        Method::TerminalClose => terminal(req, TermOp::Close),
        // No params; unknown ones are ignored (additive protocol).
        Method::TerminalClosed => Action::Terminal {
            id: req.id,
            op: TermOp::Closed,
        },
        Method::TerminalReopen => terminal(req, TermOp::Reopen),
        Method::TerminalAttach => terminal(req, TermOp::Attach),
        Method::TerminalUpdate => terminal(req, TermOp::Update),
        Method::TerminalResume => terminal(req, TermOp::Resume),
        Method::CoreResumeAll => Action::Terminal {
            id: req.id,
            op: TermOp::ResumeAll,
        },
        Method::CoreLinger => Action::Terminal {
            id: req.id,
            op: TermOp::Linger,
        },
        Method::ProjectAdd => project(req, ProjectOp::Add),
        Method::ProjectList => Action::Project {
            id: req.id,
            op: ProjectOp::List,
        },
        Method::ProjectRemove => project(req, ProjectOp::Remove),
        Method::ProjectUpdate => project(req, ProjectOp::Update),
        Method::WorktreeList => project(req, ProjectOp::WorktreeList),
        Method::WorktreeUpdate => project(req, |p| ProjectOp::WorktreeUpdate(p, caller(conn))),
        Method::ProjectRename => project(req, ProjectOp::Rename),
        Method::WorktreeRename => project(req, |p| ProjectOp::WorktreeRename(p, caller(conn))),
        Method::WorktreeMove => project(req, |p| ProjectOp::WorktreeMove(p, caller(conn))),
        Method::WorktreeHide => project(req, |p| ProjectOp::WorktreeHide(p, caller(conn))),
        // No params; unknown ones are ignored (additive protocol).
        Method::WorktreeCurrent => Action::Project {
            id: req.id,
            op: ProjectOp::WorktreeCurrent(caller(conn)),
        },
        Method::GroupCreate => project(req, |p| ProjectOp::GroupCreate(p, caller(conn))),
        Method::GroupRename => project(req, |p| ProjectOp::GroupRename(p, caller(conn))),
        Method::GroupRemove => project(req, |p| ProjectOp::GroupRemove(p, caller(conn))),
        Method::WorktreeBranches => project(req, ProjectOp::WorktreeBranches),
        Method::WorktreeCreate | Method::WorktreeRemove | Method::AgentUpdate => long::on_request(method, conn, req),
        Method::AgentSessionUpdate => long::session_update(req),
        Method::AgentVersions => match req.params::<VersionsParams>() {
            Ok(params) => Action::Versions { id: req.id, params },
            Err(err) => send(req.id, Err(err)),
        },
        Method::ErrorsList | Method::ErrorsClear | Method::ErrorsApp => errors::on_request(method, conn.role(), req),
        Method::OpResult => match req.params::<OpResultParams>() {
            Ok(params) => Action::OpResult {
                id: req.id,
                op: params.op,
            },
            Err(err) => send(req.id, Err(err)),
        },
        Method::FsComplete => match req.params::<FsComplete>() {
            Ok(FsComplete { prefix }) => Action::Complete { id: req.id, prefix },
            Err(err) => send(req.id, Err(err)),
        },
        Method::UsageShow | Method::UsageRefresh | Method::UsageClaudeStatusline => {
            usage::on_request(method, conn.role(), req)
        }
        Method::AgentReportSession => report::on_request(conn.role(), req),
        Method::SkillStatus => Action::Skill {
            id: req.id,
            op: SkillOp::Status,
        },
        Method::SkillInstall => setup::skill(req, SkillOp::Install),
        Method::SkillRemove => setup::skill(req, SkillOp::Remove),
        Method::SetupStatus => Action::Setup {
            id: req.id,
            op: SetupOp::Status,
        },
        Method::SetupInstall => setup::install(req),
        Method::SetupRemove => setup::remove(req),
        Method::SetupAnswer => setup::answer(req),
        Method::Files => files::on_request(conn, req),
        Method::Clone => long::clone(conn, req),
    }
}

/// A `terminal.*` request whose params decode as `P`.
fn terminal<P: DeserializeOwned>(req: &Request, op: impl FnOnce(P) -> TermOp) -> Action {
    match req.params::<P>() {
        Ok(params) => Action::Terminal {
            id: req.id,
            op: op(params),
        },
        Err(err) => send(req.id, Err(err)),
    }
}

/// The connection's `hello` caller; an app has none: the default one.
fn caller(conn: &Conn) -> Caller {
    conn.caller.clone().unwrap_or_default()
}

fn project<P: DeserializeOwned>(req: &Request, op: impl FnOnce(P) -> ProjectOp) -> Action {
    match req.params::<P>() {
        Ok(params) => Action::Project {
            id: req.id,
            op: op(params),
        },
        Err(err) => send(req.id, Err(err)),
    }
}

/// The answer to request `id` from a performed operation's result.
pub fn result<T: Serialize>(id: u64, result: Result<T, ErrorBody>) -> Response {
    response(id, result.and_then(|ok| to_value(&ok)))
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
