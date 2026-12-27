//! `hello` / `welcome` / `refused` and the per-connection handshake state (D11, D46, PLAN §Handshake).
//!
//! These shapes belong to the stable management envelope: every daemon accepts them whatever its `proto`, and
//! only fields are ever added. A daemon speaks exactly one `proto`; a client's single `"proto": N` must match
//! it exactly (no range, no N−1).

use serde::{Deserialize, Serialize};

use crate::error::ErrorBody;
use crate::ids::TerminalId;
use crate::mgmt::is_management;

/// The protocol version this build speaks. 2: git projects and the M2 wire `Worktree` (`main`, `env`, `name`,
/// `order`).
pub const PROTO: u32 = 2;

/// The `features` entry of a daemon whose terminals run in a PTY holder and keep running across its restart
/// (DECISIONS "PTY holder now"). A daemon without it (older than 2026-12-19) owns its PTYs: restarting it ends its
/// terminals.
pub const PTY_HOLDER: &str = "pty_holder";

/// What an app says in `hello.features` to a core of its own computer (its native environment, a WSL distro): its settings are
/// in force there.
pub const LOCAL_APP: &str = "app.local";
/// What an app says there to the core of a server. One that says neither is older than both words.
pub const SSH_APP: &str = "app.over_ssh";

/// The connecting client's role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    App,
    Cli,
    /// The WSL keeper; does not count toward idle exit.
    Keepalive,
    /// The statusline reporter; does not count toward idle exit.
    Reporter,
    /// A role this build does not know, from a client of another `proto`. Parsing it still succeeds so the
    /// daemon can answer `refused`; it is never sent.
    #[serde(other)]
    Unknown,
}

/// Who is calling, from a managed terminal's environment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caller {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Client → daemon, the first message on stream 0.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub proto: u32,
    pub client: Role,
    pub build: String,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Caller>,
    /// The running app and its environment: a random id, the same on every connection it makes for that one. An `app`
    /// connection with it closes the older ones that sent the same, so nothing they still carry arrives after it.
    /// Absent from every other client and from an app that predates the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
}

/// Environment kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvKind {
    Native,
    Wsl,
    /// A kind a newer build sends. It is not `Wsl`, so nothing WSL-specific is assumed of it.
    #[serde(other)]
    Unknown,
}

/// The daemon's environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvInfo {
    /// `native` on a host, `wsl:<distro>` inside WSL.
    pub id: String,
    pub kind: EnvKind,
    pub home: String,
    pub shell: String,
    /// `None` on Windows.
    pub uid: Option<u32>,
    /// A WSL daemon's `[automount] root` (`/mnt/`, `/`-terminated): where the app maps a Windows drive path it
    /// pastes or drops into one of its terminals. Absent elsewhere and from a daemon that predates the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automount_root: Option<String>,
}

/// Whether the daemon's terminals survive a WSL idle shutdown (D7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Persistence {
    Durable,
    Degraded,
    /// A value a newer daemon sends: survival is not promised, so read it as not `Durable`.
    #[serde(other)]
    Unknown,
}

/// Daemon → client after an accepted `hello`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Welcome {
    pub proto: u32,
    pub build: String,
    pub pid: u32,
    pub started_ms: u64,
    pub env: EnvInfo,
    /// libghostty-vt version.
    pub ghostty: String,
    #[serde(default)]
    pub features: Vec<String>,
    pub safe_mode: bool,
    pub live_terminals: u32,
    pub persistence: Persistence,
    /// Machine-readable warnings such as `conpty_inbox`.
    #[serde(default)]
    pub warnings: Vec<String>,
    /// The harness keys (`claude`, `codex`, `omp`, `pi`) installed in this environment (D40 lookup); the app
    /// offers only these.
    #[serde(default)]
    pub harnesses: Vec<String>,
    /// Every harness the daemon knows, installed or not, so that a client needs no table of its own. Absent from a
    /// daemon that predates the field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub harness_descriptors: Vec<HarnessDescriptor>,
}

/// One harness of the daemon's table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessDescriptor {
    /// The wire key, as in [`Welcome::harnesses`] and a terminal's `harness`.
    pub key: String,
    /// The display name.
    pub name: String,
}

/// Why a `hello` was refused. A separate namespace from [`crate::error::ErrorCode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusedCode {
    /// The client's `proto` differs from the daemon's.
    ProtoMismatch,
    /// A keeper is already connected (keeper only).
    Already,
    /// A code a newer daemon sends; the refusal still stands.
    #[serde(other)]
    Unknown,
}

/// Daemon → client after a refused `hello`. Management requests are still answered on the connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    pub code: RefusedCode,
    /// The daemon's `proto`.
    pub have: u32,
    pub build: String,
    pub live_terminals: u32,
    /// As in [`Welcome::features`] (e.g. [`PTY_HOLDER`]); absent from a daemon that predates the field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
}

/// A handshake message as sent: `{"hello":{…}}`, `{"welcome":{…}}` or `{"refused":{…}}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Handshake {
    Hello(Hello),
    Welcome(Box<Welcome>),
    Refused(Refused),
}

/// The daemon's answer to a `hello`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelloDecision {
    Welcome(Role),
    Refuse(RefusedCode),
}

/// Decides a `hello` for a daemon speaking `daemon_proto`: exact `proto` match only, a known role, and at most
/// one keeper.
pub fn decide_hello(daemon_proto: u32, hello: &Hello, keeper_connected: bool) -> HelloDecision {
    if hello.proto != daemon_proto || hello.client == Role::Unknown {
        return HelloDecision::Refuse(RefusedCode::ProtoMismatch);
    }
    if hello.client == Role::Keepalive && keeper_connected {
        return HelloDecision::Refuse(RefusedCode::Already);
    }
    HelloDecision::Welcome(hello.client)
}

/// Handshake state of one connection, deciding which requests it may send.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnState {
    #[default]
    AwaitingHello,
    Accepted(Role),
    Refused(RefusedCode),
}

impl ConnState {
    /// Applies a `hello`; a second one is a `bad_request`.
    pub fn on_hello(
        &mut self,
        daemon_proto: u32,
        hello: &Hello,
        keeper_connected: bool,
    ) -> Result<HelloDecision, ErrorBody> {
        if *self != ConnState::AwaitingHello {
            return Err(ErrorBody::bad_request("hello was already sent on this connection"));
        }
        let decision = decide_hello(daemon_proto, hello, keeper_connected);
        *self = match decision {
            HelloDecision::Welcome(role) => ConnState::Accepted(role),
            HelloDecision::Refuse(code) => ConnState::Refused(code),
        };
        Ok(decision)
    }

    /// Whether a request for `method` is admitted. After `refused`, only the management envelope is.
    pub fn admit(&self, method: &str) -> Result<(), ErrorBody> {
        match self {
            ConnState::AwaitingHello => Err(ErrorBody::bad_request("the first message must be hello")),
            ConnState::Accepted(_) => Ok(()),
            ConnState::Refused(_) if is_management(method) => Ok(()),
            ConnState::Refused(RefusedCode::ProtoMismatch) => Err(ErrorBody::proto_mismatch(format!(
                "{method} is unavailable across a protocol mismatch"
            ))),
            ConnState::Refused(RefusedCode::Already | RefusedCode::Unknown) => Err(ErrorBody::bad_request(format!(
                "{method} is unavailable on a refused connection"
            ))),
        }
    }

    /// The accepted role.
    pub fn role(&self) -> Option<Role> {
        match self {
            ConnState::Accepted(role) => Some(*role),
            ConnState::AwaitingHello | ConnState::Refused(_) => None,
        }
    }
}
