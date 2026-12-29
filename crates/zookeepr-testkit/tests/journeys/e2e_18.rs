//! E2E-18 · The window stays consistent across environments, sessions and dialogs: the real app with a second
//! environment (`wsl:Fake`, another instance's core) and the mouse, with the app invariants
//! (`zookeepr_testkit::app_invariants`) checked after every step. Each test follows one path the user took by hand:
//! a terminal that goes dead after an environment round trip, a toast click after an environment switch, dialog
//! buttons by mouse, a dialog left open across a session switch, Add project with a relative or `~` path, and a tab
//! with no project.

use serde_json::json;
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{GitFixture, Must, PATIENCE, eventually, zk_journey};

use crate::app_steps::{connected, shows};
use crate::env_steps::{
    FAKE, echo_product, fake_claude, launch_two, live_shell, main_worktree, notify_from_shell, open_worktree,
    plain_repo, repo, screen_has, select_env, two_envs, working_agent,
};
use crate::git_steps::{id_of, ok, results, s, until};

/// Types `path` into the open Add project step and submits it; waits for `projects` projects.
fn add_project(app: &mut AppDriver, path: &str, projects: usize) {
    app.wait(json!({"path": "$.palette.path", "eq": "Add project ›"}));
    app.type_text(path);
    app.keys("enter");
    app.wait(json!({"path": "$.projects", "len": projects}));
    app.wait(json!({"path": "$.palette", "exists": false}));
}

/// Waits for the open dialog titled `title`; checks every drawn button lies in the window (I9 runs per step).
fn dialog(app: &mut AppDriver, title: &str) {
    app.wait(json!({"path": "$.dialog.title", "eq": title}));
}

/// Clicks dialog button `button` (`cancel`, `alternate`, `action`) and waits until the dialog is gone.
fn press(app: &mut AppDriver, button: &str) {
    app.click_shown(&format!("dialog.btn:{button}"));
    app.wait(json!({"path": "$.dialog", "exists": false}));
}

zk_journey! {
    id = "E2E-18", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_18_env_round_trip_keeps_the_tab_live(j) {
        let t = two_envs(j);
        let mut app = launch_two(&t);
        j.step("two environments: native and the pseudo distro in the rail", &["AC-RAIL-03"], || {
            connected(&mut app);
            let state = until(&mut app, "both rail buttons", |state| {
                let rail = state["rail"].as_array()?;
                (rail.len() == 2 && shows(state, &format!("rail.env:{FAKE}"))).then(|| state.clone())
            });
            assert_eq!(state["rail"][0]["id"], "native", "{state:#}");
            assert_eq!(state["rail"][1]["id"], FAKE, "{state:#}");
        });
        let tab_a = j.step("native: add the project by mouse, open its worktree and a shell", &["AC-STATE-02"], || {
            app.click_shown("panel.tree.add_project");
            add_project(&mut app, s(&t.repo_a.root), 1);
            open_worktree(&mut app, &main_worktree(&t.a, "app"));
            let tab = live_shell(&mut app);
            echo_product(&mut app, 6, 7);
            tab
        });
        let tab_b = j.step("click the distro: its own tree; a shell there", &["AC-RAIL-14"], || {
            select_env(&mut app, FAKE);
            open_worktree(&mut app, &main_worktree(&t.b, "lib"));
            let tab = live_shell(&mut app);
            echo_product(&mut app, 7, 8);
            tab
        });
        j.step("click native again: the same tab, its history, and typing shows output", &[
            "AC-RAIL-14", "AC-TERM-08", "AC-PROTO-25",
        ], || {
            select_env(&mut app, "native");
            app.wait(json!({"path": "$.active_tab", "eq": tab_a}));
            let state = app.check_invariants();
            assert!(screen_has(&state, "zk42"), "the history is still there: {state:#}");
            echo_product(&mut app, 8, 9);
        });
        j.step("and the distro again: its tab is live too", &["AC-RAIL-14", "AC-TERM-08"], || {
            select_env(&mut app, FAKE);
            app.wait(json!({"path": "$.active_tab", "eq": tab_b}));
            let state = app.check_invariants();
            assert!(screen_has(&state, "zk56"), "{state:#}");
            echo_product(&mut app, 9, 9);
        });
    }
}

zk_journey! {
    id = "E2E-18", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_18_toast_after_env_switch_lands_live(j) {
        let t = two_envs(j);
        ok(&t.a, &["project", "add", s(&t.repo_a.root)]);
        let mut app = launch_two(&t);
        connected(&mut app);
        open_worktree(&mut app, &main_worktree(&t.a, "app"));
        let tab_a = live_shell(&mut app);
        select_env(&mut app, FAKE);
        open_worktree(&mut app, &main_worktree(&t.b, "lib"));
        let tab_b = live_shell(&mut app);

        j.step("a toast from native, clicked while the distro is shown, opens the native tab live", &[
            "AC-NOTIF-09", "AC-NOTIF-13",
        ], || {
            select_env(&mut app, "native");
            let toast = notify_from_shell(&mut app, "zk-from-native");
            select_env(&mut app, FAKE);
            app.toast_activate(&toast).must("toast activate");
            let state = app.check_invariants();
            assert_eq!((&state["facts"]["env"], &state["active_tab"]), (&json!("native"), &json!(tab_a)), "{state:#}");
            echo_product(&mut app, 3, 7);
        });
        j.step("a toast from the distro, clicked while native is shown, opens the distro tab live", &[
            "AC-NOTIF-09", "AC-NOTIF-13",
        ], || {
            select_env(&mut app, FAKE);
            let toast = notify_from_shell(&mut app, "zk-from-distro");
            select_env(&mut app, "native");
            app.toast_activate(&toast).must("toast activate");
            let state = app.check_invariants();
            assert_eq!((&state["facts"]["env"], &state["active_tab"]), (&json!(FAKE), &json!(tab_b)), "{state:#}");
            echo_product(&mut app, 4, 7);
        });
    }
}

zk_journey! {
    id = "E2E-18", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_18_every_dialog_button_by_mouse(j) {
        let inst = j.instance(|b| b.git_fixture().fake_harnesses(&["claude"]));
        fake_claude(&inst);
        let r = repo(&inst, "app");
        ok(&inst, &["project", "add", s(&r.root)]);
        let made: Vec<String> = ["wt-hide", "wt-delete", "wt-dirty"]
            .iter()
            .map(|name| id_of(&ok(&inst, &["worktree", "create", name, "--project", "app"])["worktree"]))
            .collect();
        let dirty_path = std::path::PathBuf::from(
            ok(&inst, &["worktree", "list", "--project", "app"])
                .as_array()
                .and_then(|ws| ws.iter().find(|w| w["id"] == made[2].as_str()).cloned())
                .must("wt-dirty")["path"]
                .as_str()
                .must("path"),
        );
        std::fs::write(dirty_path.join("scratch.txt"), "dirt\n").must("make wt-dirty dirty");
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        let main = main_worktree(&inst, "app");
        open_worktree(&mut app, &main);

        j.step("close a working agent with its ×: Cancel keeps it, Close tab closes it", &[
            "AC-TABS-13", "AC-TABS-20", "AC-MODAL-27", "AC-MODAL-28",
        ], || {
            let tab = working_agent(&mut app, &inst, "app");
            app.click_shown(&format!("tabs.tab.close:{tab}"));
            dialog(&mut app, "Close a working agent?");
            press(&mut app, "cancel");
            app.wait(json!({"path": "$.active_tab", "eq": tab}));
            app.keys_for("tab.close");
            dialog(&mut app, "Close a working agent?");
            press(&mut app, "action");
            app.wait(json!({"path": "$.tabs", "len": 0}));
            until(&mut app, "the terminal is gone", |_| {
                ok(&inst, &["terminal", "list"]).as_array().is_some_and(Vec::is_empty).then_some(())
            });
        });
        j.step("remove a worktree: Cancel, Remove from list, Delete with its branch", &["AC-MODAL-38"], || {
            for (id, button) in [(&made[0], "cancel"), (&made[0], "alternate")] {
                open_worktree(&mut app, id);
                app.action("worktree.remove");
                dialog(&mut app, "Remove a worktree?");
                press(&mut app, button);
            }
            until(&mut app, "wt-hide leaves the tree", |state| {
                (!state["facts"]["tree_worktrees"].as_array()?.contains(&json!(made[0]))).then_some(())
            });
            open_worktree(&mut app, &made[1]);
            app.action("worktree.remove");
            dialog(&mut app, "Remove a worktree?");
            app.click_shown("dialog.option");
            press(&mut app, "action");
            until(&mut app, "wt-delete and its branch are gone", |_| {
                (!r.has_ref("refs/heads/wt-delete")).then_some(())
            });
            // The tree drops its row too before the next click: a row leaving shifts the rows below it.
            until(&mut app, "wt-delete leaves the tree", |state| {
                (!state["facts"]["tree_worktrees"].as_array()?.contains(&json!(made[1]))).then_some(())
            });
        });
        j.step("a dirty worktree: Discard uncommitted changes? Cancel, then Discard and delete", &["AC-MODAL-38"], || {
            for discard in ["cancel", "action"] {
                open_worktree(&mut app, &made[2]);
                app.action("worktree.remove");
                dialog(&mut app, "Remove a worktree?");
                // The core's `dirty` answer opens the next dialog: it may be up before a wait for "no dialog" runs.
                app.click_shown("dialog.btn:action");
                dialog(&mut app, "Discard uncommitted changes?");
                press(&mut app, discard);
            }
            until(&mut app, "wt-dirty's folder is gone", |_| (!dirty_path.exists()).then_some(()));
        });
        j.step("the row's ⋯ menu by mouse: Remove project… opens the dialog, Cancel keeps the project", &[
            "AC-TREE-12", "AC-MODAL-27",
        ], || {
            let project = ok(&inst, &["project", "list"])[0]["id"].as_str().must("project id").to_owned();
            app.hover(&format!("panel.tree.row:{project}"));
            app.click_shown(&format!("panel.tree.row.actions.more:{project}"));
            let key = until(&mut app, "Remove project… in the row menu", |state| {
                results(state).into_iter().find(|k| k.contains("project.remove"))
            });
            app.click_shown(&format!("menu.row:{key}"));
            dialog(&mut app, "Remove a project?");
            press(&mut app, "cancel");
            app.wait(json!({"path": "$.projects", "len": 1}));
        });
        j.step("remove the project: Cancel keeps it, Remove project removes it", &["AC-MODAL-27"], || {
            for button in ["cancel", "action"] {
                open_worktree(&mut app, &main);
                app.action("project.remove");
                dialog(&mut app, "Remove a project?");
                press(&mut app, button);
            }
            app.wait(json!({"path": "$.projects", "len": 0}));
        });
        j.step("Quit: Cancel stays, `Quit, keep them running` keeps the core, Quit ends it", &[
            "AC-TRAY-03", "AC-MODAL-27", "AC-MODAL-40",
        ], || {
            // With a shell at its prompt it would not ask.
            app.add_folder_project("last");
            live_shell(&mut app);
            app.type_text(if cfg!(windows) { "ping -n 600 127.0.0.1\n" } else { "sleep 600\n" });
            eventually("the program in front", PATIENCE, || {
                ok(&inst, &["terminal", "list"])[0]["foreground"].is_string()
            });
            app.tray("quit");
            dialog(&mut app, "Quit zookeepr?");
            press(&mut app, "cancel");
            app.tray("quit");
            dialog(&mut app, "Quit zookeepr?");
            app.click_shown("dialog.btn:alternate");
            assert!(app.wait_exit(PATIENCE).is_some(), "the app quits");
            assert_eq!(inst.daemon().core_status()["live_terminals"], 1, "the program keeps running");
            app.relaunch();
            connected(&mut app);
            app.tray("quit");
            dialog(&mut app, "Quit zookeepr?");
            app.click_shown("dialog.btn:action");
            assert!(app.wait_exit(PATIENCE).is_some(), "the app quits after the stop");
            // The core answers the stop before it exits, and the app quits on the answer.
            eventually("no core is left", PATIENCE, || inst.serve_processes().is_empty());
        });
    }
}

zk_journey! {
    id = "E2E-18", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_18_dialog_then_session_switch(j) {
        let t = two_envs(j);
        ok(&t.a, &["project", "add", s(&t.repo_a.root)]);
        let mut app = launch_two(&t);
        connected(&mut app);
        select_env(&mut app, FAKE);
        open_worktree(&mut app, &main_worktree(&t.b, "lib"));
        let tab_b = live_shell(&mut app);
        let toast = notify_from_shell(&mut app, "zk-switch");
        select_env(&mut app, "native");
        open_worktree(&mut app, &main_worktree(&t.a, "app"));
        live_shell(&mut app);
        let tab_a = working_agent(&mut app, &t.a, "app");

        j.step("a close dialog in native, then a toast click switches to the distro: the dialog goes", &[
            "AC-NOTIF-09", "AC-MODAL-28",
        ], || {
            app.keys_for("tab.close");
            dialog(&mut app, "Close a working agent?");
            app.toast_activate(&toast).must("toast activate");
            let state = app.check_invariants();
            assert_eq!((&state["active_tab"], &state["dialog"]), (&json!(tab_b), &json!(null)), "{state:#}");
        });
        j.step("back in native nothing was closed, and nothing reached the distro", &["AC-MODAL-28"], || {
            select_env(&mut app, "native");
            app.wait(json!({"path": "$.active_tab", "eq": tab_a}));
            let listed = ok(&t.a, &["terminal", "list"]);
            assert!(listed.as_array().must("terminals").iter().any(|x| x["id"] == tab_a.as_str()), "{listed}");
            let listed = ok(&t.b, &["terminal", "list"]);
            assert!(listed.as_array().must("terminals").iter().any(|x| x["id"] == tab_b.as_str()), "{listed}");
        });
        j.step("a close dialog, then a click on the rail through its scrim: it cancels, the environment stays", &[
            "AC-MODAL-28", "AC-MODAL-29",
        ], || {
            app.keys_for("tab.close");
            dialog(&mut app, "Close a working agent?");
            app.click_shown(&format!("rail.env:{FAKE}"));
            let state = app.wait(json!({"path": "$.dialog", "exists": false}));
            assert_eq!((&state["facts"]["env"], &state["active_tab"]), (&json!("native"), &json!(tab_a)), "{state:#}");
        });
        j.step("a close dialog, then its tab closes under it: the dialog goes", &["AC-MODAL-28"], || {
            app.keys_for("tab.close");
            dialog(&mut app, "Close a working agent?");
            ok(&t.a, &["terminal", "close", &tab_a, "--force"]);
            until(&mut app, "the agent's tab leaves the strip", |state| {
                (!state["facts"]["strip"].as_array()?.contains(&json!(tab_a))).then_some(())
            });
            app.wait(json!({"path": "$.dialog", "exists": false}));
        });
    }
}

zk_journey! {
    id = "E2E-18", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_18_add_project_relative_and_home(j) {
        let inst = j.instance(|b| b.git_fixture());
        let home = inst.path("home");
        let app_dir = plain_repo(&inst, &home.join("code").join("app"));
        let lib_dir = plain_repo(&inst, &home.join("code").join("lib"));
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        let roots = |inst: &zookeepr_testkit::Instance| -> Vec<std::path::PathBuf> {
            ok(inst, &["project", "list"])
                .as_array()
                .must("projects")
                .iter()
                .map(|p| std::path::PathBuf::from(p["root"].as_str().must("root")))
                .collect()
        };
        j.step("a relative path resolves against the environment's home", &["AC-STATE-02", "AC-STATE-24"], || {
            app.click_shown("panel.tree.add_project");
            add_project(&mut app, "code/app", 1);
            assert_eq!(roots(&inst), std::slice::from_ref(&app_dir), "stored absolute, in the home");
        });
        j.step("~/ completes the home's folders; a ~ path is added", &["AC-STATE-24"], || {
            app.action("project.add");
            app.wait(json!({"path": "$.palette.path", "eq": "Add project ›"}));
            app.type_text("~/");
            until(&mut app, "the home's folders", |state| {
                let rows = state["palette"]["results"].as_array()?;
                rows.iter().any(|r| r.as_str().is_some_and(|r| r.ends_with("code"))).then_some(())
            });
            app.type_text("code/lib");
            app.keys("enter");
            app.wait(json!({"path": "$.projects", "len": 2}));
            assert_eq!(roots(&inst), [app_dir.clone(), lib_dir.clone()]);
        });
    }
}

zk_journey! {
    id = "E2E-18", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_18_no_tab_without_a_project(j) {
        let inst = j.instance(|b| b.git_fixture());
        let r = repo(&inst, "app");
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        let terminals = |inst: &zookeepr_testkit::Instance| ok(inst, &["terminal", "list"]).as_array().map_or(0, Vec::len);
        j.step("no project: the new-tab chords and + create no tab and no terminal", &[
            "AC-STATE-01", "AC-STATE-05", "AC-TABS-25",
        ], || {
            for action in ["tab.new_shell", "tab.new"] {
                app.keys_for(action);
                let state = app.query();
                assert_eq!(state["tabs"], json!([]), "{action} opened a tab: {state:#}");
                if state["menu"].is_object() || state["palette"].is_object() {
                    app.keys("escape");
                }
            }
            if shows(&app.query(), "tabs.add") {
                app.click("tabs.add");
            }
            let state = app.query();
            assert_eq!(state["tabs"], json!([]), "+ opened a tab: {state:#}");
            assert_eq!(terminals(&inst), 0, "the core has no terminal");
        });
        j.step("a project's tab closes with the project", &["AC-MODAL-27"], || {
            ok(&inst, &["project", "add", s(&r.root)]);
            open_worktree(&mut app, &main_worktree(&inst, "app"));
            live_shell(&mut app);
            app.action("project.remove");
            dialog(&mut app, "Remove a project?");
            press(&mut app, "action");
            app.wait(json!({"path": "$.projects", "len": 0}));
            app.wait(json!({"path": "$.tabs", "len": 0}));
            until(&mut app, "no terminal is left", |_| (terminals(&inst) == 0).then_some(()));
        });
    }
}
