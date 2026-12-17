//! Go to session (M3.U11; D30b; AC-PAL-15, AC-PAL-16, AC-PAL-25, AC-PAL-26): every terminal and agent tab of every
//! environment the rail shows, as two-line palette rows.
//!
//! - A row reads status glyph · `colors.muted` harness icon · title, then `Env › project › worktree · message`
//!   (`type.roles.secondary`), with the time since the agent's last status change as its end text.
//! - Rows come by recency: the latest status change first, then the terminals without a status record, in the
//!   panel's stable order (`vm::agents`). A query keeps that order and lists the rows whose title, second line
//!   (worktree, message) or harness name holds it as one run, case-insensitively; scattered letters do not match,
//!   so `plan` finds `Update PLAN.md` but not `codex` on `login`. Matches are highlighted in both lines (R4).
//! - The Attention `+N` entry opens the same mode over the items the strip does not show (AC-PANEL-21).

use zookeepr_proto::model::Worktree;
use zookeepr_proto::msg::TerminalInfo;

use crate::vm::agents::{DOT, Session};
use crate::vm::palette::{Group, Lead, PaletteItem, Ranked, run_match};

const SESSION: &str = "session:";

/// The place a row stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub env: String,
    pub project: Option<String>,
    pub worktree: Option<String>,
    pub tab: String,
}

impl Target {
    /// The place of `session`: its environment, project, worktree and tab.
    pub fn of(session: &Session) -> Target {
        Target {
            env: session.env.clone(),
            project: session.project.clone(),
            worktree: session.worktree.clone(),
            tab: session.tab.clone(),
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

    /// Nothing is pending any more.
    pub fn cancel(&mut self) {
        *self = Jump::Idle;
    }

    /// The target to jump to now: a waiting one of environment `env` whose tab and worktree `listed` finds.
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

/// Whether `target`'s tab, and its worktree when it has one, are in an environment's lists.
pub fn listed(target: &Target, terminals: &[TerminalInfo], worktrees: &[Worktree]) -> bool {
    terminals.iter().any(|t| t.id.as_str() == target.tab)
        && target
            .worktree
            .as_deref()
            .is_none_or(|w| worktrees.iter().any(|x| x.id.as_str() == w))
}

/// The open Go to session palette: its rows and their targets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GoToSession {
    targets: Vec<(String, Target)>,
    items: Vec<PaletteItem>,
}

/// The row key of `session`: the same tab id may exist in two environments.
pub fn key(session: &Session) -> String {
    format!("{SESSION}{}/{}", session.env, session.tab)
}

/// The palette row of `session` at wall time `now_ms`.
pub fn item(session: &Session, now_ms: u64) -> PaletteItem {
    let mut second = session.place();
    if let Some(msg) = &session.msg {
        second.push_str(DOT);
        second.push_str(msg);
    }
    let item = PaletteItem::new(key(session), session.title.clone())
        .group(Group::Choices)
        .lead(Lead::Agent {
            status: session.status,
            icon: session.harness.glyph(),
        })
        .second(second, Vec::new())
        .keywords(format!("{} {}", session.harness.name(), session.harness.id()));
    match session.age(now_ms) {
        Some(age) => item.end(age),
        None => item,
    }
}

impl GoToSession {
    /// The rows of `sessions`, in the given order.
    pub fn new(sessions: &[&Session], now_ms: u64) -> GoToSession {
        let mut jump = GoToSession::default();
        for session in sessions {
            jump.items.push(item(session, now_ms));
            jump.targets.push((key(session), Target::of(session)));
        }
        jump
    }

    pub fn items(&self) -> Vec<PaletteItem> {
        self.items.clone()
    }

    /// What the row `key` stands for.
    pub fn resolve(&self, key: &str) -> Option<&Target> {
        self.targets.iter().find(|(k, _)| k == key).map(|(_, target)| target)
    }
}

/// The rows of `items` that hold `query` as one run in their title, second line or keywords, in item order, with
/// the matched spans of the title and the second line.
pub fn rank(query: &str, items: &[PaletteItem]) -> Vec<Ranked> {
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let title = run_match(query, &item.title);
            let second = item.second.as_ref().and_then(|line| run_match(query, &line.text));
            let hidden = item.keywords.as_deref().and_then(|k| run_match(query, k));
            if title.is_none() && second.is_none() && hidden.is_none() {
                return None;
            }
            Some(Ranked {
                index,
                ranges: title.unwrap_or_default(),
                detail: Vec::new(),
                second: second.unwrap_or_default(),
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
