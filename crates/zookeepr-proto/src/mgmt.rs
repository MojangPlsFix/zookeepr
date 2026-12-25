//! The stable management envelope (D11, PLAN §Handshake): `core.status`, `core.stop {resume}` and
//! `core.restart {if_idle}`. Every daemon accepts them whatever its `proto`, even after `refused`, so a client of
//! any version can stop or restart a mismatched core. Their shapes are frozen: only fields are ever added
//! (fixtures under `tests/fixtures/envelope/proto1/`).

use serde::{Deserialize, Serialize};

use crate::handshake::{EnvInfo, HarnessDescriptor, Persistence};

pub const CORE_STATUS: &str = "core.status";
pub const CORE_STOP: &str = "core.stop";
pub const CORE_RESTART: &str = "core.restart";

/// The management methods.
pub const MANAGEMENT_METHODS: [&str; 3] = [CORE_STATUS, CORE_STOP, CORE_RESTART];

/// Whether `method` belongs to the management envelope. The wire `status` request does not.
pub fn is_management(method: &str) -> bool {
    MANAGEMENT_METHODS.contains(&method)
}

/// How the running daemon started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartClass {
    Clean,
    Reboot,
    Crash,
    CrashLoop,
    /// A class a newer daemon sends.
    #[serde(other)]
    Unknown,
}

/// `core.status` result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreStatus {
    /// Always `true` from a daemon; the CLI prints `{"running":false}` itself when none runs.
    pub running: bool,
    pub build: String,
    pub proto: u32,
    pub pid: u32,
    pub env: EnvInfo,
    pub started_ms: u64,
    pub start_class: StartClass,
    pub safe_mode: bool,
    pub live_terminals: u32,
    pub persistence: Persistence,
    /// Why `persistence` is `degraded`, as user-facing text (e.g. an outer kill-on-close job on Windows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistence_note: Option<String>,
    pub app_attached: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// The daemon's resolved layout (`layout::resolve`), reported as is.
    #[serde(default)]
    pub paths: serde_json::Map<String, serde_json::Value>,
    /// As in `welcome`: the harnesses installed in this environment, re-resolved on each request.
    #[serde(default)]
    pub harnesses: Vec<String>,
    /// As in `welcome`: every harness the daemon knows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub harness_descriptors: Vec<HarnessDescriptor>,
}

/// `core.status` params (none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreStatusParams {}

/// The `features` entry (`welcome`, `refused`) of a daemon that knows [`CoreStopParams::resume`].
pub const CORE_STOP_RESUME: &str = "core.stop.resume";

/// `core.stop` params: the terminals' programs end and the daemon exits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreStopParams {
    /// The terminals become `Lost`, so the next daemon resumes them, instead of `Stopped{user}`. A daemon that does
    /// not name [`CORE_STOP_RESUME`] ignores it.
    #[serde(default)]
    pub resume: bool,
    /// The user ended everything on purpose: the other apps are told ([`crate::msg::EventBody::CoreStopped`]), so that
    /// none starts the core again by itself. An older daemon ignores it, and an older app starts it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub for_good: bool,
    /// Like `for_good`, and zookeepr itself leaves this computer: the other apps are told that too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// Only within this many ms of the last `core.status` this connection was answered: a stop that the network kept
    /// longer comes when nobody expects it any more, and is refused. An older daemon ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_ms: Option<u64>,
}

/// `core.stop` result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreStopResult {
    pub stopped: bool,
    /// Terminals stopped.
    pub terminals: u32,
}

/// `core.restart {if_idle}` params. With `if_idle`, a daemon with live terminals or outstanding work answers
/// `err {code:"busy", busy:{live_terminals, pending}}` instead of restarting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreRestartParams {
    #[serde(default)]
    pub if_idle: bool,
}

/// `core.restart` result: the daemon drains (terminals `Lost`, auto-resumed by the next daemon) and exits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreRestartResult {
    pub restarted: bool,
    /// Terminals marked `Lost`.
    pub terminals: u32,
}
