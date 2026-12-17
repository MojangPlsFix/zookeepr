//! What `agent send|output|wait` (M3.C3) ask of one terminal: whether it is an agent, its status and whether its
//! program runs. The decisions are `agent::wait`'s and `agent::rows`'.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, TermKind, TermState, TerminalRec};

use super::{Terminals, lock, not_found};

/// An agent terminal as the agent verbs see it.
pub struct AgentState {
    pub status: AgentStatus,
    pub running: bool,
    /// Its record's state once no program of this run backs it (`backoff` after a failed resume attempt).
    pub state: Option<TermState>,
}

impl Terminals {
    /// The persisted records, in list order.
    pub fn records(&self) -> Vec<TerminalRec> {
        self.records.terminals()
    }

    /// The state of agent terminal `id`: a live terminal with a harness (a hand-typed agent in a shell counts,
    /// AC-AGENT-21) or the record of an earlier run of an agent. `terminal_not_found` for an unknown id,
    /// `not_an_agent` for a shell or a command.
    pub fn agent_state(&self, id: &TerminalId) -> Result<AgentState, ErrorBody> {
        let not_an_agent = || ErrorBody::new(ErrorCode::NotAnAgent, format!("terminal {id} is not an agent"));
        if let Ok(entry) = self.find(id) {
            let info = lock(&entry.info);
            return match info.harness {
                Some(_) => Ok(AgentState {
                    status: info.status.clone(),
                    running: info.exit.is_none(),
                    state: info.state.clone(),
                }),
                None => Err(not_an_agent()),
            };
        }
        match self.persisted(id) {
            Some(rec) if matches!(rec.kind, TermKind::Agent { .. }) => Ok(AgentState {
                status: rec.status,
                running: false,
                state: Some(rec.state),
            }),
            Some(_) => Err(not_an_agent()),
            None => Err(not_found(id)),
        }
    }
}
