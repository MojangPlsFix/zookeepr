//! Places to go to (M3.U11; D30b; AC-PAL-18, AC-PAL-19): a tab, a worktree or a project of an environment, and the
//! jump that waits until a stopped environment runs. The search (`vm/search.rs`), Attention, Agents and a
//! notification click go there.

use zookeepr_proto::model::{ProjectView, Worktree};
use zookeepr_proto::msg::TerminalInfo;

use crate::vm::agents::Session;

/// A place: the tab, else the worktree, else the project (its first worktree).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub env: String,
    pub project: Option<String>,
    pub worktree: Option<String>,
    pub tab: Option<String>,
}

impl Target {
    /// The place of `session`: its environment, project, worktree and tab.
    pub fn of(session: &Session) -> Target {
        Target {
            env: session.env.clone(),
            project: session.project.clone(),
            worktree: session.worktree.clone(),
            tab: Some(session.tab.clone()),
        }
    }
}

/// The worktree a focus request (`app.activate`, `focus_requested`) from environment `env` shows: the one it names,
/// else the named terminal's own, so its tab is in the strip (`terminal new --focus` names only the terminal; AC-KEY-12).
pub fn focus_worktree(
    named: Option<String>,
    terminal: Option<&str>,
    env: &str,
    sessions: &[Session],
) -> Option<String> {
    named.or_else(|| {
        let tab = terminal?;
        sessions.iter().find(|s| s.env == env && s.tab == tab)?.worktree.clone()
    })
}

/// A jump into an environment that has not connected yet (a stopped distro, AC-PAL-18): the target is kept through
/// the start confirmation and until the environment's lists arrive, then the jump is made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Jump {
    #[default]
    Idle,
    /// The start confirmation is open for this target.
    Asking(Target),
    /// The environment is starting: the jump waits for its lists.
    Waiting(Target),
}

impl Jump {
    /// The jump to `target` waits on the open start confirmation.
    pub fn ask(&mut self, target: Target) {
        *self = Jump::Asking(target);
    }

    /// The jump to `target` waits for an environment already starting.
    pub fn wait(&mut self, target: Target) {
        *self = Jump::Waiting(target);
    }

    /// The confirmation closed without starting anything.
    pub fn dismiss(&mut self) {
        if matches!(self, Jump::Asking(_)) {
            *self = Jump::Idle;
        }
    }

    /// The confirmation started environment `env`: a jump asked for it now waits for its lists.
    pub fn confirm(&mut self, env: &str) {
        if let Jump::Asking(target) = self
            && target.env == env
        {
            *self = Jump::Waiting(target.clone());
        }
    }

    /// The user went to environment `env`: a jump to another one is dropped.
    pub fn moved_to(&mut self, env: &str) {
        if let Jump::Asking(target) | Jump::Waiting(target) = self
            && target.env != env
        {
            *self = Jump::Idle;
        }
    }

    /// The core of environment `env` is given up: a jump that waits for it is over. One whose start is still to be confirmed is not.
    pub fn given_up(&mut self, env: &str) {
        if matches!(self, Jump::Waiting(target) if target.env == env) {
            *self = Jump::Idle;
        }
    }

    /// Nothing is pending any more.
    pub fn cancel(&mut self) {
        *self = Jump::Idle;
    }

    /// The target to jump to now: a waiting one of environment `env` that `listed` finds.
    pub fn due(&mut self, env: &str, listed: impl FnOnce(&Target) -> bool) -> Option<Target> {
        let Jump::Waiting(target) = self else { return None };
        if target.env != env || !listed(target) {
            return None;
        }
        let target = target.clone();
        *self = Jump::Idle;
        Some(target)
    }
}

/// Whether what `target` names (its tab, worktree and project, each when it has one) is in an environment's lists.
pub fn listed(target: &Target, terminals: &[TerminalInfo], projects: &[ProjectView], worktrees: &[Worktree]) -> bool {
    let named = |id: &Option<String>, found: &dyn Fn(&str) -> bool| id.as_deref().is_none_or(found);
    named(&target.tab, &|id| terminals.iter().any(|t| t.id.as_str() == id))
        && named(&target.worktree, &|id| worktrees.iter().any(|w| w.id.as_str() == id))
        && named(&target.project, &|id| {
            projects.iter().any(|p| p.project.id.as_str() == id)
        })
}

#[cfg(test)]
#[path = "session_tests.rs"]
pub(crate) mod tests;
