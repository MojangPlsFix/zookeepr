//! Long operations (PLAN §Requests): `worktree.create`, `worktree.remove` and `project.clone` answer with an op id at once and
//! their final result later on the same request id. The operation goes on when the client leaves; its result is
//! kept for 10 min after it finished, for `op.result {op}` and the `status` listing. Pure: ids come from the
//! injected source, times are the daemon clock's.

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::ids::OpId;
use zookeepr_proto::msg::{OpOutcome, OpPoll, OpResult, OpSummary};

/// How long a finished operation's result is kept.
pub const KEEP_MS: u64 = 600_000;

struct Entry {
    op: OpId,
    method: String,
    /// The outcome and when it arrived.
    done: Option<(OpOutcome, u64)>,
}

/// The long operations of the last 10 min.
pub struct Ops<I> {
    ids: I,
    entries: Vec<Entry>,
}

impl<I: FnMut() -> u32> Ops<I> {
    pub fn new(ids: I) -> Self {
        Ops {
            ids,
            entries: Vec::new(),
        }
    }

    fn prune(&mut self, now_ms: u64) {
        self.entries.retain(|e| {
            e.done
                .as_ref()
                .is_none_or(|(_, at)| now_ms.saturating_sub(*at) < KEEP_MS)
        });
    }

    /// Registers a pending `method` and returns its new id.
    pub fn start(&mut self, method: &str, now_ms: u64) -> OpId {
        self.prune(now_ms);
        let mut bits = (self.ids)();
        while self.entries.iter().any(|e| e.op == OpId::from_u32(bits)) {
            bits = bits.wrapping_add(1);
        }
        let op = OpId::from_u32(bits);
        self.entries.push(Entry {
            op: op.clone(),
            method: method.to_owned(),
            done: None,
        });
        op
    }

    /// Records `op`'s outcome.
    pub fn finish(&mut self, op: &OpId, outcome: OpOutcome, now_ms: u64) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.op == *op) {
            e.done = Some((outcome, now_ms));
        }
        self.prune(now_ms);
    }

    fn poll_of(entry: &Entry) -> OpPoll {
        match &entry.done {
            None => OpPoll::Pending,
            Some((outcome, _)) => OpPoll::Done {
                result: OpResult {
                    outcome: outcome.clone(),
                },
            },
        }
    }

    /// `op.result {op}`: its state; an unknown or expired op is a `bad_request`.
    pub fn poll(&mut self, op: &OpId, now_ms: u64) -> Result<OpPoll, ErrorBody> {
        self.prune(now_ms);
        self.entries
            .iter()
            .find(|e| e.op == *op)
            .map(Self::poll_of)
            .ok_or_else(|| ErrorBody::bad_request(format!("no operation {op} (unknown, or done over 10 min ago)")))
    }

    /// Every kept operation, oldest first.
    pub fn summaries(&mut self, now_ms: u64) -> Vec<OpSummary> {
        self.prune(now_ms);
        self.entries
            .iter()
            .map(|e| OpSummary {
                op: e.op.clone(),
                method: e.method.clone(),
                poll: Self::poll_of(e),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zookeepr_proto::error::ErrorCode;

    use super::*;

    fn seq(bits: &'static [u32]) -> impl FnMut() -> u32 {
        let mut at = 0;
        move || {
            at += 1;
            bits[at - 1]
        }
    }

    #[test]
    fn pending_then_done_then_expired() {
        let mut ops = Ops::new(seq(&[0x3f1a, 0x3f1a, 7]));
        let a = ops.start("worktree.create", 0);
        assert_eq!(a.as_str(), "op_00003f1a");
        let b = ops.start("worktree.remove", 0);
        assert_eq!(b.as_str(), "op_00003f1b", "a taken id moves on");
        assert_eq!(ops.poll(&a, 5).unwrap(), OpPoll::Pending);
        ops.finish(&a, OpOutcome::Ok(json!({"created": true})), 1_000);
        let done = ops.poll(&a, 1_000 + KEEP_MS - 1).unwrap();
        assert_eq!(
            serde_json::to_value(&done).unwrap(),
            json!({"state": "done", "result": {"ok": {"created": true}}})
        );
        let listed = ops.summaries(2_000);
        assert_eq!(
            listed
                .iter()
                .map(|s| (s.op.as_str(), s.method.as_str()))
                .collect::<Vec<_>>(),
            [("op_00003f1a", "worktree.create"), ("op_00003f1b", "worktree.remove")]
        );
        assert_eq!(listed[1].poll, OpPoll::Pending);
        assert_eq!(ops.poll(&a, 1_000 + KEEP_MS).unwrap_err().code, ErrorCode::BadRequest);
        assert_eq!(ops.summaries(10 * KEEP_MS).len(), 1, "pending ops are never dropped");
        let c = ops.start("worktree.create", 10 * KEEP_MS);
        assert_eq!(c.as_str(), "op_00000007");
    }

    #[test]
    fn finish_prunes_and_ignores_unknown_ops() {
        let mut ops = Ops::new(seq(&[1, 2]));
        let a = ops.start("m", 0);
        ops.finish(&a, OpOutcome::Err(ErrorBody::bad_request("x")), 0);
        let b = ops.start("m", 0);
        ops.finish(&OpId::from_u32(99), OpOutcome::Ok(json!({})), KEEP_MS);
        assert_eq!(
            ops.summaries(KEEP_MS).iter().map(|s| s.op.clone()).collect::<Vec<_>>(),
            [b]
        );
    }
}
