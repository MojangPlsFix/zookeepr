//! The user's unfinished line and `terminal wait` (AC-CLI-56, AC-CLI-57): in every shell with shell integration that is
//! installed, and in the composers of the agents.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod agents;
#[cfg(target_os = "linux")]
mod ended;
#[cfg(target_os = "linux")]
mod lines;
mod random;
mod rig;
#[cfg(target_os = "linux")]
mod shells;
#[cfg(target_os = "linux")]
mod table;
#[cfg(target_os = "linux")]
mod unix;
#[cfg(windows)]
mod windows;
