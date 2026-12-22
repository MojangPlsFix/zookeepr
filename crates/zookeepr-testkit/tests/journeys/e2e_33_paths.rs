//! E2E-33 · Paths and projects: the real app against real daemons. The forms a person types into Add project…
//! (`~`, `~/repo`, `repo`, a trailing `/`, dot segments; on Windows a lowercase drive with `/`), each added in its
//! environment with one normalized absolute path (I19), the refusals that leave the palette open, a WSL UNC path
//! routed to its distro (AC-PROJ-32), and the CLI half of "no terminal without a project" (I2): an unmanaged
//! `terminal new` with no worktree is refused `not_in_project`, and removing a project or hiding a worktree closes
//! its terminals. The §2.14 invariants run after every step.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{GitFixture, Instance, Must, PATIENCE, TestApp, wait_for, zk_journey};

use crate::app_steps::connected;
use crate::env_steps::{FAKE, launch_two, live_shell, main_worktree, open_worktree, plain_repo, repo, two_envs};
use crate::git_steps::{err, id_of, ok, path_of, s, until};
use crate::mouse_steps::terminals;

/// Opens the Add project step by its action, types `text` and submits it; waits until the step is gone and the
/// tree lists `projects` projects.
#[track_caller]
fn add(app: &mut AppDriver, text: &str, projects: usize) {
    open_step(app, text);
    app.keys("enter");
    app.wait(json!({"path": "$.projects", "len": projects}));
    app.wait(json!({"path": "$.palette", "exists": false}));
}

/// Opens the Add project step and types `text` into it.
#[track_caller]
fn open_step(app: &mut AppDriver, text: &str) {
    app.action("project.add");
    app.wait(json!({"path": "$.palette.path", "eq": "Add project ›"}));
    app.type_text(text);
}

/// Submits `text` in Add project… and waits for the refusal: the step is open again with a message under the
/// field, holding the text, and then closes it.
#[track_caller]
fn refused(app: &mut AppDriver, text: &str) -> String {
    open_step(app, text);
    app.keys("enter");
    let state = app.wait(json!({"path": "$.palette.error", "exists": true}));
    let message = state["palette"]["error"].as_str().must("the message").to_owned();
    assert_eq!(
        state["palette"]["path"], "Add project ›",
        "the step stays open: {state:#}"
    );
    app.keys("escape");
    app.wait(json!({"path": "$.palette", "exists": false}));
    message
}

/// The `(env, root)` of every project `inst`'s core lists, oldest first.
fn projects(inst: &Instance) -> Vec<(String, String)> {
    ok(inst, &["project", "list"])
        .as_array()
        .must("projects")
        .iter()
        .map(|p| {
            (
                p["env"].as_str().must("env").to_owned(),
                p["root"].as_str().must("root").to_owned(),
            )
        })
        .collect()
}

/// Whether `stored` is `expected` in the environment's path syntax: exact on POSIX, on Windows the normalized
/// `C:\a\b` (case-insensitive, no trailing separator).
fn same_path(stored: &str, expected: &Path) -> bool {
    let expected = expected.to_str().must("UTF-8 path");
    if cfg!(windows) {
        stored.eq_ignore_ascii_case(expected.replace('/', "\\").trim_end_matches('\\'))
    } else {
        stored == expected
    }
}

/// I19 for `inst`'s `workspace.json`: every stored root is absolute in the environment's syntax and clean: no `~`,
/// no dot segment, no trailing separator (a root of `/` or `C:\` aside), and on Windows an uppercase drive with
/// backslashes only.
#[track_caller]
fn stored_roots_are_clean(inst: &Instance) {
    let workspace = inst.workspace_json().must("workspace.json");
    for project in workspace["projects"].as_array().must("projects") {
        let root = project["root"].as_str().must("root");
        let rest = if cfg!(windows) {
            let bytes = root.as_bytes();
            assert!(
                bytes.len() > 3 && bytes[0].is_ascii_uppercase() && &root[1..3] == ":\\" && !root.contains('/'),
                "I19: {root:?} is not a normalized Windows path"
            );
            &root[3..]
        } else {
            assert!(root.starts_with('/'), "I19: {root:?} is not absolute");
            &root[1..]
        };
        let sep = if cfg!(windows) { '\\' } else { '/' };
        assert!(
            !rest.ends_with(sep) && rest.split(sep).all(|c| !matches!(c, "" | "." | ".." | "~")),
            "I19: {root:?} is not clean"
        );
    }
}

zk_journey! {
    id = "E2E-33", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_33_add_project_path_forms(j) {
        let inst = j.instance(|b| b.git_fixture());
        let home = inst.path("home");
        // The home is a repository too (for `~`); the others sit in it, a nested one under `code/`.
        plain_repo(&inst, &home);
        let dirs: Vec<PathBuf> = ["app", "repo", "code/lib", "dots"]
            .iter()
            .map(|name| plain_repo(&inst, &home.join(name)))
            .collect();
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        let listed = |n: usize| -> Vec<(String, String)> {
            let list = projects(&inst);
            assert_eq!(list.len(), n, "{list:?}");
            list
        };

        j.step("a relative name resolves against the environment's home", &["AC-STATE-02", "AC-STATE-24"], || {
            app.click_shown("panel.tree.add_project");
            app.wait(json!({"path": "$.palette.path", "eq": "Add project ›"}));
            app.type_text("app");
            app.keys("enter");
            app.wait(json!({"path": "$.projects", "len": 1}));
            let list = listed(1);
            assert_eq!(list[0].0, "native");
            assert!(same_path(&list[0].1, &dirs[0]), "{list:?}");
            app.check_invariants();
        });
        j.step("~/repo is the home's repo", &["AC-STATE-24"], || {
            add(&mut app, "~/repo", 2);
            let list = listed(2);
            assert!(same_path(&list[1].1, &dirs[1]), "{list:?}");
            app.check_invariants();
        });
        j.step("a trailing separator and dot segments are cleaned", &["AC-STATE-24"], || {
            add(&mut app, "~/code/lib/", 3);
            add(&mut app, "~/code/../dots/./", 4);
            let list = listed(4);
            assert!(same_path(&list[2].1, &dirs[2]), "{list:?}");
            assert!(same_path(&list[3].1, &dirs[3]), "{list:?}");
            app.check_invariants();
        });
        j.step("~ is the home itself", &["AC-STATE-24"], || {
            add(&mut app, "~", 5);
            let list = listed(5);
            assert!(same_path(&list[4].1, &home), "{list:?}");
            app.check_invariants();
        });
        j.step("another spelling of a project is the same project", &["AC-STATE-24"], || {
            // `repo/` and `./repo` are the first spelling again: no second project, the stored root unchanged.
            for again in ["repo/", "./repo", "~/repo/."] {
                open_step(&mut app, again);
                app.keys("enter");
                app.wait(json!({"path": "$.palette", "exists": false}));
                app.wait(json!({"path": "$.projects", "len": 5}));
                let list = listed(5);
                assert!(same_path(&list[1].1, &dirs[1]), "{again}: {list:?}");
            }
            app.check_invariants();
        });
        j.step("a folder that is not there is refused with the step still open, adding nothing", &["AC-PROJ-04", "AC-STATE-24"], || {
            let message = refused(&mut app, "no/such/folder");
            assert!(!message.is_empty());
            listed(5);
            app.check_invariants();
        });
        j.step("every stored root is absolute and clean in the environment's own syntax", &["AC-STATE-24"], || {
            stored_roots_are_clean(&inst);
            assert!(
                projects(&inst).iter().all(|(env, _)| env == "native"),
                "the native environment holds them: {:?}",
                projects(&inst)
            );
        });
        #[cfg(windows)]
        j.step("Windows: c:/ with forward slashes is native, normalized to C:\\", &["AC-PROJ-06", "AC-PROJ-32"], || {
            let dir = plain_repo(&inst, &inst.path("src").join("x"));
            let slashed = s(&dir).replace('\\', "/");
            let typed = format!("{}{}/", slashed[..1].to_lowercase(), &slashed[1..]);
            add(&mut app, &typed, 6);
            let list = listed(6);
            assert_eq!(list[5].0, "native");
            assert!(same_path(&list[5].1, &dir), "{typed}: {list:?}");
            assert!(list[5].1.starts_with(|c: char| c.is_ascii_uppercase()), "{list:?}");
            // The same folder spelled with backslashes and another case is the same project.
            open_step(&mut app, &s(&dir).to_uppercase());
            app.keys("enter");
            app.wait(json!({"path": "$.palette", "exists": false}));
            listed(6);
            // A rooted path without a drive is refused; the Linux form of the home is not a Windows folder.
            refused(&mut app, "/src/x");
            stored_roots_are_clean(&inst);
            app.check_invariants();
        });
        #[cfg(not(windows))]
        j.step("Linux: a Windows drive path goes to the native core, which refuses it", &["AC-PROJ-32", "AC-STATE-24"], || {
            let message = refused(&mut app, "c:/src/x");
            assert!(message.contains("Windows"), "the refusal names the cause: {message}");
            listed(5);
            app.check_invariants();
        });
    }
}

zk_journey! {
    id = "E2E-33", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_33_unc_path_routes_to_its_distro(j) {
        let t = two_envs(j);
        let wsl_dir = plain_repo(&t.b, &t.b.path("home").join("code").join("wslrepo"));
        let mut app = launch_two(&t);
        connected(&mut app);
        let before_a = projects(&t.a);
        let before_b = projects(&t.b);
        assert_eq!(before_b.len(), 1, "the distro starts with its own project: {before_b:?}");

        j.step("a UNC path of a listed distro is added there, with its Linux path (Linux hosts)", &["AC-PROJ-32", "AC-STATE-24"], || {
            if cfg!(windows) {
                // A Windows host's pseudo distro is a native core: it has no Linux folder to add. The routing
                // itself is pinned by unc_routing.rs and E2E-20's real WSL.
                // not-a-skip: a Windows pseudo distro has no Linux folder to add; E2E-20 covers it
                return;
            }
            let unc = format!(r"\\wsl$\{}{}", &FAKE["wsl:".len()..], s(&wsl_dir).replace('/', "\\"));
            open_step(&mut app, &unc);
            app.keys("enter");
            app.wait(json!({"path": "$.palette", "exists": false}));
            wait_for("the distro lists the project", PATIENCE, || {
                (projects(&t.b).len() == 2).then_some(())
            });
            let after = projects(&t.b);
            assert_eq!(after[1].1, s(&wsl_dir), "its Linux path, not the UNC one: {after:?}");
            assert_eq!(projects(&t.a), before_a, "the native core was asked for nothing");
            let state = app.check_invariants();
            assert_eq!(state["facts"]["env"], "native", "the environment stays: {state:#}");
            stored_roots_are_clean(&t.a);
        });
        j.step("a UNC path of a distro the app does not list is refused, in neither core", &["AC-PROJ-32"], || {
            let message = refused(&mut app, r"\\wsl$\Absent\home\u\app");
            assert!(!message.is_empty());
            assert_eq!(projects(&t.a), before_a);
            let after_b = projects(&t.b);
            assert_eq!(after_b.len(), if cfg!(windows) { 1 } else { 2 }, "{after_b:?}");
            app.check_invariants();
        });
    }
}

/// The ids in `terminal list` of `inst`'s worktree `w`.
fn in_worktree(inst: &Instance, w: &str) -> Vec<String> {
    ok(inst, &["terminal", "list", "--worktree", w])
        .as_array()
        .must("terminals")
        .iter()
        .map(id_of)
        .collect()
}

zk_journey! {
    id = "E2E-33", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_33_cli_no_terminal_without_a_project(j) {
        let inst = j.instance(|b| b.git_fixture().fake_harnesses(&["claude"]));
        crate::env_steps::fake_claude(&inst);
        let r = repo(&inst, "app");
        let outside = inst.path("outside");
        std::fs::create_dir_all(&outside).must("create a folder outside every project");
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        let strip = |state: &Value| state["facts"]["strip"].as_array().map_or(0, Vec::len);

        j.step("no project: terminal new and agent spawn are refused not_in_project and open nothing", &[
            "AC-CLI-21", "AC-STATE-01",
        ], || {
            for args in [&["terminal", "new"][..], &["agent", "spawn", "claude"][..]] {
                let refused = err(&inst, args, "not_in_project");
                assert_eq!(refused["hint"], "zookeepr project add <path>");
            }
            err(&inst, &["terminal", "new", "--cwd", s(&outside)], "not_in_project");
            assert!(terminals(&inst).is_empty(), "the core made no terminal");
            let state = app.check_invariants();
            assert_eq!(strip(&state), 0, "the strip stays empty: {state:#}");
            assert_eq!(state["tabs"], json!([]), "{state:#}");
        });
        let project = id_of(&ok(&inst, &["project", "add", s(&r.root)]));
        let main = main_worktree(&inst, "app");
        let second = {
            let created = ok(&inst, &["worktree", "create", "wt-two", "--project", "app"])["worktree"].clone();
            (id_of(&created), path_of(&created))
        };
        j.step("a project: a folder beside its worktrees is still outside, a cwd inside is in", &["AC-CLI-21"], || {
            let parent = r.root.parent().must("the repository's parent");
            err(&inst, &["terminal", "new", "--cwd", s(parent)], "not_in_project");
            err(&inst, &["terminal", "new", "--cwd", s(&outside)], "not_in_project");
            assert!(terminals(&inst).is_empty(), "no tab for a refused start");
            let made = ok(&inst, &["terminal", "new", "--cwd", s(&second.1)]);
            assert_eq!(made["cwd"], s(&second.1));
            assert_eq!(in_worktree(&inst, &second.0), [id_of(&made)], "placed in the worktree holding the cwd");
            ok(&inst, &["terminal", "close", &id_of(&made)]);
            wait_for("the terminal closed", PATIENCE, || terminals(&inst).is_empty().then_some(()));
            app.check_invariants();
        });
        let (shell, cli_tab) = {
            open_worktree(&mut app, &main);
            let shell = live_shell(&mut app);
            let spawned = ok(&inst, &["terminal", "new", "--worktree", &main]);
            (shell, id_of(&spawned))
        };
        j.step("hiding a worktree closes its terminals and its strip", &["AC-MODAL-38"], || {
            open_worktree(&mut app, &second.0);
            let tab = live_shell(&mut app);
            assert_eq!(in_worktree(&inst, &second.0), std::slice::from_ref(&tab));
            let mut wire = TestApp::connect_as(&inst, "cli");
            let hidden = wire.ok("worktree.hide", json!({"id": second.0}));
            assert_eq!(hidden["hidden"], true, "{hidden}");
            wait_for("the worktree's terminal closed", PATIENCE, || {
                (!terminals(&inst).contains(&tab)).then_some(())
            });
            until(&mut app, "the hidden worktree leaves the tree", |state| {
                (!state["facts"]["tree_worktrees"].as_array()?.contains(&json!(second.0))).then_some(())
            });
            let state = app.check_invariants();
            assert!(
                !state["tabs"].as_array().must("tabs").iter().any(|t| t["id"] == tab.as_str()),
                "no tab of the hidden worktree: {state:#}"
            );
            assert!(second.1.join(".git").exists(), "the checkout stays");
            let listed = terminals(&inst);
            assert!(listed.contains(&shell) && listed.contains(&cli_tab), "the other worktree's terminals stay: {listed:?}");
        });
        j.step("removing the project closes every terminal in it and empties the window", &["AC-PROJ-09"], || {
            let removed = ok(&inst, &["project", "remove", &project]);
            let closed: Vec<&str> = removed["terminals_closed"]
                .as_array()
                .must("terminals_closed")
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert_eq!(closed.len(), 2, "{removed}");
            assert!(closed.contains(&shell.as_str()) && closed.contains(&cli_tab.as_str()), "{removed}");
            assert!(terminals(&inst).is_empty(), "the core lists no terminal");
            app.wait(json!({"path": "$.projects", "len": 0}));
            app.wait(json!({"path": "$.tabs", "len": 0}));
            let state = app.check_invariants();
            assert_eq!(strip(&state), 0, "{state:#}");
            assert!(r.root.join(".git").exists(), "the folder stays");
            // With no project again, a terminal is refused again.
            err(&inst, &["terminal", "new"], "not_in_project");
            assert!(terminals(&inst).is_empty());
        });
    }
}
