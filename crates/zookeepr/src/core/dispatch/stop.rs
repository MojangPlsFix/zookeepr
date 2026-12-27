//! `core.stop` and `core.restart` (D11): what ends the daemon.

use zookeepr_proto::mgmt::{CoreRestartParams, CoreStopParams, CoreStopResult};
use zookeepr_proto::msg::Request;

use super::{Action, StopKind, send, stop, to_value};
use crate::core::info::Live;
use crate::core::restart;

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
