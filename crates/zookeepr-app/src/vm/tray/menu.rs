//! What the tray icon says (AC-TRAY-02, AC-TRAY-28 to 31): its menu, the counts of its tooltip and whether an agent needs
//! the user.
//!
//! - Top to bottom: how many agents wait for the user's answer before they come back; the agents that need the user, at
//!   most [`AGENTS`], the longest waiting first, then `+N more`; the counts of the others; each provider's tightest limit; Open, Settings and an update when there is one; the two ways to
//!   quit. What has nothing to say has no row.
//! - Only environments whose terminals are live count, as in the rail's badges.
//! - [`Menu`] follows the app's lists and tells whether a change shows. The platform keeps only the [`View`] and sends
//!   back a row's id. An agent's row keeps its id as long as its tab is there, so a click in a menu that was open while the
//!   agents changed opens the tab it named.

use std::borrow::Cow;

use crate::vm::agents::{DOT, Session, attention};
use crate::vm::close::TrayCommand;
use crate::vm::status::{self, counts_blocked};
use crate::vm::tabs::{TabStatus, place_line, short_name};

/// `limits.tray_agents`: the agents named before `+N more`.
const AGENTS: usize = 3;
/// `limits.tray_name_max_chars`: a longer program, project or worktree name is cut.
const NAME_MAX_CHARS: usize = 32;

/// `copy.tray_open`.
pub const OPEN: &str = "Open zookeepr";
/// `copy.tray_settings`.
pub const SETTINGS: &str = "Settings";
/// `copy.tray_update`.
const UPDATE: &str = "Update to {version}…";
/// `copy.tray_quit`.
pub const QUIT: &str = "Quit (terminals keep running)";
/// `copy.tray_quit_stop`, without a running terminal.
pub const QUIT_STOP: &str = "Quit and stop all terminals";
/// `copy.tray_quit_stop_count`.
const QUIT_STOP_COUNT: &str = "Quit and stop all terminals ({n})";
/// `copy.tray_answer`.
const ANSWER: &str = "1 agent waits for your answer";
/// `copy.tray_answer_count`.
const ANSWER_COUNT: &str = "{n} agents wait for your answer";
/// `copy.tray_more`.
pub(crate) const MORE: &str = "+{n} more";

// The rows' ids; 0 is the menu itself in `com.canonical.dbusmenu`.
const MORE_ID: i32 = 1;
const COUNTS_ID: i32 = 2;
const USAGE_ID: i32 = 3;
const TOP_LINE_ID: i32 = 4;
const OPEN_ID: i32 = 5;
const SETTINGS_ID: i32 = 6;
const UPDATE_ID: i32 = 7;
const BOTTOM_LINE_ID: i32 = 8;
const QUIT_ID: i32 = 9;
const QUIT_STOP_ID: i32 = 10;
const ANSWER_ID: i32 = 11;
/// The first agent row's.
const FIRST_AGENT_ID: i32 = 100;

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Item,
    /// The bold item, which a left click on the icon runs too.
    Default,
    /// A line that only tells something.
    Note,
    Separator,
}

/// One row of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: i32,
    pub kind: Kind,
    /// Empty for a separator.
    pub text: String,
}

/// What the platform shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub rows: Vec<Row>,
    /// `2 agents wait for your answer · 2 blocked · 3 working · 1 done`; empty while no agent is any of it.
    pub counts: String,
    /// An agent needs the user: the icon's dot.
    pub attention: bool,
}

impl View {
    /// The icon's tooltip under the app's `title`.
    pub fn tooltip(&self, title: &str) -> String {
        if self.counts.is_empty() {
            title.to_owned()
        } else {
            format!("{title}{DOT}{}", self.counts)
        }
    }
}

/// What a click on a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Command(TrayCommand),
    /// The window with the settings page.
    Settings,
    /// The window with the update card.
    Update,
    /// The window with the question sessions wait for.
    Question,
    /// The window with this tab, as a click on its notification.
    Tab {
        env: String,
        tab: String,
    },
}

/// What the menu is made from.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts<'a> {
    /// The terminals of every environment on the rail.
    pub sessions: &'a [Session],
    /// The resuming ones among them that wait for the user's answer
    /// ([`crate::vm::session_updates::SessionUpdates::unanswered`]).
    pub unanswered: usize,
    /// Each provider's tightest limit ([`crate::vm::usage::tightest_line`]).
    pub usage: Option<&'a str>,
    /// The newer version there is.
    pub update: Option<&'a str>,
    /// The running terminals of the connected environments.
    pub terminals: usize,
}

/// The menu as last built.
#[derive(Clone, Debug)]
pub struct Menu {
    view: View,
    /// `(id, env, tab)` of every agent row shown so far whose tab is still there: a menu that is open may show it.
    agents: Vec<(i32, String, String)>,
    next: i32,
}

impl Default for Menu {
    fn default() -> Menu {
        let mut menu = Menu {
            view: View {
                rows: Vec::new(),
                counts: String::new(),
                attention: false,
            },
            agents: Vec::new(),
            next: FIRST_AGENT_ID,
        };
        menu.follow(Facts::default());
        menu
    }
}

impl Menu {
    pub fn view(&self) -> &View {
        &self.view
    }

    /// Builds the menu from `facts`; true when it shows anything new.
    pub fn follow(&mut self, facts: Facts<'_>) -> bool {
        let waiting: Vec<&Session> = attention(facts.sessions)
            .into_iter()
            .filter(|s| s.status.is_some_and(counts_blocked))
            .collect();
        let others = counts(facts.sessions, facts.unanswered);
        let answer = match facts.unanswered {
            0 => None,
            1 => Some(ANSWER.to_owned()),
            n => Some(ANSWER_COUNT.replace("{n}", &n.to_string())),
        };
        let listed = |env: &str, tab: &str| facts.sessions.iter().any(|s| s.tab == tab && s.env == env);
        self.agents.retain(|(_, env, tab)| listed(env, tab));
        let mut rows = Vec::new();
        rows.extend(answer.iter().map(|text| Row {
            id: ANSWER_ID,
            kind: Kind::Item,
            text: text.clone(),
        }));
        for agent in waiting.iter().take(AGENTS) {
            rows.push(Row {
                id: self.id_of(agent),
                kind: Kind::Item,
                text: label(agent),
            });
        }
        let mut row = |id, kind, text: &str| {
            rows.push(Row {
                id,
                kind,
                text: text.to_owned(),
            });
        };
        let more = waiting.len().saturating_sub(AGENTS);
        if more > 0 {
            row(MORE_ID, Kind::Item, &MORE.replace("{n}", &more.to_string()));
        }
        if !others.is_empty() {
            row(COUNTS_ID, Kind::Note, &others);
        }
        if let Some(usage) = facts.usage {
            row(USAGE_ID, Kind::Note, usage);
        }
        if answer.is_some() || !waiting.is_empty() || !others.is_empty() || facts.usage.is_some() {
            row(TOP_LINE_ID, Kind::Separator, "");
        }
        row(OPEN_ID, Kind::Default, OPEN);
        row(SETTINGS_ID, Kind::Item, SETTINGS);
        if let Some(version) = facts.update {
            row(UPDATE_ID, Kind::Item, &UPDATE.replace("{version}", version));
        }
        row(BOTTOM_LINE_ID, Kind::Separator, "");
        row(QUIT_ID, Kind::Item, QUIT);
        match facts.terminals {
            0 => row(QUIT_STOP_ID, Kind::Item, QUIT_STOP),
            n => row(
                QUIT_STOP_ID,
                Kind::Item,
                &QUIT_STOP_COUNT.replace("{n}", &n.to_string()),
            ),
        }
        let blocked = count(waiting.len(), TabStatus::Blocked);
        let view = View {
            rows,
            attention: answer.is_some() || !waiting.is_empty(),
            counts: join(
                answer
                    .into_iter()
                    .chain(blocked)
                    .chain((!others.is_empty()).then_some(others)),
            ),
        };
        let changed = view != self.view;
        self.view = view;
        changed
    }

    /// What a click on row `id` does, also one that left the menu since; `None` for a line that only tells something.
    pub fn action(&self, id: i32) -> Option<Action> {
        Some(match id {
            // The window lists them all under Attention.
            MORE_ID | OPEN_ID => Action::Command(TrayCommand::Open),
            ANSWER_ID => Action::Question,
            SETTINGS_ID => Action::Settings,
            UPDATE_ID => Action::Update,
            QUIT_ID => Action::Command(TrayCommand::Quit),
            QUIT_STOP_ID => Action::Command(TrayCommand::QuitAndStop),
            _ => match self.agents.iter().find(|(agent, ..)| *agent == id) {
                Some((_, env, tab)) => Action::Tab {
                    env: env.clone(),
                    tab: tab.clone(),
                },
                // Its tab is gone.
                None if (FIRST_AGENT_ID..self.next).contains(&id) => Action::Command(TrayCommand::Open),
                None => return None,
            },
        })
    }

    fn id_of(&mut self, agent: &Session) -> i32 {
        let known = self
            .agents
            .iter()
            .find(|(_, env, tab)| *env == agent.env && *tab == agent.tab);
        if let Some((id, ..)) = known {
            return *id;
        }
        let id = self.next;
        self.next += 1;
        self.agents.push((id, agent.env.clone(), agent.tab.clone()));
        id
    }
}

/// An agent's row: `Claude Code · zookeepr › ui-mockups`; outside every project the folder stands for both.
fn label(agent: &Session) -> String {
    let name = |raw: &str| short_name(raw, NAME_MAX_CHARS);
    let worktree = name(&agent.worktree_name);
    let place = agent
        .project_name
        .as_deref()
        .and_then(|project| place_line(&name(project), &worktree));
    let parts = [name(agent.harness.name()), place.unwrap_or(worktree)];
    join(parts.into_iter().filter(|part| !part.is_empty()))
}

/// The agents that do not need the user: `3 working · 1 done`; `unanswered` of the resuming ones do. An idle one is the
/// normal state and goes unmentioned, as on the rail.
fn counts(sessions: &[Session], unanswered: usize) -> String {
    let of = |status| {
        let agents = sessions.iter().filter(|s| !s.stale && s.status == Some(status));
        let told = if status == TabStatus::Resuming { unanswered } else { 0 };
        count(agents.count().saturating_sub(told), status)
    };
    let shown = [TabStatus::Working, TabStatus::Resuming, TabStatus::Done];
    join(shown.into_iter().filter_map(of))
}

fn count(n: usize, status: TabStatus) -> Option<String> {
    (n > 0).then(|| format!("{n} {}", status::name(status).to_lowercase()))
}

fn join(parts: impl Iterator<Item = String>) -> String {
    parts.collect::<Vec<_>>().join(DOT)
}

/// `text` for a menu in which `marker` underlines the next letter: written twice it stands for itself.
pub fn literal(text: &str, marker: char) -> Cow<'_, str> {
    if text.contains(marker) {
        Cow::Owned(text.replace(marker, &format!("{marker}{marker}")))
    } else {
        Cow::Borrowed(text)
    }
}

#[cfg(test)]
#[path = "menu_tests.rs"]
mod tests;
