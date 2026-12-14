//! Rendering only: views that paint view-model state (GPUI 0.3.0, D25).
//!
//! Boundary: no deciding logic here; excluded from mutation testing and covered by the UI pixel tests (D18a).

pub mod actions;
pub mod close_confirm;
pub mod env_chooser;
#[cfg(feature = "ui-test")]
pub mod fixture;
pub mod fonts;
pub mod grid_paint;
pub mod palette;
pub mod panel;
pub mod projects;
pub mod rail;
pub mod root;
pub mod sprites;
pub mod tabs;
pub mod terminal_view;
pub mod test_ids;
pub mod text_input;
pub mod theme;
pub mod titlebar;
pub mod tray;
pub mod window;
