//! The user's unfinished line and `terminal wait` (AC-CLI-56, AC-CLI-57): in every shell with shell integration that is
//! installed, and in the composers of the agents.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

mod agents;
mod lines;
mod rig;
mod shells;
mod table;
