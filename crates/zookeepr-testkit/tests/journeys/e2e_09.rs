//! E2E-09 · Groups, aliases, icons and order survive restarts: a project alias, a curated Nerd Font icon and a
//! swatch through the app's Edit modal, a group from `New group…`, a worktree moved into it with the palette step
//! `Move worktree to group…`, a worktree alias, reordered projects, worktrees and tabs, all
//! without a git write; then `core restart`, a `kill -9` after the debounce and an app relaunch; finally the icon
//! and colour cleared and the group removed.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{GitFixture, Instance, Must, PATIENCE, Repo, TreeDigest, tree_digest, wait_for, zk_journey};

use crate::app_steps::{connected, new_shell_tab, shows};
use crate::git_steps::{id_of, listed, ok, path_of, s, select_worktree, until};

/// The debounced metadata write's window on the virtual clock, plus margin (PLAN §Persistence).
const DEBOUNCE: Duration = Duration::from_millis(600);

/// What the CLI reports: the projects in order and each project's worktrees in order.
fn cli_view(inst: &Instance) -> Value {
    let projects = ok(inst, &["project", "list"]);
    let mut worktrees = serde_json::Map::new();
    for p in projects.as_array().must("projects") {
        let id = id_of(p);
        let rows: Vec<Value> = ok(inst, &["worktree", "list", "--project", &id])
            .as_array()
            .must("worktrees")
            .iter()
            .map(|w| json!({"id": w["id"], "name": w["name"], "branch": w["branch"], "group": w["group"]}))
            .collect();
        worktrees.insert(id, Value::Array(rows));
    }
    let projects: Vec<Value> = projects
        .as_array()
        .must("projects")
        .iter()
        .map(|p| json!({"id": p["id"], "name": p["name"], "alias": p["alias"], "icon": p["icon"], "color": p["color"], "groups": p["groups"]}))
        .collect();
    json!({"projects": projects, "worktrees": worktrees})
}

/// What the app's tree shows: projects and worktrees in order.
fn app_view(app: &mut AppDriver) -> Value {
    let state = app.query();
    json!({"projects": state["projects"], "worktrees": state["worktrees"]})
}

/// The tab order of the worktree at `path` in `workspace.json`.
fn tab_order(inst: &Instance, path: &str) -> Value {
    let ws = inst.workspace_json().must("workspace.json");
    ws["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["worktrees"].as_array().into_iter().flatten())
        .find(|w| w["path"] == path)
        .map(|w| w["tab_order"].clone())
        .unwrap_or(Value::Null)
}

/// Opens Edit action `action` on the current row and waits for the modal's name field.
fn open_modal(app: &mut AppDriver, action: &str) {
    app.action(action);
    until(app, &format!("the {action} modal"), |state| {
        shows(state, "modal.name").then_some(())
    });
}

/// Saves the open modal with its primary button and waits for it to close.
fn save_modal(app: &mut AppDriver) {
    app.click("modal.btn:primary");
    until(app, "the modal closed", |state| {
        (!shows(state, "modal.name")).then_some(())
    });
}

/// Replaces the modal's name field (`len` characters now) with `text`.
fn retype(app: &mut AppDriver, len: usize, text: &str) {
    for _ in 0..len {
        app.keys("backspace");
    }
    app.type_text(text);
}

/// What metadata must never touch: `.git/config`, each worktree's `.git` file, the effective config and the
/// main checkout's `.git`.
fn git_state(repo: &Repo, worktrees: &[PathBuf]) -> (Vec<Vec<u8>>, String, TreeDigest) {
    let mut files = vec![std::fs::read(repo.root.join(".git").join("config")).must(".git/config")];
    files.extend(
        worktrees
            .iter()
            .map(|w| std::fs::read(w.join(".git")).must("a worktree's .git")),
    );
    (files, repo.config_list(), tree_digest(&repo.root.join(".git")))
}

/// Waits until the core serves again and the app is connected to it.
fn reconnected(inst: &Instance, app: &mut AppDriver) {
    ok(inst, &["project", "list"]);
    connected(app);
}

zk_journey! {
    id = "E2E-09", milestone = "M2", platforms = "linux,windows", tier = "fast",
    fn e2e_09_groups_aliases_icons_order_survive(j) {
        let inst = j.instance(|b| b.git_fixture().virtual_clock());
        let clock = inst.clock();
        let repo = Repo::builder(&inst).origin("app", |o| o.commits("main", 2)).clone("app").clone("other").build();
        let app_id = id_of(&ok(&inst, &["project", "add", s(&repo.root)]));
        let other_id = id_of(&ok(&inst, &["project", "add", s(&repo.clones[1])]));
        let mut made = BTreeMap::new();
        for branch in ["feat/a", "feat/b", "feat/c"] {
            let w = ok(&inst, &["worktree", "create", branch, "--project", "app"])["worktree"].clone();
            made.insert(branch, (id_of(&w), path_of(&w)));
        }
        let wt = |b: &str| made[b].clone();
        let paths: Vec<PathBuf> = made.values().map(|(_, p)| p.clone()).collect();
        let git_before = git_state(&repo, &paths);

        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        select_worktree(&mut app, &id_of(&listed(&inst, "app", "main")));
        j.step("edit: a project alias, a curated icon and a swatch from the Edit modal", &[
            "AC-PROJ-11", "AC-PROJ-13",
        ], || {
            open_modal(&mut app, "project.rename");
            retype(&mut app, "app".len(), "My app");
            app.click("modal.icon:owl");
            app.click("modal.color:sage");
            save_modal(&mut app);
            let p = ok(&inst, &["project", "list"])[0].clone();
            assert_eq!(
                (&p["name"], &p["alias"], &p["icon"], &p["color"]),
                (&json!("app"), &json!("My app"), &json!({"nf": "U+F03D2"}), &json!("sage")),
                "{p}"
            );
            assert_eq!(listed(&inst, &app_id, "feat/a")["branch"], "feat/a", "branches stay");
        });
        j.step("edit: a group from New group…, a worktree moved into it", &["AC-PROJ-18", "AC-PROJ-20"], || {
            open_modal(&mut app, "group.create");
            app.type_text("experiments");
            save_modal(&mut app);
            let p = ok(&inst, &["project", "list"])[0].clone();
            let groups = p["groups"].as_array().must("groups");
            assert!(groups.iter().any(|g| g["name"] == "experiments"), "{p}");
            let (a, _) = wt("feat/a");
            select_worktree(&mut app, &a);
            app.action("worktree.move");
            until(&mut app, "the group step", |state| {
                shows(state, "palette.row:group:experiments").then_some(())
            });
            app.keys("enter");
            let row = format!("panel.tree.row:{app_id}/experiments");
            until(&mut app, "the group row", |state| shows(state, &row).then_some(()));
            assert_eq!(listed(&inst, &app_id, "feat/a")["group"], "experiments", "moved by the app");
        });
        j.step("edit: a worktree alias keeps its branch", &["AC-PROJ-23"], || {
            let (b, b_path) = wt("feat/b");
            select_worktree(&mut app, &b);
            open_modal(&mut app, "worktree.rename");
            app.type_text("Login rework");
            save_modal(&mut app);
            let w = listed(&inst, &app_id, "feat/b");
            assert_eq!((&w["name"], &w["branch"]), (&json!("Login rework"), &json!("feat/b")), "{w}");
            assert_eq!(path_of(&w), b_path);
            let state = app.query();
            let row = state["worktrees"].as_array().must("worktrees").iter().find(|r| r["id"] == b.as_str()).must("row").clone();
            assert_eq!(row["branch"], "feat/b", "the branch stays visible");
        });

        let (c, c_path) = wt("feat/c");
        j.step("reorder: projects, worktrees and tabs through the palette's move actions", &[
            "AC-PROJ-27", "AC-PROJ-28", "AC-PERSIST-28",
        ], || {
            select_worktree(&mut app, &id_of(&listed(&inst, &other_id, "main")));
            app.action("project.move_up");
            wait_for("other first", PATIENCE, || {
                (ok(&inst, &["project", "list"])[0]["id"] == other_id.as_str()).then_some(())
            });
            // The tree re-lays out on the core's event; a click before it lands on a row that is moving.
            until(&mut app, "the app's tree lists other first", |state| {
                (state["projects"][0] == other_id.as_str()).then_some(())
            });
            select_worktree(&mut app, &c);
            app.action("worktree.move_up");
            wait_for("feat/c before feat/b", PATIENCE, || {
                let rows = ok(&inst, &["worktree", "list", "--project", &app_id]);
                let branches: Vec<&str> = rows.as_array()?.iter().filter_map(|w| w["branch"].as_str()).collect();
                let at = |b: &str| branches.iter().position(|x| *x == b);
                (branches.first() == Some(&"main") && at("feat/c")? < at("feat/b")?).then_some(())
            });
            let tabs: Vec<String> = (0..3).map(|_| new_shell_tab(&mut app)).collect();
            app.action("tab.move_left");
            app.action("tab.move_left");
            let want = json!([tabs[2], tabs[0], tabs[1]]);
            let state = until(&mut app, "the tabs C, A, B", |state| {
                let ids: Vec<&Value> = state["tabs"].as_array()?.iter().map(|t| &t["id"]).collect();
                (json!(ids) == want).then(|| state.clone())
            });
            assert_eq!(state["active_tab"], tabs[2].as_str());
            // The app tells the core asynchronously; the core's debounce starts when it has the order, so the
            // virtual clock advances only then.
            wait_for("the core's tab order", PATIENCE, || {
                let projects = ok(&inst, &["project", "list"]);
                let order = projects.as_array()?.iter().find(|p| p["id"] == app_id.as_str())?["worktrees"]
                    .as_array()?
                    .iter()
                    .find(|w| w["path"] == s(&c_path))?["tab_order"]
                    .clone();
                (order == want).then_some(())
            });
            clock.advance(DEBOUNCE);
            wait_for("tab_order in workspace.json", PATIENCE, || (tab_order(&inst, s(&c_path)) == want).then_some(()));
        });
        j.step("git untouched: no config, .git file or .git byte changed by any of it", &["AC-PROJ-24"], || {
            let after = git_state(&repo, &paths);
            assert_eq!(git_before.0, after.0, ".git/config and the worktrees' .git files");
            assert_eq!(git_before.1, after.1, "git config --list --show-origin");
            git_before.2.assert_same(&after.2, "the main checkout's .git");
        });

        let before = cli_view(&inst);
        let tree = app_view(&mut app);
        let tabs = tab_order(&inst, s(&c_path));
        let same_tree = |app: &mut AppDriver, what: &str| {
            until(app, what, |state| {
                (json!({"projects": state["projects"], "worktrees": state["worktrees"]}) == tree).then_some(())
            });
        };
        j.step("restart: everything is equal through the CLI and the app's tree", &["AC-PROJ-25", "AC-PERSIST-28"], || {
            ok(&inst, &["core", "restart"]);
            reconnected(&inst, &mut app);
            assert_eq!(cli_view(&inst), before, "after core restart");
            same_tree(&mut app, "the app's tree after the restart");
            assert_eq!(tab_order(&inst, s(&c_path)), tabs);
        });
        j.step("crash: after the debounce a kill -9 loses nothing", &["AC-PROJ-25", "AC-PERSIST-28"], || {
            clock.advance(DEBOUNCE);
            let mut daemon = inst.daemon();
            daemon.kill9();
            daemon.wait_exit(PATIENCE);
            reconnected(&inst, &mut app);
            assert_eq!(cli_view(&inst), before, "after kill -9");
            same_tree(&mut app, "the app's tree after the crash");
            assert_eq!(tab_order(&inst, s(&c_path)), tabs);
        });
        j.step("app relaunch: the selection, the tree and the snapshot cache come back", &["AC-PROJ-25", "AC-PROJ-33"], || {
            let selected = app.query()["selected_worktree"].clone();
            assert!(selected.is_string(), "a worktree is selected");
            // `ui.json` and `envs/native.json` are written on the app's debounce, which runs on its virtual clock.
            app.advance(DEBOUNCE);
            let snapshot = inst.state().join("envs").join("native.json");
            let doc = wait_for("envs/native.json with the edited tree", PATIENCE, || {
                let doc: Value = serde_json::from_str(&std::fs::read_to_string(&snapshot).ok()?).ok()?;
                (doc["projects"][1]["alias"] == "My app").then_some(doc)
            });
            assert_eq!(doc["env"], "native");
            let ids: Vec<&Value> = doc["projects"].as_array().must("projects").iter().map(|p| &p["id"]).collect();
            assert_eq!(ids, [&json!(other_id), &json!(app_id)], "user order");
            let p = &doc["projects"][1];
            assert_eq!((&p["name"], &p["icon"], &p["color"], &p["kind"]), (&json!("app"), &json!({"nf": "U+F03D2"}), &json!("sage"), &json!("git")), "{p}");
            assert!(p["groups"].as_array().is_some_and(|g| g.iter().any(|g| g["name"] == "experiments")), "{p}");
            let rows: Vec<(&Value, &Value)> =
                p["worktrees"].as_array().must("worktrees").iter().map(|w| (&w["branch"], &w["group"])).collect();
            assert_eq!(rows[0].0, "main", "the main checkout first: {rows:?}");
            assert!(rows.contains(&(&json!("feat/a"), &json!("experiments"))), "{rows:?}");
            let text = serde_json::to_string(&doc).must("snapshot text");
            for key in ["\"ahead\"", "\"behind\"", "\"staged\"", "\"unstaged\"", "\"untracked\"", "\"conflicted\""] {
                assert!(!text.contains(key), "no git counts in the snapshot: {key}");
            }
            app.kill();
            app.relaunch();
            connected(&mut app);
            app.wait(json!({"path": "$.selected_worktree", "eq": selected}));
            same_tree(&mut app, "the relaunched app's tree");
        });

        j.step("clear and remove: no icon or colour, the group gone, members unassigned; across a restart", &[
            "AC-PROJ-17", "AC-PROJ-21",
        ], || {
            select_worktree(&mut app, &c);
            open_modal(&mut app, "project.rename");
            app.click("modal.icon:folder");
            app.click("modal.color:none");
            save_modal(&mut app);
            let (a, a_path) = wt("feat/a");
            let a_digest = tree_digest(&a_path);
            select_worktree(&mut app, &a);
            app.action("group.remove");
            let check = |inst: &Instance, what: &str| {
                let p = ok(inst, &["project", "list"])
                    .as_array()
                    .and_then(|ps| ps.iter().find(|p| p["id"] == app_id.as_str()).cloned())
                    .must("app");
                assert_eq!(p["alias"], "My app", "{what}: the alias stays: {p}");
                assert!(p["icon"].is_null() && p["color"].is_null(), "{what}: cleared: {p}");
                assert!(p["groups"].as_array().is_none_or(Vec::is_empty), "{what}: no group: {p}");
                let w = ok(inst, &["worktree", "list", "--project", &app_id])
                    .as_array()
                    .and_then(|ws| ws.iter().find(|w| w["id"] == a.as_str()).cloned())
                    .must("feat/a");
                assert!(w["group"].is_null(), "{what}: unassigned: {w}");
            };
            // The action is the app's request to the core; its tree drops the row on the core's event.
            let row = format!("panel.tree.row:{app_id}/experiments");
            until(&mut app, "the group row gone", |state| (!shows(state, &row)).then_some(()));
            check(&inst, "at once");
            a_digest.assert_same(&tree_digest(&a_path), "the removed group's member");
            clock.advance(DEBOUNCE);
            ok(&inst, &["core", "restart"]);
            reconnected(&inst, &mut app);
            check(&inst, "after core restart");
        });
    }
}
