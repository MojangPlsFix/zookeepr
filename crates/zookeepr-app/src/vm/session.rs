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
            jump.targets.push((
                key(session),
                Target {
                    env: session.env.clone(),
                    project: session.project.clone(),
                    worktree: session.worktree.clone(),
                    tab: session.tab.clone(),
                },
            ));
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
