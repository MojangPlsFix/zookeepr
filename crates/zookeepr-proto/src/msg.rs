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

use crate::app_ask::AppAsked;
use crate::clone::CloneState;
use crate::error::ErrorBody;
use crate::errors::ErrorsChanged;
use crate::handshake::{Hello, Persistence, Refused, Welcome};
use crate::ids::{OpId, ProjectId, TerminalId, WorktreeId};
use crate::mgmt::CoreStatus;
use crate::model::{StatusView, Style, TermState};
use crate::notify::{Attention, ClipboardWrite, CommandEnded, Notify};
pub use crate::settings::{
    AgentSettings, DEFAULT_MAX_PARALLEL_AGENTS, DEFAULT_SCROLLBACK_LINES, DEFAULT_SCROLLBACK_MAX_BYTES, ResumeSettings,
    Scrollback, Settings, UpdateBeforeResume,
};
use crate::terminal::CommandState;
use crate::update::SessionUpdate;

/// The wire `status` request: `{}` → [`StatusResult`]. Distinct from `core.status` and outside the management
/// envelope, so a client of a mismatched `proto` cannot use it.
pub const STATUS: &str = "status";
/// `events.subscribe {}` → the snapshot; events follow on the connection.
pub const EVENTS_SUBSCRIBE: &str = "events.subscribe";
/// `op.result {op}` → [`OpPoll`]; an expired or unknown op is an `err`.
pub const OP_RESULT: &str = "op.result";
/// `core.settings` [`Settings`] → `{}`: the app pushes the daemon-relevant `config.toml` keys on every connect
/// and after every reload (D9, D50); the daemon keeps the last push in `core.json.settings`.
pub const CORE_SETTINGS: &str = "core.settings";
/// `display.set` [`Display`] → `{}`: the app's display facts, kept in `core.json.display` so the daemon can answer
/// colour queries while no app is attached.
pub const DISPLAY_SET: &str = "display.set";
/// `app.view` [`AppView`] → `{}`, from an `app` connection only; scoped to that connection, cleared on EOF.
pub const APP_VIEW: &str = "app.view";
/// `app.activate` [`Activate`] → [`ActivateResult`]: routed to the attached app as an `app.activate` event.
pub const APP_ACTIVATE: &str = "app.activate";
/// `terminal.new` [`TerminalNew`] → [`TerminalInfo`] (no argv = the default shell).
pub const TERMINAL_NEW: &str = "terminal.new";
/// `terminal.list {}` → `[TerminalInfo]` in tab order.
pub const TERMINAL_LIST: &str = "terminal.list";
/// `terminal.read` [`TerminalRead`] → [`TerminalText`], from the daemon VT; never resizes.
pub const TERMINAL_READ: &str = "terminal.read";
/// `terminal.kill` [`TerminalTarget`] → `{}`: the program is killed, the tab stays (attach streams: `CLOSE killed`).
pub const TERMINAL_KILL: &str = "terminal.kill";
/// `terminal.close` [`TerminalTarget`] → [`TerminalClosed`]: kills the program and removes the tab.
pub const TERMINAL_CLOSE: &str = "terminal.close";
/// `terminal.attach` [`TerminalAttach`] → [`AttachResult`]; the stream's frames follow the result (PLAN §Attach).
pub const TERMINAL_ATTACH: &str = "terminal.attach";
/// `terminal.resume` [`TerminalTarget`] → [`TerminalInfo`]: an agent that is not running starts again through its
/// harness's resume argv (D41; `conflict` while it runs, `not_an_agent` for a shell or a command).
pub const TERMINAL_RESUME: &str = "terminal.resume";
/// `core.resume_all {}` → [`ResumedAll`]: leaves safe mode and resumes every `lost` / `stopped{safe_mode}` terminal.
pub const CORE_RESUME_ALL: &str = "core.resume_all";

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
    /// An agent asks for the user (M3.A11); app-only, like `focus_requested`.
    #[serde(rename = "attention")]
    Attention(Attention),
    /// A long command ended; app-only.
    #[serde(rename = "command_ended")]
    CommandEnded(CommandEnded),
    /// A program wrote the clipboard (OSC 52); app-only, to the current app.
    #[serde(rename = "clipboard")]
    Clipboard(ClipboardWrite),
    /// Sent only to the current app connection; dropped when none is attached, never queued.
    #[serde(rename = "focus_requested")]
    FocusRequested(FocusRequested),
    /// Native core → attached app: raise and focus the window.
    #[serde(rename = "app.activate")]
    AppActivate(Activate),
    /// A terminal asks the app through its core; app-only.
    #[serde(rename = "app.asked")]
    AppAsked(AppAsked),
    #[serde(rename = "input_rejected")]
    InputRejected(InputRejected),
    #[serde(rename = "op.done")]
    OpDone(OpDone),
    #[serde(rename = "usage.changed")]
    UsageChanged { env: String, readings: Value },
    /// Banner state.
    #[serde(rename = "core")]
    Core(CoreEvent),
    /// Another app or `zookeepr core stop` stopped this core on purpose ([`crate::mgmt::CoreStopParams::for_good`]); app-only. The connection
    /// ends next, and the app that reads this makes no new one by itself.
    #[serde(rename = "core.stopped")]
    CoreStopped {
        /// zookeepr is being removed there ([`crate::mgmt::CoreStopParams::removed`]).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        removed: bool,
    },
    /// The kept errors changed; app-only. The app reads them with `errors.list`.
    #[serde(rename = "errors")]
    Errors(ErrorsChanged),
    /// A command took something off the list; app-only.
    #[serde(rename = "taken_off")]
    TakenOff(crate::workspace::TakenOff),
    #[serde(rename = "notes")]
    Notes { worktree: WorktreeId },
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
    /// A kind a newer daemon sends; receivers ignore the change.
    #[serde(other)]
    Unknown,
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

/// The `app.activate` result: whether an attached app was sent the event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivateResult {
    pub shown: bool,
}

/// What became of a `--focus`: the result's `focus`, when an app could say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FocusOutcome {
    /// The window has the tab in front.
    Shown,
    /// The user types: it comes when he stops, or gets a mark when he goes on.
    Waits,
    /// Only a mark on its tab: something is open over the terminal, or the window may not take it.
    Marked,
    /// What a newer app says.
    #[serde(other)]
    Unknown,
}

/// `app.view` params: what the app shows on this connection's environment (PLAN §Requests). `visible` is true
/// only on the connection of the selected environment while the window is shown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppView {
    pub visible: bool,
    pub focused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_worktree: Option<WorktreeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_terminal: Option<TerminalId>,
}

/// A switch that is `"auto"` (decided by a probe), `true` or `false` on the wire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutoBool {
    #[default]
    Auto,
    Fixed(bool),
}

impl Serialize for AutoBool {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            AutoBool::Auto => serializer.serialize_str("auto"),
            AutoBool::Fixed(on) => serializer.serialize_bool(*on),
        }
    }
}

impl<'de> Deserialize<'de> for AutoBool {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Word(#[allow(dead_code, reason = "read only to require a string")] String),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Bool(on) => Ok(AutoBool::Fixed(on)),
            // Any other word is one a newer build sends: left to the probe, like `auto`.
            Raw::Word(_) => Ok(AutoBool::Auto),
        }
    }
}

/// The per-provider `[usage.*]` switches (D48–D51).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageSwitches {
    pub claude: ClaudeUsage,
    pub codex: ProviderUsage,
    pub copilot: ProviderUsage,
}

/// `[usage.claude]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClaudeUsage {
    pub enabled: bool,
    /// The OAuth endpoint source.
    pub poll: bool,
    /// The chained `--settings` statusline injection.
    pub statusline: bool,
}

impl Default for ClaudeUsage {
    fn default() -> Self {
        Self {
            enabled: true,
            poll: true,
            statusline: true,
        }
    }
}

/// `[usage.codex]`, `[usage.copilot]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderUsage {
    pub enabled: bool,
}

impl Default for ProviderUsage {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Most palette entries a terminal has (indices 0–255).
pub const PALETTE_LEN: usize = 256;

/// `display.set` params: `{fg, bg, cursor, palette, cell:[w,h], grid:[cols,rows]}` (PLAN §Requests). `palette`
/// lists entries from index 0 and may be shorter than [`PALETTE_LEN`] (the rest keep their defaults).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Display {
    pub fg: Rgb,
    pub bg: Rgb,
    pub cursor: Rgb,
    #[serde(default, deserialize_with = "palette")]
    pub palette: Vec<Rgb>,
    /// Cell size in px.
    pub cell: [u16; 2],
    /// The last grid in cells.
    pub grid: [u16; 2],
}

fn palette<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<Rgb>, D::Error> {
    let entries = Vec::<Rgb>::deserialize(deserializer)?;
    if entries.len() > PALETTE_LEN {
        return Err(serde::de::Error::custom(format!(
            "palette has {} entries; at most {PALETTE_LEN}",
            entries.len()
        )));
    }
    Ok(entries)
}

/// An sRGB colour, `"#rrggbb"` on the wire (either case in, lowercase out).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub [u8; 3]);

impl Rgb {
    /// Parses `#rrggbb`.
    pub fn parse(text: &str) -> Option<Rgb> {
        let hex = text
            .strip_prefix('#')
            .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let channel = |at: usize| hex.get(at..at + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok());
        Some(Rgb([channel(0)?, channel(2)?, channel(4)?]))
    }
}

impl std::fmt::Display for Rgb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [r, g, b] = self.0;
        write!(f, "#{r:02x}{g:02x}{b:02x}")
    }
}

impl Serialize for Rgb {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Rgb::parse(&text).ok_or_else(|| serde::de::Error::custom(format!("expected #rrggbb, got {text:?}")))
    }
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
    /// A reason a newer daemon sends; the input was still refused whole.
    #[serde(other)]
    Unknown,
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
    Done {
        result: OpResult,
    },
    /// A state a newer daemon sends; it is not `done`, so a waiter keeps waiting.
    #[serde(other)]
    Unknown,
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
    /// The harnesses that are updated with their sessions, or wait for the word.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updates: Vec<SessionUpdate>,
    /// The clones a window asked for: those that run, and in a snapshot those that failed while none was there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clones: Vec<CloneState>,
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

/// `terminal.new` params (CLI `terminal new [--cwd DIR] [--title T] [--focus] [-- argv…]`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalNew {
    /// Working directory; the daemon's home when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Program and arguments; empty runs the default shell as a login shell.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub argv: Vec<String>,
    #[serde(default)]
    pub focus: bool,
    /// The tab's icon and colour, as `terminal.update` takes them. One that cannot be is left out, and so are both by an older
    /// core: the program starts all the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// What the user calls the program in `argv`, one of his own: the tab has this name until the program gives it a title. An
    /// older core leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// The grid the program starts at, in cells: the app's terminal area now, so a shell or TUI never starts at a
    /// default size and is resized at once. Absent (the CLI): the app's last grid, else 80×24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
}

/// The `welcome.features` entry of a daemon that tells [`TerminalInfo::jobs`] and answers
/// [`crate::terminal::TERMINAL_DETACHED`].
pub const TERMINAL_JOBS: &str = "terminal.jobs";

/// What a terminal runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalKind {
    Shell,
    Command,
    /// A kind a newer daemon sends: not known to be an idle shell.
    #[serde(other)]
    Unknown,
}

/// A terminal as `terminal.new` and `terminal.list` return it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalInfo {
    pub id: TerminalId,
    pub title: String,
    /// The environment id (`native`, `wsl:<distro>`).
    pub env: String,
    /// The live working directory (moves with OSC 7).
    pub cwd: String,
    /// The worktree the terminal belongs to, fixed at its start: the deepest project worktree at or above its
    /// start cwd, else that cwd. Empty from a daemon that predates the field.
    #[serde(default)]
    pub worktree: String,
    pub kind: TerminalKind,
    /// The harness key (`claude`, `codex`, `omp`, `pi`) of an agent terminal; absent for shells and commands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    pub running: bool,
    /// Set once the program exited with a code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub persistence: Persistence,
    /// The program in front when it is not the terminal's own (a shell running `sleep 30` → `sleep`), read when
    /// `terminal.list` asks; absent while the shell itself is in front and in events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
    /// What runs in a terminal that is no shell: the name the user gave the tab or the program, else its file's. Empty for
    /// tmux and screen; absent for shells, agents and from an older daemon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// Its file's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// What a shell runs beside the program in front: the name of each job in its background, read with
    /// [`TerminalInfo::foreground`]. Only a daemon that names [`TERMINAL_JOBS`] tells.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<String>,
    /// A loss brings back what runs in it although no session of it is known: a program told how it is started again
    /// (OSC 7577), or its agent's harness resumes the latest session. Read with [`TerminalInfo::foreground`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resumable: bool,
    /// The agent status as the `status` event carries it; absent until the program first reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<StatusView>,
    /// The record's state while no program of this run backs it (`pending`, `backoff`, `lost`, `stopped`, `exited`),
    /// also once the program of an ended tab exited (`backoff` after a failed resume attempt, `stopped{resume_failed}`
    /// after the last); absent while the terminal runs. The app tells a resuming terminal and a failed resume from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<TermState>,
    /// The daemon's wall clock (Unix ms) at the terminal's last PTY output (a typed key echoes or runs, so input
    /// counts), else at its start: Go to session shows it as a shell row's time. Absent for a record of an earlier
    /// run and from a daemon that predates the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_active_ms: Option<u64>,
    /// How many sessions of agents its record has held one after the other, 0 while it holds none: another number is
    /// another session, so whether a resume brings the agent back may have changed.
    #[serde(default, skip_serializing_if = "no_session")]
    pub sessions: u32,
    /// Who sent the messages that wait for the line the user is typing there (a terminal's title, or `a command`):
    /// they go in once he sends or clears it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<String>,
    /// The command its shell ran last in this run of the daemon; absent before the first one, and where nothing marks them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandState>,
    /// The user pinned it ([`crate::terminal::TERMINAL_PIN`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// `agent spawn --quiet`: a finished turn of its agent is not told of. A daemon that predates the field never says it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
    #[serde(flatten)]
    pub style: Style,
}

/// The process names of clients of tmux and screen. Their server and what runs in it live outside the terminal.
pub const MULTIPLEXER_CLIENTS: [&str; 2] = ["tmux: client", "screen"];
/// The programs that start as such a client.
pub const MULTIPLEXERS: [&str; 2] = ["tmux", "screen"];

/// What ends for good when a terminal's core stops ([`TerminalInfo::lost`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost<'a> {
    /// An agent, by its harness.
    Agent(&'a str),
    /// A program, by its name.
    Program(&'a str),
}

impl TerminalInfo {
    /// The harness of the agent that runs in it: the record's, or the one of the program that reports its status. A
    /// shell's is the record's alone: the status of an agent that ended there stays until somebody saw it.
    pub fn agent(&self) -> Option<&str> {
        let reported = self.status.as_ref().filter(|_| self.kind != TerminalKind::Shell);
        self.harness
            .as_deref()
            .or(reported.and_then(|s| s.status.harness.as_deref()))
    }

    /// What does not come back at the next start when its core stops, beside its [`TerminalInfo::jobs`]; `resumes`: that
    /// start resumes what the stop ended. A shell loses nothing, and without a session the core knows, only what it says
    /// comes back does. The app's question and the answer to `core.stop` go by this.
    pub fn lost(&self, resumes: bool) -> Option<Lost<'_>> {
        if !self.running || (resumes && (self.sessions > 0 || self.resumable)) {
            return None;
        }
        match self.agent() {
            Some(harness) => Some(Lost::Agent(harness)),
            None => self.lost_program().map(Lost::Program),
        }
    }

    /// The program that ends with a running terminal of no agent: the one in front of a shell, or what the terminal was
    /// started for. Whatever ends a terminal asks by this.
    pub fn lost_program(&self) -> Option<&str> {
        let front = self.lost_in_front();
        if self.kind == TerminalKind::Shell {
            return front;
        }
        front.or(match self.program.as_deref() {
            Some("") => None,
            Some(name) => Some(name),
            None => Some(&self.title),
        })
    }

    /// The program in front that is lost with the terminal: not a client of tmux or screen, whose sessions go on or are told
    /// by themselves ([`crate::terminal::Detached`]).
    pub fn lost_in_front(&self) -> Option<&str> {
        let front = self.foreground.as_deref().filter(|name| !name.is_empty());
        front.filter(|name| !MULTIPLEXER_CLIENTS.contains(name))
    }
}

fn no_session(sessions: &u32) -> bool {
    *sessions == 0
}

/// `terminal.kill` / `terminal.close` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalTarget {
    pub id: TerminalId,
}

/// `core.resume_all` result: the terminals queued to come back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumedAll {
    pub resumed: Vec<TerminalId>,
}

/// `terminal.close` result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalClosed {
    pub closed: bool,
}

/// `terminal.read` params: `lines` defaults to [`TerminalRead::DEFAULT_LINES`] and is capped at
/// [`TerminalRead::MAX_LINES`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalRead {
    pub id: TerminalId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
}

impl TerminalRead {
    pub const DEFAULT_LINES: u32 = 60;
    pub const MAX_LINES: u32 = 2000;

    /// The number of lines to read.
    pub fn line_count(&self) -> usize {
        self.lines.unwrap_or(Self::DEFAULT_LINES).min(Self::MAX_LINES) as usize
    }
}

/// `terminal.read` result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalText {
    pub terminal: TerminalId,
    pub cols: u16,
    pub rows: u16,
    pub alt_screen: bool,
    /// `[x, y]` in the active area.
    pub cursor: [u16; 2],
    pub text: String,
}

/// `terminal.attach` params. `cols`×`rows` and `owner:true` set the size only for the app's active attachment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalAttach {
    pub id: TerminalId,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub owner: bool,
}

/// `terminal.attach` result: the stream the terminal's frames come on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachResult {
    pub stream: u32,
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

#[cfg(test)]
#[path = "msg_tests.rs"]
mod tests;
