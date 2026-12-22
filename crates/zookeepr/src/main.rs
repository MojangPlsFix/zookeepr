//! `zookeepr`: the CLI plus the `core serve|connect|keepalive|stop|restart|status` daemon modes (D13).
//!
//! Boundary: owns PTYs, IPC, git, worktrees, agents, usage and the store. Platform `#[cfg]` code lives only in
//! `pty/` and `ipc/platform/`; deciding code stays separate from IO. Never depended on by `zookeepr-app`.
//!
//! `core serve` (the daemon) and `core connect` (the stdio bridge) are dispatched here before any argument
//! parsing; everything else is the `cli` grammar. The copy in `<state>/terminal-bin` first hands over to the serving
//! core's build (`zookeepr::serving`).

use std::process::ExitCode;

/// A 0–255 process exit code.
fn exit(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Ok(exe) = std::env::current_exe() {
        let rest = args.get(1..).unwrap_or_default();
        match zookeepr::serving::forward(&exe, rest, zookeepr::ipc::sys_forward) {
            Some(Ok(code)) => return exit(code),
            Some(Err(message)) => {
                eprintln!("zookeepr: {message}");
                return exit(zookeepr::ipc::launch::policy::EXIT_TRANSPORT);
            }
            None => {}
        }
    }
    match args.get(1..3) {
        Some([core, serve]) if core == "core" && serve == "serve" && args.len() == 3 => {
            exit(zookeepr::ipc::daemon::run())
        }
        Some([core, keepalive]) if core == "core" && keepalive == "keepalive" && args.len() == 3 => {
            exit(zookeepr::ipc::keepalive::run())
        }
        // The PTY holder a core starts (PLAN §PTY holder): not part of the public grammar.
        Some([core, holder]) if core == "core" && holder == "holder" && args.len() == 4 => {
            exit(zookeepr::ipc::holder::serve::run(&args[3].to_string_lossy()))
        }
        Some([core, connect]) if core == "core" && connect == "connect" => {
            let rest: Vec<String> = args[3..].iter().map(|a| a.to_string_lossy().into_owned()).collect();
            zookeepr::ipc::bridge::run(&rest)
        }
        // The hidden statusline reporter (D44): not part of the public grammar, never autostarts a daemon.
        Some([usage, report]) if usage == "usage" && report == "report-claude" => {
            let rest: Vec<String> = args[3..].iter().map(|a| a.to_string_lossy().into_owned()).collect();
            exit(zookeepr::usage::reporter_sys::run(&rest))
        }
        // The harness session hooks and extensions (D41): hidden, silent, never autostarts a daemon.
        Some([agent, report]) if agent == zookeepr::agent::report::NOUN && report == zookeepr::agent::report::VERB => {
            let rest: Vec<String> = args[3..].iter().map(|a| a.to_string_lossy().into_owned()).collect();
            exit(zookeepr::agent::report_sys::run(&rest))
        }
        // The installers' uninstall (D55): takes this instance's session hooks out; hidden.
        _ if args.get(1..).is_some_and(|rest| {
            rest.iter()
                .map(|a| a.to_str())
                .eq(zookeepr::agent::hooks::REMOVE_ARGV.map(Some))
        }) =>
        {
            exit(zookeepr::agent::hooks::sys::remove_now())
        }
        // The resumed shell's helper (D41): runs its hand-typed agent's launch file.
        _ if args.len() == 2 && args[1] == zookeepr::agent::relaunch::VERB => {
            exit(zookeepr::agent::relaunch_sys::run())
        }
        _ => exit(zookeepr::cli::run(args)),
    }
}
