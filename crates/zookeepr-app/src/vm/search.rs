//! The search (M2.U4, M3.U11; D30b as amended 2026-12-22; AC-PAL-15, AC-PAL-16, AC-PAL-19, AC-PAL-25, AC-PAL-26): the
//! open tabs, projects and worktrees of every environment the rail shows, as two-line palette rows.
//!
//! - A tab reads status glyph · `colors.muted` harness icon · title, then `Env › project › worktree · message`
//!   (`type.roles.secondary`), with the time since the agent's last status change as its end text. A project reads
//!   folder icon · name, then `Env`; a worktree branch icon · name · branch, then `Env › project`; their end text says
//!   which of the two they are.
//! - Before anything is typed only tabs are listed, by recency: the latest status change first, then the terminals
//!   without a status record, in the panel's stable order (`vm::agents`).
//! - A query lists the rows that hold it as one run, case-insensitively; scattered letters do not match, so `plan`
//!   finds `Update PLAN.md` but not `codex` on `login`. First come the rows it names (a tab by its title or harness, a
//!   project by its name or alias, a worktree by its name, alias or branch), then the tabs it finds only by their place
//!   or message. Within both, tabs come first, by recency, then each environment's projects, each followed by its
//!   worktrees. Matches are highlighted in both lines (R4).
//! - The Attention `+N` entry opens the search on the items the strip does not show (AC-PANEL-21).

use zookeepr_proto::model::{ProjectKind, ProjectView, Style, Worktree};

use crate::icons::Icon;
use crate::vm::agents::{CRUMB, DOT, EnvLists, Session, by_recency};
use crate::vm::jump::project_name;
use crate::vm::palette::{Group, Lead, PaletteItem, Ranked, run_match};
use crate::vm::session::Target;

const SESSION: &str = "session:";
const PROJECT: &str = "project:";
const WORKTREE: &str = "wt:";
/// `copy.search_end_project`, `copy.search_end_worktree`: what a row without a time is.
pub const PROJECT_END: &str = "Project";
pub const WORKTREE_END: &str = "Worktree";

/// The open search: its rows and where each of them goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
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
        .lead(Lead::Found {
            status: session.status,
            icon: session.harness.icon(),
            style: session.style.clone(),
        })
        .second(second, Vec::new())
        .keywords(format!("{} {}", session.harness.name(), session.harness.id()));
    match session.age(now_ms) {
        Some(age) => item.end(age),
        None => item,
    }
}

/// A project's or worktree's row: listed only once something is typed.
fn place(key: String, name: &str, icon: Icon, second: String, end: &'static str) -> PaletteItem {
    PaletteItem::new(key, name.to_owned())
        .group(Group::Choices)
        .lead(Lead::Found {
            status: None,
            icon,
            style: Style::default(),
        })
        .second(second, Vec::new())
        .end(end)
        .typed_only()
}

fn project_item(key: String, env: &EnvLists<'_>, project: &ProjectView) -> PaletteItem {
    let item = place(
        key,
        project_name(project),
        Icon::Folder,
        env.label.to_owned(),
        PROJECT_END,
    );
    match project.project.alias {
        Some(_) => item.keywords(project.project.name.clone()),
        None => item,
    }
}

fn worktree_item(key: String, env: &EnvLists<'_>, project: &ProjectView, worktree: &Worktree) -> PaletteItem {
    let name = worktree.display_name();
    let second = format!("{}{CRUMB}{}", env.label, project_name(project));
    let item = place(key, name, Icon::Branch, second, WORKTREE_END);
    match worktree.branch_beside() {
        Some(branch) => item.detail(branch.to_owned()),
        None => item,
    }
}

/// Whether `worktree` has a row beside its `project`'s: not one taken off the list, nor a folder project's only one, which
/// is the project itself unless the user named it.
fn has_row(project: &ProjectView, worktree: &Worktree) -> bool {
    worktree.project == project.project.id
        && !worktree.hidden
        && (project.project.kind != ProjectKind::Folder || worktree.alias.is_some())
}

impl Search {
    /// The search over `sessions` (the tabs of `envs`) and the projects and worktrees of `envs`.
    pub fn new(sessions: &[Session], envs: &[EnvLists<'_>], now_ms: u64) -> Search {
        let mut search = Search::default();
        for session in by_recency(sessions) {
            search.push(item(session, now_ms), Target::of(session));
        }
        for env in envs {
            let mut projects: Vec<&ProjectView> = env.projects.iter().collect();
            projects.sort_by_key(|p| p.project.order);
            for project in projects {
                let id = &project.project.id;
                let target = |worktree: Option<&Worktree>| Target {
                    env: env.id.to_owned(),
                    project: Some(id.as_str().to_owned()),
                    worktree: worktree.map(|w| w.id.as_str().to_owned()),
                    tab: None,
                };
                let key = format!("{PROJECT}{}/{}", env.id, id.as_str());
                search.push(project_item(key, env, project), target(None));
                for worktree in env.worktrees.iter().filter(|w| has_row(project, w)) {
                    let key = format!("{WORKTREE}{}/{}", env.id, worktree.id.as_str());
                    search.push(worktree_item(key, env, project, worktree), target(Some(worktree)));
                }
            }
        }
        search
    }

    fn push(&mut self, item: PaletteItem, target: Target) {
        self.targets.push((item.id.to_string(), target));
        self.items.push(item);
    }

    /// Lists only `tabs`, in that order, until something is typed.
    pub fn starting_with(mut self, tabs: &[&Session]) -> Search {
        let keys: Vec<String> = tabs.iter().map(|s| key(s)).collect();
        let at = |id: &str| keys.iter().position(|k| k == id).unwrap_or(keys.len());
        for item in &mut self.items {
            item.typed_only = at(&item.id) == keys.len();
        }
        self.items.sort_by_key(|item| at(&item.id));
        self
    }

    /// The rows, for the palette to hold; [`Search::resolve`] still knows their targets.
    pub fn take_items(&mut self) -> Vec<PaletteItem> {
        std::mem::take(&mut self.items)
    }

    /// Where the row `key` goes.
    pub fn resolve(&self, key: &str) -> Option<&Target> {
        self.targets.iter().find(|(k, _)| k == key).map(|(_, target)| target)
    }
}

/// `item`'s match for `query`, and whether the query names it (its title, detail or keywords hold it) rather than only
/// a tab's place or message.
fn matched(query: &str, index: usize, item: &PaletteItem) -> Option<(bool, Ranked)> {
    let title = run_match(query, &item.title);
    let detail = item.detail.as_deref().and_then(|d| run_match(query, d));
    let hidden = item.keywords.as_deref().and_then(|k| run_match(query, k));
    // A project's rows would otherwise all follow it: only a tab is found by where it is.
    let second = item
        .second
        .as_ref()
        .filter(|_| item.id.starts_with(SESSION))
        .and_then(|line| run_match(query, &line.text));
    let named = title.is_some() || detail.is_some() || hidden.is_some();
    (named || second.is_some()).then(|| {
        let ranked = Ranked {
            index,
            ranges: title.unwrap_or_default(),
            detail: detail.unwrap_or_default(),
            second: second.unwrap_or_default(),
        };
        (named, ranked)
    })
}

/// The rows of `items` for `query`, with their matched spans: the ones it names, then the tabs it finds by place or
/// message, each in item order.
pub fn rank(query: &str, items: &[PaletteItem]) -> Vec<Ranked> {
    let (named, found): (Vec<_>, Vec<_>) = items
        .iter()
        .enumerate()
        .filter(|(_, item)| !query.is_empty() || !item.typed_only)
        .filter_map(|(index, item)| matched(query, index, item))
        .partition(|(named, _)| *named);
    named.into_iter().chain(found).map(|(_, ranked)| ranked).collect()
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
