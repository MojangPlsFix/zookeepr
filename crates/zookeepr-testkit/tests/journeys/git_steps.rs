//! Steps the git journeys share (M2.X1: E2E-01, E2E-07, E2E-08, E2E-09): CLI calls with their result, the app's
//! tree and palette rows, and polling the app's state for a condition its `wait` predicates cannot name.

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::repo::ran;
use zookeepr_testkit::{Instance, PATIENCE};

use crate::app_steps::shows;

/// `zookeepr <args>` (unmanaged), which must succeed; its `result`.
#[track_caller]
pub fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// `zookeepr <args>`, which must fail with `code`; its `error`.
#[track_caller]
pub fn err(inst: &Instance, args: &[&str], code: &str) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_err(code).clone()
}

/// `path` as UTF-8.
pub fn s(path: &Path) -> &str {
    path.to_str().expect("UTF-8 path")
}

/// Queries the app until `check` finds what it wants in the state; panics with the last state after
/// [`PATIENCE`].
#[track_caller]
pub fn until<T>(app: &mut AppDriver, what: &str, mut check: impl FnMut(&Value) -> Option<T>) -> T {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let state = app.query();
        if let Some(found) = check(&state) {
            return found;
        }
        assert!(Instant::now() < deadline, "{what}: last state {state:#}");
        app.idle();
    }
}

/// The app's tree worktree (`{id, branch, path, main}`) on `branch`.
pub fn tree_worktree(state: &Value, branch: &str) -> Option<Value> {
    state["worktrees"]
        .as_array()?
        .iter()
        .find(|w| w["branch"] == branch)
        .cloned()
}

/// Waits until the app's tree lists a worktree on `branch`; returns it.
#[track_caller]
pub fn tree_row(app: &mut AppDriver, branch: &str) -> Value {
    until(app, &format!("a tree row on {branch}"), |state| {
        tree_worktree(state, branch)
    })
}

/// The keys of the rows of the open menu, else of the palette's.
pub fn results(state: &Value) -> Vec<String> {
    let menu = &state["menu"]["rows"];
    let rows = if menu.is_null() {
        &state["palette"]["results"]
    } else {
        menu
    };
    rows.as_array()
        .map(|r| r.iter().filter_map(|k| k.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// The key of the row Enter takes, in the open menu or the palette.
fn marked(state: &Value) -> &Value {
    let menu = &state["menu"]["marked"];
    if menu.is_null() {
        &state["palette"]["selected"]
    } else {
        menu
    }
}

/// Moves the mark of the open menu or palette onto row `key` (with ↑/↓, as a user would) once the row is listed.
#[track_caller]
pub fn select_row(app: &mut AppDriver, key: &str) {
    let (at, from) = until(app, &format!("the row {key}"), |state| {
        let rows = results(state);
        let at = rows.iter().position(|k| k == key)?;
        let from = marked(state)
            .as_str()
            .and_then(|sel| rows.iter().position(|k| k == sel));
        Some((at, from))
    });
    // No selection is the field, above the first row.
    let (at, from) = (at as isize, from.map_or(-1, |f| f as isize));
    let key_name = if at > from { "down" } else { "up" };
    for _ in 0..(at - from).unsigned_abs() {
        app.keys(key_name);
    }
    until(app, &format!("the mark on {key}"), |state| {
        (marked(state) == key).then_some(())
    });
}

/// Selects the worktree `id` by clicking its tree row, once the row is drawn.
#[track_caller]
pub fn select_worktree(app: &mut AppDriver, id: &str) {
    let row = format!("panel.tree.row:{id}");
    until(app, &format!("the tree row {id}"), |state| {
        shows(state, &row).then_some(())
    });
    app.click(&row);
    app.wait(json!({"path": "$.selected_worktree", "eq": id}));
}

/// The `git-shim.log` lines that ran `words`.
pub fn shim_runs(inst: &Instance, words: &[&str]) -> Vec<Value> {
    inst.git_shim_log().into_iter().filter(|l| ran(l, words)).collect()
}

/// The worktree record of `worktree list --project <project>` whose branch is `branch`.
#[track_caller]
pub fn listed(inst: &Instance, project: &str, branch: &str) -> Value {
    ok(inst, &["worktree", "list", "--project", project])
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["branch"] == branch).cloned())
        .unwrap_or_else(|| panic!("{project} lists no worktree on {branch}"))
}

/// The path field of a record.
pub fn path_of(record: &Value) -> PathBuf {
    PathBuf::from(record["path"].as_str().expect("path"))
}

/// The id field of a record.
pub fn id_of(record: &Value) -> String {
    record["id"].as_str().expect("id").to_owned()
}
