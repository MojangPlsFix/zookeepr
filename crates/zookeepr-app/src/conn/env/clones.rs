//! The repositories one environment's core clones (user, 2026-12-28). A clone outlives the connection that asked for it: the
//! next one finds it in the core's snapshot, or asks how it ended.

use serde_json::Value;
use zookeepr_proto::clone::{
    CANCELLED, CloneCancel, ClonePlan, ClonePlanned, CloneStart, CloneState, PROJECT_CLONE, PROJECT_CLONE_CANCEL,
    PROJECT_CLONE_PLAN,
};
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::ids::OpId;
use zookeepr_proto::msg::{OP_RESULT, OpOutcome, OpPoll, OpResultParams};

use super::{EnvConn, Pending, Update, params};
use crate::vm::clone::{Failed, older_core};
use crate::vm::conn_state::not_connected;
use crate::vm::new_worktree::tilde;
use crate::vm::palette::{Answer, Planned};

/// A clone this app waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Asked {
    address: String,
    /// What it is called in a sentence.
    name: String,
}

#[derive(Default)]
pub(super) struct Clones {
    /// As the core told last.
    running: Vec<CloneState>,
    /// Those whose connection ended before they did.
    lost: Vec<(OpId, Asked)>,
    /// One failed while another environment was shown.
    unseen: Option<Failed>,
    /// The address of the last one that failed: the next `Add project…` begins with it.
    again: Option<String>,
}

/// What a clone that ended with `err` leaves to say.
pub(super) fn failed(asked: Asked, err: ErrorBody) -> Option<Update> {
    let failed = Failed {
        address: asked.address,
        message: err.message,
    };
    (err.detail.as_deref() != Some(CANCELLED)).then_some(Update::CloneFailed(failed))
}

impl EnvConn {
    /// `project.clone_plan`: where would the address go? The answer comes as [`Update::ClonePlanned`]; `Some` is one that
    /// needs no core.
    pub fn plan_clone(&mut self, question: &ClonePlan) -> Option<Answer> {
        if !self.admits() {
            return Some(Answer::Failed(not_connected(&self.spec.name)));
        }
        if !self.has_feature(PROJECT_CLONE) {
            return Some(Answer::Older(older_core(self.upgrade.banner().is_some())));
        }
        self.live_request(
            PROJECT_CLONE_PLAN,
            params(question),
            Pending::ClonePlan(question.clone()),
        );
        None
    }

    pub(super) fn clone_planned(&self, question: ClonePlan, answer: Result<Value, ErrorBody>) -> Update {
        let home = self.welcome.as_ref().map_or("", |w| w.env.home.as_str());
        let planned = answer.map(serde_json::from_value::<ClonePlanned>);
        let answer = match planned {
            Ok(Ok(plan)) => Answer::Planned(Planned {
                shown: tilde(plan.path.as_str(), home),
                path: plan.path.0,
                address: plan.address,
                name: plan.name,
                exists: plan.exists,
            }),
            Ok(Err(err)) => Answer::Failed(err.to_string()),
            Err(err) => Answer::Failed(err.message),
        };
        Update::ClonePlanned { question, answer }
    }

    /// `project.clone` of `address` to `path`; the end comes as `project.add`'s does, or as [`Update::CloneFailed`].
    pub fn clone_repository(&mut self, address: &str, name: &str, path: &str) -> bool {
        let start = CloneStart {
            address: address.to_owned(),
            path: Some(path.to_owned()),
            focus: false,
        };
        let asked = Asked {
            address: address.to_owned(),
            name: name.to_owned(),
        };
        self.clones.again = None;
        self.live_request(PROJECT_CLONE, params(start), Pending::Clone(asked))
    }

    /// `project.clone_cancel`; the clone's end says nothing then.
    pub fn cancel_clone(&mut self, op: &OpId) -> bool {
        let cancel = params(CloneCancel { op: op.clone() });
        self.live_request(PROJECT_CLONE_CANCEL, cancel, Pending::Fire(PROJECT_CLONE_CANCEL))
    }

    /// The clones that run there and were started in a window, the oldest first.
    pub fn clones(&self) -> &[CloneState] {
        &self.clones.running
    }

    /// `failed` is told when this environment is shown next.
    pub fn keep_failed_clone(&mut self, failed: Failed) {
        self.clones.unseen = Some(failed);
    }

    pub fn unseen_failed_clone(&mut self) -> Option<Failed> {
        self.clones.unseen.take()
    }

    /// The next add step begins with `address`.
    pub fn clone_again(&mut self, address: String) {
        self.clones.again = Some(address);
    }

    pub fn address_again(&mut self) -> Option<String> {
        self.clones.again.take()
    }

    /// The `core` event's clones.
    pub(super) fn clones_told(&mut self, clones: Vec<CloneState>) -> Option<Update> {
        if self.clones.running == clones {
            return None;
        }
        self.clones.running = clones;
        Some(Update::Clones)
    }

    /// The link ends: what it waited for is asked about on the next one.
    pub(super) fn clones_lost(&mut self) {
        self.clones.running.clear();
        for (op, id) in &self.ops {
            if let (Some(Pending::Clone(asked)), Ok(op)) = (self.pending.get(id), op.parse()) {
                self.clones.lost.push((op, asked.clone()));
            }
        }
    }

    /// The clones in the snapshot of a new link: each that runs is waited for again, whichever window began it; one that
    /// failed while no window was there says so now; and the core is asked how those ended that it no longer names.
    pub(super) fn clones_found(&mut self, clones: Vec<CloneState>) -> Vec<Update> {
        let mut updates = Vec::new();
        let mut running = Vec::new();
        for clone in clones {
            self.clones.lost.retain(|(op, _)| *op != clone.op);
            let asked = Asked {
                address: clone.address.clone(),
                name: clone.name.clone(),
            };
            match clone.error {
                Some(err) => updates.extend(failed(asked, err)),
                None => {
                    self.wait_for(&clone.op, asked);
                    running.push(clone);
                }
            }
        }
        updates.extend(self.clones_told(running));
        for (op, asked) in std::mem::take(&mut self.clones.lost) {
            let ask = params(OpResultParams { op });
            self.request(OP_RESULT, ask, Pending::CloneEnd(asked));
        }
        updates
    }

    /// The end of `op` comes as `op.done`, under a request id of this link that nothing was sent with.
    fn wait_for(&mut self, op: &OpId, asked: Asked) {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.insert(id, Pending::Clone(asked));
        self.ops.insert(op.as_str().to_owned(), id);
    }

    /// How a clone of an earlier link ended; a core that does not know it is another one.
    pub(super) fn clone_end(&mut self, asked: Asked, answer: Result<Value, ErrorBody>) -> Vec<Update> {
        let outcome = match answer.map(serde_json::from_value::<OpPoll>) {
            Ok(Ok(OpPoll::Done { result })) => result.outcome,
            _ => return vec![Update::CloneFailed(Failed::lost(asked.address, &asked.name))],
        };
        match outcome {
            OpOutcome::Ok(value) => self.project_added(value),
            OpOutcome::Err(err) => failed(asked, err).into_iter().collect(),
        }
    }
}

#[cfg(test)]
#[path = "clones_tests.rs"]
mod tests;
