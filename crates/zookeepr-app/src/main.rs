//! `zookeepr-app`: the GUI (D13). Reaches every environment by spawning `zookeepr core connect`.
//!
//! Entry point only: everything else lives in the library (`src/lib.rs`).

fn main() {
    // First statement, before any thread exists (D25a).
    zookeepr_app::dozen::reexec_without_dozen();
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => zookeepr_app::ui::window::run(false),
        // The login launch (M1.U24, AC-PKG-20): tray-only when a tray host exists.
        Some(zookeepr_app::vm::autostart::BACKGROUND_FLAG) => zookeepr_app::ui::window::run(true),
        Some("--version") => println!("zookeepr-app {}", env!("CARGO_PKG_VERSION")),
        // Dev-only UI fixture window (ui/TEST-PLAN.md §10); absent without the `ui-test` feature.
        #[cfg(feature = "ui-test")]
        Some("--fixture") => {
            let Some(scenario) = args.next() else {
                eprintln!("usage: zookeepr-app --fixture <scenario>");
                std::process::exit(2);
            };
            zookeepr_app::ui::fixture::run(scenario);
        }
        Some(other) => {
            eprintln!("zookeepr-app: unknown argument {other:?}; usage: zookeepr-app [--background | --version]");
            std::process::exit(2);
        }
    }
}
