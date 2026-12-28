//! The long operations (PLAN §Requests): answered with an op id at once, their result later on the same request id.

use zookeepr_proto::clone::{CloneCancel, ClonePlan, CloneStart, PROJECT_CLONE, PROJECT_CLONE_CANCEL};
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::model::Creator;
use zookeepr_proto::msg::Request;
use zookeepr_proto::update::{AGENT_UPDATE, SessionUpdateOp, SessionUpdateParams, UpdateParams};
use zookeepr_proto::worktree::{WORKTREE_CREATE, WORKTREE_REMOVE, WorktreeCreate, WorktreeRemove};

use super::{Action, Conn, Method, ProjectOp, caller, send};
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
    /// A clone, and who asked for it.
    ProjectClone(CloneStart, Creator),
    AgentUpdate(UpdateParams),
}

impl LongOp {
    /// The wire method.
    pub fn method(&self) -> &'static str {
        match self {
            LongOp::WorktreeCreate { .. } => WORKTREE_CREATE,
            LongOp::WorktreeRemove { .. } => WORKTREE_REMOVE,
            LongOp::ProjectClone(..) => PROJECT_CLONE,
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
        Method::Clone => req
            .params::<CloneStart>()
            .map(|params| LongOp::ProjectClone(params, conn.creator())),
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

/// `project.clone*`: the clone itself is a long operation.
pub(super) fn clone(conn: &Conn, req: &Request) -> Action {
    let op = match req.m.as_str() {
        PROJECT_CLONE => return on_request(Method::Clone, conn, req),
        PROJECT_CLONE_CANCEL => req.params::<CloneCancel>().map(ProjectOp::CloneCancel),
        _ => req.params::<ClonePlan>().map(ProjectOp::ClonePlan),
    };
    match op {
        Ok(op) => Action::Project { id: req.id, op },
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

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zookeepr_proto::clone::PROJECT_CLONE_PLAN;

    use super::super::Admission;
    use super::*;

    /// The clone is work that keeps a silent restart away; asking where it would go, or stopping it, is none.
    #[test]
    fn a_clone_is_a_long_operation_and_the_words_about_it_are_not() {
        let ask = |m: &str, p: serde_json::Value| {
            let req = Request {
                id: 7,
                m: m.to_owned(),
                p,
            };
            assert_eq!(Method::route(m), Some(Method::Clone));
            clone(&Conn::default(), &req)
        };
        let began = ask(
            PROJECT_CLONE,
            json!({"address": "github.com/o/zoo", "path": "/w", "into": true}),
        );
        assert!(
            matches!(&began, Action::Long { id: 7, op } if op.method() == PROJECT_CLONE),
            "{began:?}"
        );
        assert_eq!(began.admission(), Admission::Work);
        let planned = ask(PROJECT_CLONE_PLAN, json!({"address": "zoo", "path": "~/w/"}));
        let cancelled = ask(PROJECT_CLONE_CANCEL, json!({"op": "op_1"}));
        let (Action::Project { op: plan, .. }, Action::Project { op: cancel, .. }) = (&planned, &cancelled) else {
            panic!("{planned:?} {cancelled:?}");
        };
        assert!(plan.blocks() && !cancel.blocks(), "git may be asked what is there");
        assert_eq!(planned.admission(), Admission::None);
        assert_eq!(cancelled.admission(), Admission::None);
        for m in [PROJECT_CLONE, PROJECT_CLONE_PLAN, PROJECT_CLONE_CANCEL] {
            assert!(matches!(ask(m, json!({})), Action::Send(_)), "{m}");
        }
    }
}
