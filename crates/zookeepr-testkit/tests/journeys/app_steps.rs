//! Steps the `AppDriver` journeys share (M2.X4): the connected app, a shell tab with its prompt, the `ui-spec.toml`
//! copy the app shows, and the ids of the drawn frame.

use std::path::PathBuf;
use std::time::Instant;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{PATIENCE, POLL};

/// Waits for the selected environment's connection to be welcomed and subscribed.
pub fn connected(app: &mut AppDriver) -> Value {
    app.wait(json!({"path": "$.phase", "eq": "connected"}))
}

/// Opens a tab with the `tab.new` chord and waits until it is the active tab, attached under its terminal id, with
/// its shell prompt painted; returns the terminal id. Tabs the core's snapshot adds meanwhile are not mistaken for
/// it. A tab needs a project: without one, a repository is added first ([`AppDriver::ensure_project`]).
pub fn new_shell_tab(app: &mut AppDriver) -> String {
    app.ensure_project();
    let tab_ids = |state: &Value| -> Vec<String> {
        state["tabs"]
            .as_array()
            .map(|tabs| {
                tabs.iter()
                    .filter_map(|t| t["id"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    // A tab opens in the selected worktree: the journey added a project first (2026-12-14).
    app.wait(serde_json::json!({"path": "$.selected_worktree", "exists": true}));
    let before = tab_ids(&app.query());
    // `tab.new` opens the chooser once an agent program is installed (M3.U7); the shell has its own chord.
    app.keys_for("tab.new_shell");
    let deadline = Instant::now() + PATIENCE;
    loop {
        let state = app.query();
        let active = state["active_tab"].as_str().unwrap_or_default().to_owned();
        let fresh = !active.is_empty() && !active.starts_with("pending:") && !before.contains(&active);
        if fresh && state["input_held"] == false && !state["screen"][0].is_null() {
            return active;
        }
        assert!(Instant::now() < deadline, "no new attached shell tab: {state:#}");
        std::thread::sleep(POLL);
    }
}

/// The testkit helper `name` as a command word of the tab's shell: its absolute path, quoted (`sh`), or the call
/// operator on a quoted path (PowerShell). The shell's own `PATH` does not carry the instance's `fakebin`.
pub fn shell_exe(inst: &zookeepr_testkit::Instance, name: &str) -> String {
    let path = inst.helper(name).to_str().expect("UTF-8 helper path").to_owned();
    if cfg!(windows) {
        format!("& {}", zookeepr_testkit::ps_quote(&path))
    } else {
        zookeepr_testkit::sh_quote(&path)
    }
}

/// The banners of the connection's state: the persistence-degraded banner is the environment's (a host running
/// the test in a kill-on-close job), not the connection's, so it is left out.
pub fn connection_banners(state: &Value) -> Vec<String> {
    state["banners"]
        .as_array()
        .map(|b| {
            b.iter()
                .filter_map(Value::as_str)
                .filter(|b| *b != "degraded")
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Waits until no connection banner (disconnected, reconnect failed, update) shows; returns that state.
pub fn wait_no_connection_banner(app: &mut AppDriver) -> Value {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let state = app.query();
        if connection_banners(&state).is_empty() {
            return state;
        }
        assert!(Instant::now() < deadline, "a connection banner stays: {state:#}");
        std::thread::sleep(POLL);
    }
}

/// `docs/ui/ui-spec.toml [copy] <key>`.
pub fn copy(key: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let text = std::fs::read_to_string(&path).expect("read ui-spec.toml");
    let spec: toml::Table = text.parse().expect("ui-spec.toml parses");
    spec.get("copy")
        .and_then(|c| c.get(key))
        .and_then(toml::Value::as_str)
        .unwrap_or_else(|| panic!("ui-spec.toml [copy] has no {key:?}"))
        .to_owned()
}

/// Whether the drawn frame of `state` shows the `ui_id` `id`.
pub fn shows(state: &Value, id: &str) -> bool {
    state["ids"]
        .as_array()
        .is_some_and(|ids| ids.iter().any(|i| i["id"] == id && i["visible"] == true))
}

/// The `platform_log` entries of `state` equal to `entry`.
pub fn logged(state: &Value, entry: &Value) -> usize {
    state["platform_log"]
        .as_array()
        .map_or(0, |log| log.iter().filter(|e| *e == entry).count())
}
