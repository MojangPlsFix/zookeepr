//! CLI: `zookeepr <noun> <verb>` with the JSON envelope and exit codes 0/1/2/3 (M1.C1, D43, D44).
//!
//! `args` is the grammar and the argument → request mapping, `outcome` the envelope, the exit codes and the
//! wait for a reply, [`deadline_for`] the per-method deadlines (PLAN §Conventions); all three are pure.
//! `session` is the connection IO. Usage errors exit 2 before any socket is touched; `core status|stop|restart`
//! go through the management-envelope client and never autostart. Logs go to stderr only (`warn` unless
//! `ZOOKEEPR_LOG` says otherwise, M1.D2); stdout carries only the envelope.

pub mod args;
pub mod outcome;
mod session;

use std::ffi::OsString;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::time::Duration;

use clap::Parser;
use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};

use crate::ipc::client;
use args::{Call, Cli, Plan, WAIT_TIMEOUT_S};
use outcome::{EXIT_OK, EXIT_USAGE};

/// The deadline of a method with no override.
pub const DEFAULT_DEADLINE: Duration = Duration::from_secs(10);

/// The CLI deadline of `call` (PLAN §Conventions): it covers the daemon's full bounded execution of the method.
/// `worktree create`: fetch 10 s + add 600 s and margin; `worktree remove`: dirty check 30 s + terminal exit
/// 10 s + remove 600 s + branch 10 s and margin; `core restart` 30 s; `agent wait`: its `--timeout` + 5 s.
pub fn deadline_for(call: &Call) -> Duration {
    match call.method {
        "worktree.create" => Duration::from_secs(900),
        "worktree.remove" => Duration::from_secs(760),
        "core.restart" => Duration::from_secs(30),
        "agent.wait" => {
            let wait = call.params["timeout_s"].as_u64().unwrap_or(WAIT_TIMEOUT_S);
            Duration::from_secs(wait.saturating_add(5))
        }
        _ => DEFAULT_DEADLINE,
    }
}

/// Writes the envelope of `outcome` to stdout and returns its exit code.
fn print(outcome: &Result<Value, ErrorBody>) -> i32 {
    let stdout = std::io::stdout();
    let text = outcome::render(&outcome::envelope(outcome), stdout.is_terminal());
    // A closed stdout leaves only the exit code to report with.
    let _ = stdout.lock().write_all(text.as_bytes());
    outcome::exit_code(outcome)
}

/// A clap error: help and version print and exit 0; anything else is a usage error (exit 2) with clap's text
/// on stderr and a `bad_request` envelope on stdout.
fn usage(err: &clap::Error) -> i32 {
    if err.exit_code() == EXIT_OK {
        let _ = err.print();
        return EXIT_OK;
    }
    let rendered = err.render().to_string();
    let _ = std::io::stderr().write_all(rendered.as_bytes());
    let first = rendered
        .lines()
        .next()
        .unwrap_or_default()
        .trim_start_matches("error: ");
    print(&Err(ErrorBody::bad_request(first)));
    EXIT_USAGE
}

/// Runs the CLI on `args` (including the program name); returns the exit code.
pub fn run<I, T>(args: I) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    // The only failure is a subscriber already installed, and `run` is this process's one entry point.
    let _ = crate::log::init_cli();
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(err) => return usage(&err),
    };
    let cwd = std::env::current_dir().ok();
    let layout = match crate::layout::resolve_current() {
        Ok(layout) => layout,
        Err(err) => return print(&Err(ErrorBody::new(ErrorCode::Unavailable, err.to_string()))),
    };
    match args::plan(cli.noun, cwd.as_deref().unwrap_or(&PathBuf::new())) {
        Plan::Core(cmd) => {
            tracing::debug!(?cmd, socket = %layout.socket.display(), "core management command");
            client::run(&layout, cmd)
        }
        Plan::Wire(call) => {
            tracing::debug!(method = call.method, socket = %layout.socket.display(), "request");
            let terminal = std::env::var("ZOOKEEPR_TERMINAL_ID").ok();
            let caller = outcome::caller(terminal.as_deref(), cwd.as_deref());
            let outcome = std::env::current_exe()
                .map_err(|err| ErrorBody::new(ErrorCode::Unavailable, format!("cannot locate zookeepr: {err}")))
                .and_then(|exe| session::call(&layout, &call, caller, &exe));
            print(&outcome)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn call(method: &'static str, params: Value) -> Call {
        Call { method, params }
    }

    #[test]
    fn per_method_deadlines() {
        // AC-CLI-08.
        for method in [
            "status",
            "project.add",
            "project.list",
            "terminal.new",
            "op.result",
            "worktree.list",
        ] {
            assert_eq!(
                deadline_for(&call(method, json!({}))),
                Duration::from_secs(10),
                "{method}"
            );
        }
        assert_eq!(
            deadline_for(&call("worktree.create", json!({}))),
            Duration::from_secs(900)
        );
        assert_eq!(
            deadline_for(&call("worktree.remove", json!({}))),
            Duration::from_secs(760)
        );
        assert_eq!(deadline_for(&call("core.restart", json!({}))), Duration::from_secs(30));
        assert_eq!(
            deadline_for(&call("agent.wait", json!({"timeout_s": 110}))),
            Duration::from_secs(115)
        );
        assert_eq!(
            deadline_for(&call("agent.wait", json!({"timeout_s": 7}))),
            Duration::from_secs(12)
        );
        assert_eq!(deadline_for(&call("agent.wait", json!({}))), Duration::from_secs(115));
        assert_eq!(
            deadline_for(&call("agent.wait", json!({"timeout_s": u64::MAX}))),
            Duration::from_secs(u64::MAX)
        );
    }

    #[test]
    fn default_agent_wait_maps_to_115_s() {
        let Plan::Wire(wait) = args::plan(
            Cli::try_parse_from(["zookeepr", "agent", "wait", "t_1", "--until", "turn-end"])
                .unwrap()
                .noun,
            &PathBuf::from("/"),
        ) else {
            panic!("agent wait is a wire request");
        };
        assert_eq!(deadline_for(&wait), Duration::from_secs(115));
    }
}
