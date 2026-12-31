//! The managed terminal the CLI runs in (`ZOOKEEPR_TERMINAL_ID`): the `<terminal>` selector of the terminal and
//! agent verbs (D44, PLAN §Conventions), an id or `current`; and the guard of `core stop`, which would end that
//! terminal with its core (DECISIONS, Agent decisions 2026-12-20: dogfooding). Pure.

use clap::Args;
use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::layout::SocketSource;

use super::args::Call;

/// What `terminal send` and `agent send` take.
#[derive(Debug, Args)]
pub struct SendArgs {
    pub terminal: String,
    pub text: String,
    /// Do not press Enter after the text.
    #[arg(long)]
    pub no_enter: bool,
    /// Send at once: even to an agent that waits for the user, or while the user has an unfinished line there.
    #[arg(long)]
    pub force: bool,
}

/// The selector naming the caller's own terminal.
pub const CURRENT: &str = "current";

/// `--icon` / `--color` (`none` clears).
#[derive(Debug, Args)]
pub struct Style {
    #[arg(long)]
    pub icon: Option<String>,
    #[arg(long)]
    pub color: Option<String>,
}

/// Methods whose `id` param is a `<terminal>` selector.
const TARGETED: [&str; 10] = [
    "terminal.send",
    "terminal.send_key",
    "terminal.wait",
    "terminal.read",
    "terminal.close",
    "terminal.resume",
    "terminal.update",
    "agent.send",
    "agent.output",
    "agent.restart",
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

/// `core stop` without `force` in a terminal of the core it would stop (the caller names its terminal, and the
/// socket is the one its `ZOOKEEPR_SOCKET` names): refused, since that terminal ends with the core. `core restart`
/// keeps every terminal (its PTY holder hands them over) and is never refused.
pub fn stop_guard(force: bool, socket: SocketSource, caller: Option<&str>) -> Option<ErrorBody> {
    let hosted = socket == SocketSource::Explicit && caller.is_some_and(|t| !t.is_empty());
    (hosted && !force).then(|| {
        ErrorBody::new(
            ErrorCode::CallerInside,
            "core stop would end every terminal of this core, including the one it runs in",
        )
        .with_hint("run it outside zookeepr or add --force; core restart keeps the terminals running")
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn core_stop_is_refused_only_inside_a_terminal_of_that_core() {
        // AC-CLI-44.
        let refused = stop_guard(false, SocketSource::Explicit, Some("t_1")).expect("refused");
        assert_eq!(refused.code, ErrorCode::CallerInside);
        assert!(refused.message.contains("the one it runs in"), "{}", refused.message);
        assert!(refused.hint.is_some_and(|h| h.contains("--force")));
        assert_eq!(stop_guard(true, SocketSource::Explicit, Some("t_1")), None);
        // Outside a terminal, or for a socket the caller's terminal does not name, nothing ends with it.
        assert_eq!(stop_guard(false, SocketSource::Explicit, None), None);
        assert_eq!(stop_guard(false, SocketSource::Explicit, Some("")), None);
        for other in [SocketSource::Home, SocketSource::Runtime, SocketSource::StateRun] {
            assert_eq!(stop_guard(false, other, Some("t_1")), None, "{other:?}");
        }
    }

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
