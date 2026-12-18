//! Library half of `zookeepr-app`, shared by the binary and the UI test harness (`tests/ui`).
//!
//! Boundary: never depends on the `zookeepr` crate (D14). `vm/` holds gpui-free view models (mutation scope);
//! `ui/` holds rendering only and is the one module behind the default `gui` feature, so `vm/`, `wsl` and
//! `font_files` build, test and mutation-test without GPUI (`--no-default-features`).

pub mod applog;
#[cfg(feature = "gui")]
pub mod conn;
pub mod dozen;
#[cfg(feature = "test-hooks")]
pub mod e2e_control;
pub mod font_files;
pub mod icons;
#[cfg(feature = "gui")]
pub mod motion_sys;
#[cfg(feature = "gui")]
pub mod notify_sys;
pub mod open_path;
pub mod reveal_plan;
#[cfg(feature = "gui")]
pub mod tray_sys;
#[cfg(feature = "gui")]
pub mod ui;
pub mod vm;
#[cfg(windows)]
pub mod win_job;
pub mod wsl;
pub mod wsl_deploy;
