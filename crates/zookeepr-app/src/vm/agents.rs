//! Sessions across environments (M3.U1, M3.U2, M3.U11; D26, D30, D30b, D39; PLAN §Panel and rail, §Attention and
//! notifications): every terminal of every environment the rail shows, in one stable order, and the two panel
//! lists drawn from it.
//!
//! - Order (AC-PANEL-24): environment (rail order) → project (user order) → worktree (user order) → tab (the
//!   daemon's order); a terminal outside every listed worktree follows its environment's worktrees. Urgency never
//!   reorders it; that is the Attention strip's job.
//! - An agent is a terminal with a harness (`agent spawn`, or an OSC 7501 `app` naming one) or a status record. The
//!   Agents list holds them all, cached data of stopped environments included (AC-PANEL-25); past its height cap
//!   the idle ones fold into one `+n idle` row (AC-PANEL-26). What the user pinned has a section of its own (`vm/pinned.rs`).
//! - Attention (AC-PANEL-20): the blocked agents (an unseen error counts) oldest first, then the done-unseen ones
//!   oldest first. A stale environment (drawn from its snapshot, M2.D2) raises none: its statuses are old news.
//!   The app derives the strip from the daemons' `status` records; the attention events of M3.A11 are for
//!   notifications.

use std::cmp::Reverse;

use zookeepr_proto::model::{ProjectView, StatusView, Style, Worktree};
use zookeepr_proto::msg::TerminalInfo;

use crate::vm::attention::can_mark_unread;
use crate::vm::jump::project_name;
use crate::vm::new_worktree::age;
use crate::vm::resume;
use crate::vm::status::{self, counts_blocked};
use crate::vm::tabs::{Harness, TabStatus, sanitize_title};

/// Between the environment, project and worktree of a session's place (`WSL · Ubuntu › zookeepr › main`).
pub const CRUMB: &str = " › ";
/// Between a session's place and its agent message.
pub const DOT: &str = " · ";

/// What the mark of a pinned row says.
pub const PINNED: &str = "Pinned";

/// One environment's lists, as the rail shows it.
#[derive(Clone, Copy, Debug)]
pub struct EnvLists<'a> {
    pub id: &'a str,
    /// The rail's label (`WSL · Ubuntu`, `Windows`).
    pub label: &'a str,
    /// Drawn from the environment's snapshot, not (yet) from its core.
    pub stale: bool,
    /// No agent here ranks as waiting since before this (Unix ms): a server's could claim any time. 0 for this computer's.
    pub known_ms: u64,
    pub projects: &'a [ProjectView],
    pub worktrees: &'a [Worktree],
    pub terminals: &'a [TerminalInfo],
}

/// One terminal of one environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub env: String,
    pub env_label: String,
    pub stale: bool,
    pub project: Option<String>,
    pub project_name: Option<String>,
    pub worktree: Option<String>,
    /// The worktree's display name (alias, name, branch), or the last part of a path outside every worktree.
    pub worktree_name: String,
    /// Shown dim beside a label that is a worktree's name and does not say it ([`Worktree::branch_beside`]).
    pub branch: Option<String>,
    /// An agent row's label: a main checkout reads as its project, a linked worktree as itself (c3:234).
    pub label: String,
    pub tab: String,
    pub title: String,
    /// The program's icon: an agent harness, else the shell's.
    pub harness: Harness,
    pub agent: bool,
    /// The user pinned its tab.
    pub pinned: bool,
    /// The icon and colour the user gave its tab. The lists of agents show `harness` whatever he chose.
    pub style: Style,
    pub status: Option<TabStatus>,
    /// Its latest finished turn was seen: `agent.mark_unread` applies ([`can_mark_unread`]).
    pub markable: bool,
    /// The sanitized agent message (AC-PANEL-23).
    pub msg: Option<String>,
    /// The last status change (Unix ms) when there is a status record, else the terminal's last activity (its last
    /// PTY output, else its start): what a shell row's time reads (`TerminalInfo::last_active_ms`).
    pub since_ms: Option<u64>,
    /// Its environment's [`EnvLists::known_ms`]: for its rank in Attention only.
    pub known_ms: u64,
}

impl Session {
    /// `Env › project › worktree`.
    pub fn place(&self) -> String {
        let mut place = self.env_label.clone();
        if let Some(project) = &self.project_name {
            place.push_str(CRUMB);
            place.push_str(project);
        }
        place.push_str(CRUMB);
        place.push_str(&self.worktree_name);
        if let Some(branch) = &self.branch {
            place.push_str(&format!(" ({branch})"));
        }
        place
    }

    /// The time since the last status change at `now_ms` (`2m`, `1h`), when there is one.
    pub fn age(&self, now_ms: u64) -> Option<String> {
        self.since_ms.map(|since| age(now_ms, since))
    }

    /// Idle for the `+n idle` fold: no state, or idle.
    pub fn idle(&self) -> bool {
        matches!(self.status, None | Some(TabStatus::Idle))
    }

    /// What its row in the Agents list says, and what stands dim beside that: where an agent works, with the branch; of a
    /// plain terminal its title and then where it is, as it is there for what runs in it.
    pub fn row_label(&self) -> (&str, Option<&str>) {
        if self.agent || self.title.is_empty() {
            (&self.label, self.label_branch())
        } else {
            (&self.title, Some(&self.label))
        }
    }

    /// The branch to show beside the label: only where the label is the worktree's name, not its project's.
    pub fn label_branch(&self) -> Option<&str> {
        self.branch.as_deref().filter(|_| self.label == self.worktree_name)
    }

    /// The label with its branch in full (`s5 (next)`).
    fn named(&self) -> String {
        match self.label_branch() {
            Some(branch) => format!("{} ({branch})", self.label),
            None => self.label.clone(),
        }
    }

    /// What stands under its name in the Agents list where there is room (AC-PANEL-62): what the agent said last, once it
    /// rests. While it waits for the user Attention has it, and while it works it changes every few seconds.
    pub fn last_words(&self) -> Option<&str> {
        let rests = match self.status {
            None | Some(TabStatus::Idle) => true,
            Some(TabStatus::Working | TabStatus::Resuming) => false,
            Some(TabStatus::Blocked | TabStatus::Error | TabStatus::Done) => self.stale,
        };
        self.msg.as_deref().filter(|_| self.agent && rests)
    }

    /// The tooltip of its row (`Claude Code · ui-mockups`).
    pub fn agent_tooltip(&self) -> String {
        let what = if self.agent {
            self.harness.name()
        } else {
            self.row_label().0
        };
        format!("{what}{DOT}{}", self.named())
    }
}

/// The last component of `path` (either separator), or `path` itself.
fn last_part(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(path)
}

fn session(env: &EnvLists<'_>, t: &TerminalInfo, place: Option<(&ProjectView, &Worktree)>) -> Session {
    let view = t.status.as_ref().filter(|view| status::reported(view));
    let harness = status::harness_of(t.harness.as_deref(), view.and_then(|v| v.status.harness.as_deref()));
    let beside = place.and_then(|(_, w)| w.branch_beside()).map(str::to_owned);
    let (project, project_name, worktree, worktree_name, label) = match place {
        Some((p, w)) => {
            let project = project_name(p).to_owned();
            let label = if w.main {
                project.clone()
            } else {
                w.display_name().to_owned()
            };
            (
                Some(p.project.id.as_str().to_owned()),
                Some(project),
                Some(w.id.as_str().to_owned()),
                w.display_name().to_owned(),
                label,
            )
        }
        None => {
            let name = last_part(if t.worktree.is_empty() { &t.cwd } else { &t.worktree }).to_owned();
            (None, None, None, name.clone(), name)
        }
    };
    Session {
        env: env.id.to_owned(),
        env_label: env.label.to_owned(),
        stale: env.stale,
        project,
        project_name,
        worktree,
        worktree_name,
        branch: beside,
        label,
        tab: t.id.as_str().to_owned(),
        title: sanitize_title(&t.title),
        agent: harness.is_some() || view.is_some(),
        pinned: t.pinned,
        style: t.style.clone(),
        harness: harness.unwrap_or(Harness::Shell),
        status: status::shown(view, resume::resuming(t.state.as_ref())),
        markable: view.is_some_and(can_mark_unread),
        msg: msg_of(view),
        since_ms: view.map(|v| v.status.since_ms).or(t.last_active_ms),
        known_ms: env.known_ms,
    }
}

/// The sanitized message of status `view` (AC-PANEL-23).
fn msg_of(view: Option<&StatusView>) -> Option<String> {
    view.and_then(|v| v.status.msg.as_deref())
        .map(status::sanitize_msg)
        .filter(|msg| !msg.is_empty())
}

/// `sessions` with the messages of their terminals' latest statuses (`latest(env, tab)`), for what tells the
/// user now (a toast): the lists pace a terminal's status with its glyph (AC-STAT-13), so theirs may be the one
/// before.
pub fn with_latest_msgs<'v>(sessions: &mut [Session], latest: impl Fn(&str, &str) -> Option<&'v StatusView>) {
    for session in sessions {
        session.msg = msg_of(latest(&session.env, &session.tab));
    }
}

/// Every terminal of `envs` in the stable order (AC-PANEL-24).
pub fn sessions(envs: &[EnvLists<'_>]) -> Vec<Session> {
    let mut out = Vec::new();
    for env in envs {
        let mut projects: Vec<&ProjectView> = env.projects.iter().collect();
        projects.sort_by_key(|p| p.project.order);
        let mut keyed: Vec<((usize, usize, usize), Session)> = Vec::with_capacity(env.terminals.len());
        for (index, t) in env.terminals.iter().enumerate() {
            let place = env
                .worktrees
                .iter()
                .enumerate()
                .filter(|(_, w)| w.path.as_str() == t.worktree)
                .find_map(|(at, w)| {
                    let rank = projects.iter().position(|p| p.project.id == w.project)?;
                    Some(((rank, at), (projects[rank], w)))
                });
            let key = match &place {
                Some(((rank, at), _)) => (*rank, *at, index),
                None => (usize::MAX, 0, index),
            };
            keyed.push((key, session(env, t, place.map(|(_, pw)| pw))));
        }
        keyed.sort_by_key(|(key, _)| *key);
        out.extend(keyed.into_iter().map(|(_, s)| s));
    }
    out
}

/// The Agents list: the agents of `sessions`, in their order.
pub fn agents(sessions: &[Session]) -> Vec<&Session> {
    sessions.iter().filter(|s| s.agent).collect()
}

/// Whether the panel lists draw `old` at `old_ms` and `new` at `new_ms` alike: the same agents and pins in the same order,
/// each with the same age, and the same Attention order. What only the search shows (a shell, a title) is not drawn there.
pub fn drawn_alike((old, old_ms): (&[Session], u64), (new, new_ms): (&[Session], u64)) -> bool {
    fn drawn(s: &Session, now_ms: u64) -> impl PartialEq {
        let row = (&s.env, &s.env_label, &s.tab, &s.label, &s.branch, &s.msg);
        (
            row,
            s.row_label(),
            s.stale,
            // The other lists show the program's own.
            s.pinned.then_some(&s.style),
            s.harness,
            s.status,
            s.age(now_ms),
        )
    }
    fn places(sessions: &[Session]) -> impl Iterator<Item = (&str, &str)> {
        attention(sessions)
            .into_iter()
            .map(|s| (s.env.as_str(), s.tab.as_str()))
    }
    let listed = |sessions| {
        let mut rows = agents(sessions);
        rows.extend(sessions.iter().filter(|s| s.pinned && !s.agent));
        rows
    };
    let (old_rows, new_rows) = (listed(old), listed(new));
    old_rows.len() == new_rows.len()
        && old_rows
            .iter()
            .zip(&new_rows)
            .all(|(a, b)| drawn(a, old_ms) == drawn(b, new_ms))
        && places(old).eq(places(new))
}

/// Where an agent is in [`attention`]: the lowest is first.
type Rank = (u8, u64, u64);

fn rank(s: &Session) -> Option<Rank> {
    let first = match s.status.filter(|_| !s.stale)? {
        status if counts_blocked(status) => 0,
        TabStatus::Done => 1,
        _ => return None,
    };
    let since = s.since_ms.unwrap_or(0);
    Some((first, since.max(s.known_ms), since))
}

/// The Attention strip (AC-PANEL-20): blocked (unseen errors included) oldest first, then done-unseen oldest
/// first; none from a stale environment. One that has waited since before its environment was known ranks from then on,
/// among its like by the time it gives.
pub fn attention(sessions: &[Session]) -> Vec<&Session> {
    let mut items: Vec<(Rank, &Session)> = sessions.iter().filter_map(|s| Some((rank(s)?, s))).collect();
    items.sort_by_key(|&(key, _)| key);
    items.into_iter().map(|(_, s)| s).collect()
}

/// `agent.next_blocked`: what [`attention`] lists, in its order (who asks first, then what finished), and the one after
/// `current` (environment id, tab id) in that cycle, wrapping, with the place it has there. `last` is where the user came by
/// this before: a result he looked at leaves the list, and it goes on from there all the same while he is still at it. The
/// first when `current` waits for nothing; `None` when no agent does.
pub fn next_waiting<'a>(
    sessions: &'a [Session],
    current: Option<(&str, &str)>,
    last: Option<&Jumped>,
) -> Option<(&'a Session, Jumped)> {
    let waiting = attention(sessions);
    let at = current.and_then(|(env, tab)| waiting.iter().position(|s| s.env == env && s.tab == tab));
    let left = last.filter(|last| current == Some((&last.env, &last.tab)));
    let next = match (at, left) {
        (Some(at), _) => at + 1,
        (None, Some(left)) => waiting.partition_point(|s| rank(s).is_some_and(|rank| rank < left.rank)),
        (None, None) => 0,
    };
    let to = *waiting.get(next).or(waiting.first())?;
    let jumped = Jumped {
        env: to.env.clone(),
        tab: to.tab.clone(),
        rank: rank(to)?,
    };
    Some((to, jumped))
}

/// The agent [`next_waiting`] went to, and where it was in Attention then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Jumped {
    env: String,
    tab: String,
    rank: Rank,
}

/// `agents.mark_read`: the agents of `sessions` whose result was not looked at yet, done or failed. One that asks something
/// is not among them: it goes on waiting for its answer.
pub fn unread(sessions: &[Session]) -> Vec<&Session> {
    let result = |s: &&Session| matches!(s.status, Some(TabStatus::Done | TabStatus::Error));
    sessions.iter().filter(|s| !s.stale).filter(result).collect()
}

/// One row of the Agents list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentRow {
    /// The agent at this index of the list.
    Agent(usize),
    /// `+n idle`: the folded idle agents (AC-PANEL-26).
    Idle(usize),
}

/// The Agents rows of `agents`: every agent, or with `fold` (the list is past its cap, `vm::sections`) the agents
/// that are not idle, in order, then one `+n idle` row.
pub fn agent_rows(agents: &[&Session], fold: bool) -> Vec<AgentRow> {
    let idle = agents.iter().filter(|a| a.idle()).count();
    if !fold || idle == 0 {
        return (0..agents.len()).map(AgentRow::Agent).collect();
    }
    let mut rows: Vec<AgentRow> = (0..agents.len())
        .filter(|&i| !agents[i].idle())
        .map(AgentRow::Agent)
        .collect();
    rows.push(AgentRow::Idle(idle));
    rows
}

/// The Agents list's keyboard cursor: a rendered row, an agent (by tab id) or the `+n idle` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cursor {
    Agent(String),
    Idle,
}

/// The cursor stops of the rendered `rows` of `agents`, in row order.
pub fn cursor_rows(agents: &[&Session], rows: &[AgentRow]) -> Vec<Cursor> {
    rows.iter()
        .map(|row| match *row {
            AgentRow::Agent(i) => Cursor::Agent(agents[i].tab.clone()),
            AgentRow::Idle(_) => Cursor::Idle,
        })
        .collect()
}

/// The stop one row down (or up) from `at`, held at the ends; the first row when `at` is not a rendered row (none
/// yet, or its agent is folded away).
pub fn cursor_step(rows: &[Cursor], at: Option<&Cursor>, down: bool) -> Option<Cursor> {
    let to = match at.and_then(|at| rows.iter().position(|r| r == at)) {
        Some(i) if down => (i + 1).min(rows.len().saturating_sub(1)),
        Some(i) => i.saturating_sub(1),
        None => 0,
    };
    rows.get(to).cloned()
}

/// The agent the cursor lands on when `+n idle` opens: the first idle one.
pub fn first_idle<'a>(agents: &[&'a Session]) -> Option<&'a Session> {
    agents.iter().copied().find(|a| a.idle())
}

/// The row count with the idle agents folded (one `+n idle` row in their place).
pub fn folded_count(agents: &[&Session]) -> usize {
    let idle = agents.iter().filter(|a| a.idle()).count();
    agents.len() - idle + usize::from(idle > 0)
}

/// `+n idle`.
pub fn idle_label(n: usize) -> String {
    format!("+{n} idle")
}

/// The Attention overflow entry (`+2`).
pub fn more_label(n: usize) -> String {
    format!("+{n}")
}

/// Sessions by recency for the search: the latest status change first, then the ones without a status record
/// in list order.
pub fn by_recency(sessions: &[Session]) -> Vec<&Session> {
    let mut sorted: Vec<&Session> = sessions.iter().collect();
    sorted.sort_by_key(|s| Reverse(s.since_ms));
    sorted
}

#[cfg(test)]
#[path = "agents_tests.rs"]
pub(super) mod tests;
