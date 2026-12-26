//! Rendering only: views that paint view-model state (GPUI 0.3.0, D25).
//!
//! Boundary: no deciding logic here; excluded from mutation testing and covered by the UI pixel tests (D18a).

pub mod about;
pub mod actions;
pub mod agents;
pub mod ask_dialog;
pub mod clock;
pub mod close_confirm;
pub mod config_watch;
pub mod edit_modal;
pub mod env_chooser;
pub mod errors;
pub mod file_manager;
#[cfg(feature = "ui-test")]
pub mod fixture;
pub mod fonts;
pub mod grid_paint;
pub mod icon_picker;
pub mod icons;
pub mod motion;
pub mod palette;
pub mod panel;
pub mod panel_filter;
pub mod panel_search;
pub mod picture;
pub mod press;
pub mod projects;
pub mod rail;
pub mod root;
pub mod scrollbar;
pub mod server_dialog;
pub mod settings;
pub mod skills;
pub mod smoke;
pub mod sprites;
pub mod status;
pub mod tabs;
pub mod terminal_view;
pub mod test_ids;
pub mod text_input;
pub mod theme;
pub mod titlebar;
pub mod tray;
pub mod update_card;
pub mod usage_popover;
pub mod window;
