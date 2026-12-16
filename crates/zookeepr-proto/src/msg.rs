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
use crate::model::StatusView;

/// The wire `status` request: `{}` → [`StatusResult`]. Distinct from `core.status` and outside the management
/// envelope, so a client of a mismatched `proto` cannot use it.
pub const STATUS: &str = "status";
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

/// The `app.activate` result: whether an attached app was sent the event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivateResult {
    pub shown: bool,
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
    pub visible_terminal: Option<TerminalId>,
}

/// `config.toml` `[terminal] scrollback_lines` default (D23).
pub const DEFAULT_SCROLLBACK_LINES: u32 = 10_000;
/// `config.toml` `[terminal] scrollback_max_bytes` default: 8 MiB (D23).
pub const DEFAULT_SCROLLBACK_MAX_BYTES: u64 = 8 << 20;
/// `config.toml` `[resume] max_parallel_agents` default (D41).
pub const DEFAULT_MAX_PARALLEL_AGENTS: u32 = 2;

/// `core.settings` params: the daemon-relevant keys of `config.toml` (PLAN §`config.toml`, D9). A missing key
/// takes its `config.toml` default, so every push is complete and replaces the previous one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The `[shell]` entry for this daemon's OS: `"auto"` (D24) or a program path.
    pub shell: String,
    /// `[shell_integration] enabled` (D21).
    pub shell_integration: bool,
    pub scrollback: Scrollback,
    pub resume: ResumeSettings,
    pub agents: AgentSettings,
    pub usage: UsageSwitches,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shell: "auto".to_owned(),
            shell_integration: true,
            scrollback: Scrollback::default(),
            resume: ResumeSettings::default(),
            agents: AgentSettings::default(),
            usage: UsageSwitches::default(),
        }
    }
}

/// `[terminal] scrollback_lines` / `scrollback_max_bytes` (D23, enforced in the daemon).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scrollback {
    pub lines: u32,
    pub max_bytes: u64,
}

impl Default for Scrollback {
    fn default() -> Self {
        Self {
            lines: DEFAULT_SCROLLBACK_LINES,
            max_bytes: DEFAULT_SCROLLBACK_MAX_BYTES,
        }
    }
}

/// `[resume]` (D41).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResumeSettings {
    pub enabled: bool,
    pub max_parallel_agents: u32,
}

impl Default for ResumeSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_parallel_agents: DEFAULT_MAX_PARALLEL_AGENTS,
        }
    }
}

/// `[agents]` (D40).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    pub codex_no_daemon: AutoBool,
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
            Word(String),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Bool(on) => Ok(AutoBool::Fixed(on)),
            Raw::Word(word) if word == "auto" => Ok(AutoBool::Auto),
            Raw::Word(word) => Err(serde::de::Error::custom(format!(
                "expected \"auto\", true or false, got {word:?}"
            ))),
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

    /// The X11 form of an OSC 10/11/12 reply: `rgb:rrrr/gggg/bbbb` (each channel scaled to 16 bits).
    pub fn x11(self) -> String {
        let [r, g, b] = self.0;
        format!("rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}")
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
    /// The grid the program starts at, in cells: the app's terminal area now, so a shell or TUI never starts at a
    /// default size and is resized at once. Absent (the CLI): the app's last grid, else 80×24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
}

/// What a terminal runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalKind {
    Shell,
    Command,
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
    /// The agent status as the `status` event carries it; absent until the program first reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<StatusView>,
}

/// `terminal.kill` / `terminal.close` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalTarget {
    pub id: TerminalId,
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
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn rgb_parses_only_hash_and_six_hex_digits() {
        assert_eq!(Rgb::parse("#d0D0d0"), Some(Rgb([0xd0, 0xd0, 0xd0])));
        assert_eq!(Rgb::parse("#010203"), Some(Rgb([1, 2, 3])));
        for bad in [
            "d0d0d0", "#d0d0d", "#d0d0d0d", "#1234567", "#+f+f+f", "#12345g", "#ééé", "",
        ] {
            assert_eq!(Rgb::parse(bad), None, "{bad}");
        }
        assert_eq!(Rgb([0xab, 0x0c, 0xff]).to_string(), "#ab0cff");
        assert_eq!(serde_json::to_value(Rgb([0xab, 0x0c, 0xff])).unwrap(), json!("#ab0cff"));
        assert!(serde_json::from_value::<Rgb>(json!("red")).is_err());
    }

    #[test]
    fn rgb_x11_scales_each_channel_to_16_bits() {
        assert_eq!(Rgb([0, 0, 0]).x11(), "rgb:0000/0000/0000");
        assert_eq!(Rgb([0xd0, 0x01, 0xff]).x11(), "rgb:d0d0/0101/ffff");
    }

    #[test]
    fn settings_default_to_the_config_defaults() {
        let s: Settings = serde_json::from_value(json!({})).unwrap();
        assert_eq!(s, Settings::default());
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            json!({"shell":"auto","shell_integration":true,
                   "scrollback":{"lines":10000,"max_bytes":8388608},
                   "resume":{"enabled":true,"max_parallel_agents":2},
                   "agents":{"codex_no_daemon":"auto"},
                   "usage":{"claude":{"enabled":true,"poll":true,"statusline":true},
                            "codex":{"enabled":true},"copilot":{"enabled":true}}})
        );
    }

    #[test]
    fn settings_keep_what_is_pushed() {
        let s: Settings = serde_json::from_value(json!({
            "shell":"/bin/fish","shell_integration":false,"scrollback":{"lines":1000},
            "resume":{"max_parallel_agents":4},"agents":{"codex_no_daemon":true},
            "usage":{"claude":{"poll":false},"copilot":{"enabled":false}},"unknown":1}))
        .unwrap();
        assert_eq!((s.shell.as_str(), s.shell_integration), ("/bin/fish", false));
        assert_eq!(
            s.scrollback,
            Scrollback {
                lines: 1000,
                max_bytes: DEFAULT_SCROLLBACK_MAX_BYTES
            }
        );
        assert_eq!(
            s.resume,
            ResumeSettings {
                enabled: true,
                max_parallel_agents: 4
            }
        );
        assert_eq!(s.agents.codex_no_daemon, AutoBool::Fixed(true));
        assert_eq!(
            s.usage.claude,
            ClaudeUsage {
                enabled: true,
                poll: false,
                statusline: true
            }
        );
        assert_eq!((s.usage.codex.enabled, s.usage.copilot.enabled), (true, false));
    }

    #[test]
    fn auto_bool_round_trips() {
        for (wire, value) in [
            (json!("auto"), AutoBool::Auto),
            (json!(true), AutoBool::Fixed(true)),
            (json!(false), AutoBool::Fixed(false)),
        ] {
            assert_eq!(serde_json::from_value::<AutoBool>(wire.clone()).unwrap(), value);
            assert_eq!(serde_json::to_value(value).unwrap(), wire);
        }
        let err = serde_json::from_value::<AutoBool>(json!("maybe")).unwrap_err();
        assert!(err.to_string().contains("\"maybe\""), "{err}");
        assert!(serde_json::from_value::<AutoBool>(json!(1)).is_err());
    }

    #[test]
    fn display_caps_the_palette() {
        let mut d = json!({"fg":"#d0d0d0","bg":"#000000","cursor":"#d0d0d0","cell":[8,15],"grid":[130,48]});
        let parsed: Display = serde_json::from_value(d.clone()).unwrap();
        assert!(parsed.palette.is_empty());
        d["palette"] = json!(vec!["#000000"; PALETTE_LEN]);
        assert_eq!(
            serde_json::from_value::<Display>(d.clone()).unwrap().palette.len(),
            PALETTE_LEN
        );
        d["palette"] = json!(vec!["#000000"; PALETTE_LEN + 1]);
        let err = serde_json::from_value::<Display>(d.clone()).unwrap_err();
        assert!(err.to_string().contains("at most 256"), "{err}");
        d["palette"] = json!(["#00000"]);
        assert!(serde_json::from_value::<Display>(d).is_err());
    }

    #[test]
    fn app_view_and_activate_shapes() {
        let view: AppView = serde_json::from_value(json!({"visible":true,"focused":false})).unwrap();
        assert_eq!(
            serde_json::to_value(&view).unwrap(),
            json!({"visible":true,"focused":false})
        );
        assert!(serde_json::from_value::<AppView>(json!({"visible":true})).is_err());
        assert_eq!(
            serde_json::to_value(ActivateResult { shown: false }).unwrap(),
            json!({"shown":false})
        );
    }

    #[test]
    fn terminal_read_lines_default_to_60_and_cap_at_2000() {
        let read = |lines: Option<u32>| TerminalRead {
            id: TerminalId::from_u32(1),
            lines,
        };
        assert_eq!(read(None).line_count(), 60);
        assert_eq!(read(Some(5)).line_count(), 5);
        assert_eq!(read(Some(2000)).line_count(), 2000);
        assert_eq!(read(Some(2001)).line_count(), 2000);
        assert_eq!(read(Some(0)).line_count(), 0);
    }

    #[test]
    fn terminal_shapes() {
        let attach: TerminalAttach = serde_json::from_value(json!({"id":"t_1","cols":130,"rows":48})).unwrap();
        assert!(!attach.owner);
        let new: TerminalNew = serde_json::from_value(json!({"argv":["sh"],"worktree":"w_1"})).unwrap();
        assert_eq!((new.argv, new.cwd, new.focus), (vec!["sh".to_owned()], None, false));
        let info = TerminalInfo {
            id: TerminalId::from_u32(1),
            title: "sh".into(),
            env: "native".into(),
            cwd: "/tmp".into(),
            worktree: "/w/app".into(),
            kind: TerminalKind::Command,
            harness: None,
            running: false,
            exit_code: Some(3),
            persistence: Persistence::Durable,
            foreground: None,
            status: None,
        };
        let value = json!({"id":"t_00000001","title":"sh","env":"native","cwd":"/tmp","worktree":"/w/app",
                           "kind":"command","running":false,"exit_code":3,"persistence":"durable"});
        assert_eq!(serde_json::to_value(&info).unwrap(), value);
        assert_eq!(serde_json::from_value::<TerminalInfo>(value).unwrap(), info);
        let busy = TerminalInfo {
            running: true,
            exit_code: None,
            foreground: Some("sleep".into()),
            ..info
        };
        let value = serde_json::to_value(&busy).unwrap();
        assert_eq!(value["foreground"], "sleep");
        assert_eq!(serde_json::from_value::<TerminalInfo>(value).unwrap(), busy);
        let agent = TerminalInfo {
            harness: Some("claude".into()),
            ..busy
        };
        let value = serde_json::to_value(&agent).unwrap();
        assert_eq!(value["harness"], "claude");
        assert_eq!(serde_json::from_value::<TerminalInfo>(value).unwrap(), agent);
    }

    #[test]
    fn terminal_info_worktree_round_trips_and_defaults_when_absent() {
        // The envelope an app sees: a `terminal` upsert event carrying the record, then the same record from an
        // older daemon without the field.
        let info = TerminalInfo {
            id: TerminalId::from_u32(2),
            title: "bash".into(),
            env: "native".into(),
            cwd: "/tmp".into(),
            worktree: "/home/u/app".into(),
            kind: TerminalKind::Shell,
            harness: None,
            running: true,
            exit_code: None,
            persistence: Persistence::Durable,
            foreground: None,
            status: None,
        };
        let event = EventBody::Upsert {
            kind: RecordKind::Terminal,
            value: serde_json::to_value(&info).unwrap(),
        };
        let wire = serde_json::to_value(&event).unwrap();
        let EventBody::Upsert { value, .. } = serde_json::from_value::<EventBody>(wire).unwrap() else {
            panic!("not an upsert");
        };
        assert_eq!(value["worktree"], "/home/u/app");
        assert_eq!(serde_json::from_value::<TerminalInfo>(value.clone()).unwrap(), info);
        let mut old = value;
        old.as_object_mut().unwrap().remove("worktree");
        assert_eq!(serde_json::from_value::<TerminalInfo>(old).unwrap().worktree, "");
    }
}
