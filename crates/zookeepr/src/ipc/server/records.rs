//! Replies that carry one record the client upserts (`core::list_order::RecordReply`): the record is read again
//! when the reply is queued, in the order of the events, so it is never older than an event the client got before
//! it. A record gone meanwhile is followed by its `remove`.

use std::sync::PoisonError;

use serde_json::Value;
use zookeepr_proto::ids::OpId;
use zookeepr_proto::msg::{EventBody, OpDone, OpOutcome, RecordKind, Reply, Response};

use super::Shared;
use crate::core::list_order::{RecordReply, splice};
use crate::ipc::hub::{Answer, ClientId};

impl Shared {
    /// Answers client `id` with `response`, whose `ok` value holds the record of `reply`; with `op`, `op.done`
    /// repeats it right behind and `op.result` and `status.ops` keep that same value. `false` when the client is
    /// gone.
    pub(crate) fn reply_record(&self, id: ClientId, reply: RecordReply, response: Response, op: Option<&OpId>) -> bool {
        let build = || {
            let mut response = response.clone();
            let gone = match &mut response.reply {
                Reply::Ok(value) => self.read_again(reply, value),
                _ => None,
            };
            self.holds.listed(reply.hold());
            let announce = match (op, &response.reply) {
                (Some(op), Reply::Ok(value)) => Some(EventBody::OpDone(OpDone {
                    op: op.clone(),
                    outcome: OpOutcome::Ok(value.clone()),
                })),
                _ => None,
            };
            Answer {
                response,
                announce,
                gone,
            }
        };
        self.hub.reply_ordered(id, reply.watched(), build, |announce| {
            if let EventBody::OpDone(done) = announce {
                let now = self.clock.wall_ms();
                let mut ops = self.ops.lock().unwrap_or_else(PoisonError::into_inner);
                ops.finish(&done.op, done.outcome.clone(), now);
            }
        })
    }

    /// Replaces the record in `value` with what it is now, or returns its `remove`.
    fn read_again(&self, reply: RecordReply, value: &mut Value) -> Option<EventBody> {
        let slot = value.pointer_mut(reply.pointer())?;
        let id = slot.get("id")?.as_str()?.to_owned();
        match self.record_now(reply.kind(), &id) {
            Some(now) => {
                splice(slot, now);
                None
            }
            None => Some(EventBody::Remove { kind: reply.kind(), id }),
        }
    }

    /// The record `id` of `kind` as an `upsert` would carry it now.
    fn record_now(&self, kind: RecordKind, id: &str) -> Option<Value> {
        let record = match kind {
            RecordKind::Terminal => serde_json::to_value(self.terminals.current(&id.parse().ok()?)?),
            RecordKind::Project => {
                let guard = self.projects.lock();
                let mut projects = guard.as_ref()?.list_projects().into_iter();
                serde_json::to_value(projects.find(|p| p.project.id.as_str() == id)?)
            }
            RecordKind::Worktree => {
                let guard = self.projects.lock();
                let mut worktrees = guard.as_ref()?.worktrees(None).ok()?.into_iter();
                serde_json::to_value(worktrees.find(|w| w.id.as_str() == id)?)
            }
            // Only read off the wire; no reply carries one.
            RecordKind::Unknown => return None,
        };
        record.ok()
    }
}
