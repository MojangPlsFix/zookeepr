//! Socket server, client connections, stream-0 dispatch, event fan-out and the daemon lifecycle (M1.D6–D8).
//!
//! The thin IO shell around `core`: `daemon` runs `core serve` (start sequence, stop reasons, drain); `server`
//! owns `core.lock`, the bind, the accept thread and the idle timer thread; `conn` runs the reader and writer
//! threads of one client; `hub` is the client registry, event fan-out with the global `seq` and the idle load;
//! `clock` is the daemon clock (real or virtual); `client` is the CLI side of `core status|stop|restart`.
//! Platform syscalls (socket types, `SO_PEERCRED`, boot facts, SIGTERM) live in `platform`.

pub mod client;
pub mod clock;
mod conn;
pub mod daemon;
mod hub;
mod platform;
pub mod server;
