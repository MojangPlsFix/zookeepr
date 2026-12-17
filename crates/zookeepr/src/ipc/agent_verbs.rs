//! The connection side of `agent list|send|output|wait` (M3.C3, PLAN §Command table): the terminal verbs
//! restricted to agents (`not_an_agent`), the listing, and the server-side waiter on the completion generation.
//! The decisions are `agent::rows`' and `agent::wait`'s.

use std::time::Duration;

use zookeepr_proto::agent::{Agent, AgentList, AgentWait, AgentWaited};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, TermKind};
use zookeepr_proto::msg::{TerminalRead, TerminalText};
use zookeepr_proto::terminal::{TerminalScope, TerminalSend};

use super::server::Shared;
use super::term_ops;
use crate::agent::rows::{self, Home};
use crate::agent::wait::Watch;
use crate::status;

/// `agent.list` within `list`'s scope, in tab order.
pub fn list(shared: &Shared, list: &AgentList, caller: &Caller) -> Result<Vec<Agent>, ErrorBody> {
    let scope = TerminalScope {
        project: list.project.clone(),
        worktree: list.worktree.clone(),
    };
    let terminals = term_ops::listed(shared, &scope, caller)?;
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
        let (session, ambiguous) = match rec.map(|rec| &rec.kind) {
            Some(TermKind::Agent { session_id, .. }) => (session_id.as_str(), rec.is_some_and(|r| r.session_ambiguous)),
            _ => ("", false),
        };
        let home = worktrees.iter().find(|w| w.path.as_str() == info.worktree);
        let home = home.map(|w| Home {
            project: w.project.as_str(),
            worktree: w.id.as_str(),
        });
        agents.extend(rows::row(&info, session, ambiguous, home).filter(|agent| rows::in_state(agent, list.state)));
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

/// One watched agent: its id, the turn watch and the last status seen (a tab closed meanwhile has exited).
struct Watched {
    id: TerminalId,
    watch: Watch,
    last: AgentStatus,
}

/// `agent.wait --until turn-end`: returns when one of the agents ends its turn (the first in `ids` order if
/// several have), or after `timeout_s` on the daemon clock with `timed_out`. Every id is checked first:
/// `terminal_not_found`, `not_an_agent`.
pub fn wait(shared: &Shared, params: &AgentWait) -> Result<AgentWaited, ErrorBody> {
    if params.ids.is_empty() {
        return Err(ErrorBody::bad_request("agent wait needs at least one terminal"));
    }
    let mut watched = Vec::with_capacity(params.ids.len());
    for id in &params.ids {
        let state = shared.terminals.agent_state(id)?;
        watched.push(Watched {
            id: id.clone(),
            watch: Watch::new(&state.status),
            last: state.status,
        });
    }
    let clock = &shared.clock;
    let deadline = clock.mono_ms().saturating_add(params.timeout_s().saturating_mul(1000));
    shared.hub.wait_begin(deadline);
    let waited = loop {
        let seen = shared.hub.pulse.now();
        let ended = watched
            .iter_mut()
            .find_map(|w| match shared.terminals.agent_state(&w.id) {
                Ok(state) => {
                    let reason = w.watch.observe(&state.status, state.running);
                    w.last = state.status;
                    reason.map(|reason| (w.id.clone(), w.last.clone(), reason))
                }
                Err(err) if err.code == ErrorCode::TerminalNotFound => {
                    let closed = w.last.clone();
                    Some((w.id.clone(), closed, zookeepr_proto::model::Reason::Exited))
                }
                Err(_) => None,
            });
        if let Some((terminal, status, reason)) = ended {
            break waited(terminal, &status, Some(reason), false);
        }
        let now = clock.mono_ms();
        if now >= deadline {
            break waited(watched[0].id.clone(), &watched[0].last, None, true);
        }
        // A real clock also bounds the sleep itself; a virtual one moves only with `test.clock`, which fires the
        // timeout deadline.
        let limit = (!clock.is_virtual()).then(|| Duration::from_millis(deadline - now));
        shared.hub.pulse.wait_past(seen, limit);
    };
    shared.hub.wait_end(deadline);
    Ok(waited)
}

fn waited(
    terminal: TerminalId,
    status: &AgentStatus,
    reason: Option<zookeepr_proto::model::Reason>,
    timed_out: bool,
) -> AgentWaited {
    AgentWaited {
        terminal,
        state: status::shown(status),
        reason,
        msg: status.msg.clone(),
        completion_gen: status.completion_gen,
        timed_out,
    }
}
