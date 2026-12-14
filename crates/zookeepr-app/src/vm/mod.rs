//! View models: tree order, tab strip, attention queue, palette ranking, usage text.
//!
//! Boundary: no `gpui` import (checked); in mutation scope (D18a).

pub mod attach_plan;
pub mod autostart;
pub mod close;
pub mod config;
pub mod conn_state;
pub mod env_chooser;
pub mod grid_ops;
pub mod keymap;
pub mod metrics;
pub mod palette;
pub mod panel;
pub mod projects;
pub mod rail;
pub mod tabs;
pub mod terminal_input;
pub mod text_edit;
pub mod tray;
pub mod ui_state;
