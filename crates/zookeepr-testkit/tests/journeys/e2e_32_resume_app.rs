//! E2E-32 · Resume and CLI spawns through the real app (M3): the paths E2E-04 and the UI harness check only in
//! parts, driven end to end with the app invariants after every step.
//!
//! `e2e_32_crash_resume_takes_keys`: the daemon is killed under the visible shell tab. Keys typed while the app is
//! disconnected go nowhere, not even after the reconnect (D46, I23); once the replacement resumes the shell, the
//! same tab repaints and takes keys (I4), and the agent comes back as `--resume <id>` (D41, I21).
//!
//! `e2e_32_cli_spawns_never_steal_focus`: while the user types into a shell, the CLI opens a shell in the same
//! worktree, one in another worktree, one in the other environment and an agent; the environment, tree selection,
//! visible tab and keyboard focus never move and every key lands in the shell (D44, I24).

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::zk_journey;

use crate::app_steps::{connected, wait_no_connection_banner};
use crate::env_steps::{
    FAKE, echo_product, fake_claude, launch_two, live_shell, main_worktree, open_worktree, two_envs,
};
use crate::git_steps::{id_of, ok, s, until};
use crate::life_steps::{
    argv, focus_facts, kill9, launch, on_screen, reconnected, running, spawn_claude, type_while, worktree_path,
};

/// Typed while the app is disconnected; it must never reach a PTY.
const FROZEN: &str = "zkfrozen";

zk_journey! {
    id = "E2E-32", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_32_crash_resume_takes_keys(j) {
        let inst = j.instance(|b| b.virtual_clock().fake_harnesses(&["claude"]));
        fake_claude(&inst);
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        let dir = app.add_folder_project("app");
        let shell = live_shell(&mut app);
        echo_product(&mut app, 6, 7);
        let (agent, session) = spawn_claude(&inst, s(&dir));
        until(&mut app, "the agent's tab in the strip", |state| {
            state["facts"]["strip"].as_array()?.contains(&json!(agent)).then_some(())
        });
        let spawn_lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(inst.layout().spawn_lock())
            .expect("open spawn.lock");

        let old = j.step(
            "kill -9 while the test holds spawn.lock: the tab freezes, and keys typed now are not sent",
            &["AC-STATE-08"],
            || {
                spawn_lock.lock().expect("hold spawn.lock");
                let old = kill9(&inst);
                let state = app.wait(json!({"path": "$.banners", "contains": "disconnected"}));
                assert_eq!(state["active_tab"], shell.as_str(), "the tab stays: {state:#}");
                app.type_text(FROZEN);
                old
            },
        );

        j.step(
            "the replacement starts as a crash; the same tab resumes, repaints and takes keys; the frozen keys never arrive",
            &["AC-PERSIST-13", "AC-STATE-10", "AC-STATE-08"],
            || {
                spawn_lock.unlock().expect("release spawn.lock");
                let daemon = reconnected(&mut app, &inst, &old);
                assert_eq!(daemon.core_status()["start_class"], "crash");
                running(&inst, &shell);
                wait_no_connection_banner(&mut app);
                app.wait(json!({"path": "$.active_tab", "eq": shell}));
                // I4: attached, mirrored, the prompt painted; the probe's keys echo.
                app.check_invariants();
                echo_product(&mut app, 7, 8);
                let state = app.query();
                assert!(!on_screen(&state, FROZEN), "keys typed while disconnected reached the shell: {state:#}");
                let read = ok(&inst, &["terminal", "read", &shell]);
                assert!(!read["text"].as_str().expect("text").contains(FROZEN), "{read}");
            },
        );

        j.step("the agent resumes with --resume <id> and no typed bytes; its tab and the shell's stay live", &[
            "AC-RESUME-01",
        ], || {
            running(&inst, &agent);
            let resumed = launch(&inst, &agent, 1);
            assert_eq!(argv(&resumed), ["--resume", session.as_str()], "{resumed}");
            assert_eq!((&resumed["prompt"], &resumed["stdin_bytes_first_50ms"]), (&Value::Null, &json!(0)), "{resumed}");
            app.click_shown(&format!("tabs.tab:{agent}"));
            app.wait(json!({"path": "$.active_tab", "eq": agent}));
            app.check_invariants();
            app.click_shown(&format!("tabs.tab:{shell}"));
            app.wait(json!({"path": "$.active_tab", "eq": shell}));
            app.check_invariants();
            echo_product(&mut app, 8, 9);
        });
        drop(app);
        inst.assert_sentinels_untouched();
    }
}

zk_journey! {
    id = "E2E-32", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_32_cli_spawns_never_steal_focus(j) {
        let t = two_envs(j);
        ok(&t.a, &["project", "add", s(&t.repo_a.root)]);
        let other = id_of(&ok(&t.a, &["worktree", "create", "wt-other", "--project", "app"])["worktree"]);
        let main = main_worktree(&t.a, "app");
        let (main_path, other_path) = (worktree_path(&t.a, "app", &main), worktree_path(&t.a, "app", &other));
        let lib_path = worktree_path(&t.b, "lib", &main_worktree(&t.b, "lib"));
        let mut app = launch_two(&t);
        connected(&mut app);
        open_worktree(&mut app, &main);
        let tab = live_shell(&mut app);
        let seen = focus_facts(&app.query());
        let id = |r: &Value| r["id"].as_str().expect("terminal id").to_owned();

        j.step("a shell the CLI opens in the same worktree joins the strip; every key lands in the shell", &[
            "AC-KEY-11",
        ], || {
            type_while(&mut app, &t.a, &["terminal", "new", "--cwd", &main_path], |state, r| {
                state["facts"]["strip"].as_array().is_some_and(|ts| ts.contains(&json!(id(r))))
            });
        });
        j.step("a shell in another worktree: the tree stays on the shell's worktree", &["AC-KEY-11"], || {
            type_while(&mut app, &t.a, &["terminal", "new", "--cwd", &other_path], |state, r| {
                let known = state["facts"]["terminals"].as_array().is_some_and(|ts| ts.iter().any(|x| x["id"] == id(r)));
                let strip = state["facts"]["strip"].as_array().is_some_and(|ts| ts.contains(&json!(id(r))));
                known && !strip
            });
        });
        j.step("a shell in the other environment: the rail stays on native", &["AC-KEY-11"], || {
            let r = type_while(&mut app, &t.b, &["terminal", "new", "--cwd", &lib_path], |_, _| true);
            let listed = ok(&t.b, &["terminal", "list"]);
            assert!(listed.as_array().is_some_and(|ts| ts.iter().any(|x| x["id"] == id(&r))), "{listed}");
            let state = app.query();
            assert_eq!(state["facts"]["env"], "native", "not {FAKE}: {state:#}");
        });
        j.step("an agent the CLI spawns in the same worktree: a tab, never the visible one", &["AC-KEY-11"], || {
            type_while(&mut app, &t.a, &["agent", "spawn", "claude", "--cwd", &main_path], |state, r| {
                let t = r["terminal"]["id"].as_str().expect("terminal id");
                state["facts"]["strip"].as_array().is_some_and(|ts| ts.contains(&json!(t)))
            });
        });
        j.step("the shell is still the visible tab and runs what is typed", &["AC-KEY-11"], || {
            let state = app.check_invariants();
            assert_eq!(focus_facts(&state), seen, "{state:#}");
            assert_eq!(state["active_tab"], tab.as_str(), "{state:#}");
            echo_product(&mut app, 5, 9);
        });
    }
}
