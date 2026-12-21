//! The agent skill stub on the wire (M3.A14; D47, PLAN §Protocol, §Skill installation): `skill.status`,
//! `skill.install` and `skill.remove` act on the stub `SKILL.md` in the daemon's own environment and answer with
//! every requested target's state afterwards.

use serde::{Deserialize, Serialize};

/// `skill.status {}` → [`SkillStatus`] for both targets; read-only.
pub const SKILL_STATUS: &str = "skill.status";
/// `skill.install` [`SkillParams`] → [`SkillStatus`] of the requested targets after the write; `conflict` for a
/// `modified` target.
pub const SKILL_INSTALL: &str = "skill.install";
/// `skill.remove` [`SkillParams`] → [`SkillStatus`] of the requested targets after the delete; `conflict` for a
/// `modified` target.
pub const SKILL_REMOVE: &str = "skill.remove";

/// A harness family's skill root: Claude Code (`~/.claude/skills`) or Codex / Pi / omp (`~/.agents/skills`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillTarget {
    Claude,
    Agents,
    /// A target a newer build names; nothing is written for it.
    #[serde(other)]
    Unknown,
}

impl SkillTarget {
    /// Every target, in reply order.
    pub const ALL: [SkillTarget; 2] = [SkillTarget::Claude, SkillTarget::Agents];
}

/// The stub's state in one target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillState {
    /// No `SKILL.md`.
    NotInstalled,
    /// This build's stub, unchanged.
    Installed,
    /// A stub an earlier build wrote, unchanged since.
    UpdateAvailable,
    /// Edited, unmarked or unreadable: never overwritten or deleted.
    Modified,
    /// A state a newer daemon sends; like [`SkillState::Modified`], nothing is offered for it.
    #[serde(other)]
    Unknown,
}

/// `skill.install` / `skill.remove` params: one target, or both when omitted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<SkillTarget>,
}

/// One target's row: its `SKILL.md` path in the daemon's environment and its state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillRow {
    pub target: SkillTarget,
    pub path: String,
    pub state: SkillState,
}

/// The result of every `skill.*` method.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillStatus {
    pub targets: Vec<SkillRow>,
}
