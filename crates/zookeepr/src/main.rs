//! `zookeepr`: the CLI plus the `core serve|connect|keepalive|stop|restart|status` daemon modes (D13).
//!
//! Boundary: owns PTYs, IPC, git, worktrees, agents, usage and the store. Platform `#[cfg]` code lives only in
//! `pty/` and `ipc/platform/`; deciding code stays separate from IO. Never depended on by `zookeepr-app`.
//!
//! `core serve` (the daemon) and `core connect` (the stdio bridge) are dispatched here before any argument
//! parsing; everything else is the `cli` grammar. The copy in `<state>/terminal-bin` first hands over to the serving
//! core's build (`zookeepr::serving`).

use std::ffi::OsString;
use std::process::ExitCode;

/// A 0–255 process exit code.
fn exit(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

fn main() -> ExitCode {
    zookeepr::ipc::sys_keep_exit_codes();
    let args: Vec<OsString> = std::env::args_os().collect();
    // Before all else: started by `ssh` to ask the user, its one argument is a question and never a command.
    if let Some(code) = zookeepr::ssh_ask::sys::asked(&args) {
        return exit(code);
    }
    let hidden = hidden(&args);
    let bin_dir = std::env::var_os("ZOOKEEPR_BIN_DIR");
    if let Some(exe) = zookeepr::serving::own_exe(std::env::current_exe(), args.first(), bin_dir) {
        let rest = args.get(1..).unwrap_or_default();
        match zookeepr::serving::forward(&exe, rest, zookeepr::ipc::sys_forward) {
            Some(Ok(code)) => return exit(code),
            Some(Err(message)) if hidden.is_none() => return exit(zookeepr::cli::unforwarded(args, &message)),
            // Daemon modes and the hooks' and reporters' verbs: their stdout never carries an envelope.
            Some(Err(message)) => {
                eprintln!("zookeepr: {message}");
                return exit(zookeepr::ipc::launch::policy::EXIT_TRANSPORT);
            }
            None => {}
        }
    }
    match hidden {
        Some(run) => run(&args),
        None => exit(zookeepr::cli::run(args)),
    }
}

/// The arguments after the mode's two words, for the modes that parse their own.
fn tail(args: &[OsString]) -> Vec<String> {
    args[3..].iter().map(|a| a.to_string_lossy().into_owned()).collect()
}

/// What runs `args` when they are not a command of the public grammar.
fn hidden(args: &[OsString]) -> Option<fn(&[OsString]) -> ExitCode> {
    let run: fn(&[OsString]) -> ExitCode = match args.get(1..3) {
        Some([core, serve]) if core == "core" && serve == "serve" && args.len() == 3 => {
            |_| exit(zookeepr::ipc::daemon::run())
        }
        Some([core, keepalive]) if core == "core" && keepalive == "keepalive" && args.len() == 3 => {
            |_| exit(zookeepr::ipc::keepalive::run())
        }
        // What the shell integration asks on `Tab`: hidden, reaches no core.
        Some([core, complete]) if core == "core" && complete == zookeepr::cli::complete::VERB => {
            |args| exit(zookeepr::cli::complete::run(&args[3..]))
        }
        // Between a launcher and the daemon on Windows: not part of the public grammar.
        Some([core, detach]) if core == "core" && detach == zookeepr::ipc::launch::detach::win::DETACH => {
            |args| exit(zookeepr::ipc::launch::run_detach(&args[3..]))
        }
        // The PTY holder a core starts (PLAN §PTY holder): not part of the public grammar.
        Some([core, holder]) if core == "core" && holder == "holder" && args.len() == 4 => {
            |args| exit(zookeepr::ipc::holder::serve::run(&args[3].to_string_lossy()))
        }
        Some([core, connect]) if core == "core" && connect == "connect" => {
            |args| zookeepr::ipc::bridge::run(&tail(args))
        }
        // The hidden statusline reporter (D44): not part of the public grammar, never autostarts a daemon.
        Some([usage, report]) if usage == "usage" && report == "report-claude" => {
            |args| exit(zookeepr::usage::reporter_sys::run(&tail(args)))
        }
        // The harness session hooks and extensions (D41): hidden, silent, never autostarts a daemon.
        Some([agent, report]) if agent == zookeepr::agent::report::NOUN && report == zookeepr::agent::report::VERB => {
            |args| exit(zookeepr::agent::report_sys::run(&tail(args)))
        }
        // The installers' uninstall (D55): takes this instance's agent setup out; hidden.
        _ if args.get(1..).is_some_and(|rest| {
            rest.iter()
                .map(|a| a.to_str())
                .eq(zookeepr::agent::hooks::REMOVE_ARGV.map(Some))
        }) =>
        {
            |_| exit(zookeepr::agent::setup::sys::remove_now())
        }
        // The app's own update (D55): the release check and the download; hidden, reaches no core.
        Some([update, verb])
            if update == zookeepr::update::NOUN
                && (verb == zookeepr::update::CHECK || verb == zookeepr::update::FETCH) =>
        {
            |args| {
                let words: Vec<String> = args[2..].iter().map(|a| a.to_string_lossy().into_owned()).collect();
                exit(zookeepr::update::sys::run(&words))
            }
        }
        // The same as an app of alpha 5 calls it. Delete after alpha 7.
        _ if args.get(1..).is_some_and(zookeepr::update::sys::asked_by_alpha_5) => |args| {
            let words: Vec<String> = args[2..].iter().map(|a| a.to_string_lossy().into_owned()).collect();
            exit(zookeepr::update::sys::run_for_alpha_5(&words))
        },
        // The resumed shell's helper (D41): runs its hand-typed agent's launch file.
        _ if args.len() == 2 && args[1] == zookeepr::agent::relaunch::VERB => {
            |_| exit(zookeepr::agent::relaunch_sys::run())
        }
        // The app's way to the questions of a server's `ssh`: hidden, reaches no core.
        _ if args.len() == 2 && args[1] == zookeepr_proto::ssh_ask::VERB => |_| exit(zookeepr::ssh_ask::sys::listen()),
        _ => return None,
    };
    Some(run)
}
