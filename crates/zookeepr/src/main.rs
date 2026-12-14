//! `zookeepr`: the CLI plus the `core serve|connect|keepalive|stop|restart|status` daemon modes (D13).
//!
//! Boundary: owns PTYs, IPC, git, worktrees, agents, usage and the store. Platform `#[cfg]` code lives only in
//! `pty/` and `ipc/platform/`; deciding code stays separate from IO. Never depended on by `zookeepr-app`.

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("zookeepr {}", env!("CARGO_PKG_VERSION"));
    }
}
