//! Socket server, client connections, stream-0 dispatch, event fan-out and the daemon lifecycle (M1.D6–D8).
//!
//! The thin IO shell around `core`: `daemon` runs `core serve` (start sequence, stop reasons, drain); `server`
//! owns `core.lock`, the bind, the accept thread, the timer thread and the daemon's terminals; `conn` runs the
//! reader and writer threads of one client (stream 0, and its attach streams routed to the terminals, M1.T9);
//! `hub` is the client registry, event fan-out with the global `seq`, the idle load and the terminals' host;
//! `clock` is the daemon clock (real or virtual), `hold` the `test-hooks` hold points; `client` is the CLI side of
//! `core status|stop|restart`;
//! `core_file` is the running daemon's `core.json` (pushed settings and display facts, the clean-exit mark);
//! `keeper` launches a WSL daemon's Windows-side keeper and `keepalive` is that keeper (`core keepalive`).
//! `clones` runs `project.clone`.
//! `command` tells whether the login shell finds the app's `zookeepr`.
//! `linger` keeps a server's core and its terminals from ending with their login (`core.linger`).
//! `ending` asks the system whether it or the login ends.
//! `holder` is the PTY holder (`core holder`) that keeps every terminal running across core restarts, and the
//! core's links to it.
//! Platform syscalls (socket types, `SO_PEERCRED`, boot facts, SIGTERM) live in `platform`.

pub(crate) mod agent_ops;
pub(crate) mod agent_update;
mod agent_verbs;
pub mod bridge;
pub mod bridge_plan;
pub mod client;
pub mod clock;
pub(crate) mod clones;
mod command;
mod conn;
pub mod core_file;
pub mod daemon;
pub(crate) mod ending;
mod files_ops;
pub mod fs_list;
pub mod hold;
pub mod holder;
pub(crate) mod hub;
pub mod keepalive;
pub mod keeper;
pub mod launch;
mod linger;
pub(crate) mod platform;
pub use platform::{sys_forward, sys_keep_exit_codes};
mod resumer;
pub mod server;
mod term_ops;
mod term_waits;
