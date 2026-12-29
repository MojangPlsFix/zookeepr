//! `agent.restart` (AC-RESUME-47): one agent ends and comes back in its tab with its conversation, as an update brings the
//! open sessions back ([`super::rounds`]).

use std::path::Path;

use zookeepr_proto::agent::AgentRestart;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::msg::TerminalInfo;

use super::returns::{returns_now, under};
use super::rounds::END_WAIT;
use super::{Resumer, no_terminal};
use crate::agent::harness::Harness;
use crate::agent::options;
use crate::agent::typed::from_cwd;
use crate::ipc::server::Shared;
use crate::resume::plan::Gate;
use crate::resume::sched::Lane;
use crate::term::control::Ends;

/// The options that the agent tab launched with `argv` comes back with in `cwd`, by the rules of one typed by hand. None
/// where a restriction among them cannot be repeated.
pub(super) fn kept_options(harness: Harness, argv: &[String], cwd: &str) -> Vec<String> {
    let is_dir = |folder: &str| Path::new(&from_cwd(cwd, folder)).is_dir();
    let kept = options::launched(harness, argv, &is_dir);
    if options::restriction_lost(&kept) {
        return Vec::new();
    }
    kept
}

impl Resumer {
    /// Ends the agent `params` names and starts it again; one that does not run is resumed. Nothing ends when it would not
    /// come back as it is, when its harness is being updated, or when it works or waits and `force` is not given.
    pub(crate) fn restart(&self, shared: &Shared, params: &AgentRestart) -> Result<TerminalInfo, ErrorBody> {
        let id = &params.id;
        let Some(info) = shared.terminals.list().into_iter().find(|info| info.id == *id) else {
            return Err(no_terminal(id));
        };
        if !info.running {
            return self.resume_one(shared, id);
        }
        // An unknown one is no agent.
        shared.terminals.agent_state(id)?;
        let stays = |why: &str| ErrorBody::new(ErrorCode::Conflict, why);
        let rec = shared.terminals.rec(id).ok_or_else(|| stays("it has no record"))?;
        let back = under(shared, std::slice::from_ref(&rec), Gate::Resume).pop();
        let Some((_, harness, _)) = back else {
            return Err(stays("the agent has no conversation to come back to yet")
                .with_hint("send it a message first, or close it and start a new one"));
        };
        shared.updates.gate.check(harness)?;
        if self.holds(harness) {
            return Err(ErrorBody::new(ErrorCode::Busy, "its harness is updated first"));
        }
        let folder = |_: &str| true;
        if options::restriction_lost(&options::launched(harness, &rec.argv, &folder)) {
            return Err(stays(
                "the agent was started with a restriction that a restart cannot repeat",
            ));
        }
        if let Some(job) = info.jobs.first().filter(|_| !params.force) {
            return Err(
                ErrorBody::new(ErrorCode::Busy, format!("{job} runs in the background of its shell"))
                    .with_hint("pass --force to end it too"),
            );
        }
        let ends = Ends::Asked { force: params.force };
        // Should it not end in time, or this core with it, it comes back once it has.
        let later = self.clock.mono_ms().saturating_add(millis(END_WAIT));
        let queued = || self.change(|sched| sched.postpone(id, later, Lane::Agent));
        let returns = || returns_now(shared, id, harness, Gate::Resume);
        shared.terminals.suspend(id, ends, returns, queued)?;
        tracing::info!(terminal = %id, harness = harness.key(), "restarts an agent for the user");
        if !shared.terminals.wait_ended(std::slice::from_ref(id), END_WAIT) {
            return Err(ErrorBody::new(
                ErrorCode::Timeout,
                "the agent has not ended yet; it comes back once it has",
            ));
        }
        self.bring_back(shared, id)
    }
}

fn millis(time: std::time::Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}
