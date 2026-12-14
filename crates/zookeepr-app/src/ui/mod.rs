//! Rendering only: views that paint view-model state (GPUI 0.3.0, D25).
//!
//! Boundary: no deciding logic here; excluded from mutation testing and covered by the UI pixel tests (D18a).

#[cfg(feature = "ui-test")]
pub mod fixture;
pub mod fonts;
pub mod sprites;
pub mod test_ids;
pub mod text_input;
pub mod theme;
