//! Socket server, client connections, stream-0 dispatch, event fan-out (M1.D6, M1.D5).
//!
//! The thin IO shell around `core`: `server` owns `core.lock`, the bind and the accept thread; `conn` runs the
//! reader and writer threads of one client; `hub` is the client registry and event fan-out with the global
//! `seq`. Platform syscalls (socket types, `SO_PEERCRED`) live in `platform`.

mod conn;
mod hub;
mod platform;
pub mod server;
