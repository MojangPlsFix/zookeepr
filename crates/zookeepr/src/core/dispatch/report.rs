//! `agent.report_session` (D41, User decisions 2026-12-19): a harness's session hook or extension names a
//! hand-typed agent's session, from a `reporter` connection only. [`super::on_msg`] decodes it into an
//! [`Action::SessionReport`] the IO shell hands to the terminals.

use zookeepr_proto::agent::{AGENT_REPORT_SESSION, SessionReport};
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::handshake::Role;
use zookeepr_proto::msg::Request;

use super::{Action, send};

/// Decides an `agent.report_session` request from a connection of `role`.
pub fn on_request(role: Option<Role>, req: &Request) -> Action {
    if role != Some(Role::Reporter) {
        return send(
            req.id,
            Err(ErrorBody::bad_request(format!(
                "{AGENT_REPORT_SESSION} is accepted only on a reporter connection"
            ))),
        );
    }
    match req.params::<SessionReport>() {
        Ok(report) => Action::SessionReport { id: req.id, report },
        Err(err) => send(req.id, Err(err)),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use zookeepr_proto::error::ErrorCode;
    use zookeepr_proto::ids::TerminalId;
    use zookeepr_proto::msg::{Reply, Response};

    use super::*;
    use crate::core::dispatch::{Method, Outbound};

    fn req(params: Value) -> Request {
        serde_json::from_value(json!({"id": 4, "m": AGENT_REPORT_SESSION, "p": params})).unwrap()
    }

    fn rejected(action: &Action) -> Option<ErrorCode> {
        match action {
            Action::Send(Outbound::Response(Response {
                reply: Reply::Err(e), ..
            })) => Some(e.code),
            _ => None,
        }
    }

    #[test]
    fn only_a_reporter_reports_sessions() {
        let params = json!({"terminal": "t_00000001", "harness": "claude", "session_id": "s", "seq": 3});
        assert_eq!(Method::route(AGENT_REPORT_SESSION), Some(Method::AgentReportSession));
        match on_request(Some(Role::Reporter), &req(params.clone())) {
            Action::SessionReport { id: 4, report } => {
                assert_eq!(report.terminal, TerminalId::from_u32(1));
                assert_eq!((report.harness.as_str(), report.seq), ("claude", 3));
            }
            other => panic!("{other:?}"),
        }
        for role in [None, Some(Role::App), Some(Role::Cli), Some(Role::Keepalive)] {
            assert_eq!(
                rejected(&on_request(role, &req(params.clone()))),
                Some(ErrorCode::BadRequest),
                "{role:?}"
            );
        }
        assert_eq!(
            rejected(&on_request(Some(Role::Reporter), &req(json!({"harness": "claude"})))),
            Some(ErrorCode::BadRequest)
        );
    }
}
