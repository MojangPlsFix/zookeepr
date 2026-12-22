//! `config.toml`: schema with serde defaults, template, unknown-key warnings, reload decisions (M1.U20, D52).
//!
//! The file is edited by the user and only read here. It is written exactly once, from [`TEMPLATE`], when it does
//! not exist. Everything that touches the disk goes through [`ConfigFs`]; the rest is pure.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::vm::metrics::TerminalFont;
use crate::vm::wsl_id;
use zookeepr_proto::msg::{
    AgentSettings, AutoBool, ClaudeUsage, ProviderUsage, ResumeSettings, Scrollback, Settings, UsageSwitches,
};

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
    /// D12: background tray client at login.
    pub start_at_login: bool,
}

impl Default for App {
    fn default() -> Self {
        Self { start_at_login: true }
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
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            font_size: 13,
            line_height: LineHeight::DEFAULT,
            scrollback_lines: 10_000,
            scrollback_max_bytes: 8 * 1024 * 1024,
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
}

/// `[resume]` (D41).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Resume {
    pub enabled: bool,
    pub max_parallel_agents: u32,
    /// Keep the harnesses' session hooks installed (User decisions 2026-12-19); `false` removes them.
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
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            codex_no_daemon: CodexNoDaemon::Auto,
            check_updates: true,
        }
    }
}

/// `[notify]` (D30).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notify {
    pub os_toasts: bool,
}

impl Default for Notify {
    fn default() -> Self {
        Self { os_toasts: true }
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
    pub const ALL: [Section; 12] = [
        Section::App,
        Section::Terminal,
        Section::Shell,
        Section::ShellIntegration,
        Section::Environments,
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
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
    }

    pub fn contains(&self, section: Section) -> bool {
        self.changed.contains(&section)
    }
}

/// The OS a core runs on, which picks its `[shell]` entry (D24): `windows` for the native Windows core, `unix`
/// for a Linux core (native Linux or a WSL distro).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreOs {
    Windows,
    Unix,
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
            CoreOs::Windows => &self.shell.windows,
            CoreOs::Unix => &self.shell.unix,
        };
        let usage = &self.usage;
        Settings {
            shell: shell.clone(),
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

/// A problem that does not stop the file from being used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// A key or table the app does not know, as a dotted path (`usage.claude.bogus`).
    UnknownKey(String),
    /// The first-run template could not be written; defaults are in force.
    TemplateNotWritten(String),
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Warning::UnknownKey(path) => write!(f, "config.toml: unknown key `{path}` ignored"),
            Warning::TemplateNotWritten(why) => write!(f, "config.toml: could not write the default template: {why}"),
        }
    }
}

/// A problem that keeps the previous settings in force.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// The file is not valid TOML or a value has the wrong type.
    Parse(String),
    /// The file could not be read.
    Io(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Parse(why) => write!(f, "config.toml: {why}"),
            ConfigError::Io(why) => write!(f, "config.toml: {why}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Parses file contents. Unknown keys are collected as warnings and ignored; a syntax or type error is an error.
pub fn parse(text: &str) -> Result<(Config, Vec<Warning>), ConfigError> {
    let table: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| ConfigError::Parse(e.to_string()))?;
    let known = toml::Table::try_from(Config::default()).unwrap_or_default();
    let mut warnings = Vec::new();
    unknown_keys(&table, &known, "", &mut warnings);
    let config = table
        .try_into::<Config>()
        .map_err(|e| ConfigError::Parse(e.to_string()))?;
    Ok((config, warnings))
}

/// Walks `table` against the serialised defaults. `[keys]` holds free-form action ids and is never descended.
fn unknown_keys(table: &toml::Table, known: &toml::Table, prefix: &str, out: &mut Vec<Warning>) {
    for (key, value) in table {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match known.get(key) {
            None => out.push(Warning::UnknownKey(path)),
            Some(_) if path == Section::Keys.name() => {}
            Some(toml::Value::Table(known_inner)) => {
                if let toml::Value::Table(inner) = value {
                    unknown_keys(inner, known_inner, &path, out);
                }
            }
            Some(_) => {}
        }
    }
}

/// Modification time of the file, the only change signal (D52). `None`: the file does not exist.
pub type Stamp = Option<SystemTime>;

/// The disk, as the config loader needs it.
pub trait ConfigFs {
    /// Modification time; `Ok(None)` when the file does not exist.
    fn mtime(&self, path: &Path) -> io::Result<Stamp>;
    /// Contents; `Ok(None)` when the file does not exist.
    fn read(&self, path: &Path) -> io::Result<Option<String>>;
    /// Creates parent directories and the file, failing with `AlreadyExists` when it exists.
    fn create_new(&self, path: &Path, contents: &str) -> io::Result<()>;
}

/// A boxed file system, so the app can keep one loader type whatever disk it reads (the real one or a test's).
impl<T: ConfigFs + ?Sized> ConfigFs for Box<T> {
    fn mtime(&self, path: &Path) -> io::Result<Stamp> {
        (**self).mtime(path)
    }

    fn read(&self, path: &Path) -> io::Result<Option<String>> {
        (**self).read(path)
    }

    fn create_new(&self, path: &Path, contents: &str) -> io::Result<()> {
        (**self).create_new(path, contents)
    }
}

/// [`ConfigFs`] over `std::fs`.
#[derive(Debug, Clone, Copy, Default)]
pub struct StdFs;

impl ConfigFs for StdFs {
    fn mtime(&self, path: &Path) -> io::Result<Stamp> {
        match std::fs::metadata(path) {
            Ok(meta) => meta.modified().map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn read(&self, path: &Path) -> io::Result<Option<String>> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn create_new(&self, path: &Path, contents: &str) -> io::Result<()> {
        use std::io::Write;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(contents.as_bytes())
    }
}

/// Where the config file and the logs live, resolved from the instance layout's directories (D52).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigPaths {
    file: PathBuf,
    logs: PathBuf,
}

impl ConfigPaths {
    /// `config_dir` and `state_dir` are the layout's `config` and `state` (`app.log` and `core.log` live in the
    /// state directory).
    pub fn new(config_dir: &Path, state_dir: &Path) -> Self {
        Self {
            file: config_dir.join(FILE_NAME),
            logs: state_dir.to_path_buf(),
        }
    }

    /// `config.toml`.
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The folder "Open logs folder" shows.
    pub fn logs_dir(&self) -> &Path {
        &self.logs
    }
}

/// What triggered a reload check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The window gained focus: reload only when the file changed since the last load.
    Focus,
    /// The "Reload config" action (`config.reload`): reload regardless.
    Action,
}

/// The reload decision (AC-PROTO-46, AC-STATE-26): `last` is the stamp of the last load, `now` the current one.
pub fn should_reload(trigger: Trigger, last: Stamp, now: Stamp) -> bool {
    match trigger {
        Trigger::Action => true,
        Trigger::Focus => last != now,
    }
}

/// A successful (re)load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// Sections that differ from the config that was in force.
    pub diff: ConfigDiff,
    /// Unknown keys and other non-fatal problems.
    pub warnings: Vec<Warning>,
}

/// The outcome of a reload check. `Applied` and `Failed` are both reported to the user; only `Applied` is pushed
/// to the cores with `core.settings` (once per reload, whether or not the contents changed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reload {
    /// Nothing was read: a focus gain with an unchanged mtime.
    Skipped,
    /// The new settings are in force.
    Applied(Applied),
    /// The file could not be used; the previous settings stay in force.
    Failed(ConfigError),
}

/// Owns the settings in force and the stamp of the file they were read from.
pub struct ConfigLoader<F> {
    fs: F,
    paths: ConfigPaths,
    config: Config,
    stamp: Stamp,
}

impl<F: ConfigFs> ConfigLoader<F> {
    /// Startup: writes the template when the file does not exist, then loads. An unusable file leaves the
    /// defaults in force and is reported as `Failed`.
    pub fn start(fs: F, paths: ConfigPaths) -> (Self, Reload) {
        let mut loader = Self {
            fs,
            paths,
            config: Config::default(),
            stamp: None,
        };
        let template_error = loader.ensure_template().err();
        let mut result = loader.load();
        if let (Some(why), Reload::Applied(applied)) = (template_error, &mut result) {
            applied.warnings.push(Warning::TemplateNotWritten(why));
        }
        (loader, result)
    }

    /// The settings in force.
    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn paths(&self) -> &ConfigPaths {
        &self.paths
    }

    /// The window gained focus: reloads when the file's mtime differs from the last load.
    pub fn on_focus(&mut self) -> Reload {
        self.check(Trigger::Focus)
    }

    /// The "Reload config" action: reloads regardless of the mtime.
    pub fn reload(&mut self) -> Reload {
        self.check(Trigger::Action)
    }

    /// "Open config": the path to hand to the opener. A deleted file is recreated from the template first.
    pub fn open_config_path(&self) -> Result<PathBuf, ConfigError> {
        self.ensure_template().map_err(ConfigError::Io)?;
        Ok(self.paths.file().to_path_buf())
    }

    /// "Open logs folder": the folder to hand to the opener.
    pub fn logs_dir(&self) -> &Path {
        self.paths.logs_dir()
    }

    fn check(&mut self, trigger: Trigger) -> Reload {
        if trigger == Trigger::Focus {
            match self.fs.mtime(self.paths.file()) {
                Ok(now) if !should_reload(trigger, self.stamp, now) => return Reload::Skipped,
                Ok(_) => {}
                Err(e) => return Reload::Failed(ConfigError::Io(e.to_string())),
            }
        }
        self.load()
    }

    /// Reads the file and, when usable, makes it the config in force. The stamp is taken before the read so that
    /// a write racing with the read is picked up by the next focus.
    fn load(&mut self) -> Reload {
        let stamp = match self.fs.mtime(self.paths.file()) {
            Ok(stamp) => stamp,
            Err(e) => return Reload::Failed(ConfigError::Io(e.to_string())),
        };
        let text = match self.fs.read(self.paths.file()) {
            Ok(text) => text,
            Err(e) => return Reload::Failed(ConfigError::Io(e.to_string())),
        };
        // A missing file means defaults; a broken one is not retried until it changes again.
        self.stamp = stamp;
        let parsed = match text {
            Some(text) => parse(&text),
            None => Ok((Config::default(), Vec::new())),
        };
        match parsed {
            Ok((config, warnings)) => {
                let diff = self.config.diff(&config);
                self.config = config;
                Reload::Applied(Applied { diff, warnings })
            }
            Err(e) => Reload::Failed(e),
        }
    }

    /// Writes the template unless the file exists. The existing file is never touched.
    fn ensure_template(&self) -> Result<(), String> {
        match self.fs.create_new(self.paths.file(), TEMPLATE) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}
