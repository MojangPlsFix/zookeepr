//! The `<terminal>` selector of the terminal and agent verbs (D44, PLAN §Conventions): an id, or `current`, the
//! managed terminal the CLI runs in (`ZOOKEEPR_TERMINAL_ID`). Pure.

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};

use super::args::Call;

/// The selector naming the caller's own terminal.
pub const CURRENT: &str = "current";

/// Methods whose `id` param is a `<terminal>` selector.
const TARGETED: [&str; 6] = [
    "terminal.send",
    "terminal.read",
    "terminal.close",
    "terminal.resume",
    "agent.send",
    "agent.output",
];

/// Replaces a `current` terminal selector in `call` with the caller's terminal id; outside a managed terminal it
/// is `terminal_not_found`.
pub fn resolve_current(call: &mut Call, caller: Option<&str>) -> Result<(), ErrorBody> {
    if !TARGETED.contains(&call.method) {
        return Ok(());
    }
    let Some(id) = call.params.get_mut("id").filter(|id| *id == CURRENT) else {
        return Ok(());
    };
    let own = caller.ok_or_else(|| {
        ErrorBody::new(ErrorCode::TerminalNotFound, "`current` names no terminal here")
            .with_hint("run it inside a zookeepr terminal, or pass a terminal id")
    })?;
    *id = Value::String(own.to_owned());
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn call(method: &'static str, params: Value) -> Call {
        Call { method, params }
    }

    #[test]
    fn current_becomes_the_callers_terminal() {
        for method in TARGETED {
            let mut c = call(method, json!({"id":"current","text":"x"}));
            resolve_current(&mut c, Some("t_1")).expect("resolved");
            assert_eq!(c.params, json!({"id":"t_1","text":"x"}), "{method}");
        }
    }

    #[test]
    fn current_outside_a_terminal_is_not_found() {
        let mut c = call("terminal.read", json!({"id":"current"}));
        let err = resolve_current(&mut c, None).expect_err("no caller");
        assert_eq!(err.code, ErrorCode::TerminalNotFound);
        assert!(err.hint.is_some_and(|h| h.contains("terminal id")));
    }

    #[test]
    fn other_ids_and_methods_are_left_alone() {
        let mut c = call("terminal.read", json!({"id":"t_9"}));
        resolve_current(&mut c, None).expect("untouched");
        assert_eq!(c.params, json!({"id":"t_9"}));
        let mut c = call("worktree.rename", json!({"id":"current","name":"x"}));
        resolve_current(&mut c, Some("t_1")).expect("untouched");
        assert_eq!(c.params["id"], "current");
        let mut c = call("terminal.list", json!({}));
        resolve_current(&mut c, Some("t_1")).expect("untouched");
        assert_eq!(c.params, json!({}));
    }
}
