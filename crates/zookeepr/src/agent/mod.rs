//! Agents (M3): the harness table, launch plans, per-environment probes and prompt delivery.

pub mod harness;
pub mod hooks;
pub mod launch;
pub mod options;
mod own_sys;
pub mod probe;
pub mod prompt;
pub mod relaunch;
pub mod relaunch_sys;
pub mod report;
pub mod report_sys;
pub mod rows;
#[cfg(test)]
pub(crate) mod scratch;
pub mod setup;
pub mod sys;
pub mod typed;
pub mod update;
pub mod wait;
