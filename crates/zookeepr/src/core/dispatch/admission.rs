//! What admitting a decided action does to the daemon's admission (D11): an accepted stop closes it, so nothing is
//! admitted after `restart_if_idle` (or any stop) said yes; a launch or a mutation is pending work from its
//! admission until it is done, so `restart_if_idle` never slips into one. The IO shell (`ipc::hub`) applies it under
//! the registry lock the decision was made in.

use super::{Action, ProjectOp, SetupOp, TermOp};
use crate::skill::Op as SkillOp;

/// The effect of admitting an [`Action`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    /// Nothing to reserve.
    None,
    /// A launch or a mutation: pending work until it is performed.
    Work,
    /// An accepted `core.stop` or `core.restart`: every later request is answered `busy`.
    Close,
}

impl Action {
    /// What admitting this action does.
    pub fn admission(&self) -> Admission {
        match self {
            Action::Stop { .. } => Admission::Close,
            Action::Long { .. } => Admission::Work,
            Action::Terminal { op, .. } if op.launches() => Admission::Work,
            Action::Project { op, .. } if op.mutates() => Admission::Work,
            Action::Files(_, op, _) if op.writes() => Admission::Work,
            Action::Skill {
                op: SkillOp::Install(_) | SkillOp::Remove(_),
                ..
            }
            | Action::Setup {
                op: SetupOp::Install(_) | SetupOp::Remove(_) | SetupOp::Answer(_),
                ..
            } => Admission::Work,
            _ => Admission::None,
        }
    }
}

impl TermOp {
    /// Whether it starts programs (`terminal.new`, `agent.spawn`, `terminal.resume`, `agent.restart`,
    /// `core.resume_all`), or moves them (`core.linger`).
    fn launches(&self) -> bool {
        matches!(
            self,
            TermOp::New { .. }
                | TermOp::Spawn { .. }
                | TermOp::Resume(_)
                | TermOp::Restart(_)
                | TermOp::ResumeAll
                | TermOp::Linger
        )
    }
}

impl ProjectOp {
    /// Whether it changes the workspace (every method but the listings and lookups).
    fn mutates(&self) -> bool {
        !matches!(
            self,
            ProjectOp::List
                | ProjectOp::WorktreeList(_)
                | ProjectOp::WorktreeCurrent(_)
                | ProjectOp::WorktreeBranches(_)
                | ProjectOp::ClonePlan(_)
                | ProjectOp::CloneCancel(_)
        )
    }
}
