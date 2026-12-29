//! Steps of the mouse-and-overlay journeys (E2E-31): the confirmation dialog, the palette and the Edit modal
//! driven by real hit-tested clicks (`AppDriver::click_shown`), a click on an overlay's scrim beside its box, a
//! tree row's `⋯` menu, a shell with a program in front, and the I9 check that every button of an open dialog or
//! modal lies inside the window even when it is clipped (the per-step check sees only drawn ones).

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::{AppDriver, shown};
use zookeepr_testkit::{Instance, PATIENCE, procs, wait_for};

use crate::app_steps::shell_exe;
use crate::env_steps::live_shell;
use crate::git_steps::{ok, results, until};

/// The rect `(x, y, w, h)` of the first record of `id` in the drawn frame of `state`, drawn or clipped.
fn rect(state: &Value, id: &str) -> Option<(f64, f64, f64, f64)> {
    let r = state["ids"].as_array()?.iter().find(|r| r["id"] == id)?;
    let n = |k: &str| r[k].as_f64();
    Some((n("x")?, n("y")?, n("w")?, n("h")?))
}

/// I9 for the open dialog or modal: it has buttons, and each one (`<overlay>.btn:*`), drawn or clipped by the
/// window, lies wholly inside the window, so a click can reach it.
#[track_caller]
pub fn buttons_reachable(state: &Value, overlay: &str) {
    let size = &state["window"]["size"];
    let (w, h) = (size[0].as_f64().unwrap_or(0.0), size[1].as_f64().unwrap_or(0.0));
    let prefix = format!("{overlay}.btn:");
    let buttons: Vec<&Value> = state["ids"]
        .as_array()
        .map(|ids| {
            ids.iter()
                .filter(|r| r["id"].as_str().is_some_and(|i| i.starts_with(&prefix)))
                .collect()
        })
        .unwrap_or_default();
    assert!(!buttons.is_empty(), "the open {overlay} draws no button: {state:#}");
    for b in buttons {
        let n = |k: &str| b[k].as_f64().unwrap_or(f64::NAN);
        let (x, y, bw, bh) = (n("x"), n("y"), n("w"), n("h"));
        assert!(
            b["visible"] == true && x >= 0.0 && y >= 0.0 && x + bw <= w && y + bh <= h && bw > 0.0 && bh > 0.0,
            "I9: {} at ({x}, {y}, {bw}×{bh}) is not inside the {w}×{h} window",
            b["id"]
        );
    }
}

/// Whether the drawn frame of `state` has a button of `overlay`.
fn draws_buttons(state: &Value, overlay: &str) -> bool {
    let prefix = format!("{overlay}.btn:");
    state["ids"].as_array().is_some_and(|ids| {
        ids.iter()
            .any(|r| r["id"].as_str().is_some_and(|i| i.starts_with(&prefix)))
    })
}

/// Waits for the confirmation dialog titled `title` in a drawn frame; checks its buttons are reachable (I9);
/// returns the state.
#[track_caller]
pub fn dialog(app: &mut AppDriver, title: &str) -> Value {
    app.wait(json!({"path": "$.dialog.title", "eq": title}));
    let state = until(app, &format!("the dialog {title:?} drawn"), |state| {
        (state["dialog"]["title"] == title && draws_buttons(state, "dialog")).then(|| state.clone())
    });
    buttons_reachable(&state, "dialog");
    state
}

/// Clicks dialog button `button` (`cancel`, `alternate`, `action`) and waits until the dialog is gone (I9: the
/// click resolves it).
#[track_caller]
pub fn press(app: &mut AppDriver, button: &str) {
    app.click_shown(&format!("dialog.btn:{button}"));
    app.wait(json!({"path": "$.dialog", "exists": false}));
}

/// Whether the drawn frame of `state` shows the Edit modal.
pub fn modal_open(state: &Value) -> bool {
    shown(state, "modal")
}

/// Waits until the Edit modal shows; checks its buttons are reachable (I9).
#[track_caller]
pub fn modal(app: &mut AppDriver) {
    let state = until(app, "the Edit modal", |state| {
        (modal_open(state) && draws_buttons(state, "modal")).then(|| state.clone())
    });
    buttons_reachable(&state, "modal");
}

/// Waits until no dialog, menu, palette or Edit modal is open; returns that state.
#[track_caller]
pub fn no_overlay(app: &mut AppDriver) -> Value {
    until(app, "no dialog, menu, palette or Edit modal", |state| {
        let closed = ["dialog", "menu", "palette"].iter().all(|of| state[of].is_null());
        (closed && !modal_open(state)).then(|| state.clone())
    })
}

/// Whether `overlay` is open in `state`.
fn is_open(state: &Value, overlay: &str) -> bool {
    match overlay {
        "modal" => modal_open(state),
        _ => !state[overlay].is_null(),
    }
}

/// A click on the scrim of the open `overlay`: at the centre of a rail button, tree row or tab that lies wholly
/// beside the overlay's box (the scrim covers it and takes the click); waits until the overlay is gone. Returns
/// the id under the scrim that was clicked through.
#[track_caller]
pub fn click_scrim(app: &mut AppDriver, overlay: &str) -> String {
    let state = until(app, &format!("the {overlay} drawn"), |state| {
        (is_open(state, overlay) && rect(state, overlay).is_some()).then(|| state.clone())
    });
    let (bx, by, bw, bh) = rect(&state, overlay).expect("the overlay's box");
    let beside = |r: &Value| {
        let n = |k: &str| r[k].as_f64().unwrap_or(f64::NAN);
        let (x, y, w, h) = (n("x"), n("y"), n("w"), n("h"));
        w > 0.0 && h > 0.0 && (x + w <= bx || x >= bx + bw || y + h <= by || y >= by + bh)
    };
    let target = state["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["visible"] == true && beside(r))
        .filter_map(|r| r["id"].as_str())
        .find(|id| {
            ["rail.env:", "panel.tree.row:", "tabs.tab:"]
                .iter()
                .any(|p| id.starts_with(p) && !id[p.len()..].contains('.'))
        })
        .unwrap_or_else(|| panic!("nothing under the {overlay}'s scrim beside its box: {state:#}"))
        .to_owned();
    app.click(&target);
    until(app, &format!("the {overlay} closed by its scrim"), |state| {
        (!is_open(state, overlay)).then_some(())
    });
    target
}

/// Opens the `⋯` menu of tree row `row` (a project or worktree id) by mouse: hover, then a click on its `⋯`.
#[track_caller]
pub fn row_menu(app: &mut AppDriver, row: &str) {
    app.hover(&format!("panel.tree.row:{row}"));
    app.click_shown(&format!("panel.tree.row.actions.more:{row}"));
    app.wait(json!({"path": "$.menu", "exists": true}));
}

/// Clicks the row `key` of the open menu or palette once it is listed and drawn.
#[track_caller]
pub fn click_row(app: &mut AppDriver, key: &str) {
    let of = until(app, &format!("the row {key}"), |state| {
        let listed = results(state).iter().any(|row| row == key);
        listed.then_some(if state["menu"].is_null() { "palette" } else { "menu" })
    });
    app.click_shown(&format!("{of}.row:{key}"));
}

/// The ids of `inst`'s terminals (`terminal list`).
pub fn terminals(inst: &Instance) -> Vec<String> {
    ok(inst, &["terminal", "list"])
        .as_array()
        .map(|ts| ts.iter().filter_map(|t| t["id"].as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// Waits until `inst` lists terminal `tab` running (also across a daemon restart that resumes it).
#[track_caller]
pub fn listed_running(inst: &Instance, tab: &str) {
    wait_for(&format!("{tab} running"), PATIENCE, || {
        ok(inst, &["terminal", "list"])
            .as_array()?
            .iter()
            .any(|t| t["id"] == tab && t["running"] == true)
            .then_some(())
    });
}

/// A new shell tab in the selected worktree, checked live, then running `zk-test-block` in front (closing or
/// hiding it asks first: `Close a running program?`); returns its terminal id once the core reports the program.
#[track_caller]
pub fn running_child(app: &mut AppDriver, inst: &Instance) -> String {
    let tab = live_shell(app);
    app.type_text(&format!("{}\n", shell_exe(inst, "zk-test-block")));
    wait_for("zk-test-block in front", PATIENCE, || {
        ok(inst, &["terminal", "list"])
            .as_array()?
            .iter()
            .any(|t| t["id"] == tab.as_str() && t["foreground"].as_str().is_some_and(|f| f.contains("zk-test-block")))
            .then_some(())
    });
    tab
}

/// A fake `claude` spawned through `inst`'s CLI in the checkout `cwd`, reporting `state` (`working`, `blocked`)
/// once the core shows it so; returns its terminal id and process `(pid, start time)`.
#[track_caller]
pub fn agent_in(inst: &Instance, cwd: &str, state: &str) -> (String, (u32, u64)) {
    let spawned = ok(inst, &["agent", "spawn", "claude", "--cwd", cwd]);
    let tab = spawned["terminal"]["id"].as_str().expect("terminal id").to_owned();
    let process = agent_process(inst, &tab);
    inst.fake()
        .ctl(u64::from(process.0))
        .send(&format!("emit 7501 state={state} msg=\"Building\""));
    wait_for(&format!("the agent {state}"), PATIENCE, || {
        ok(inst, &["terminal", "list"])
            .as_array()?
            .iter()
            .any(|t| t["id"] == tab.as_str() && t["status"]["word"] == state)
            .then_some(())
    });
    (tab, process)
}

/// The fake harness process of terminal `tab`: `(pid, start time)`.
#[track_caller]
pub fn agent_process(inst: &Instance, tab: &str) -> (u32, u64) {
    let launch = wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == tab)
    });
    let pid = u32::try_from(launch["pid"].as_u64().expect("pid")).expect("pid fits");
    (pid, procs::start_time(pid).expect("the fake agent runs"))
}

/// The live `zk-test-block` processes of `inst`.
pub fn blockers(inst: &Instance) -> usize {
    procs::scan(inst.base(), false)
        .iter()
        .filter(|p| p.cmdline.contains("zk-test-block") && procs::alive(p.pid, p.stat.start))
        .count()
}
