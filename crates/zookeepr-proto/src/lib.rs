//! Shared protocol: frame codec over byte slices and the message, record and id types used by CLI, daemon and app.
//!
//! Boundary: pure types and codec, no I/O dependencies and no optional I/O feature (D14). Must not depend on
//! `ghostty-vt-sys`, `zookeepr-vt` or any network crate.
