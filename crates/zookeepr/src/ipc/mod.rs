//! Socket server, client connections, stream-0 dispatch, event fan-out and the daemon lifecycle (M1.D6–D8).
//!
//! The thin IO shell around `core`: `daemon` runs `core serve` (start sequence, stop reasons, drain); `server`
//! owns `core.lock`, the bind, the accept thread, the timer thread and the daemon's terminals; `conn` runs the
//! reader and writer threads of one client (stream 0, and its attach streams routed to the terminals, M1.T9);
//! `hub` is the client registry, event fan-out with the global `seq`, the idle load and the terminals' host;
//! `clock` is the daemon clock (real or virtual); `client` is the CLI side of `core status|stop|restart`;
//! `core_file` is the running daemon's `core.json` (pushed settings and display facts, the clean-exit mark).
//! Platform syscalls (socket types, `SO_PEERCRED`, boot facts, SIGTERM) live in `platform`.

pub mod bridge;
pub mod bridge_plan;
pub mod client;
pub mod clock;
mod conn;
pub mod core_file;
pub mod daemon;
mod hub;
pub mod launch;
mod platform;
pub mod server;
