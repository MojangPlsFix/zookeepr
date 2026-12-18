//! E2E-30 · Two environments across focus requests, a stopped distro, the window's lifecycle and a core restart:
//! the real app with `native` and the pseudo distro `wsl:Fake` (a second instance's daemon, `ZOOKEEPR_TEST_ENVS`),
//! with the app invariants checked after every step. Each test follows one path:
//! - a tab the distro's CLI creates without `--focus` changes nothing; with `--focus` the app selects the distro,
//!   its worktree and the tab, also from the tray with `--worktree` (I24);
//! - a stopped distro shows its cached lists; new tab, close and remove reach no core, native's least of all; its
//!   start asks first (D37, D42);
//! - closing the window keeps both bridges with no attachment; Open and an app crash's relaunch come back on the
//!   same environment and tab (I5, I16);
//! - native's core restarts while the distro shows a tab, which stays live (D11).

use std::time::Duration;

use serde_json::json;
use zookeepr_testkit::{Must, PATIENCE, procs, zk_journey};

use crate::app_steps::{connected, connection_banners, shows};
use crate::env_steps::{
    FAKE, echo_product, launch_two, live_shell, main_worktree, open_worktree, screen_has, select_env, two_envs,
};
use crate::envs2_steps::{
    attached, daemon_app, env_facts, kill_core, launch_stopped, project_ids, rail, running, terminal_ids,
};
use crate::git_steps::{id_of, ok, s, until};

zk_journey! {
    id = "E2E-30", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_30_focus_from_the_other_env(j) {
        let t = two_envs(j);
        ok(&t.a, &["project", "add", s(&t.repo_a.root)]);
        let wt_b = main_worktree(&t.b, "lib");
        let side_b = id_of(&ok(&t.b, &["worktree", "create", "side", "--project", "lib"])["worktree"]);
        let mut app = launch_two(&t);
        connected(&mut app);
        let wt_a = main_worktree(&t.a, "app");
        open_worktree(&mut app, &wt_a);
        let tab_a = live_shell(&mut app);

        let quiet = j.step("a tab from the distro's CLI without --focus: native, its tab and its keys stay", &[
            "AC-KEY-11",
        ], || {
            let made = ok(&t.b, &["terminal", "new", "--worktree", &wt_b]);
            assert_eq!(made["focused"], false, "{made}");
            echo_product(&mut app, 5, 11);
            let state = app.check_invariants();
            assert_eq!(
                (&state["facts"]["env"], &state["selected_worktree"], &state["active_tab"], &state["focus"]),
                (&json!("native"), &json!(wt_a), &json!(tab_a), &json!(true)),
                "{state:#}"
            );
            id_of(&made)
        });
        j.step("--focus in another worktree of the distro: the app shows the distro, that worktree and the tab, live", &[
            "AC-KEY-12", "AC-RAIL-14",
        ], || {
            let made = ok(&t.b, &["terminal", "new", "--worktree", &side_b, "--focus"]);
            let tab = id_of(&made);
            let state = until(&mut app, "the distro's new tab shown", |state| {
                (state["facts"]["env"] == FAKE && state["active_tab"] == tab.as_str()).then(|| state.clone())
            });
            assert_eq!(state["selected_worktree"], side_b.as_str(), "the tab's worktree: {state:#}");
            app.check_invariants();
            echo_product(&mut app, 6, 11);
            let state = app.query();
            assert_eq!(attached(&state, "native"), Vec::<String>::new(), "native is not shown: {state:#}");
        });
        j.step("tray-only, native selected: --focus in the distro's other worktree opens the window on that tab", &[
            "AC-KEY-12", "AC-TRAY-01",
        ], || {
            select_env(&mut app, "native");
            app.wait(json!({"path": "$.active_tab", "eq": tab_a}));
            app.window_close();
            let state = app.wait(json!({"path": "$.window_open", "eq": false}));
            for env in ["native", FAKE] {
                assert_eq!(attached(&state, env), Vec::<String>::new(), "{env} tray-only: {state:#}");
            }
            let made = ok(&t.b, &["terminal", "new", "--worktree", &wt_b, "--focus"]);
            let tab = id_of(&made);
            app.wait(json!({"path": "$.window_open", "eq": true}));
            let state = until(&mut app, "the window on the distro's main worktree and tab", |state| {
                (state["facts"]["env"] == FAKE && state["selected_worktree"] == wt_b.as_str() && state["active_tab"] == tab.as_str())
                    .then(|| state.clone())
            });
            assert_eq!(rail(&state, FAKE)["selected"], true, "{state:#}");
            assert!(state["facts"]["strip"].as_array().must("strip").contains(&json!(quiet)), "{state:#}");
            app.check_invariants();
            echo_product(&mut app, 7, 11);
        });
    }
}

zk_journey! {
    id = "E2E-30", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_30_stopped_env_snapshot(j) {
        let t = two_envs(j);
        ok(&t.a, &["project", "add", s(&t.repo_a.root)]);
        let (wt_a, wt_b) = (main_worktree(&t.a, "app"), main_worktree(&t.b, "lib"));
        let lib = project_ids(&t.b);
        let (tab_a, tab_b) = {
            let mut app = launch_two(&t);
            connected(&mut app);
            open_worktree(&mut app, &wt_a);
            let tab_a = live_shell(&mut app);
            select_env(&mut app, FAKE);
            open_worktree(&mut app, &wt_b);
            let tab_b = live_shell(&mut app);
            echo_product(&mut app, 3, 13);
            select_env(&mut app, "native");
            app.tray("quit");
            assert!(app.wait_exit(PATIENCE).is_some(), "Quit exits the app");
            (tab_a, tab_b)
        };
        // The distro stops with everything in it.
        kill_core(&t.b);
        let (a_terminals, a_projects) = (terminal_ids(&t.a), project_ids(&t.a));
        let mut app = launch_stopped(&t);
        connected(&mut app);

        j.step("a stopped distro is listed stopped, and nothing starts its core", &["AC-STATE-06"], || {
            let state = app.wait(json!({"path": "$.active_tab", "eq": tab_a}));
            assert_eq!(rail(&state, FAKE)["state"], "Stopped", "{state:#}");
            assert_eq!(env_facts(&state, FAKE)["linked"], false, "{state:#}");
            assert!(t.b.serve_processes().is_empty(), "no core serve for the stopped distro");
        });
        j.step("click it: its cached tree and tab, and the Start notice", &["AC-STATE-06", "AC-STATE-25"], || {
            let state = select_env(&mut app, FAKE);
            let state = if shows(&state, "panel.notice:stopped") {
                state
            } else {
                until(&mut app, "the stopped notice", |state| shows(state, "panel.notice:stopped").then(|| state.clone()))
            };
            let facts = &state["facts"];
            assert_eq!((&facts["tree_projects"], &facts["stale"]), (&json!(lib), &json!(true)), "{state:#}");
            assert!(facts["tree_worktrees"].as_array().must("tree").contains(&json!(wt_b)), "{state:#}");
            app.click_shown(&format!("panel.tree.row:{wt_b}"));
            let state = until(&mut app, "the cached tab", |state| {
                state["facts"]["strip"].as_array()?.contains(&json!(tab_b)).then(|| state.clone())
            });
            assert!(shows(&state, "panel.notice.action:stopped"), "{state:#}");
        });
        j.step("new tab, close and remove reach no core: the distro stays stopped, native unchanged", &[
            "AC-STATE-06",
        ], || {
            let strip = app.query()["facts"]["strip"].clone();
            for action in ["tab.new_shell", "tab.close"] {
                app.keys_for(action);
                let state = app.query();
                assert_eq!(state["facts"]["strip"], strip, "{action}: {state:#}");
                assert_eq!(state["facts"]["pending"], json!([]), "{action}: {state:#}");
                assert_eq!(state["dialog"], json!(null), "{action}: {state:#}");
            }
            app.action("project.remove");
            let state = app.query();
            if state["dialog"].is_object() {
                app.click_shown("dialog.btn:action");
                app.wait(json!({"path": "$.dialog", "exists": false}));
            }
            let state = app.check_invariants();
            assert_eq!(state["facts"]["tree_projects"], json!(lib), "the cached project stays: {state:#}");
            assert!(t.b.serve_processes().is_empty(), "nothing started the distro's core");
            assert_eq!((terminal_ids(&t.a), project_ids(&t.a)), (a_terminals.clone(), a_projects.clone()), "native untouched");
        });
        j.step("Start asks first; confirmed, the distro connects and its tab comes back live", &["AC-STATE-06"], || {
            app.click_shown("panel.notice.action:stopped");
            let state = app.wait(json!({"path": "$.palette", "exists": true}));
            assert!(t.b.serve_processes().is_empty(), "no start before the confirmation: {state:#}");
            app.keys("enter");
            app.wait(json!({"path": "$.facts.phase", "eq": "connected"}));
            until(&mut app, "the distro's tab resumed", |_| running(&t.b, &tab_b).then_some(()));
            app.click_shown(&format!("tabs.tab:{tab_b}"));
            app.wait(json!({"path": "$.active_tab", "eq": tab_b}));
            app.check_invariants();
            echo_product(&mut app, 4, 13);
            assert_eq!((terminal_ids(&t.a), project_ids(&t.a)), (a_terminals.clone(), a_projects.clone()), "native untouched");
        });
    }
}

zk_journey! {
    id = "E2E-30", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_30_close_reopen_two_envs(j) {
        let t = two_envs(j);
        ok(&t.a, &["project", "add", s(&t.repo_a.root)]);
        let mut app = launch_two(&t);
        connected(&mut app);
        open_worktree(&mut app, &main_worktree(&t.a, "app"));
        let tab_a = live_shell(&mut app);
        select_env(&mut app, FAKE);
        open_worktree(&mut app, &main_worktree(&t.b, "lib"));
        let tab_b = live_shell(&mut app);
        echo_product(&mut app, 2, 17);
        let bridges = app.bridges();
        assert_eq!(bridges.len(), 2, "a bridge per environment: {bridges:?}");

        j.step("window close: both bridges stay, neither environment keeps an attachment or a visible view", &[
            "AC-TRAY-01", "AC-CORE-41",
        ], || {
            app.window_close();
            let state = app.wait(json!({"path": "$.window_open", "eq": false}));
            for env in ["native", FAKE] {
                assert_eq!(attached(&state, env), Vec::<String>::new(), "{env}: {state:#}");
            }
            assert!(app.wait_exit(Duration::ZERO).is_none(), "the app keeps running");
            assert_eq!(app.bridges(), bridges, "the same bridges, no reconnect");
            for inst in [&t.a, &t.b] {
                let (view, attached) = daemon_app(inst);
                assert_eq!(attached, true, "each core still counts the app");
                assert_eq!(view["focused"], false, "{view}");
                assert!(view.get("visible_terminal").is_none_or(serde_json::Value::is_null), "{view}");
            }
        });
        j.step("tray open: the distro and its tab again, live; native's tab too", &["AC-TRAY-03", "AC-CORE-41"], || {
            app.tray("open");
            app.wait(json!({"path": "$.window_open", "eq": true}));
            let state = app.wait(json!({"path": "$.active_tab", "eq": tab_b}));
            assert_eq!(state["facts"]["env"], FAKE, "{state:#}");
            let state = app.check_invariants();
            assert!(screen_has(&state, "zk34"), "the history: {state:#}");
            echo_product(&mut app, 3, 17);
            assert_eq!(attached(&app.query(), "native"), Vec::<String>::new());
            select_env(&mut app, "native");
            app.wait(json!({"path": "$.active_tab", "eq": tab_a}));
            app.check_invariants();
            echo_product(&mut app, 4, 17);
            select_env(&mut app, FAKE);
            app.wait(json!({"path": "$.active_tab", "eq": tab_b}));
            assert_eq!(app.bridges(), bridges, "the same bridges, no reconnect");
        });
        j.step("app kill -9: both bridges end and both cores drop the app; the relaunch shows the distro's tab, live", &[
            "AC-CORE-39", "AC-RAIL-19",
        ], || {
            let starts: Vec<(u32, u64)> = bridges.iter().map(|(_, pid)| (*pid, procs::start_time(*pid).must("bridge runs"))).collect();
            // The selection reaches `ui.json` on the app's debounce (its virtual clock); a kill -9 before it fires
            // relaunches on what was saved before, which is the product's behaviour, not this step's question.
            let worktree = app.query()["selected_worktree"].clone();
            app.advance(Duration::from_millis(600));
            let ui = t.a.state().join("ui.json");
            zookeepr_testkit::eventually("ui.json holds the distro's tab", PATIENCE, || {
                std::fs::read_to_string(&ui)
                    .ok()
                    .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                    .is_some_and(|doc| {
                        doc["selected_env"] == FAKE
                            && doc["selection"][FAKE]["worktree"] == worktree
                            && doc["selection"][FAKE]["tab_per_worktree"][worktree.as_str().unwrap_or_default()]
                                == tab_b.as_str()
                    })
            });
            app.kill();
            until_gone(&starts);
            for inst in [&t.a, &t.b] {
                zookeepr_testkit::wait_for("the core drops the app", PATIENCE, || (daemon_app(inst).1 == false).then_some(()));
            }
            app.relaunch();
            let state = until(&mut app, "the distro's tab after the relaunch", |state| {
                (state["facts"]["env"] == FAKE && state["active_tab"] == tab_b.as_str() && state["facts"]["phase"] == "connected")
                    .then(|| state.clone())
            });
            assert_eq!(attached(&state, "native"), Vec::<String>::new(), "{state:#}");
            app.check_invariants();
            echo_product(&mut app, 5, 17);
        });
    }
}

/// Waits until every `(pid, start time)` process has ended.
fn until_gone(processes: &[(u32, u64)]) {
    zookeepr_testkit::wait_for("the bridges end", PATIENCE, || {
        processes
            .iter()
            .all(|(pid, start)| !procs::alive(*pid, *start))
            .then_some(())
    });
}

zk_journey! {
    id = "E2E-30", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_30_restart_core_keeps_the_other_env_live(j) {
        let t = two_envs(j);
        ok(&t.a, &["project", "add", s(&t.repo_a.root)]);
        let mut app = launch_two(&t);
        connected(&mut app);
        open_worktree(&mut app, &main_worktree(&t.a, "app"));
        let tab_a = live_shell(&mut app);
        echo_product(&mut app, 2, 19);
        select_env(&mut app, FAKE);
        open_worktree(&mut app, &main_worktree(&t.b, "lib"));
        let tab_b = live_shell(&mut app);
        let distro = t.b.daemon();

        let new = j.step("native's core restarts while the distro shows its tab: the distro's tab stays live throughout", &[
            "AC-TERM-08", "AC-CLI-41",
        ], || {
            let old = t.a.daemon();
            let restarted = ok(&t.a, &["core", "restart"]);
            assert_eq!(restarted["restarted"], true, "{restarted}");
            echo_product(&mut app, 3, 19);
            let new = t.a.daemon().pid;
            assert_ne!(new, old.pid, "a new native core");
            let state = until(&mut app, "native connected to its new core", |state| {
                (env_facts(state, "native")["phase"] == "connected").then(|| state.clone())
            });
            assert_eq!(t.b.daemon().pid, distro.pid, "the distro's core is untouched");
            assert_eq!((&state["facts"]["env"], &state["active_tab"]), (&json!(FAKE), &json!(tab_b)), "{state:#}");
            assert_eq!(connection_banners(&state), Vec::<String>::new(), "{state:#}");
            app.check_invariants();
            echo_product(&mut app, 4, 19);
            new
        });
        j.step("back in native: its tab was resumed by the new core and takes input", &["AC-RAIL-14", "AC-CLI-41"], || {
            until(&mut app, "native's shell resumed", |_| running(&t.a, &tab_a).then_some(()));
            select_env(&mut app, "native");
            until(&mut app, "native on its new core", |state| {
                (state["core_pid"] == new && state["phase"] == "connected").then_some(())
            });
            app.wait(json!({"path": "$.active_tab", "eq": tab_a}));
            app.check_invariants();
            echo_product(&mut app, 5, 19);
        });
    }
}
