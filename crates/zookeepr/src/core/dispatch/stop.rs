//! `core.stop` and `core.restart` (D11): what ends the daemon.

use zookeepr_proto::mgmt::{CoreRestartParams, CoreStopParams, CoreStopResult};
use zookeepr_proto::msg::Request;

use super::{Action, send, stop, to_value};
use crate::core::info::Live;
use crate::core::restart;

/// Why the daemon ends (PLAN §Autostart 5); see `core::lifecycle` for what each does to the records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopKind {
    /// `core.stop`: every program ends; terminals become `Stopped{user}`, or `Lost` to `resume` with the next daemon.
    /// `for_good`: the other apps are told, so that none starts the next one by itself; `removed`: and that zookeepr
    /// leaves this computer.
    Stop {
        resume: bool,
        for_good: bool,
        removed: bool,
    },
    /// `core.restart` (also an accepted `if_idle`): terminals become `Lost` and are resumed by the next daemon.
    Restart,
    /// SIGTERM: a planned resumable shutdown, like a restart; not `core.stop`.
    Signal,
    /// 60 s idle: nothing is live.
    Idle,
}

/// `core.stop`.
pub(super) fn on_stop(req: &Request, live: Live) -> Action {
    let params = match req.params::<CoreStopParams>() {
        Ok(params) => params,
        Err(err) => return send(req.id, Err(err)),
    };
    let stopped = to_value(&CoreStopResult {
        stopped: true,
        terminals: live.live_terminals,
        ended: Vec::new(),
    });
    match stopped {
        Ok(ok) => stop(
            req.id,
            ok,
            StopKind::Stop {
                resume: params.resume,
                for_good: params.for_good || params.removed,
                removed: params.removed,
            },
        ),
        Err(err) => send(req.id, Err(err)),
    }
}

/// `core.restart`.
pub(super) fn on_restart(req: &Request, live: Live) -> Action {
    let decided = req
        .params::<CoreRestartParams>()
        .and_then(|params| restart::decide(params.if_idle, live))
        .and_then(|ok| to_value(&ok));
    match decided {
        Ok(ok) => stop(req.id, ok, StopKind::Restart),
        Err(err) => send(req.id, Err(err)),
    }
}
