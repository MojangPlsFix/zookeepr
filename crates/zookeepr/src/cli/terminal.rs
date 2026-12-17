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

/// Methods whose `ids` param is a list of `<terminal>` selectors.
const TARGETED_ALL: [&str; 1] = ["agent.wait"];

/// Replaces each `current` terminal selector in `call` with the caller's terminal id; outside a managed terminal
/// it is `terminal_not_found`.
pub fn resolve_current(call: &mut Call, caller: Option<&str>) -> Result<(), ErrorBody> {
    let selectors: Vec<&mut Value> = if TARGETED.contains(&call.method) {
        call.params.get_mut("id").into_iter().collect()
    } else if TARGETED_ALL.contains(&call.method) {
        match call.params.get_mut("ids") {
            Some(Value::Array(ids)) => ids.iter_mut().collect(),
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    for id in selectors.into_iter().filter(|id| **id == CURRENT) {
        let own = caller.ok_or_else(|| {
            ErrorBody::new(ErrorCode::TerminalNotFound, "`current` names no terminal here")
                .with_hint("run it inside a zookeepr terminal, or pass a terminal id")
        })?;
        *id = Value::String(own.to_owned());
    }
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
    fn current_among_wait_ids_becomes_the_callers_terminal() {
        // `agent wait current t_2 --until turn-end`: each selector is resolved, explicit ids stay.
        let mut c = call("agent.wait", json!({"ids":["t_2","current"],"until":"turn-end"}));
        resolve_current(&mut c, Some("t_1")).expect("resolved");
        assert_eq!(c.params, json!({"ids":["t_2","t_1"],"until":"turn-end"}));
        let mut c = call("agent.wait", json!({"ids":["current"]}));
        let err = resolve_current(&mut c, None).expect_err("no caller");
        assert_eq!(err.code, ErrorCode::TerminalNotFound);
        let mut c = call("agent.wait", json!({"ids":["t_2"]}));
        resolve_current(&mut c, None).expect("explicit ids need no caller");
        assert_eq!(c.params, json!({"ids":["t_2"]}));
        // `ids` is only a selector list for `agent.wait`.
        let mut c = call("terminal.read", json!({"ids":["current"]}));
        resolve_current(&mut c, Some("t_1")).expect("untouched");
        assert_eq!(c.params, json!({"ids":["current"]}));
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
