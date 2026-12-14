//! `zookeepr`: the CLI plus the `core serve|connect|keepalive|stop|restart|status` daemon modes (D13).
//!
//! Boundary: owns PTYs, IPC, git, worktrees, agents, usage and the store. Platform `#[cfg]` code lives only in
//! `pty/` and `ipc/platform/`; deciding code stays separate from IO. Never depended on by `zookeepr-app`.
//!
//! Argument handling stays minimal until the clap CLI (M1.C1).

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["--version"] => println!("zookeepr {}", env!("CARGO_PKG_VERSION")),
        ["core", "serve"] => std::process::exit(zookeepr::ipc::server::run()),
        _ => {}
    }
}
