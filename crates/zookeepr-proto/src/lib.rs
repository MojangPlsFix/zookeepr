//! Shared protocol: frame codec over byte slices and the message, record and id types used by CLI, daemon and app.
//!
//! Boundary: pure types and codec, no I/O dependencies and no optional I/O feature (D14). Must not depend on
//! `ghostty-vt-sys`, `zookeepr-vt` or any network crate.

pub mod agent;
pub mod app_ask;
pub mod atomic;
pub mod base64;
pub mod clone;
pub mod closed;
pub mod error;
pub mod errors;
pub mod files;
pub mod fit;
pub mod frame;
pub mod handshake;
pub mod ids;
pub mod json;
pub mod layout;
pub mod linger;
pub mod mgmt;
pub mod model;
pub mod msg;
pub mod notes;
pub mod notify;
pub mod picture;
pub mod quote;
pub mod release;
pub mod repo_address;
pub mod settings;
pub mod setup;
pub mod since;
pub mod skill;
pub mod slug;
pub mod ssh_ask;
pub mod statefile;
pub mod terminal;
pub mod text;
pub mod unknown;
pub mod update;
pub mod usage;
pub mod variables;
pub mod workspace;
pub mod worktree;
