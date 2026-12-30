//! The files zookeepr puts into a harness's own folders for it to run. The omp and Pi extension (D41, User decisions
//! 2026-12-19; like Herdr's `herdr-omp-agent-state.ts`): a file in the harness's extension dir that reports the session
//! file and id at `session_start` (and omp's `session_switch`, and each `agent_start`) by running `zookeepr agent
//! report-session <harness> --path … --id …` from the terminal's `ZOOKEEPR_BIN_DIR`. The plugin of [`super::plugin`]
//! reports the id the same way. A file of hooks ([`HOOKS_FILE`]) has the commands of [`super::command`] instead.
//! Ours is recognised by its marker line or its command; it is rewritten only when it differs. Pure.

use serde_json::json;

use super::super::harness::{Hook, Mark};
use super::{MARK, TIMEOUT_S, command};
use crate::term::spawn::Os;

/// The extension's file name in the harness's extension dir.
pub const FILE: &str = "zookeepr-session.ts";
/// The folder in Copilot's config dir whose every `*.json` has hooks, and our file there.
pub const HOOKS_DIR: &str = "hooks";
pub const HOOKS_FILE: &str = "zookeepr-session.json";
/// Bumped whenever the asset changes in a way a reader of an installed copy should notice.
pub const VERSION: u32 = 2;
const EXTENSION: &str = include_str!("../../../assets/hooks/zookeepr-session.ts");
const TUI_PLUGIN: &str = include_str!("../../../assets/hooks/zookeepr-session.tui.js");

/// The text of `harness`'s extension or plugin.
pub fn text(harness: &Mark) -> String {
    match harness.hook {
        Some((Hook::HooksFile, _)) => return hooks_file(harness),
        Some((Hook::TuiPlugin, _)) => TUI_PLUGIN,
        _ => EXTENSION,
    }
    .replace("@HARNESS@", harness.key)
    .replace("@VERSION@", &VERSION.to_string())
}

/// The file of hooks: the event by its name in Pascal case, for which Copilot gives the input Claude Code gives. The same on
/// every system, as it picks the entry of the shell it has.
fn hooks_file(harness: &Mark) -> String {
    let handler = json!({
        "type": "command",
        "bash": command(harness, Os::Unix),
        "powershell": command(harness, Os::Windows),
        "timeoutSec": TIMEOUT_S,
    });
    let file = json!({"version": 1, "hooks": {"SessionStart": [handler]}});
    format!("{}\n", serde_json::to_string_pretty(&file).unwrap_or_default())
}

/// Whether `text` is a file of hooks that runs ours.
fn is_hooks_file(text: &str) -> bool {
    text.starts_with('{') && super::is_ours(text)
}

/// Whether `text` is a zookeepr extension, plugin or file of hooks (any harness, any version): its header or command says so.
pub fn is_ours(text: &str) -> bool {
    if is_hooks_file(text) {
        return true;
    }
    text.starts_with("// installed by zookeepr")
        && text
            .lines()
            .take(8)
            .any(|line| line.starts_with("// ZOOKEEPR_INTEGRATION="))
}

/// Whether `text` is ours for `harness`.
pub fn is_of(text: &str, harness: &Mark) -> bool {
    if is_hooks_file(text) {
        return text.contains(&format!("{MARK} {} ", harness.key));
    }
    let marker = format!("// ZOOKEEPR_INTEGRATION={}", harness.key);
    is_ours(text) && text.lines().take(8).any(|line| line == marker)
}

#[cfg(test)]
#[path = "ext_run_tests.rs"]
mod run_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::harness::Harness;

    #[test]
    fn each_harness_gets_its_own_copy() {
        let ours = text(&Harness::Test.mark());
        assert!(ours.contains("const HARNESS = \"zk-test-harness\";"));
        assert!(ours.contains("// ZOOKEEPR_INTEGRATION=zk-test-harness\n// ZOOKEEPR_INTEGRATION_VERSION=2\n"));
        assert!(!ours.contains("@HARNESS@") && !ours.contains("@VERSION@"));
        assert!(is_ours(&ours));
        assert!(!is_ours("export default function (pi) {}\n// ZOOKEEPR_INTEGRATION=x"));
        assert!(!is_ours(""));
    }

    #[test]
    fn it_reports_through_the_terminals_own_zookeepr() {
        let extension = text(&Harness::Test.mark());
        for needle in [
            "env.ZOOKEEPR_TERMINAL_ID && !!env.ZOOKEEPR_SOCKET && !!env.ZOOKEEPR_BIN_DIR",
            "[\"agent\", \"report-session\", HARNESS]",
            "pi.on(\"session_start\"",
            "\"--path\", file",
            "\"--id\", id",
        ] {
            assert!(extension.contains(needle), "{needle}");
        }
    }
}
