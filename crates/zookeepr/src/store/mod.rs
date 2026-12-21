//! Atomic, versioned JSON state files (M1.D3, D53).
//!
//! Deciding code is pure and separate from syscalls:
//! `schema` (version + migration ladder), `recover` (the load decision table, quarantine naming) and `debounce`
//! (cosmetic-write scheduling over an injected clock); the Windows rename retry is `zookeepr_proto::atomic`, shared
//! with the app. `publish`, `load` and `writer` sequence those decisions over the `Fs` trait in `io`; `sys` holds
//! the real syscalls.

mod debounce;
mod io;
mod load;
mod publish;
mod recover;
mod schema;
mod sys;
mod writer;

#[cfg(test)]
pub(crate) mod memfs;
#[cfg(test)]
mod tests;

pub use debounce::{DEBOUNCE_MS, Debouncer};
pub use io::{Clock, Env, FaultPoint, Fs};
pub use load::{LoadError, LoadReport, Loaded, Source, load, quarantine};
pub use publish::{PublishError, Stage, publish};
pub use recover::{Plan, bak_path, decide, quarantine_name, tmp_path};
pub use schema::{Kind, Migration, Parsed, Schema, has_envelope, migrate, parse, to_bytes, version_of};
pub(crate) use sys::rename_over;
pub use sys::{RealFs, SystemClock};
pub use writer::Writer;
