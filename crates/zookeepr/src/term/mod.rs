//! Terminal sessions in the daemon: PTY + VT, reader/writer threads, input admission (M1.T7), VT reports as
//! coalesced events (M1.T8) and the spawn plan: default shell and terminal env (M1.T11).

pub mod coalesce;
pub mod queue;
#[cfg(target_os = "linux")]
pub mod session;
pub mod spawn;

#[cfg(target_os = "linux")]
pub use session::{Clock, Mark, Session, Sink, SystemClock, VtEvent};
