//! `zookeepr-app`: the GUI (D13). Reaches every environment by spawning `zookeepr core connect`.
//!
//! Boundary: never depends on the `zookeepr` crate (D14). `vm/` holds gpui-free view models (mutation scope);
//! `ui/` holds rendering only.

mod ui;
mod vm;
mod wsl;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("zookeepr-app {}", env!("CARGO_PKG_VERSION"));
    }
}
