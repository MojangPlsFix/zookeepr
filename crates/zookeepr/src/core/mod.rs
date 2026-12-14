//! Daemon lifecycle: `core serve`, core.lock, start classification, idle exit (M1.D6+).
//!
//! Deciding code only (mutation scope): the IO shells live in `ipc` (socket server, client threads) and call in.
//! - `info`: the daemon's self-description (`welcome`, `refused`, `core.status`).
//! - `dispatch`: per-connection handshake state, the stream-0 method table and request decisions.
//! - `queue`: the per-client outbound queue and its 8 MiB cap.

pub mod dispatch;
pub mod info;
pub mod queue;
