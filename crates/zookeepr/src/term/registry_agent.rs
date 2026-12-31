//! What `agent send|output|wait` (M3.C3) ask of one terminal: whether it is an agent, its status and whether its
//! program runs. The decisions are `agent::wait`'s and `agent::rows`'.

use std::ffi::{OsStr, OsString};
use std::sync::{Arc, MutexGuard};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, TermKind, TermState, TerminalRec};

use super::super::spawn::{self, Os};
use super::{Entry, Info, Terminals, lock, not_found};

/// An agent terminal as the agent verbs see it.
pub struct AgentState {
    pub harness: String,
    pub status: AgentStatus,
    pub running: bool,
    /// Its record's state once no program of this run backs it (`backoff` after a failed resume attempt).
    pub state: Option<TermState>,
}

impl Terminals {
    /// The environment of a program run for the user outside a terminal, with the login shell's `PATH` (waiting for
    /// it): what an agent launch starts from ([`spawn::tool_env`]).
    pub fn tool_env(&self) -> Vec<(OsString, OsString)> {
        let login_path = self.facts.probe.as_deref().and_then(|probe| probe.login_path());
        let base = spawn::with_login_path(Os::HOST, crate::pty::base_env(), login_path.map(OsStr::new));
        spawn::tool_env(base, Os::HOST, &self.facts.bin_dir)
    }

    /// The persisted records, in list order.
    pub fn records(&self) -> Vec<TerminalRec> {
        self.records.terminals()
    }

    /// The state of agent terminal `id`: a live terminal with a harness (a hand-typed agent in a shell counts,
    /// AC-AGENT-21) or the record of an earlier run of an agent. `terminal_not_found` for an unknown id,
    /// `not_an_agent` for a shell or a command.
    pub fn agent_state(&self, id: &TerminalId) -> Result<AgentState, ErrorBody> {
        match self.find(id) {
            Ok(entry) => live_agent(id, &lock(&entry.info)),
            Err(_) => self.dormant_agent(id),
        }
    }

    /// Reads the states of agent terminals `ids` (as [`Terminals::agent_state`]) and runs `then` (an `agent wait`
    /// registering its waiter) at one moment: no change to them is published in between, so each change is in
    /// the states or reaches the waiter, never both and never neither. The lifecycle lock keeps every terminal
    /// from starting or ending meanwhile, and the live ones' info locks (taken in key order), under which their
    /// changes are made and published, hold their status until `then` has run. An earlier run's record changes
    /// only by `upsert`s and `remove`s that state it whole, so it is read after `then`, and none is lost.
    pub fn agent_states<R>(
        &self,
        ids: &[TerminalId],
        then: impl FnOnce() -> R,
    ) -> (R, Result<Vec<AgentState>, ErrorBody>) {
        let _life = lock(&self.lifecycle);
        let entries: Vec<Option<Arc<Entry>>> = ids.iter().map(|id| self.find(id).ok()).collect();
        let mut live: Vec<&Arc<Entry>> = entries.iter().flatten().collect();
        live.sort_by_key(|entry| entry.key);
        live.dedup_by_key(|entry| entry.key);
        let mut states: Vec<Option<Result<AgentState, ErrorBody>>> = ids.iter().map(|_| None).collect();
        let mut held: Vec<MutexGuard<'_, Info>> = Vec::with_capacity(live.len());
        for entry in live {
            let info = lock(&entry.info);
            let same = ids.iter().zip(&entries).zip(&mut states);
            for ((id, _), state) in same.filter(|((_, other), _)| other.as_ref().is_some_and(|o| o.key == entry.key)) {
                *state = Some(live_agent(id, &info));
            }
            held.push(info);
        }
        let then = then();
        drop(held);
        let states = ids
            .iter()
            .zip(states)
            .map(|(id, state)| state.unwrap_or_else(|| self.dormant_agent(id)))
            .collect();
        (then, states)
    }

    /// The state of `id` from the record of an earlier run.
    fn dormant_agent(&self, id: &TerminalId) -> Result<AgentState, ErrorBody> {
        match self.persisted(id) {
            Some(rec) if rec.state == TermState::Running => Err(super::send::restarts(id)),
            Some(TerminalRec {
                kind: TermKind::Agent { harness, .. },
                status,
                state,
                ..
            }) => Ok(AgentState {
                harness,
                status,
                running: false,
                state: Some(state),
            }),
            Some(_) => Err(not_an_agent(id)),
            None => Err(not_found(id)),
        }
    }
}

/// The state of live terminal `id` with `info`.
fn live_agent(id: &TerminalId, info: &Info) -> Result<AgentState, ErrorBody> {
    match &info.harness {
        Some(harness) => Ok(AgentState {
            harness: harness.clone(),
            status: info.status.clone(),
            running: info.exit.is_none(),
            state: info.state.clone(),
        }),
        None => Err(not_an_agent(id)),
    }
}

fn not_an_agent(id: &TerminalId) -> ErrorBody {
    ErrorBody::new(ErrorCode::NotAnAgent, format!("terminal {id} is not an agent"))
}
