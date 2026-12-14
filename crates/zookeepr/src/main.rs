//! `zookeepr`: the CLI plus the `core serve|connect|keepalive|stop|restart|status` daemon modes (D13).
//!
//! Boundary: owns PTYs, IPC, git, worktrees, agents, usage and the store. Platform `#[cfg]` code lives only in
//! `pty/` and `ipc/platform/`; deciding code stays separate from IO. Never depended on by `zookeepr-app`.
//!
//! Argument handling stays minimal until the clap CLI (M1.C1).

use zookeepr::ipc::client::{self, CoreCmd};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let cmd = match args.as_slice() {
        ["--version"] => {
            println!("zookeepr {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        ["core", "serve"] => std::process::exit(zookeepr::ipc::daemon::run()),
        ["core", "status"] => CoreCmd::Status,
        ["core", "stop"] => CoreCmd::Stop,
        ["core", "restart"] => CoreCmd::Restart { if_idle: false },
        ["core", "restart", "--if-idle"] => CoreCmd::Restart { if_idle: true },
        _ => return,
    };
    let code = match zookeepr::layout::resolve_current() {
        Ok(layout) => client::run(&layout, cmd),
        Err(err) => {
            eprintln!("zookeepr: {err}");
            1
        }
    };
    std::process::exit(code);
}
