//! CLI: `zookeepr <noun> <verb>` with the JSON envelope and exit codes 0/1/2/3 (M1.C1, D43, D44).
//!
//! `args` is the grammar and the argument → request mapping, `outcome` the envelope, the exit codes and the
//! wait for a reply, `deadline` the per-method deadlines (PLAN §Conventions), `terminal` the `current` terminal
//! selector; all four are pure.
//! `env` is the noun that asks the app, `files` holds `files` and `changes`. `session` is the connection IO. Usage errors exit 2 before any socket is touched; `core status|stop|restart`
//! go through the management-envelope client and never autostart. Logs go to stderr only (`warn` unless
//! `ZOOKEEPR_LOG` says otherwise, M1.D2); stdout carries only the envelope.

pub mod args;
pub mod complete;
pub mod config;
pub mod deadline;
pub mod env;
mod errors;
pub mod files;
pub mod outcome;
pub mod program;
mod session;
pub mod terminal;

use std::ffi::OsString;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use clap::{CommandFactory, Parser};
use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::layout::Layout;

use crate::ipc::client;
use args::{Call, Cli, Plan};
use outcome::{EXIT_OK, EXIT_TRANSPORT, EXIT_USAGE};

/// Writes the envelope of `outcome` to stdout and returns its exit code.
fn print(outcome: &Result<Value, ErrorBody>) -> i32 {
    print_with(outcome, None)
}

/// [`print`], an error with the `result` it still has (the rows of `agent update` when one failed).
fn print_with(outcome: &Result<Value, ErrorBody>, result: Option<&Value>) -> i32 {
    let mut envelope = outcome::envelope(outcome);
    if let Some(result) = result {
        envelope["result"] = result.clone();
    }
    let stdout = std::io::stdout();
    let text = outcome::render(&envelope, stdout.is_terminal());
    // A closed stdout leaves only the exit code to report with.
    let _ = stdout.lock().write_all(text.as_bytes());
    outcome::exit_code(outcome)
}

/// A clap error: help and version print and exit 0; anything else is a usage error (exit 2) with clap's text
/// on stderr and a `bad_request` envelope on stdout. The version is this binary's build (`<ver>+<hash8>`, the name
/// of its versioned copy), worked out only when asked for.
fn usage(args: &[OsString], err: &clap::Error) -> i32 {
    if err.kind() == clap::error::ErrorKind::DisplayVersion {
        let _ = writeln!(std::io::stdout(), "zookeepr {}", crate::ipc::launch::own_build());
        return EXIT_OK;
    }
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
    let mut told = ErrorBody::bad_request(first);
    let unknown = match err.get(clap::error::ContextKind::InvalidArg) {
        Some(clap::error::ContextValue::String(arg)) if err.kind() == clap::error::ErrorKind::UnknownArgument => arg,
        _ => "",
    };
    if err.kind() != clap::error::ErrorKind::InvalidSubcommand
        && let Some(hint) = dashed(args, unknown, rendered.contains("as a value, use '--"))
    {
        told = told.with_hint(hint);
    }
    print(&Err(told));
    EXIT_USAGE
}

/// How to give the text in `args` that begins with `-` and was taken for an option. `unknown`: the argument clap does not know;
/// one that was given a value is a wrong option, no text. `tip`: clap says that there is a text, which it does not of every.
fn dashed(args: &[OsString], unknown: &str, tip: bool) -> Option<String> {
    let args: Vec<&str> = args.iter().map(|arg| arg.to_str().unwrap_or_default()).collect();
    let end = args.iter().position(|arg| *arg == "--").unwrap_or(args.len());
    let args = &args[..end];
    let root = Cli::command();
    let mut command = &root;
    while let Some(next) = args.iter().skip(1).find_map(|name| command.find_subcommand(name)) {
        command = next;
    }
    let takes = |option: &str| {
        let long = option.strip_prefix("--");
        let named = |arg: &clap::Arg| long.is_some() && arg.get_long() == long && arg.get_action().takes_values();
        command.get_arguments().any(named)
    };
    let given = args.windows(2).find(|two| two[1].starts_with('-') && takes(two[0]));
    if let Some([option, ..]) = given {
        return Some(format!("a value that begins with - goes behind a =: {option}=\"- a\""));
    }
    let known = |arg: &str| {
        command
            .get_arguments()
            .any(|a| a.get_long().is_some() && a.get_long() == arg.strip_prefix("--"))
    };
    let named = unknown.starts_with("--") && !unknown.contains(char::is_whitespace);
    let valued = |two: &[&str]| two[0] == unknown && !known(two[1]);
    let with_value = |arg: &&str| arg.strip_prefix(unknown).is_some_and(|rest| rest.starts_with('='));
    if named && (args.windows(2).any(valued) || args.iter().any(with_value)) {
        return None;
    }
    // No option has a blank in its name.
    let is_text = |arg: &&str| {
        let name = arg.split('=').next().unwrap_or_default();
        arg.starts_with('-') && name.contains(char::is_whitespace)
    };
    (args.iter().any(is_text) || tip)
        .then(|| "a text that begins with - goes behind --: `zookeepr agent send <terminal> -- \"- a\"`".to_owned())
}

/// Whether the public command `args` (with the program name) answers with a JSON envelope: all but help, the version,
/// the guide and the errors as text, so also a command this build does not know (a newer build's, or a usage error).
fn answers_json(args: &[OsString]) -> bool {
    match Cli::try_parse_from(args) {
        Ok(cli) => !matches!(
            args::plan(cli.noun, Path::new("")),
            Plan::Guide | Plan::Errors { json: false, .. }
        ),
        Err(err) => err.exit_code() != EXIT_OK,
    }
}

/// The terminals' copy cannot run the serving build (`why`), so nothing runs the command `args`: the diagnostic goes
/// to stderr, and a JSON command answers `unavailable` as whenever the core cannot be reached (D43).
pub fn unforwarded(args: Vec<OsString>, why: &str) -> i32 {
    let _ = writeln!(std::io::stderr(), "zookeepr: {why}");
    if answers_json(&args) {
        return print(&Err(ErrorBody::new(ErrorCode::Unavailable, why)));
    }
    EXIT_TRANSPORT
}

/// The core's answer to `call` from this terminal in `cwd`.
fn request(layout: &Layout, mut call: Call, cwd: Option<&Path>) -> Result<Value, ErrorBody> {
    tracing::debug!(method = call.method, socket = %layout.socket.display(), "request");
    let terminal = std::env::var("ZOOKEEPR_TERMINAL_ID").ok();
    terminal::resolve_current(&mut call, terminal.as_deref())?;
    let caller = outcome::caller(terminal.as_deref(), cwd);
    let argv0 = std::env::args_os().next();
    let exe = crate::serving::own_exe(std::env::current_exe(), argv0.as_ref(), None)
        .ok_or_else(|| ErrorBody::new(ErrorCode::Unavailable, "cannot locate zookeepr's executable"))?;
    session::call(layout, &call, caller, &exe)
}

/// Runs the CLI on `args` (including the program name); returns the exit code.
pub fn run<I, T>(args: I) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    // The only failure is a subscriber already installed, and `run` is this process's one entry point.
    let _ = crate::log::init_cli();
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    let cli = match Cli::try_parse_from(&args) {
        Ok(cli) => cli,
        Err(err) => return usage(&args, &err),
    };
    let cwd = std::env::current_dir().ok();
    let plan = args::plan(cli.noun, cwd.as_deref().unwrap_or(&PathBuf::new()));
    if plan == Plan::Guide {
        // Plain text, the same for a pipe and a terminal; a closed stdout leaves only the exit code.
        let _ = std::io::stdout().lock().write_all(crate::skill::GUIDE.as_bytes());
        return EXIT_OK;
    }
    let layout = match crate::layout::resolve_current() {
        Ok(layout) => layout,
        Err(err) => return print(&Err(ErrorBody::new(ErrorCode::Unavailable, err.to_string()))),
    };
    match plan {
        Plan::Core(cmd) => {
            tracing::debug!(?cmd, socket = %layout.socket.display(), "core management command");
            client::run(&layout, cmd)
        }
        Plan::Stop { force, then } => {
            let caller = std::env::var("ZOOKEEPR_TERMINAL_ID").ok();
            if let Some(refused) = terminal::stop_guard(force, layout.socket_source, caller.as_deref()) {
                return print(&Err(refused));
            }
            tracing::debug!(socket = %layout.socket.display(), "core stop");
            client::run(&layout, client::CoreCmd::Stop(then))
        }
        Plan::Errors { json, clear } => match errors::run(&layout, json, clear) {
            Ok(errors::Printed::Json(result)) => print(&Ok(result)),
            Ok(errors::Printed::Text(text)) => {
                // A closed stdout leaves only the exit code to report with.
                let _ = std::io::stdout().lock().write_all(text.as_bytes());
                EXIT_OK
            }
            Err(err) => print(&Err(err)),
        },
        Plan::Program { ask, mut new } => print(&request(&layout, ask, cwd.as_deref()).and_then(|program| {
            new.params["argv"] = program["command"].clone();
            for look in ["icon", "color"] {
                if let Some(chosen) = program.get(look) {
                    new.params[look] = chosen.clone();
                }
            }
            request(&layout, new, cwd.as_deref())
        })),
        Plan::Show(show) => print(&request(&layout, show.list_call(), cwd.as_deref()).and_then(|listed| {
            let listed = serde_json::from_value(listed)
                .map_err(|err| ErrorBody::new(ErrorCode::Internal, format!("cannot read the changes: {err}")))?;
            request(&layout, show.diff_call(listed)?, cwd.as_deref())
        })),
        Plan::Hunks(hunks) => print(&hunks.diff_call().and_then(|diff| {
            let diffs = request(&layout, diff, cwd.as_deref())?;
            let diffs: Vec<zookeepr_proto::files::FileDiff> = serde_json::from_value(diffs)
                .map_err(|err| ErrorBody::new(ErrorCode::Internal, format!("cannot read the diff: {err}")))?;
            request(&layout, hunks.stage_call(&diffs)?, cwd.as_deref())
        })),
        Plan::Wire(call) => {
            let method = call.method;
            let outcome = request(&layout, call, cwd.as_deref());
            if let Ok(result) = &outcome
                && let Some(failed) = outcome::failed_updates(method, result)
            {
                return print_with(&Err(failed), Some(result));
            }
            print(&outcome)
        }
        Plan::Guide => EXIT_OK,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use deadline::deadline_for;

    fn call(method: &'static str, params: Value) -> Call {
        Call { method, params }
    }

    #[test]
    fn every_command_but_help_the_version_and_the_guide_answers_json() {
        let json = |args: &[&str]| answers_json(&args.iter().map(OsString::from).collect::<Vec<_>>());
        for args in [
            &["zookeepr", "status"][..],
            &["zookeepr", "core", "restart"],
            &["zookeepr", "agent", "a-newer-builds-verb"],
            &["zookeepr", "errors", "--json"],
            &["zookeepr"],
        ] {
            assert!(json(args), "{args:?}");
        }
        for args in [
            &["zookeepr", "--version"][..],
            &["zookeepr", "--help"],
            &["zookeepr", "agent", "--help"],
            &["zookeepr", "skill"],
            &["zookeepr", "errors"],
        ] {
            assert!(!json(args), "{args:?}");
        }
        // Either way the call ends as one that never reached the core.
        for verb in ["status", "--version"] {
            let args = vec!["zookeepr".into(), verb.into()];
            assert_eq!(unforwarded(args, "no such program"), EXIT_TRANSPORT, "{verb}");
        }
    }

    #[test]
    fn per_method_deadlines() {
        // AC-CLI-08.
        for method in ["status", "project.list", "op.result"] {
            assert_eq!(
                deadline_for(&call(method, json!({}))),
                Duration::from_secs(10),
                "{method}"
            );
        }
        for method in ["project.add", "worktree.list", "terminal.new", "agent.spawn"] {
            assert_eq!(
                deadline_for(&call(method, json!({}))),
                Duration::from_secs(120),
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
        // The app answers within what the caller asked for, else within the core's own limit.
        for (params, limit) in [
            (json!({"op": {"do": "env_list"}}), 10),
            (json!({"op": {"do": "env_list"}, "timeout_s": 3}), 8),
            (json!({"op": {"do": "env_list"}, "timeout_s": u64::MAX}), 605),
        ] {
            assert_eq!(deadline_for(&call("app.ask", params)), Duration::from_secs(limit));
        }
        // The daemon runs one updater after the other, each at most 10 min.
        for (params, updates) in [
            (json!({"harnesses": ["pi"]}), 1),
            (json!({"harnesses": ["pi", "omp"]}), 2),
            (
                json!({"all": true}),
                u64::try_from(crate::agent::harness::supported().count()).unwrap(),
            ),
        ] {
            assert_eq!(
                deadline_for(&call("agent.update", params)),
                Duration::from_secs(45 + updates * 630)
            );
        }
        assert_eq!(
            deadline_for(&call("agent.versions", json!({}))),
            Duration::from_secs(45)
        );
        // The daemon cuts a longer timeout to 600 s.
        assert_eq!(
            deadline_for(&call("agent.wait", json!({"timeout_s": 600}))),
            Duration::from_secs(605)
        );
        assert_eq!(
            deadline_for(&call("agent.wait", json!({"timeout_s": u64::MAX}))),
            Duration::from_secs(605)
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
