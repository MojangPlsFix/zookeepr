//! The UI test harness of `docs/ui/TEST-PLAN.md` §2: scenarios, the headless renderer, element ids, and the
//! probe/scan/layout/golden/a11y/perf/report methods of §3.

pub mod a11y;
pub mod contrast;
pub mod fonts;
pub mod golden;
pub mod ids;
pub mod input;
pub mod logger;
pub mod perf;
pub mod probe;
pub mod render;
pub mod report;
pub mod scan;
pub mod scenario;
pub mod scenes;
pub mod spec;

use std::path::PathBuf;

pub use render::Backend;
pub use report::case;
pub use scenario::Scenario;
pub use spec::Spec;

/// The repository root (two levels above this crate).
pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The cargo target directory of this build (`CARGO_TARGET_TMPDIR` is `<target>/tmp`).
pub fn target_dir() -> PathBuf {
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    tmp.parent().map(PathBuf::from).unwrap_or(tmp)
}

/// `tests/ui/` of this crate.
pub fn ui_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/ui")
}

/// Golden platform directory name (TEST-PLAN §2.1 `golden/<platform>/`).
pub fn platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// A `ZOOKEEPR_TEST_UI_*` variable, unset or empty as `None`.
pub fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}
