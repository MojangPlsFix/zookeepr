//! Library half of the `zookeepr` crate: daemon, CLI and their modules. `main.rs` is a thin entry point.

pub mod agent;
pub mod changes;
pub mod cli;
pub mod clone;
pub mod core;
pub mod env;
pub mod errors;
pub mod exec;
pub mod files;
pub mod git;
pub mod ipc;
pub mod layout;
pub mod log;
pub mod model;
pub mod notes;
pub mod pty;
pub mod resume;
pub mod serving;
pub mod skill;
pub mod ssh_ask;
pub mod status;
pub mod store;
pub mod term;
pub mod update;
pub mod usage;
pub mod worktree;
