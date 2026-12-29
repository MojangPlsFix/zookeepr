//! `core.settings`: what of `config.toml` the daemon follows. [`crate::msg`] exports it too.

use serde::{Deserialize, Serialize};

use crate::closed::ClosedLimits;
use crate::msg::{AutoBool, UsageSwitches};
use crate::variables::Variables;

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
    /// `[terminal] closed_tabs` and `closed_tab_days`.
    pub closed: ClosedLimits,
    /// The user's variables for new terminals, those of this environment.
    #[serde(skip_serializing_if = "Variables::is_empty")]
    pub variables: Variables,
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
            closed: ClosedLimits::default(),
            variables: Variables::default(),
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
    /// `[resume] harness_hooks` (User decisions 2026-12-19): the daemon keeps the session hooks of the agents the user
    /// set up; `false` removes them and lets none in.
    pub harness_hooks: bool,
}

impl Default for ResumeSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_parallel_agents: DEFAULT_MAX_PARALLEL_AGENTS,
            harness_hooks: true,
        }
    }
}

/// `[agents]` (D40).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    pub codex_no_daemon: AutoBool,
    /// `[agents] check_updates` (User decisions 2026-12-22): the daemon asks the harnesses' publishers, at most daily,
    /// which version is the newest; `false` asks nothing.
    pub check_updates: bool,
    /// `[agents] update_before_resume` (User decisions 2026-12-22): whether an outdated agent is updated before its lost
    /// sessions come back. Absent from an app that cannot ask: they come back at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_before_resume: Option<UpdateBeforeResume>,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            codex_no_daemon: AutoBool::Auto,
            check_updates: true,
            update_before_resume: None,
        }
    }
}

/// What happens to an outdated agent before its lost sessions come back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateBeforeResume {
    /// The app asks, once per start of the core.
    Ask,
    Always,
    /// Also a word a newer build sends: nothing is updated or held back on a guess.
    #[default]
    #[serde(other)]
    Never,
}
