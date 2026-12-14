//! Library half of `zookeepr-app`, shared by the binary and the UI test harness (`tests/ui`).
//!
//! Boundary: never depends on the `zookeepr` crate (D14). `vm/` holds gpui-free view models (mutation scope);
//! `ui/` holds rendering only.

pub mod dozen;
pub mod ui;
pub mod vm;
