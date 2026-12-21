//! The usage methods (M4.Q3): `usage.show` and `usage.refresh` from the app only, `usage.claude_statusline` from
//! the statusline reporter only. [`super::on_msg`] decodes them into a [`UsageOp`] the IO shell performs on the
//! usage service.

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::handshake::Role;
use zookeepr_proto::msg::Request;
use zookeepr_proto::usage::{Statusline, USAGE_CLAUDE_STATUSLINE, USAGE_REFRESH, USAGE_SHOW, UsageRefresh};

use super::{Action, Method, known, send};

/// A decoded `usage.*` request.
#[derive(Clone, Debug, PartialEq)]
pub enum UsageOp {
    Show,
    /// A long operation: its op id goes out at once and the result when the reload ends.
    Refresh(UsageRefresh),
    Statusline(Statusline),
}

/// The wire name and the one role allowed to call `method`.
fn rule(method: Method) -> (&'static str, Role) {
    match method {
        Method::UsageShow => (USAGE_SHOW, Role::App),
        Method::UsageRefresh => (USAGE_REFRESH, Role::App),
        _ => (USAGE_CLAUDE_STATUSLINE, Role::Reporter),
    }
}

/// Decides a `usage.*` request from a connection of `role`.
pub fn on_request(method: Method, role: Option<Role>, req: &Request) -> Action {
    let (name, allowed) = rule(method);
    if role != Some(allowed) {
        let who = if allowed == Role::App { "an app" } else { "a reporter" };
        return send(
            req.id,
            Err(ErrorBody::bad_request(format!(
                "{name} is accepted only on {who} connection"
            ))),
        );
    }
    let op = match method {
        // No params; unknown ones are ignored (additive protocol).
        Method::UsageShow => Ok(UsageOp::Show),
        Method::UsageRefresh => req
            .params::<UsageRefresh>()
            .and_then(known::usage_refresh)
            .map(UsageOp::Refresh),
        _ => req.params::<Statusline>().map(UsageOp::Statusline),
    };
    match op {
        Ok(op) => Action::Usage { id: req.id, op },
        Err(err) => send(req.id, Err(err)),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use zookeepr_proto::error::ErrorCode;
    use zookeepr_proto::msg::{Reply, Response};
    use zookeepr_proto::usage::Provider;

    use super::*;
    use crate::core::dispatch::Outbound;

    fn req(m: &str, params: Value) -> Request {
        serde_json::from_value(json!({"id": 3, "m": m, "p": params})).unwrap()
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
    fn show_and_refresh_are_for_the_app_only() {
        for role in [Role::Cli, Role::Reporter, Role::Keepalive] {
            let show = on_request(Method::UsageShow, Some(role), &req(USAGE_SHOW, json!({})));
            assert_eq!(rejected(&show), Some(ErrorCode::BadRequest), "{role:?}");
            let refresh = on_request(Method::UsageRefresh, Some(role), &req(USAGE_REFRESH, json!({})));
            assert_eq!(rejected(&refresh), Some(ErrorCode::BadRequest), "{role:?}");
        }
        assert_eq!(
            rejected(&on_request(Method::UsageShow, None, &req(USAGE_SHOW, json!({})))),
            Some(ErrorCode::BadRequest)
        );
        let show = on_request(
            Method::UsageShow,
            Some(Role::App),
            &req(USAGE_SHOW, json!({"ignored": 1})),
        );
        assert_eq!(
            show,
            Action::Usage {
                id: 3,
                op: UsageOp::Show
            }
        );
    }

    /// The refusal names the connection the method belongs to.
    #[test]
    fn refusals_name_the_connection_the_method_needs() {
        let message = |action: &Action| match action {
            Action::Send(Outbound::Response(Response {
                reply: Reply::Err(e), ..
            })) => e.message.clone(),
            other => panic!("not a refusal: {other:?}"),
        };
        let show = on_request(Method::UsageShow, Some(Role::Cli), &req(USAGE_SHOW, json!({})));
        assert_eq!(message(&show), "usage.show is accepted only on an app connection");
        let post = on_request(
            Method::UsageClaudeStatusline,
            Some(Role::Cli),
            &req(USAGE_CLAUDE_STATUSLINE, json!({})),
        );
        assert_eq!(
            message(&post),
            "usage.claude_statusline is accepted only on a reporter connection"
        );
    }

    #[test]
    fn refresh_takes_an_optional_provider() {
        let all = on_request(Method::UsageRefresh, Some(Role::App), &req(USAGE_REFRESH, json!({})));
        assert_eq!(
            all,
            Action::Usage {
                id: 3,
                op: UsageOp::Refresh(UsageRefresh { provider: None })
            }
        );
        let one = on_request(
            Method::UsageRefresh,
            Some(Role::App),
            &req(USAGE_REFRESH, json!({"provider": "codex"})),
        );
        assert_eq!(
            one,
            Action::Usage {
                id: 3,
                op: UsageOp::Refresh(UsageRefresh {
                    provider: Some(Provider::Codex)
                })
            }
        );
        let bad = on_request(
            Method::UsageRefresh,
            Some(Role::App),
            &req(USAGE_REFRESH, json!({"provider": "gemini"})),
        );
        assert_eq!(rejected(&bad), Some(ErrorCode::BadRequest));
    }

    #[test]
    fn statusline_is_for_the_reporter_only_and_needs_a_terminal() {
        let params =
            json!({"terminal": "t_0000000a", "five_hour": {"used_percentage": 12.5, "resets_at": 1_738_425_600}});
        for role in [Role::App, Role::Cli, Role::Keepalive] {
            let post = on_request(
                Method::UsageClaudeStatusline,
                Some(role),
                &req(USAGE_CLAUDE_STATUSLINE, params.clone()),
            );
            assert_eq!(rejected(&post), Some(ErrorCode::BadRequest), "{role:?}");
        }
        let post = on_request(
            Method::UsageClaudeStatusline,
            Some(Role::Reporter),
            &req(USAGE_CLAUDE_STATUSLINE, params),
        );
        let Action::Usage {
            op: UsageOp::Statusline(post),
            ..
        } = post
        else {
            panic!("the reporter's post is accepted");
        };
        assert_eq!(post.terminal.as_str(), "t_0000000a");
        assert_eq!(post.five_hour.unwrap().used_percentage, 12.5);
        let missing = on_request(
            Method::UsageClaudeStatusline,
            Some(Role::Reporter),
            &req(USAGE_CLAUDE_STATUSLINE, json!({"five_hour": {"used_percentage": 1}})),
        );
        assert_eq!(rejected(&missing), Some(ErrorCode::BadRequest));
    }
}
