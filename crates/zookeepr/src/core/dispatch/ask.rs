//! `app.ask` and `app.answer`: what a terminal asks of the app, which the core only carries (`ipc::hub::asks`).

use std::time::Duration;

use zookeepr_proto::app_ask::{AppAnswer, AppAsk, AppOp};
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::Request;

use super::{Action, Conn, Method, caller, send};
use crate::core::app;

/// A question or its answer.
#[derive(Clone, Debug, PartialEq)]
pub enum AskOp {
    Ask {
        by: Option<TerminalId>,
        op: AppOp,
        wait: Duration,
        /// Against whom a worktree the question names is resolved.
        caller: Caller,
    },
    Answer(AppAnswer),
}

pub(super) fn on_request(method: Method, conn: &Conn, req: &Request) -> Action {
    let op = if method == Method::AppAsk {
        req.params::<AppAsk>().and_then(|ask| {
            let wait = Duration::from_secs(ask.wait_s());
            match ask.op {
                // `Show` is what the core asks for a `--focus`: no terminal asks it for itself.
                AppOp::Unknown | AppOp::Show(_) => Err(ErrorBody::bad_request("unknown op")),
                op => {
                    let caller = caller(conn);
                    Ok(AskOp::Ask {
                        by: caller.terminal.clone(),
                        op,
                        wait,
                        caller,
                    })
                }
            }
        })
    } else if app::may_view(conn.role()) {
        req.params().map(AskOp::Answer)
    } else {
        Err(ErrorBody::bad_request(
            "app.answer is accepted only on an app connection",
        ))
    };
    match op {
        Ok(op) => Action::Ask(req.id, op),
        Err(err) => send(req.id, Err(err)),
    }
}
