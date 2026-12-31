//! `agent.restart` (AC-RESUME-47): one agent ends and comes back in its tab with its conversation, as an update brings the
//! open sessions back ([`super::rounds`]).

use std::path::Path;

use zookeepr_proto::agent::AgentRestart;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::TermKind;
use zookeepr_proto::msg::TerminalInfo;

use super::Resumer;
use super::returns::{refusal, returns_now, under, uninstalled};
use super::rounds::END_WAIT;
use crate::agent::harness::Harness;
use crate::agent::launch::start_flags;
use crate::agent::options;
use crate::agent::typed::from_cwd;
use crate::ipc::server::Shared;
use crate::resume::plan::Gate;
use crate::resume::sched::Lane;
use crate::term::control::Ends;

/// The options that the agent tab launched with `argv` comes back with in `cwd`, by the rules of one typed by hand; in a new
/// session (`fresh`) all of them when it was started with nothing but flags. An error, and no start, where a restriction would
/// be gone.
pub(super) fn options_again(
    harness: Harness,
    argv: &[String],
    cwd: &str,
    fresh: bool,
) -> Result<Vec<String>, &'static str> {
    if let Some(flags) = start_flags(harness, argv).filter(|_| fresh) {
        return Ok(flags.to_vec());
    }
    let is_dir = |folder: &str| Path::new(&from_cwd(cwd, folder)).is_dir();
    options::repeated(harness, argv, &is_dir)
}

pub(super) fn no_terminal(id: &TerminalId) -> ErrorBody {
    ErrorBody::new(ErrorCode::TerminalNotFound, format!("no terminal {id}"))
}

impl Resumer {
    /// Ends the agent `params` names and starts it again; one that does not run is resumed. Nothing ends when it would not
    /// come back as it is, when its program is gone, when its harness is being updated, or when it works or waits and `force` is not given.
    pub(crate) fn restart(&self, shared: &Shared, params: &AgentRestart) -> Result<TerminalInfo, ErrorBody> {
        let id = &params.id;
        let Some(info) = shared.terminals.list().into_iter().find(|info| info.id == *id) else {
            return Err(no_terminal(id));
        };
        let stays = |why: &str| ErrorBody::new(ErrorCode::Conflict, why);
        if !info.running {
            let rec = shared
                .terminals
                .rec(id)
                .filter(|rec| matches!(rec.kind, TermKind::Agent { .. }));
            if let Some(why) = rec.and_then(|rec| refusal(shared, &rec)) {
                return Err(stays(why).with_hint("start a new one with its options"));
            }
            return self.resume_one(shared, id);
        }
        // An unknown one is no agent.
        shared.terminals.agent_state(id)?;
        let rec = shared.terminals.rec(id).ok_or_else(|| stays("it has no record"))?;
        if let Some(uninstalled) = uninstalled(shared, &rec) {
            return Err(uninstalled);
        }
        if let Some(why) = refusal(shared, &rec) {
            return Err(stays(why).with_hint("close it and start a new one"));
        }
        let back = under(shared, std::slice::from_ref(&rec), Gate::Resume).pop();
        // Typed by hand, and nothing told its session.
        let unknown = !matches!(rec.kind, TermKind::Agent { .. }) && rec.typed_agent.is_none();
        let Some((_, harness, _)) = back else {
            if unknown {
                return Err(stays("zookeepr does not know which conversation the agent is in").with_hint(
                    "the user can set up the agent's hook on the Agents page, which tells it for agents started after that",
                ));
            }
            return Err(stays("the agent has no conversation to come back to yet")
                .with_hint("send it a message first, or close it and start a new one"));
        };
        shared.updates.gate.check(harness)?;
        if self.holds(harness) {
            return Err(ErrorBody::new(ErrorCode::Busy, "its harness is updated first"));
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
