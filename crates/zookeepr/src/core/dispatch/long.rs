//! The long operations (PLAN §Requests): answered with an op id at once, their result later on the same request id.

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::model::Creator;
use zookeepr_proto::msg::Request;
use zookeepr_proto::update::{AGENT_UPDATE, SessionUpdateParams, UpdateParams};
use zookeepr_proto::worktree::{WORKTREE_CREATE, WORKTREE_REMOVE, WorktreeCreate, WorktreeRemove};

use super::{Action, Conn, Method, caller, send};
use crate::agent::update::named;

/// A decoded long operation. `caller` is the connection's `hello` caller (the default project, `caller_inside`); `by`
/// records the agent terminal a create starts (M3.A12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LongOp {
    WorktreeCreate {
        params: WorktreeCreate,
        caller: Caller,
        by: Creator,
    },
    WorktreeRemove {
        params: WorktreeRemove,
        caller: Caller,
    },
    AgentUpdate(UpdateParams),
}

impl LongOp {
    /// The wire method.
    pub fn method(&self) -> &'static str {
        match self {
            LongOp::WorktreeCreate { .. } => WORKTREE_CREATE,
            LongOp::WorktreeRemove { .. } => WORKTREE_REMOVE,
            LongOp::AgentUpdate(_) => AGENT_UPDATE,
        }
    }
}

/// The long operation `req` of `method` asks for.
pub(super) fn on_request(method: Method, conn: &Conn, req: &Request) -> Action {
    let caller = caller(conn);
    let op: Result<LongOp, ErrorBody> = match method {
        Method::WorktreeCreate => req.params::<WorktreeCreate>().map(|params| LongOp::WorktreeCreate {
            params,
            caller,
            by: conn.creator(),
        }),
        Method::AgentUpdate => req.params::<UpdateParams>().map(LongOp::AgentUpdate),
        _ => req
            .params::<WorktreeRemove>()
            .map(|params| LongOp::WorktreeRemove { params, caller }),
    };
    match op {
        Ok(op) => Action::Long { id: req.id, op },
        Err(err) => send(req.id, Err(err)),
    }
}

/// `agent.session_update`: answered at once; how the updates go on is told in the `core` event.
pub(super) fn session_update(req: &Request) -> Action {
    let asked = req.params::<SessionUpdateParams>();
    match asked.and_then(|params| Ok((named(&params.harnesses)?, params.update))) {
        Ok((harnesses, update)) => Action::SessionUpdate(req.id, harnesses, update),
        Err(err) => send(req.id, Err(err)),
    }
}
