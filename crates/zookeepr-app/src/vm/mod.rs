//! View models: tree order, tab strip, attention queue, palette ranking, usage text.
//!
//! Boundary: no `gpui` import (checked); in mutation scope (D18a).

pub mod a11y;
pub mod agents;
pub mod attach_plan;
pub mod attention;
pub mod autostart;
pub mod boot;
pub mod close;
pub mod config;
pub mod conn_state;
pub mod deploy;
pub mod dev_mark;
pub mod distro_list;
pub mod drvfs;
#[cfg(any(test, feature = "test-hooks"))]
pub mod e2e_control;
pub mod edit;
pub mod env_chooser;
pub mod env_snapshot;
pub mod filter;
pub mod frame_rate;
pub mod grid_ops;
pub mod groups;
pub mod harness_versions;
pub mod input_hold;
pub mod jump;
pub mod keymap;
pub mod metrics;
pub mod motion;
pub mod new_worktree;
pub mod palette;
pub mod panel;
pub mod paste;
pub mod projects;
pub mod rail;
pub mod remove;
pub mod resume;
pub mod scrollbar;
pub mod search;
pub mod sections;
pub mod session;
pub mod skills;
pub mod status;
pub mod status_pace;
pub mod tabs;
pub mod terminal_input;
pub mod text_edit;
pub mod toast;
pub mod tray;
pub mod tree;
pub mod ui_state;
pub mod upgrade;
pub mod usage;
pub mod wsl_id;
pub mod zoom_indicator;
