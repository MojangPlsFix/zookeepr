//! `core.stop` and `core.restart` (D11): what ends the daemon, and what a stop must still be to do it.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::mgmt::{CoreRestartParams, CoreStopParams, CoreStopResult};
use zookeepr_proto::msg::Request;

use super::{Action, StopKind, send, stop, to_value};
use crate::core::info::Live;
use crate::core::restart;

/// Whether a stop that asks for `fresh_ms` comes too late at `now_ms`: the network held it back since the `core.status`
/// this connection was answered at `told_ms`. One that names no time is never late.
fn late(fresh_ms: Option<u64>, told_ms: Option<u64>, now_ms: u64) -> bool {
    let kept = |fresh| told_ms.is_some_and(|told| now_ms.saturating_sub(told) <= fresh);
    fresh_ms.is_some_and(|fresh| !kept(fresh))
}

/// `core.stop` on a connection whose last `core.status` was answered at `told_ms`.
pub(super) fn on_stop(req: &Request, live: Live, told_ms: Option<u64>, now_ms: u64) -> Action {
    let params = match req.params::<CoreStopParams>() {
        Ok(params) if late(params.fresh_ms, told_ms, now_ms) => {
            let error = ErrorBody::new(ErrorCode::Timeout, "the stop came too late, so nothing was stopped");
            return send(req.id, Err(error));
        }
        Ok(params) => params,
        Err(err) => return send(req.id, Err(err)),
    };
    let stopped = to_value(&CoreStopResult {
        stopped: true,
        terminals: live.live_terminals,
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
