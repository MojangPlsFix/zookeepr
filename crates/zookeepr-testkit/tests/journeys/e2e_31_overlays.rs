//! E2E-31 · Overlays by mouse under the app invariants: the real app against real daemons, every overlay driven by
//! hit-tested clicks the way a user drives it. The close dialog of a running program (Cancel, its scrim, Escape,
//! Close tab), Remove worktree from a row's `⋯` (Remove from list, Delete clean and dirty), Remove from list while a
//! program runs in the worktree, a dialog left open across a window close and a daemon `kill -9`, the palette's
//! scrim and row clicks (the new-tab chooser, a `⋯` menu, Go to session) and the Edit project modal. The §2.14
//! invariants run after every step; I9 is also checked on clipped buttons (`mouse_steps::buttons_reachable`).

use std::path::PathBuf;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{GitFixture, Instance, PATIENCE, Repo, procs, wait_for, zk_journey};

use crate::app_steps::{connected, copy};
use crate::env_steps::{
    FAKE, fake_claude, launch_two, live_shell, main_worktree, open_worktree, repo, select_env, two_envs, working_agent,
};
use crate::git_steps::{err, id_of, ok, path_of, results, s, select_row, until};
use crate::mouse_steps::{
    agent_in, agent_process, blockers, buttons_reachable, click_row, click_scrim, dialog, listed_running, modal,
    modal_open, no_overlay, press, row_menu, running_child, terminals,
};

/// A window a quarter of a 1080p screen: every dialog and modal button must still be inside it (I9).
const SMALL: (f32, f32) = (960.0, 540.0);

/// A git-fixture instance with the fake `claude`, its repository `app` added as a project; the project id.
fn instance_with_project(j: &mut zookeepr_testkit::Journey) -> (Instance, Repo, String) {
    let inst = j.instance(|b| b.git_fixture().fake_harnesses(&["claude"]));
    fake_claude(&inst);
    let r = repo(&inst, "app");
    let project = id_of(&ok(&inst, &["project", "add", s(&r.root)]));
    (inst, r, project)
}

/// `worktree create <name> --project app`: its id and folder.
fn worktree(inst: &Instance, name: &str) -> (String, PathBuf) {
    let w = ok(inst, &["worktree", "create", name, "--project", "app"])["worktree"].clone();
    (id_of(&w), path_of(&w))
}

/// Waits until the tree no longer lists worktree `id`.
#[track_caller]
fn leaves_tree(app: &mut AppDriver, id: &str) {
    until(app, &format!("{id} leaves the tree"), |state| {
        (!state["facts"]["tree_worktrees"].as_array()?.contains(&json!(id))).then_some(())
    });
}

/// Whether the tree lists worktree `id`.
fn in_tree(state: &Value, id: &str) -> bool {
    state["facts"]["tree_worktrees"]
        .as_array()
        .is_some_and(|w| w.contains(&json!(id)))
}

/// The ids of the strip of `state`.
fn strip(state: &Value) -> Vec<String> {
    state["facts"]["strip"]
        .as_array()
        .map(|s| s.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// Resizes the window to `size` and waits until the window reports it.
#[track_caller]
fn resize(app: &mut AppDriver, (w, h): (f32, f32)) {
    app.window_size(w, h);
    until(app, "the window size", |state| {
        (state["window"]["size"] == json!([w, h])).then_some(())
    });
}

/// The `(icon, color)` the core stores for the first project.
fn style(inst: &Instance) -> (Value, Value) {
    let p = ok(inst, &["project", "list"])[0].clone();
    (p["icon"].clone(), p["color"].clone())
}

zk_journey! {
    id = "E2E-31", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_31_close_dialog_by_mouse(j) {
        let (inst, _r, _) = instance_with_project(j);
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        open_worktree(&mut app, &main_worktree(&inst, "app"));
        live_shell(&mut app);
        let tab = working_agent(&mut app, &inst, "app");
        let (pid, start) = agent_process(&inst, &tab);
        let close = format!("tabs.tab.close:{tab}");
        let title = copy("confirm_title_working");
        let kept = |app: &mut AppDriver| {
            app.wait(json!({"path": "$.active_tab", "eq": tab}));
            listed_running(&inst, &tab);
            assert!(procs::alive(pid, start), "the agent still runs");
        };

        j.step("the working agent's ×: the dialog; a click on Cancel keeps the tab", &[
            "AC-TABS-13", "AC-TABS-20", "AC-MODAL-26", "AC-MODAL-27",
        ], || {
            app.click_shown(&close);
            dialog(&mut app, &title);
            press(&mut app, "cancel");
            kept(&mut app);
        });
        j.step("a click on the scrim cancels; nothing under the scrim sees the click", &["AC-MODAL-29"], || {
            app.click_shown(&close);
            dialog(&mut app, &title);
            let before = app.query();
            click_scrim(&mut app, "dialog");
            let state = app.check_invariants();
            assert_eq!(
                (&state["facts"]["env"], &state["selected_worktree"]),
                (&before["facts"]["env"], &before["selected_worktree"]),
                "the click went to the scrim only: {state:#}"
            );
            kept(&mut app);
        });
        j.step("Escape cancels", &["AC-MODAL-29"], || {
            app.click_shown(&close);
            dialog(&mut app, &title);
            app.keys("escape");
            app.wait(json!({"path": "$.dialog", "exists": false}));
            kept(&mut app);
        });
        j.step("a small window: the buttons stay inside it and a click on Cancel still resolves it", &[
            "AC-MODAL-26",
        ], || {
            let size = app.query()["window"]["size"].clone();
            resize(&mut app, SMALL);
            app.click_shown(&close);
            dialog(&mut app, &title);
            press(&mut app, "cancel");
            kept(&mut app);
            let w = |i: usize| size[i].as_f64().unwrap_or_default() as f32;
            resize(&mut app, (w(0), w(1)));
        });
        j.step("a click on Close tab: the tab goes, the core's terminal goes, the agent is killed", &[
            "AC-TABS-20", "AC-MODAL-27",
        ], || {
            app.click_shown(&close);
            dialog(&mut app, &title);
            press(&mut app, "action");
            until(&mut app, "the agent's tab leaves the strip", |state| {
                (!strip(state).contains(&tab)).then_some(())
            });
            wait_for("the core's terminal gone", PATIENCE, || (!terminals(&inst).contains(&tab)).then_some(()));
            wait_for("the agent killed", PATIENCE, || (!procs::alive(pid, start)).then_some(()));
            app.check_invariants();
        });
    }
}

zk_journey! {
    id = "E2E-31", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_31_remove_worktree_by_mouse(j) {
        let (inst, r, _) = instance_with_project(j);
        let (listed, listed_dir) = worktree(&inst, "wt-list");
        let (clean, clean_dir) = worktree(&inst, "wt-clean");
        let (dirty, dirty_dir) = worktree(&inst, "wt-dirty");
        std::fs::write(dirty_dir.join("scratch.txt"), "dirt\n").expect("make wt-dirty dirty");
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        open_worktree(&mut app, &main_worktree(&inst, "app"));
        let remove = copy("confirm_title_remove_worktree");
        let ask = |app: &mut AppDriver, id: &str| {
            row_menu(app, id);
            click_row(app, "worktree.remove");
            dialog(app, &remove);
        };

        j.step("⋯ → a click on Remove worktree…: the dialog; a click on its scrim removes nothing", &[
            "AC-TREE-12", "AC-MODAL-29", "AC-MODAL-38",
        ], || {
            ask(&mut app, &listed);
            click_scrim(&mut app, "dialog");
            let state = app.check_invariants();
            assert!(in_tree(&state, &listed), "{state:#}");
            assert!(listed_dir.join(".git").exists(), "the checkout stays");
        });
        j.step("Remove from list: the row goes; the folder, its git worktree and the branch stay", &[
            "AC-MODAL-38",
        ], || {
            ask(&mut app, &listed);
            press(&mut app, "alternate");
            leaves_tree(&mut app, &listed);
            assert!(listed_dir.join(".git").exists(), "the checkout stays");
            assert!(r.has_ref("refs/heads/wt-list"), "the branch stays");
        });
        j.step("Delete worktree on a clean worktree: the folder goes, the branch stays (box unchecked)", &[
            "AC-MODAL-38",
        ], || {
            ask(&mut app, &clean);
            press(&mut app, "action");
            wait_for("wt-clean's folder gone", PATIENCE, || (!clean_dir.exists()).then_some(()));
            leaves_tree(&mut app, &clean);
            assert!(r.has_ref("refs/heads/wt-clean"), "the branch stays");
        });
        j.step("Delete worktree on a dirty one: Discard? Cancel keeps it, Discard and delete removes it", &[
            "AC-MODAL-38",
        ], || {
            let discard = copy("confirm_title_discard");
            ask(&mut app, &dirty);
            app.click_shown("dialog.btn:action");
            dialog(&mut app, &discard);
            press(&mut app, "cancel");
            let state = app.check_invariants();
            assert!(in_tree(&state, &dirty) && dirty_dir.join("scratch.txt").exists(), "{state:#}");
            ask(&mut app, &dirty);
            app.click_shown("dialog.btn:action");
            dialog(&mut app, &discard);
            press(&mut app, "action");
            wait_for("wt-dirty's folder gone", PATIENCE, || (!dirty_dir.exists()).then_some(()));
            leaves_tree(&mut app, &dirty);
            assert!(r.has_ref("refs/heads/wt-dirty"), "the branch stays");
        });
    }
}

zk_journey! {
    id = "E2E-31", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_31_remove_from_list_with_running_tabs(j) {
        let (inst, r, _) = instance_with_project(j);
        let (wt, dir) = worktree(&inst, "wt-run");
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        open_worktree(&mut app, &wt);
        let idle = live_shell(&mut app);
        let busy = running_child(&mut app, &inst);
        let remove = copy("confirm_title_remove_worktree");
        let running = copy("confirm_title_running");
        let ask = |app: &mut AppDriver| {
            row_menu(app, &wt);
            click_row(app, "worktree.remove");
            dialog(app, &remove);
            // The running dialog replaces this one once the core lists the worktree's programs.
            app.click_shown("dialog.btn:alternate");
            let state = dialog(app, &running);
            assert!(
                state["dialog"]["body"].as_str().is_some_and(|b| b.contains("zk-test-block")),
                "the dialog names the running program: {state:#}"
            );
            assert_eq!(state["dialog"]["action"], copy("confirm_action_hide_worktree"), "{state:#}");
        };

        j.step("⋯ → Remove worktree… → Remove from list: a program runs, so the dialog asks; Cancel keeps all", &[
            "AC-TREE-12", "AC-MODAL-27", "AC-MODAL-38",
        ], || {
            ask(&mut app);
            press(&mut app, "cancel");
            // The visible tab runs zk-test-block in front: no echo probe (it is not at its prompt).
            let state = app.query();
            assert!(in_tree(&state, &wt), "{state:#}");
            let listed = terminals(&inst);
            assert!(listed.contains(&idle) && listed.contains(&busy), "{listed:?}");
            assert_eq!(blockers(&inst), 1, "zk-test-block still runs");
        });
        j.step("confirm: the worktree's terminals close, its row goes, folder and branch stay", &["AC-MODAL-38"], || {
            ask(&mut app);
            press(&mut app, "action");
            leaves_tree(&mut app, &wt);
            wait_for("the worktree's terminals closed", PATIENCE, || {
                let listed = terminals(&inst);
                (!listed.contains(&idle) && !listed.contains(&busy)).then_some(())
            });
            wait_for("zk-test-block stopped", PATIENCE, || (blockers(&inst) == 0).then_some(()));
            let state = app.check_invariants();
            assert!(strip(&state).is_empty(), "no tab of the hidden worktree: {state:#}");
            assert!(dir.join(".git").exists(), "the checkout stays");
            assert!(r.has_ref("refs/heads/wt-run"), "the branch stays");
        });
    }
}

zk_journey! {
    id = "E2E-31", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_31_remove_worktree_with_busy_agents(j) {
        let (inst, r, _) = instance_with_project(j);
        let (hide, hide_dir) = worktree(&inst, "wt-working");
        let (delete, delete_dir) = worktree(&inst, "wt-blocked");
        let (working, working_proc) = agent_in(&inst, s(&hide_dir), "working");
        let (blocked, blocked_proc) = agent_in(&inst, s(&delete_dir), "blocked");
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        open_worktree(&mut app, &main_worktree(&inst, "app"));
        let remove = copy("confirm_title_remove_worktree");
        let ask = |app: &mut AppDriver, id: &str, button: &str, title: &str| -> Value {
            row_menu(app, id);
            click_row(app, "worktree.remove");
            dialog(app, &remove);
            // The agent's dialog replaces this one.
            app.click_shown(&format!("dialog.btn:{button}"));
            dialog(app, title)
        };

        j.step("the core refuses to remove a worktree whose agent works, unless forced", &["AC-MODAL-38"], || {
            let refused = err(&inst, &["worktree", "remove", &delete], "busy");
            assert!(refused["hint"].as_str().is_some_and(|h| h.contains("--force")), "{refused}");
            assert!(delete_dir.exists() && procs::alive(blocked_proc.0, blocked_proc.1), "nothing changed");
        });
        j.step("Remove from list with a working agent: Close a working agent? Cancel keeps it", &[
            "AC-TABS-20", "AC-MODAL-38",
        ], || {
            let state = ask(&mut app, &hide, "alternate", &copy("confirm_title_working"));
            assert_eq!(
                state["dialog"]["body"],
                "Claude Code is still working in wt-working. Removing it from the list stops it.",
                "{state:#}"
            );
            press(&mut app, "cancel");
            let state = app.check_invariants();
            assert!(in_tree(&state, &hide), "{state:#}");
            assert!(terminals(&inst).contains(&working) && procs::alive(working_proc.0, working_proc.1));
        });
        j.step("confirm: the agent is stopped, the row goes, the folder and branch stay", &["AC-MODAL-38"], || {
            ask(&mut app, &hide, "alternate", &copy("confirm_title_working"));
            press(&mut app, "action");
            leaves_tree(&mut app, &hide);
            wait_for("the working agent stopped", PATIENCE, || {
                (!terminals(&inst).contains(&working) && !procs::alive(working_proc.0, working_proc.1)).then_some(())
            });
            assert!(hide_dir.join(".git").exists() && r.has_ref("refs/heads/wt-working"));
        });
        j.step("Delete worktree with a blocked agent in a dirty worktree: Cancel on the discard question stops nothing", &[
            "AC-TABS-20", "AC-MODAL-38",
        ], || {
            std::fs::write(delete_dir.join("scratch.txt"), "x").expect("dirty the worktree");
            let state = ask(&mut app, &delete, "action", &copy("confirm_title_blocked"));
            assert_eq!(
                state["dialog"]["body"],
                "Claude Code is waiting for input in wt-blocked. Deleting the worktree stops it.",
                "{state:#}"
            );
            app.click_shown("dialog.btn:action");
            // The core refuses `dirty_worktree` before it stops anything.
            dialog(&mut app, &copy("confirm_title_discard"));
            press(&mut app, "cancel");
            let state = app.check_invariants();
            assert!(in_tree(&state, &delete), "{state:#}");
            assert!(delete_dir.exists(), "the worktree stays");
            assert!(terminals(&inst).contains(&blocked) && procs::alive(blocked_proc.0, blocked_proc.1));
        });
        j.step("Delete worktree again and discard: the agent and folder go", &["AC-TABS-20", "AC-MODAL-38"], || {
            ask(&mut app, &delete, "action", &copy("confirm_title_blocked"));
            app.click_shown("dialog.btn:action");
            dialog(&mut app, &copy("confirm_title_discard"));
            press(&mut app, "action");
            wait_for("wt-blocked's folder gone", PATIENCE, || (!delete_dir.exists()).then_some(()));
            leaves_tree(&mut app, &delete);
            assert!(!terminals(&inst).contains(&blocked), "the blocked agent's terminal closed");
            wait_for("the blocked agent stopped", PATIENCE, || {
                (!procs::alive(blocked_proc.0, blocked_proc.1)).then_some(())
            });
            assert!(r.has_ref("refs/heads/wt-blocked"), "the branch stays");
            app.check_invariants();
        });
    }
}

zk_journey! {
    id = "E2E-31", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_31_overlay_across_window_close_and_daemon_kill(j) {
        let t = two_envs(j);
        let project = id_of(&ok(&t.a, &["project", "add", s(&t.repo_a.root)]));
        let mut app = launch_two(&t);
        connected(&mut app);
        select_env(&mut app, FAKE);
        open_worktree(&mut app, &main_worktree(&t.b, "lib"));
        let tab_b = live_shell(&mut app);
        select_env(&mut app, "native");
        open_worktree(&mut app, &main_worktree(&t.a, "app"));
        let tab = running_child(&mut app, &t.a);
        let running = copy("confirm_title_running");
        let close = format!("tabs.tab.close:{tab}");
        let untouched = |app: &mut AppDriver| {
            app.wait(json!({"path": "$.active_tab", "eq": tab}));
            listed_running(&t.a, &tab);
            assert!(terminals(&t.b).contains(&tab_b), "nothing reached the distro");
        };

        j.step("a dialog, the palette, the Edit modal: each open as the window closes is gone when it reopens", &[
            "AC-TRAY-01", "AC-MODAL-28",
        ], || {
            for overlay in ["dialog", "palette", "modal"] {
                match overlay {
                    "dialog" => {
                        app.click_shown(&close);
                        dialog(&mut app, &running);
                    }
                    "palette" => {
                        app.keys_for("palette.open");
                        app.wait(json!({"path": "$.palette", "exists": true}));
                    }
                    _ => {
                        row_menu(&mut app, &project);
                        click_row(&mut app, "project.rename");
                        modal(&mut app);
                    }
                }
                app.window_close();
                app.wait(json!({"path": "$.window_open", "eq": false}));
                app.tray("open");
                // The visible tab runs zk-test-block in front: the per-step checks, no echo probe.
                let state = app.wait(json!({"path": "$.window_open", "eq": true}));
                assert!(
                    state["dialog"].is_null() && state["palette"].is_null() && !modal_open(&state),
                    "the {overlay} stayed open across the window close: {state:#}"
                );
                untouched(&mut app);
            }
        });
        j.step("a dialog, then kill -9 of its daemon: the dialog goes; after the reconnect nothing was closed", &[
            "AC-MODAL-28", "AC-STATE-08",
        ], || {
            app.click_shown(&close);
            dialog(&mut app, &running);
            // Holding spawn.lock keeps the app disconnected (no replacement daemon) while the dialog is checked.
            let spawn_lock = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(t.a.layout().spawn_lock())
                .expect("open spawn.lock");
            spawn_lock.lock().expect("hold spawn.lock");
            let mut daemon = t.a.daemon();
            daemon.kill9();
            daemon.wait_exit(PATIENCE);
            app.wait(json!({"path": "$.banners", "contains": "disconnected"}));
            let state = no_overlay(&mut app);
            assert!(!state["facts"]["dialog"].is_object(), "{state:#}");
            spawn_lock.unlock().expect("release spawn.lock");
            app.wait(json!({"path": "$.phase", "eq": "connected"}));
            let state = no_overlay(&mut app);
            assert_eq!(state["facts"]["env"], "native", "{state:#}");
            untouched(&mut app);
            // Input reaches the adopted terminal: Ctrl+C ends zk-test-block and the shell's prompt comes back. The
            // probe of the invariants needs that prompt: a Windows console echoes keys only to a program reading
            // them, and zk-test-block does not.
            app.keys("ctrl-c");
            until(&mut app, "the shell's prompt after Ctrl+C", |state| {
                let line = state["screen"]
                    .as_array()?
                    .iter()
                    .rev()
                    .filter_map(Value::as_str)
                    .find(|line| !line.trim().is_empty())?;
                line.trim_end().ends_with(['>', '$', '%', '#']).then_some(())
            });
            app.check_invariants();
        });
    }
}

zk_journey! {
    id = "E2E-31", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_31_palette_by_mouse(j) {
        let t = two_envs(j);
        let project = id_of(&ok(&t.a, &["project", "add", s(&t.repo_a.root)]));
        let mut app = launch_two(&t);
        connected(&mut app);
        select_env(&mut app, FAKE);
        open_worktree(&mut app, &main_worktree(&t.b, "lib"));
        let tab_b = live_shell(&mut app);
        select_env(&mut app, "native");
        open_worktree(&mut app, &main_worktree(&t.a, "app"));
        let tab_a = live_shell(&mut app);
        let new_tab = |app: &mut AppDriver, before: &[String]| -> String {
            until(app, "a new tab is the visible one", |state| {
                let active = state["facts"]["active"]["id"].as_str()?;
                (state["facts"]["active"]["pending"] != true && !before.iter().any(|b| b == active))
                    .then(|| active.to_owned())
            })
        };

        j.step("the palette: a click on its scrim closes it and the terminal takes keys again", &[
            "AC-PAL-11", "AC-MODAL-29", "AC-TERM-08",
        ], || {
            app.keys_for("palette.open");
            app.wait(json!({"path": "$.palette", "exists": true}));
            click_scrim(&mut app, "palette");
            let state = app.check_invariants();
            assert_eq!((&state["facts"]["env"], &state["active_tab"]), (&json!("native"), &json!(tab_a)), "{state:#}");
        });
        j.step("the + chooser: its scrim opens nothing; a click on Claude Code opens it, as Enter on Shell does", &[
            "AC-TABS-21", "AC-PAL-14", "AC-PAL-24",
        ], || {
            let before = strip(&app.query());
            let core_before = terminals(&t.a).len();
            app.click_shown("tabs.add");
            until(&mut app, "the chooser lists Claude Code", |state| {
                results(state).iter().any(|k| k == "harness:claude").then_some(())
            });
            click_scrim(&mut app, "palette");
            let state = app.check_invariants();
            assert_eq!(strip(&state), before, "the scrim opened no tab: {state:#}");
            assert_eq!(terminals(&t.a).len(), core_before, "nor a terminal");

            app.click_shown("tabs.add");
            click_row(&mut app, "harness:claude");
            let claude = new_tab(&mut app, &before);
            wait_for("the fake claude launched in the new tab", PATIENCE, || {
                t.a.fake().launches().into_iter().find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == claude.as_str())
            });
            let before = strip(&app.query());
            app.click_shown("tabs.add");
            select_row(&mut app, "harness:shell");
            app.keys("enter");
            new_tab(&mut app, &before);
            app.check_invariants();
        });
        j.step("a row's ⋯ menu: its scrim closes it; Enter on Edit project… and a click on it both open the modal", &[
            "AC-TREE-12", "AC-PAL-11", "AC-MODAL-29",
        ], || {
            row_menu(&mut app, &project);
            click_scrim(&mut app, "palette");
            row_menu(&mut app, &project);
            select_row(&mut app, "project.rename");
            app.keys("enter");
            modal(&mut app);
            app.keys("escape");
            no_overlay(&mut app);
            row_menu(&mut app, &project);
            click_row(&mut app, "project.rename");
            modal(&mut app);
            click_scrim(&mut app, "modal");
            no_overlay(&mut app);
        });
        j.step("Go to session: its scrim jumps nowhere; a click on the distro's shell goes there, Enter back", &[
            "AC-PAL-15", "AC-PAL-18", "AC-PAL-24",
        ], || {
            show_first_tab(&mut app);
            app.keys_for("session.goto");
            app.wait(json!({"path": "$.palette", "exists": true}));
            click_scrim(&mut app, "palette");
            let state = app.check_invariants();
            assert_eq!(state["facts"]["env"], "native", "{state:#}");

            app.keys_for("session.goto");
            click_row(&mut app, &format!("session:{FAKE}/{tab_b}"));
            app.wait(json!({"path": "$.facts.env", "eq": FAKE}));
            app.wait(json!({"path": "$.active_tab", "eq": tab_b}));
            app.check_invariants();

            app.keys_for("session.goto");
            select_row(&mut app, &format!("session:native/{tab_a}"));
            app.keys("enter");
            app.wait(json!({"path": "$.facts.env", "eq": "native"}));
            app.wait(json!({"path": "$.active_tab", "eq": tab_a}));
            app.check_invariants();
        });
    }
}

/// Makes the first native shell tab the visible one again (the chooser step left another tab in front).
fn show_first_tab(app: &mut AppDriver) {
    let state = app.query();
    if let Some(first) = strip(&state).first() {
        app.click_shown(&format!("tabs.tab:{first}"));
        app.wait(json!({"path": "$.active_tab", "eq": first}));
    }
}

zk_journey! {
    id = "E2E-31", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_31_edit_project_by_mouse(j) {
        let (inst, _r, project) = instance_with_project(j);
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        open_worktree(&mut app, &main_worktree(&inst, "app"));
        let open = |app: &mut AppDriver| {
            row_menu(app, &project);
            click_row(app, "project.rename");
            modal(app);
        };
        let saved = (json!({"nf": "U+F011B"}), json!("sage"));

        j.step("⋯ → Edit project…: a click on an icon and on a swatch, then Save: the core stores both", &[
            "AC-TREE-12", "AC-MODAL-09", "AC-MODAL-12",
        ], || {
            open(&mut app);
            app.click_shown("modal.icon:cat");
            app.click_shown("modal.color:sage");
            app.click_shown("modal.btn:primary");
            until(&mut app, "the modal closed", |state| (!modal_open(state)).then_some(()));
            wait_for("the icon and colour stored", PATIENCE, || (style(&inst) == saved).then_some(()));
        });
        j.step("Cancel, a click on the scrim and Escape each close it without saving", &[
            "AC-MODAL-09", "AC-MODAL-29",
        ], || {
            for close in ["cancel", "scrim", "escape"] {
                open(&mut app);
                app.click_shown("modal.icon:dog");
                app.click_shown("modal.color:clay");
                match close {
                    "cancel" => app.click_shown("modal.btn:cancel"),
                    "scrim" => {
                        click_scrim(&mut app, "modal");
                    }
                    _ => app.keys("escape"),
                }
                until(&mut app, "the modal closed", |state| (!modal_open(state)).then_some(()));
            }
            // A save sent by any of them would have reached the core by now.
            open(&mut app);
            app.keys("escape");
            no_overlay(&mut app);
            assert_eq!(style(&inst), saved, "nothing was saved");
        });
        j.step("a small window: Save and Cancel stay inside it, and Save still saves", &[
            "AC-MODAL-01", "AC-MODAL-12",
        ], || {
            resize(&mut app, SMALL);
            open(&mut app);
            let state = app.query();
            buttons_reachable(&state, "modal");
            app.click_shown("modal.color:olive");
            app.click_shown("modal.btn:primary");
            until(&mut app, "the modal closed", |state| (!modal_open(state)).then_some(()));
            wait_for("the colour stored", PATIENCE, || (style(&inst).1 == "olive").then_some(()));
        });
    }
}
