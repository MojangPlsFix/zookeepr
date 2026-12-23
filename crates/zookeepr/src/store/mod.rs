//! Atomic, versioned JSON state files (M1.D3, D53).
//!
//! Deciding code is pure and separate from syscalls. What the app's store shares lives in `zookeepr_proto`:
//! `statefile` (versions, migration ladder, the load decision table, the names beside a file) and `atomic` (the
//! Windows rename retry). `debounce` schedules cosmetic writes over an injected clock. `publish`, `load` and
//! `writer` sequence those decisions over the `Fs` trait in `io`; `sys` holds the real syscalls.

mod debounce;
mod io;
mod load;
mod publish;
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
pub(crate) use sys::rename_over;
pub use sys::{RealFs, SystemClock};
pub use writer::{Due, Writer};
pub use zookeepr_proto::statefile::{
    Kind, Migration, Parsed, Plan, Schema, bak_path, decide, has_envelope, migrate, parse, parse_unversioned,
    quarantine_name, tmp_path, to_bytes, version_of,
};

// The shared decisions under the names the fault-point suites import them by.
#[cfg(test)]
use zookeepr_proto::statefile as recover;
#[cfg(test)]
use zookeepr_proto::statefile as schema;
