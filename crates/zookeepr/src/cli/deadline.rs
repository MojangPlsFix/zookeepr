//! Per-method CLI deadlines (PLAN §Conventions): each covers the daemon's full bounded execution of the method, so
//! a CLI only reports `timeout` when the daemon itself is overdue; a long operation's `timeout` names its op id.
//! Pure.

use std::time::Duration;

use zookeepr_proto::agent::WAIT_TIMEOUT_MAX_S;
use zookeepr_proto::app_ask::{APP_ASK, ASK_TIMEOUT_MAX_S};
use zookeepr_proto::clone::PROJECT_CLONE;
use zookeepr_proto::files::{
    CHANGES_BASES, CHANGES_DIFF, CHANGES_FILE, CHANGES_LIST, CHANGES_STAGE, FILES_FIND, FILES_LIST, FILES_PART,
    FILES_READ,
};
use zookeepr_proto::terminal::SEND_HOLD_S;
use zookeepr_proto::update::{AGENT_UPDATE, AGENT_VERSIONS};

use super::args::{Call, WAIT_TIMEOUT_S};
use crate::agent::harness;
use crate::agent::update::sys::UPDATE_TIMEOUT;

/// The deadline of a method with no override.
pub const DEFAULT_DEADLINE: Duration = Duration::from_secs(10);

/// `agent update` per harness: its updater's 10 min, and its version read before and after.
const UPDATE_EACH: Duration = Duration::from_secs(UPDATE_TIMEOUT.as_secs() + 30);
/// `agent update --check`, and what comes before every update: the login shell, each `--version` and each publisher at
/// their longest.
const VERSIONS: Duration = Duration::from_secs(45);

/// What a send takes at most behind that wait: its Enter waits for its text to be seen, and then what became of it.
const SENT: Duration = Duration::from_secs(30);

/// What may wait for the login shell, whose `PATH` has the git and is the terminals' (two runs of 10 s), and then for git:
/// a project's repository is looked for and its worktrees are refreshed. A `<project>/<branch>` can need that too.
const LOOKUP: Duration = Duration::from_secs(120);

/// No clone takes this long: the core ends one that is silent for minutes, and a big one takes what it takes.
const CLONE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The CLI deadline of `call`. `worktree create`: fetch 10 s + add 600 s and margin; `worktree remove`: dirty check
/// 30 s + terminal exit 10 s + remove 600 s + branch 10 s and margin; `core restart` 30 s; `agent wait`: its
/// `--timeout` (at most the daemon's cap) + 5 s, as `terminal wait`; a send: the longest wait for the user's line + 30 s.
pub fn deadline_for(call: &Call) -> Duration {
    match call.method {
        "worktree.create" => Duration::from_secs(900),
        "worktree.remove" => Duration::from_secs(760),
        "project.add" | "worktree.list" | "worktree.rename" | "worktree.move" | "worktree.hide" | "worktree.update"
        | "terminal.new" | "terminal.reopen" | "terminal.list" | "agent.spawn" | "agent.list" => LOOKUP,
        // The login shell, then git for at most 30 s, and after a stage the status.
        FILES_LIST | FILES_PART | FILES_READ | FILES_FIND | CHANGES_LIST | CHANGES_DIFF | CHANGES_FILE
        | CHANGES_BASES | CHANGES_STAGE => LOOKUP,
        PROJECT_CLONE => CLONE,
        "core.restart" => Duration::from_secs(30),
        // A message waits for the line the user is typing.
        "terminal.send" | "terminal.send_key" | "agent.send" => Duration::from_secs(SEND_HOLD_S) + SENT,
        "agent.wait" | "terminal.wait" => {
            let wait = call.params["timeout_s"].as_u64().unwrap_or(WAIT_TIMEOUT_S);
            Duration::from_secs(wait.min(WAIT_TIMEOUT_MAX_S) + 5)
        }
        APP_ASK => match call.params["timeout_s"].as_u64() {
            Some(wait) => Duration::from_secs(wait.min(ASK_TIMEOUT_MAX_S) + 5),
            None => DEFAULT_DEADLINE,
        },
        AGENT_VERSIONS => VERSIONS,
        AGENT_UPDATE => {
            let named = call.params["harnesses"].as_array().map_or(0, Vec::len);
            let harnesses = if named == 0 {
                harness::supported().count()
            } else {
                named
            };
            VERSIONS + UPDATE_EACH * u32::try_from(harnesses).unwrap_or(u32::MAX)
        }
        _ => DEFAULT_DEADLINE,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Instant;

    use serde_json::{Value, json};
    use zookeepr_proto::error::ErrorCode;
    use zookeepr_proto::ids::OpId;
    use zookeepr_proto::msg::{DaemonMsg, OpOutcome, OpPoll, OpResult, Reply, Response};

    use super::*;
    use crate::cli::outcome::{self, REQUEST_ID};
    use crate::core::ops::Ops;
    use crate::env::LOGIN_SHELL_TIMEOUT;
    use crate::git::resolve::DEFAULT_BRANCH_TIMEOUT;
    use crate::git::run::INDEX_LOCK_RETRY;
    use crate::git::script::{MIN_BATCH_WORKTREES, STEP_TIMEOUT, batch_timeout};
    use crate::worktree::remove::{BRANCH_TIMEOUT, DIRTY_TIMEOUT, EXIT_WAIT, REMOVE_TIMEOUT, UNPUSHED_TIMEOUT};

    fn call(method: &'static str, params: Value) -> Call {
        Call { method, params }
    }

    /// A slow login shell and a slow git: the core still answers in time.
    #[test]
    fn what_waits_for_the_login_shell_outlasts_it() {
        let shell = LOGIN_SHELL_TIMEOUT * 2;
        // The path, its worktrees, the checkout of a submodule, the default branch; then the refresh.
        let found = STEP_TIMEOUT * 3 + DEFAULT_BRANCH_TIMEOUT;
        let worst = shell + found + batch_timeout(MIN_BATCH_WORKTREES);
        for method in [
            "project.add",
            "worktree.list",
            "worktree.rename",
            "worktree.move",
            "worktree.hide",
            "worktree.update",
            "terminal.new",
            "terminal.reopen",
            "terminal.list",
            "agent.spawn",
            "agent.list",
        ] {
            assert!(deadline_for(&call(method, json!({}))) > worst, "{method}");
        }
    }

    #[test]
    fn worktree_remove_deadline_760s() {
        // AC-WTREE-27. The phases of the AC (dirty check 30 s, terminal exit 10 s, G14 600 s, branch 10 s) end
        // before the deadline; so does the flow's worst case, which adds both listings, G13 and the index-lock
        // retries of G14 and G15 (a retry only follows a failure git reports at once).
        let deadline = deadline_for(&call("worktree.remove", json!({})));
        assert_eq!(deadline, Duration::from_secs(760));
        let ac = [DIRTY_TIMEOUT, EXIT_WAIT, REMOVE_TIMEOUT, BRANCH_TIMEOUT];
        assert_eq!(ac.iter().sum::<Duration>(), Duration::from_secs(650));
        let worst = [
            LOGIN_SHELL_TIMEOUT * 2,
            STEP_TIMEOUT,
            DIRTY_TIMEOUT,
            UNPUSHED_TIMEOUT,
            EXIT_WAIT,
            INDEX_LOCK_RETRY,
            REMOVE_TIMEOUT,
            STEP_TIMEOUT,
            INDEX_LOCK_RETRY,
            BRANCH_TIMEOUT,
        ];
        assert!(
            worst.iter().sum::<Duration>() < deadline,
            "{:?}",
            worst.iter().sum::<Duration>()
        );

        // The CLI waits through an op reply and returns the result that follows.
        let op = OpId::from_u32(0x3f1a);
        let response = |reply: Reply| Ok(DaemonMsg::Response(Response { id: REQUEST_ID, reply }));
        let (tx, rx) = mpsc::channel();
        tx.send(response(Reply::Op(op.clone()))).unwrap();
        tx.send(response(Reply::Ok(json!({"removed": true})))).unwrap();
        let done = outcome::await_reply(&rx, "worktree.remove", Instant::now(), deadline).unwrap();
        assert_eq!(done["removed"], true);

        // Past the deadline (a stall after G14 pushed the total beyond 760 s; here the deadline is scaled down to
        // 20 ms): `timeout` naming the op, while the daemon goes on.
        let (tx, rx) = mpsc::channel();
        tx.send(response(Reply::Op(op.clone()))).unwrap();
        let e = outcome::await_reply(&rx, "worktree.remove", Instant::now(), Duration::from_millis(20)).unwrap_err();
        assert_eq!(e.code, ErrorCode::Timeout);
        assert!(e.hint.unwrap().contains("op_00003f1a"));
        drop(tx);

        // The daemon finishes at 770 s; `op.result` returns `removed:true`.
        let mut ops = Ops::new(|| 0x3f1a);
        let started = ops.start("worktree.remove", 0);
        assert_eq!(started, op);
        assert_eq!(ops.poll(&op, 760_000).unwrap(), OpPoll::Pending);
        ops.finish(&op, OpOutcome::Ok(json!({"removed": true})), 770_000);
        assert_eq!(
            ops.poll(&op, 770_001).unwrap(),
            OpPoll::Done {
                result: OpResult {
                    outcome: OpOutcome::Ok(json!({"removed": true}))
                }
            }
        );
    }
}
