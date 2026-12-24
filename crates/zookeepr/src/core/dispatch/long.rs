//! The long operations (PLAN §Requests): answered with an op id at once, their result later on the same request id.

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::model::Creator;
use zookeepr_proto::msg::Request;
use zookeepr_proto::update::{AGENT_UPDATE, SessionUpdateOp, SessionUpdateParams, UpdateParams};
use zookeepr_proto::worktree::{WORKTREE_CREATE, WORKTREE_REMOVE, WorktreeCreate, WorktreeRemove};

use super::{Action, Conn, Method, caller, send};
use crate::agent::harness::Harness;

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
    let words = |params: SessionUpdateParams| {
        if params.op == SessionUpdateOp::Unknown {
            return Err(ErrorBody::bad_request("unknown op"));
        }
        let known = params.harnesses.into_iter().map(|of| {
            let harness = Harness::from_key(&of.harness);
            let unknown = || ErrorBody::bad_request(format!("unknown harness {}", of.harness));
            harness.map(|harness| (harness, of.round)).ok_or_else(unknown)
        });
        Ok((params.op, known.collect::<Result<_, _>>()?))
    };
    match asked.and_then(words) {
        Ok((op, rounds)) => Action::SessionUpdate(req.id, op, rounds),
        Err(err) => send(req.id, Err(err)),
    }
}
