//! The files zookeepr puts into a harness's own folders for it to run. The omp and Pi extension (D41, User decisions
//! 2026-12-19; like Herdr's `herdr-omp-agent-state.ts`): a file in the harness's extension dir that reports the session
//! file and id at `session_start` (and omp's `session_switch`, and each `agent_start`) by running `zookeepr agent
//! report-session <harness> --path … --id …` from the terminal's `ZOOKEEPR_BIN_DIR`. The plugin of [`super::plugin`]
//! reports the id the same way. Ours is recognised by its marker line; it is rewritten only when it differs. Pure.

use super::super::harness::{Harness, Hook};

/// The extension's file name in the harness's extension dir.
pub const FILE: &str = "zookeepr-session.ts";
/// Bumped whenever the asset changes in a way a reader of an installed copy should notice.
pub const VERSION: u32 = 1;
const EXTENSION: &str = include_str!("../../../assets/hooks/zookeepr-session.ts");
const TUI_PLUGIN: &str = include_str!("../../../assets/hooks/zookeepr-session.tui.js");

/// The text of `harness`'s extension or plugin.
pub fn text(harness: Harness) -> String {
    match harness.spec().hook {
        Some((Hook::TuiPlugin, _)) => TUI_PLUGIN,
        _ => EXTENSION,
    }
    .replace("@HARNESS@", harness.key())
    .replace("@VERSION@", &VERSION.to_string())
}

/// Whether `text` is a zookeepr extension or plugin (any harness, any version): its header says so.
pub fn is_ours(text: &str) -> bool {
    text.starts_with("// installed by zookeepr")
        && text
            .lines()
            .take(8)
            .any(|line| line.starts_with("// ZOOKEEPR_INTEGRATION="))
}

/// Whether `text` is ours for `harness`.
pub fn is_of(text: &str, harness: Harness) -> bool {
    let marker = format!("// ZOOKEEPR_INTEGRATION={}", harness.key());
    is_ours(text) && text.lines().take(8).any(|line| line == marker)
}

#[cfg(test)]
#[path = "ext_run_tests.rs"]
mod run_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_harness_gets_its_own_copy() {
        let omp = text(Harness::Omp);
        assert!(omp.contains("const HARNESS = \"omp\";"));
        assert!(omp.contains("// ZOOKEEPR_INTEGRATION=omp\n// ZOOKEEPR_INTEGRATION_VERSION=1\n"));
        assert!(!omp.contains("@HARNESS@") && !omp.contains("@VERSION@"));
        assert!(text(Harness::Pi).contains("const HARNESS = \"pi\";"));
        assert!(is_ours(&omp));
        assert!(!is_ours("export default function (pi) {}\n// ZOOKEEPR_INTEGRATION=x"));
        assert!(!is_ours(""));
    }

    #[test]
    fn it_reports_through_the_terminals_own_zookeepr() {
        let pi = text(Harness::Pi);
        for needle in [
            "env.ZOOKEEPR_TERMINAL_ID && !!env.ZOOKEEPR_SOCKET && !!env.ZOOKEEPR_BIN_DIR",
            "[\"agent\", \"report-session\", HARNESS]",
            "pi.on(\"session_start\"",
            "\"--path\", file",
            "\"--id\", id",
        ] {
            assert!(pi.contains(needle), "{needle}");
        }
    }
}
