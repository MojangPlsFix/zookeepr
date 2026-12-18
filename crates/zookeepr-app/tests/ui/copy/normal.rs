//! COPY normal state is unmarked (AC-COPY-12).

use super::*;

use crate::harness::{fake_core::try_real_id, ui_dir};

#[test]
fn ac_copy_12_normal_state_is_unmarked() {
    case(
        "ac_copy_12_normal_state_is_unmarked",
        Some("AC-COPY-12"),
        "c3-main",
        "text",
        || {
            let shot = Scenario::new("c3-main").render();
            let base = std::fs::read_to_string(ui_dir().join("fixtures/base-c3.toml")).expect("base-c3");
            let base: toml::Table = toml::from_str(&base).expect("base-c3 toml");
            let rows = |key: &str| base[key].as_array().cloned().unwrap_or_default();
            let mut bad = Vec::new();
            // Clean worktrees: no git counters, no "clean".
            let mut clean = 0;
            for w in rows("worktree") {
                let git = w.get("git");
                let n = |k: &str| git.and_then(|g| g.get(k)).and_then(|v| v.as_integer()).unwrap_or(0);
                let dirty = git
                    .and_then(|g| g.get("dirty"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let id = w["id"].as_str().unwrap_or_default();
                // Worktrees of other environments are not in this core.
                let Some(real) = try_real_id("base-c3", id) else {
                    continue;
                };
                let shown = shot.has_id(&format!("panel.tree.row:{real}"));
                if dirty || n("ahead") != 0 || n("behind") != 0 || !shown {
                    continue;
                }
                clean += 1;
                let git_id = format!("panel.tree.row.git:{real}");
                if shot.has_id(&git_id) {
                    bad.push(format!("clean worktree {id} paints {git_id}"));
                }
            }
            assert!(clean > 0, "c3-main shows no clean worktree");
            // Groups: only their lead, chevron, icon and name.
            for g in rows("group") {
                let Some(key) = try_real_id("base-c3", g["id"].as_str().unwrap_or_default()) else {
                    continue;
                };
                for b in shot
                    .ids
                    .iter()
                    .filter(|b| b.visible && b.id.ends_with(&format!(":{key}")))
                {
                    let part = b.id.split(':').next().unwrap_or_default();
                    if ![
                        "panel.tree.row",
                        "panel.tree.row.lead",
                        "panel.tree.row.chevron",
                        "panel.tree.row.icon",
                        "panel.tree.row.name",
                    ]
                    .contains(&part)
                    {
                        bad.push(format!("group {key} paints {}", b.id));
                    }
                }
            }
            // Idle shell tabs: their title only, no status glyph.
            for t in rows("tab") {
                let id = t["id"].as_str().unwrap_or_default();
                let idle_shell = t.get("kind").and_then(|k| k.as_str()) == Some("shell") && t.get("status").is_none();
                let Some(real) = try_real_id("base-c3", id) else {
                    continue;
                };
                if idle_shell && shot.has_id(&format!("tabs.tab.glyph:{real}")) {
                    bad.push(format!("idle shell tab {id} paints a status glyph"));
                }
            }
            // And no status word anywhere.
            for line in shot.text().flow() {
                for word in ["clean", "idle", "ok", "OK", "normal", "synced", "up to date"] {
                    if has_phrase(&line, word) {
                        bad.push(format!("{line:?} writes out {word:?}"));
                    }
                }
            }
            assert!(bad.is_empty(), "marked normal state (AC-COPY-12): {bad:#?}");
        },
    );
}
