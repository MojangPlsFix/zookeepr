//! Library half of `zookeepr-app`, shared by the binary and the UI test harness (`tests/ui`).
//!
//! Boundary: never depends on the `zookeepr` crate (D14). `vm/` holds gpui-free view models and `conn/` the
//! gpui-free client engine (both in the mutation scope); `ui/` holds rendering only. `ui/` and the OS integrations
//! sit behind the default `gui` feature, so the rest builds, tests and mutation-tests without GPUI
//! (`--no-default-features`).
//!
//! Nothing here prints: an app started from the Start menu has no output to read, so every problem goes to the log
//! (`tracing`), from where an error is also kept and listed (AC-ERR-01). An exception says why with `#[expect]`.
#![warn(clippy::print_stderr, clippy::print_stdout)]

#[cfg(feature = "gui")]
pub mod apart;
pub mod applog;
pub mod conn;
#[cfg(feature = "gui")]
pub mod diagram;
#[cfg(feature = "gui")]
pub mod display_sys;
pub mod dozen;
#[cfg(feature = "test-hooks")]
pub mod e2e_control;
pub mod editor_plan;
pub mod errors;
pub mod font_files;
pub mod icons;
#[cfg(feature = "gui")]
pub mod motion_sys;
#[cfg(feature = "gui")]
pub mod notify_sys;
#[cfg(feature = "gui")]
pub mod open_path;
pub mod open_plan;
pub mod os_name;
#[cfg(feature = "gui")]
pub mod pdf;
#[cfg(feature = "gui")]
pub mod pdf_sys;
pub mod raster;
pub mod reveal_plan;
pub mod run_sys;
pub mod signal;
#[cfg(feature = "gui")]
pub mod sound_sys;
pub mod ssh_deploy;
mod ssh_errand;
pub mod ssh_hosts;
pub mod ssh_remove;
#[cfg(feature = "gui")]
pub mod svg;
#[cfg(feature = "gui")]
pub mod svg_sys;
#[cfg(feature = "gui")]
pub mod tray_sys;
#[cfg(feature = "gui")]
pub mod ui;
pub mod update_sys;
pub mod vm;
#[cfg(all(feature = "gui", target_os = "linux"))]
pub mod wake_sys;
#[cfg(feature = "gui")]
pub mod watch_sys;
#[cfg(windows)]
pub mod win_job;
pub mod windows_setup;
pub mod wsl;
pub mod wsl_deploy;
