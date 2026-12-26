//! Daemon lifecycle: `core serve`, core.lock, start classification, idle exit (M1.D6+).
//!
//! Deciding code only (mutation scope): the IO shells live in `ipc` (socket server, client threads) and call in.
//! - `info`: the daemon's self-description (`welcome`, `refused`, `core.status`).
//! - `dispatch`: per-connection handshake state, the stream-0 method table and request decisions.
//! - `queue`: the per-client outbound queue and its 8 MiB cap.
//! - `boot`: boot identity parsing for the `reboot` start class.
//! - `ending`: what the end of the computer or the login explains: a lost holder, a program Windows ended.
//! - `startup`: start classification, the crash window, record reconcile and the start order.
//! - `idle`: idle-exit accounting (roles, load, the 60 s deadline).
//! - `timer`: the timer thread's deadline set and loop.
//! - `lifecycle`: shutdown kinds, final record states and the drain order.
//! - `restart`: the admission gate and the atomic `restart_if_idle` decision (D11).
//! - `settings`: the app's `core.settings` / `display.set` pushes and their `core.json` keys.
//! - `app`: app routing (`app.view`, `app.activate`, `focus_requested`).
//! - `keeper`: the WSL keeper's launch schedule and argv, and the persistence the daemon reports.
//! - `linger`: what of the instance leaves a login's session on `core.linger`, and its answer.
//! - `ops`: long operations (op ids, pending/done state, results kept 10 min).
//! - `holder`, `holder_lane`, `holder_proto`: the PTY holder's rules (tail, drain, versions, replay, handover), each
//!   terminal's way to the controller, and its wire.
//! - `list_order`: list replies in the order of the events.

pub mod app;
pub mod boot;
pub mod dispatch;
pub mod ending;
pub mod fs_complete;
pub mod holder;
pub mod holder_lane;
pub mod holder_proto;
pub mod idle;
pub mod info;
pub mod keeper;
pub mod lifecycle;
pub mod linger;
pub mod list_order;
pub mod ops;
pub mod queue;
pub mod restart;
pub mod settings;
pub mod startup;
pub mod timer;
