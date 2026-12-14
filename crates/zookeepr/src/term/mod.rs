//! Terminal sessions in the daemon: PTY + VT, reader/writer threads, input admission (M1.T7).

pub mod queue;
#[cfg(target_os = "linux")]
pub mod session;

#[cfg(target_os = "linux")]
pub use session::{Session, Sink};
