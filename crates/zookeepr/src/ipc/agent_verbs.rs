//! The connection side of `agent list|send|output|wait` (M3.C3, PLAN §Command table): the terminal verbs
//! restricted to agents (`not_an_agent`), the listing, and the server-side waiter, which the hub hands every
//! change published for its terminals. The decisions are `agent::rows`' and `agent::wait`'s.

use std::time::Duration;

use serde::Deserialize;
use zookeepr_proto::agent::{Agent, AgentList, AgentWait, AgentWaited};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, Reason, TermKind, TermState};
use zookeepr_proto::msg::{EventBody, RecordKind, TerminalRead, TerminalText};
use zookeepr_proto::terminal::{TerminalScope, TerminalSend};

use super::hub::{ClientId, Waiter};
use super::server::Shared;
use super::term_ops;
use crate::agent::rows::{self, Home};
use crate::agent::wait::{Change, Watch, gone};
use crate::status;
use crate::term::registry::{AgentState, Terminals};

/// Logged (debug) once a waiter watches its terminals: tests wait for it before they change them.
const WATCHING: &str = "agent wait watching";

/// `agent.list` within `list`'s scope, in tab order.
pub fn list(shared: &Shared, list: &AgentList, caller: &Caller) -> Result<Vec<Agent>, ErrorBody> {
    let scope = TerminalScope {
        project: list.project.clone(),
        worktree: list.worktree.clone(),
    };
    let terminals = term_ops::scoped(shared, &scope, caller, Terminals::list_without_foreground)?;
    let worktrees = {
        let guard = shared.projects.lock();
        guard
            .as_ref()
            .map(|model| model.worktrees(None))
            .transpose()?
            .unwrap_or_default()
    };
    let records = shared.terminals.records();
    let mut agents = Vec::new();
    for info in terminals {
        let rec = records.iter().find(|rec| rec.id == info.id);
        let stored = rec.map_or_else(rows::Stored::default, |rec| {
            let (session_id, ambiguous) = match &rec.kind {
                TermKind::Agent { session_id, .. } => (session_id.as_str(), rec.session_ambiguous),
                _ => ("", false),
            };
            let quiet = rec.quiet;
            rows::Stored {
                session_id,
                ambiguous,
                quiet,
            }
        });
        let home = worktrees.iter().find(|w| w.path.as_str() == info.worktree);
        let home = home.map(|w| Home {
            project: w.project.as_str(),
            worktree: w.id.as_str(),
        });
        agents.extend(rows::row(&info, stored, home).filter(|agent| rows::in_state(agent, list.state)));
    }
    Ok(agents)
}

/// `agent.send`: `terminal.send` to an agent.
pub fn send(shared: &Shared, params: &TerminalSend) -> Result<serde_json::Value, ErrorBody> {
    shared.terminals.agent_state(&params.id)?;
    term_ops::send(shared, params)
}

/// `agent.output`: `terminal.read` of an agent.
pub fn output(shared: &Shared, params: &TerminalRead) -> Result<TerminalText, ErrorBody> {
    shared.terminals.agent_state(&params.id)?;
    shared.terminals.read(params)
}

/// `agent.wait --until turn-end` from client `client`: returns at the first change that ends one of the agents'
/// turns (an agent already gone answers at once, the first in `ids` order), or after `timeout_s` on the daemon
/// clock with `timed_out`. Every id is checked first: `terminal_not_found`, `not_an_agent`. The waiter is
/// registered at the moment the agents are read ([`crate::term::registry::Terminals::agent_states`]): every
/// change after it reaches the waiter and none before it does. One its client left is dropped.
pub fn wait(shared: &Shared, client: ClientId, params: &AgentWait) -> Result<AgentWaited, ErrorBody> {
    if params.ids.is_empty() {
        return Err(ErrorBody::bad_request("agent wait needs at least one terminal"));
    }
    let clock = &shared.clock;
    let deadline = clock.mono_ms().saturating_add(params.timeout_s() * 1000);
    let waiter = Waiter::new(client, params.ids.clone(), deadline);
    let (waiter, states) = shared
        .terminals
        .agent_states(&params.ids, || shared.hub.wait_begin(waiter));
    let waiter = waiter.ok_or_else(client_left)?;
    let waited = states.and_then(|states| watch(shared, &waiter, states));
    shared.hub.wait_end(&waiter);
    waited
}

fn client_left() -> ErrorBody {
    ErrorBody::new(ErrorCode::Unavailable, "the client of this agent wait left")
}

/// Waits on `waiter`'s agents, from their `states` when it was registered, until one's turn ends, the timeout or
/// its client leaves.
fn watch(shared: &Shared, waiter: &Waiter, states: Vec<AgentState>) -> Result<AgentWaited, ErrorBody> {
    let ids = waiter.ids();
    if let Some((at, state)) = states
        .iter()
        .enumerate()
        .find(|(_, state)| gone(state.running, state.state.as_ref()))
    {
        return Ok(waited(ids[at].clone(), &state.status, Some(Reason::Exited), false));
    }
    let mut watches: Vec<Watch> = states.into_iter().map(|state| Watch::new(state.status)).collect();
    tracing::debug!(terminals = ?ids, deadline = waiter.deadline(), "{WATCHING}");
    shared.holds.before_agent_wait();
    let clock = &shared.clock;
    loop {
        let seen = shared.hub.pulse.now();
        let (changes, cancelled) = waiter.take();
        for (at, change) in changes {
            if let Some(reason) = watches[at].observe(&change) {
                return Ok(waited(ids[at].clone(), watches[at].last(), Some(reason), false));
            }
        }
        if cancelled {
            tracing::debug!(terminals = ?ids, "agent wait dropped: its client left");
            return Err(client_left());
        }
        let now = clock.mono_ms();
        if now >= waiter.deadline() {
            return Ok(waited(ids[0].clone(), watches[0].last(), None, true));
        }
        // A real clock also bounds the sleep itself; a virtual one moves only with `test.clock`, which fires the
        // timeout deadline.
        let limit = (!clock.is_virtual()).then(|| Duration::from_millis(waiter.deadline() - now));
        shared.hub.pulse.wait_past(seen, limit);
    }
}

/// The terminal a published event is about, for the waiters: a `status`, or a terminal's `upsert` or `remove`.
pub(super) fn terminal_of(body: &EventBody) -> Option<&str> {
    match body {
        EventBody::Status { terminal, .. } => Some(terminal.as_str()),
        EventBody::Upsert {
            kind: RecordKind::Terminal,
            value,
        } => value.get("id")?.as_str(),
        EventBody::Remove {
            kind: RecordKind::Terminal,
            id,
        } => Some(id),
        _ => None,
    }
}

/// The fields of a terminal's `upsert` a waiter reads.
#[derive(Deserialize)]
struct Upserted {
    running: bool,
    #[serde(default)]
    state: Option<TermState>,
}

/// The change a published terminal event (see [`terminal_of`]) brings to a waiter.
pub(super) fn change_of(body: &EventBody) -> Option<Change> {
    match body {
        EventBody::Status { status, .. } => AgentStatus::deserialize(status).ok().map(Change::Status),
        EventBody::Upsert { value, .. } => Upserted::deserialize(value).ok().map(|rec| Change::Record {
            running: rec.running,
            state: rec.state,
        }),
        EventBody::Remove { .. } => Some(Change::Removed),
        _ => None,
    }
}

fn waited(terminal: TerminalId, status: &AgentStatus, reason: Option<Reason>, timed_out: bool) -> AgentWaited {
    AgentWaited {
        terminal,
        state: status::shown(status),
        reason,
        msg: status.msg.clone(),
        completion_gen: status.completion_gen,
        timed_out,
    }
}
