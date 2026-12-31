//! `config.toml`: schema with serde defaults and template (M1.U20, D52); every key with the values it takes
//! ([`keys`]), reading the file key by key ([`check()`]), reload decisions ([`ConfigLoader`]) and the banner about its
//! problems ([`Notice`]).
//!
//! The file is the user's. It is written from [`TEMPLATE`] when it does not exist, and after that one key at a time, for
//! the settings page ([`ConfigLoader::change`], [`change()`], [`change_program()`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::vm::attention::Kind;
use crate::vm::env_look::Look;
use crate::vm::metrics::TerminalFont;
use crate::vm::rail::NativeOs;
use crate::vm::sounds::Moment;
use crate::vm::wsl_id;
use zookeepr_proto::closed::ClosedLimits;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::{
    AgentSettings, AutoBool, ClaudeUsage, ProviderUsage, ResumeSettings, Scrollback, Settings, UpdateBeforeResume,
    UsageSwitches,
};
use zookeepr_proto::variables::{Named, Variables};

mod check;
mod edit;
pub mod keys;
mod load;
mod notice;
pub(crate) mod programs;
pub mod servers;
pub mod sheets;
pub mod variables;

pub use check::{Checked, Problem, Unparsable, check, keys_path};
pub use edit::{Edit, EditError, Key, ProgramEdit, change, change_program};
pub use load::{
    ChangeError, ConfigFs, ConfigLoader, ConfigPaths, FileStamp, Reload, Stamp, StdFs, Trigger, should_reload,
    watched_dirs,
};
pub use notice::Notice;
pub use programs::Program;

/// File name inside the config directory (PLAN §Paths).
pub const FILE_NAME: &str = "config.toml";

/// The commented defaults template written on first run. Every setting line is `#key = value`; uncommenting all
/// of them yields exactly [`Config::default`].
pub const TEMPLATE: &str = include_str!("config_template.toml");

/// Value of `[agents] codex_no_daemon` (D40): `"auto"` probes `codex --help`; `true` and `false` force it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "CodexNoDaemonRaw", into = "CodexNoDaemonRaw")]
pub enum CodexNoDaemon {
    Auto,
    On,
    Off,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum CodexNoDaemonRaw {
    Flag(bool),
    Word(String),
}

impl TryFrom<CodexNoDaemonRaw> for CodexNoDaemon {
    type Error = String;

    fn try_from(raw: CodexNoDaemonRaw) -> Result<Self, String> {
        match raw {
            CodexNoDaemonRaw::Flag(true) => Ok(Self::On),
            CodexNoDaemonRaw::Flag(false) => Ok(Self::Off),
            CodexNoDaemonRaw::Word(w) if w == "auto" => Ok(Self::Auto),
            CodexNoDaemonRaw::Word(w) => Err(format!("expected \"auto\", true or false, found \"{w}\"")),
        }
    }
}

impl From<CodexNoDaemon> for CodexNoDaemonRaw {
    fn from(value: CodexNoDaemon) -> Self {
        match value {
            CodexNoDaemon::Auto => Self::Word("auto".to_owned()),
            CodexNoDaemon::On => Self::Flag(true),
            CodexNoDaemon::Off => Self::Flag(false),
        }
    }
}

/// `[app]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
    /// Background tray client at login, for who turns it on (DECISIONS 2026-12-29).
    pub start_at_login: bool,
    /// D55: ask GitHub for a newer zookeepr at the app's start and every hour.
    pub check_updates: bool,
}

impl Default for App {
    fn default() -> Self {
        Self {
            start_at_login: false,
            check_updates: true,
        }
    }
}

/// `[terminal] line_height`: a multiplier on the font's natural line height (user decision 2026-12-14). Any finite
/// number is accepted; the cell metrics clamp it to 0.8–2.0 (`vm::metrics::clamp_line_height`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct LineHeight(f64);

/// Finite by construction, so equality is reflexive.
impl Eq for LineHeight {}

impl LineHeight {
    pub const DEFAULT: LineHeight = LineHeight(1.0);

    pub fn get(self) -> f32 {
        self.0 as f32
    }
}

impl Default for LineHeight {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl TryFrom<f64> for LineHeight {
    type Error = String;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        if value.is_finite() {
            Ok(LineHeight(value))
        } else {
            Err(format!("line_height must be a finite number, not {value}"))
        }
    }
}

impl From<LineHeight> for f64 {
    fn from(value: LineHeight) -> Self {
        value.0
    }
}

/// `[terminal]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Terminal {
    /// Pixels.
    pub font_size: u32,
    /// × the font's natural line height.
    pub line_height: LineHeight,
    /// D23, enforced in the daemon.
    pub scrollback_lines: u32,
    /// D23, 8 MiB.
    pub scrollback_max_bytes: u64,
    /// Whether programs in terminals may put text on the clipboard (OSC 52); they never read it.
    pub clipboard_write: bool,
    /// Whether text goes to the clipboard as soon as the mouse has selected it.
    pub copy_on_select: bool,
    /// How many closed tabs can be opened again, enforced in the daemon.
    pub closed_tabs: u32,
    /// For how many days.
    pub closed_tab_days: u32,
}

impl Terminal {
    /// Whether `text`, which a program wrote, goes to the clipboard. The length is checked here too: what a server
    /// sends is not trusted to keep the limit.
    pub fn takes_clipboard(&self, text: &str) -> bool {
        self.clipboard_write && !text.is_empty() && text.len() <= zookeepr_vt::CLIPBOARD_MAX
    }
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            font_size: 13,
            line_height: LineHeight::DEFAULT,
            scrollback_lines: 10_000,
            scrollback_max_bytes: 8 * 1024 * 1024,
            clipboard_write: true,
            copy_on_select: false,
            closed_tabs: ClosedLimits::default().tabs,
            closed_tab_days: ClosedLimits::default().days,
        }
    }
}

/// `[shell]` (D24): `"auto"` or a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shell {
    pub windows: String,
    pub unix: String,
}

impl Default for Shell {
    fn default() -> Self {
        Self {
            windows: "auto".to_owned(),
            unix: "auto".to_owned(),
        }
    }
}

/// `[shell_integration]` (D21): the one global switch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellIntegration {
    pub enabled: bool,
}

impl Default for ShellIntegration {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// `[environments]` (D37).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Environments {
    /// Environment ids that are not shown. `docker-desktop*` distros are always hidden on top of this.
    pub hidden: Vec<String>,
    /// The names and icons the user gave, by environment id; a server's stand in its entry.
    #[serde(flatten)]
    pub looks: BTreeMap<String, Look>,
}

impl Environments {
    /// Whether the environment id (`native`, `wsl:<distro>`) is hidden: a distro by [`wsl_id::is_hidden`], any other
    /// id when `hidden` lists it.
    pub fn is_hidden(&self, env_id: &str) -> bool {
        match wsl_id::distro_of(env_id) {
            Some(distro) => wsl_id::is_hidden(distro, &self.hidden),
            None => self.hidden.iter().any(|h| h == env_id),
        }
    }

    /// What showing or hiding the environment makes of `hidden`: shown, every way it is listed goes; one is enough to
    /// hide it.
    pub fn show(&self, env_id: &str, shown: bool) -> Edit {
        let listed = self.hidden.iter().any(|other| same_env(other, env_id));
        if listed != shown {
            return Edit::Keep;
        }
        let mut hidden = self.hidden.clone();
        if shown {
            hidden.retain(|other| !same_env(other, env_id));
        } else {
            hidden.push(env_id.to_owned());
        }
        Edit::Set(hidden.into())
    }
}

/// Whether two environment ids name the same one: distros by [`wsl_id::same_name`].
pub fn same_env(a: &str, b: &str) -> bool {
    match (wsl_id::distro_of(a), wsl_id::distro_of(b)) {
        (Some(a), Some(b)) => wsl_id::same_name(a, b),
        _ => a == b,
    }
}

/// `[resume]` (D41).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Resume {
    pub enabled: bool,
    pub max_parallel_agents: u32,
    /// The session hooks of the agents that are set up (User decisions 2026-12-19); `false` removes them all.
    pub harness_hooks: bool,
}

impl Default for Resume {
    fn default() -> Self {
        Self {
            enabled: true,
            max_parallel_agents: 2,
            harness_hooks: true,
        }
    }
}

/// `[agents]` (D40).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agents {
    pub codex_no_daemon: CodexNoDaemon,
    /// The cores ask the agents' publishers for their newest version, at most daily.
    pub check_updates: bool,
    /// Whether an outdated agent is updated before its sessions come back after a restart.
    pub update_before_resume: UpdateFirst,
}

/// Value of `[agents] update_before_resume`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateFirst {
    #[default]
    Ask,
    Always,
    Never,
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            codex_no_daemon: CodexNoDaemon::Auto,
            check_updates: true,
            update_before_resume: UpdateFirst::Ask,
        }
    }
}

/// Value of `[notify] show`: who tells the user, and with whose sound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Show {
    /// zookeepr's own window and sounds.
    #[default]
    Zookeepr,
    /// The operating system, which makes its own sound.
    System,
    /// zookeepr's sounds alone.
    Sound,
    Off,
}

impl Show {
    /// Whether zookeepr's sounds are heard.
    pub const fn sounds(self) -> bool {
        matches!(self, Show::Zookeepr | Show::Sound)
    }
}

/// `[notify]` (D30).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notify {
    pub show: Show,
    /// Which notices there are: an agent asks, is done, hit an error, a long command ended.
    pub asks: bool,
    pub done: bool,
    pub failed: bool,
    pub commands: bool,
    /// What they are heard with ([`crate::vm::sounds::choice`]).
    pub sound_asks: String,
    pub sound_done: String,
    pub sound_failed: String,
    /// Percent.
    pub sound_volume: u8,
}

impl Default for Notify {
    fn default() -> Self {
        Self {
            show: Show::Zookeepr,
            asks: true,
            done: true,
            failed: true,
            commands: true,
            sound_asks: "owl".to_owned(),
            sound_done: "zookeepers-keys".to_owned(),
            sound_failed: "turtle".to_owned(),
            sound_volume: 100,
        }
    }
}

impl Notify {
    /// Whether a notice of `kind` is raised.
    pub fn wants(&self, kind: Kind) -> bool {
        self.show != Show::Off
            && match kind {
                Kind::Blocked => self.asks,
                Kind::Done => self.done,
                Kind::Error => self.failed,
                Kind::Command { .. } => self.commands,
                // A program or an agent says it on purpose.
                Kind::Notify => true,
            }
    }

    /// The value of the sound for `moment`.
    pub fn sound_for(&self, moment: Moment) -> &str {
        match moment {
            Moment::Asks => &self.sound_asks,
            Moment::Done => &self.sound_done,
            Moment::Failed => &self.sound_failed,
        }
    }
}

/// `[usage.claude]` (D48 to D51).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageClaude {
    pub enabled: bool,
    /// The OAuth usage endpoint.
    pub poll: bool,
    /// `--settings` injection (chained).
    pub statusline: bool,
}

impl Default for UsageClaude {
    fn default() -> Self {
        Self {
            enabled: true,
            poll: true,
            statusline: true,
        }
    }
}

/// `[usage.codex]` and `[usage.copilot]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageProvider {
    pub enabled: bool,
}

impl Default for UsageProvider {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// `[usage]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    /// Show remaining instead of used percent.
    pub show_remaining: bool,
    pub claude: UsageClaude,
    pub codex: UsageProvider,
    pub copilot: UsageProvider,
}

/// `[files]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Files {
    /// The program files open in, with its arguments ([`crate::editor_plan`]); empty for the one found.
    pub editor: String,
}

/// `[ui]` (D27).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ui {
    /// Also honours the OS reduced-motion setting.
    pub reduce_motion: bool,
}

/// `[log]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Log {
    /// Overridden by `ZOOKEEPR_LOG`.
    pub level: String,
}

impl Default for Log {
    fn default() -> Self {
        Self {
            level: "info".to_owned(),
        }
    }
}

/// The whole file. Every section and key is optional; a missing one takes its default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub app: App,
    pub terminal: Terminal,
    pub shell: Shell,
    pub shell_integration: ShellIntegration,
    pub environments: Environments,
    /// The Linux servers over SSH, by their keys ([`Config::servers`]).
    pub servers: BTreeMap<String, servers::Entry>,
    /// The user's own programs, in file order.
    pub programs: Vec<Program>,
    /// The user's variables for new terminals; none is ever printed.
    pub variables: Named,
    pub project_variables: BTreeMap<String, Named>,
    pub worktree_variables: BTreeMap<String, Named>,
    pub files: Files,
    pub resume: Resume,
    pub agents: Agents,
    pub notify: Notify,
    pub usage: Usage,
    pub ui: Ui,
    /// Action id to chord, or `"none"` (D29). Only overrides are listed; chords are validated by the key layer.
    pub keys: BTreeMap<String, String>,
    pub log: Log,
}

/// One top-level section, the unit of [`ConfigDiff`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    App,
    Terminal,
    Shell,
    ShellIntegration,
    Environments,
    Servers,
    Programs,
    Variables,
    ProjectVariables,
    WorktreeVariables,
    Files,
    Resume,
    Agents,
    Notify,
    Usage,
    Ui,
    Keys,
    Log,
}

impl Section {
    /// Every section in file order.
    pub const ALL: [Section; 18] = [
        Section::App,
        Section::Terminal,
        Section::Shell,
        Section::ShellIntegration,
        Section::Environments,
        Section::Servers,
        Section::Programs,
        Section::Variables,
        Section::ProjectVariables,
        Section::WorktreeVariables,
        Section::Files,
        Section::Resume,
        Section::Agents,
        Section::Notify,
        Section::Usage,
        Section::Ui,
        Section::Keys,
        Section::Log,
    ];

    /// The table name in `config.toml`.
    pub fn name(self) -> &'static str {
        match self {
            Section::App => "app",
            Section::Terminal => "terminal",
            Section::Shell => "shell",
            Section::ShellIntegration => "shell_integration",
            Section::Environments => "environments",
            Section::Servers => "servers",
            Section::Programs => "programs",
            Section::Variables => "variables",
            Section::ProjectVariables => "project_variables",
            Section::WorktreeVariables => "worktree_variables",
            Section::Files => "files",
            Section::Resume => "resume",
            Section::Agents => "agents",
            Section::Notify => "notify",
            Section::Usage => "usage",
            Section::Ui => "ui",
            Section::Keys => "keys",
            Section::Log => "log",
        }
    }
}

/// The sections whose contents differ between two configs, in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigDiff {
    pub changed: Vec<Section>,
}

impl ConfigDiff {
    /// Every section: settings nothing has followed yet.
    pub fn all() -> ConfigDiff {
        ConfigDiff {
            changed: Section::ALL.to_vec(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
    }

    pub fn contains(&self, section: Section) -> bool {
        self.changed.contains(&section)
    }
}

/// The OS a core runs on, which picks its `[shell]` entry (D24): `windows` for the native Windows core, `unix`
/// for a Linux core of this computer (native Linux or a WSL distro). A path from here means nothing on a server, whose
/// core finds its shell itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreOs {
    Windows,
    Unix,
    Server,
}

impl CoreOs {
    /// The OS of environment `env`'s core, on a computer that runs `native`.
    pub fn of(env: &str, native: NativeOs) -> CoreOs {
        match (env.parse(), native) {
            (Ok(EnvId::Native), NativeOs::Windows) => CoreOs::Windows,
            (Ok(EnvId::Native), NativeOs::Linux) | (Ok(EnvId::Wsl(_)), _) => CoreOs::Unix,
            (Ok(EnvId::Ssh(_)) | Err(_), _) => CoreOs::Server,
        }
    }
}

impl Config {
    /// The terminal font of `[terminal]` (`font_size`, `line_height`) for the cell metrics (M1.U8).
    pub fn terminal_font(&self) -> TerminalFont {
        TerminalFont {
            size_px: self.terminal.font_size as f32,
            line_height: self.terminal.line_height.get(),
        }
    }

    /// The daemon-relevant keys as `core.settings` (D9, AC-PROTO-41) for a core running on `os`: its `[shell]`
    /// entry, `[shell_integration]`, `[terminal]` scrollback, `[resume]`, `[agents]` and the `[usage.*]` switches.
    pub fn core_settings(&self, os: CoreOs) -> Settings {
        let shell = match os {
            CoreOs::Windows => self.shell.windows.clone(),
            CoreOs::Unix => self.shell.unix.clone(),
            CoreOs::Server => Settings::default().shell,
        };
        let usage = &self.usage;
        Settings {
            // Those of one environment: `AppConfig::settings_for`.
            variables: Variables::default(),
            shell,
            shell_integration: self.shell_integration.enabled,
            scrollback: Scrollback {
                lines: self.terminal.scrollback_lines,
                max_bytes: self.terminal.scrollback_max_bytes,
            },
            resume: ResumeSettings {
                enabled: self.resume.enabled,
                max_parallel_agents: self.resume.max_parallel_agents,
                harness_hooks: self.resume.harness_hooks,
            },
            agents: AgentSettings {
                codex_no_daemon: match self.agents.codex_no_daemon {
                    CodexNoDaemon::Auto => AutoBool::Auto,
                    CodexNoDaemon::On => AutoBool::Fixed(true),
                    CodexNoDaemon::Off => AutoBool::Fixed(false),
                },
                check_updates: self.agents.check_updates,
                update_before_resume: Some(match self.agents.update_before_resume {
                    UpdateFirst::Ask => UpdateBeforeResume::Ask,
                    UpdateFirst::Always => UpdateBeforeResume::Always,
                    UpdateFirst::Never => UpdateBeforeResume::Never,
                }),
            },
            closed: ClosedLimits {
                tabs: self.terminal.closed_tabs,
                days: self.terminal.closed_tab_days,
            },
            usage: UsageSwitches {
                claude: ClaudeUsage {
                    enabled: usage.claude.enabled,
                    poll: usage.claude.poll,
                    statusline: usage.claude.statusline,
                },
                codex: ProviderUsage {
                    enabled: usage.codex.enabled,
                },
                copilot: ProviderUsage {
                    enabled: usage.copilot.enabled,
                },
            },
        }
    }

    /// Which sections differ between `self` (the config in force) and `new`.
    pub fn diff(&self, new: &Config) -> ConfigDiff {
        let changed = Section::ALL
            .into_iter()
            .filter(|s| match s {
                Section::App => self.app != new.app,
                Section::Terminal => self.terminal != new.terminal,
                Section::Shell => self.shell != new.shell,
                Section::ShellIntegration => self.shell_integration != new.shell_integration,
                Section::Environments => self.environments != new.environments,
                Section::Servers => self.servers != new.servers,
                Section::Programs => self.programs != new.programs,
                Section::Variables => self.variables != new.variables,
                Section::ProjectVariables => self.project_variables != new.project_variables,
                Section::WorktreeVariables => self.worktree_variables != new.worktree_variables,
                Section::Files => self.files != new.files,
                Section::Resume => self.resume != new.resume,
                Section::Agents => self.agents != new.agents,
                Section::Notify => self.notify != new.notify,
                Section::Usage => self.usage != new.usage,
                Section::Ui => self.ui != new.ui,
                Section::Keys => self.keys != new.keys,
                Section::Log => self.log != new.log,
            })
            .collect();
        ConfigDiff { changed }
    }
}
