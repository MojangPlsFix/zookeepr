//! E2E-38 · A Linux server over SSH, from adding it to removing it: the real app and its `ssh`, the testkit's `sshd` as the
//! server and the real core there. Everything goes through the window; the journey looks at the server's home only to see
//! what is left at the end.

use std::path::{Path, PathBuf};

use serde_json::json;
use zookeepr_testkit::sshd::HOST;
use zookeepr_testkit::{Must as _, Sshd, skip_without, zk_journey};

use crate::app_steps::{connected, copy, shows};
use crate::env_steps::{echo_product, live_shell, open_worktree, screen_has};
use crate::git_steps::until;
use crate::mouse_steps::{dialog, press};
use crate::server_steps::{SERVER, furnish, launch, tabs};

/// The programs that run from below `dir`.
fn running_from(dir: &Path) -> Vec<PathBuf> {
    let processes = std::fs::read_dir("/proc").must("the processes").flatten();
    let programs = processes.filter_map(|p| std::fs::read_link(p.path().join("exe")).ok());
    programs.filter(|program| program.starts_with(dir)).collect()
}

zk_journey! {
    id = "E2E-38", milestone = "M5", platforms = "linux", tier = "fast",
    fn e2e_38_a_server_from_adding_to_removing(j) {
        let sshd = match Sshd::start() {
            Ok(sshd) => sshd,
            Err(why) => return skip_without("sshd", &why),
        };
        let home = furnish(&sshd).0;
        let inst = j.instance(|b| b);
        let mut app = launch(&inst, &sshd);
        connected(&mut app);

        j.step("`+` on the rail adds the server with one field, installs the core there and connects", &[
            "AC-SSH-40", "AC-RAIL-26", "AC-SSH-12",
        ], || {
            app.click_shown("rail.add");
            app.type_text(HOST);
            app.keys("enter");
            let state = until(&mut app, "the server's core", |state| {
                (state["facts"]["env"] == SERVER && state["phase"] == "connected" && !shows(state, "server"))
                    .then(|| state.clone())
            });
            assert!(state["ask"].is_null(), "a key needs no question: {state:#}");
            let config = std::fs::read_to_string(inst.path("config/config.toml")).must("config.toml");
            assert!(config.contains("[servers.box]\ndestination = \"box\"\n"), "{config}");
        });
        let (shell, agent) = j.step("a project, a shell and an agent there, as in a distro", &["AC-SSH-47"], || {
            app.click_shown("panel.tree.add_project");
            app.wait(json!({"path": "$.palette.path", "eq": "Add project ›"}));
            app.type_text("~/work");
            app.keys("enter");
            let state = until(&mut app, "the worktree", |state| {
                (state["worktrees"].as_array()?.len() == 1).then(|| state.clone())
            });
            open_worktree(&mut app, state["worktrees"][0]["id"].as_str().must("its id"));
            let shell = live_shell(&mut app);
            app.type_text("pwd\n");
            let work = home.join("work").display().to_string();
            until(&mut app, "the server's folder", |state| screen_has(state, &work).then_some(()));
            echo_product(&mut app, 6, 7);
            app.action("tab.new_claude");
            let state = until(&mut app, "the agent's tab", |state| {
                let tabs = tabs(state);
                let active = state["active_tab"].as_str()?;
                (tabs.len() == 2 && active != shell && !active.starts_with("pending:")).then(|| state.clone())
            });
            (shell, state["active_tab"].as_str().must("the agent").to_owned())
        });
        j.step("the window closed and opened again shows both, still running", &["AC-SSH-47"], || {
            app.window_close();
            app.wait(json!({"path": "$.window_open", "eq": false}));
            app.tray("open");
            app.wait(json!({"path": "$.window_open", "eq": true}));
            app.click_shown(&format!("tabs.tab:{shell}"));
            until(&mut app, "what the shell printed", |state| screen_has(state, "zk42").then_some(()));
            echo_product(&mut app, 7, 8);
        });
        j.step("the app started again connects it without a question and finds both", &[
            "AC-SSH-21", "AC-SSH-47",
        ], || {
            app.tray("quit");
            app.wait_exit(zookeepr_testkit::PATIENCE).must("the app quits");
            app = launch(&inst, &sshd);
            let state = until(&mut app, "the server again", |state| {
                (state["facts"]["env"] == SERVER && state["phase"] == "connected" && tabs(state).len() == 2)
                    .then(|| state.clone())
            });
            assert!(state["ask"].is_null() && tabs(&state).contains(&agent), "{state:#}");
            let running = state["facts"]["terminals"].as_array().must("terminals");
            assert!(running.iter().all(|t| t["running"] == true), "{running:#?}");
            echo_product(&mut app, 8, 9);
        });
        j.step("removed with the tick, nothing of zookeepr is left on it", &["AC-SSH-42", "AC-SSH-43"], || {
            let root = home.join(".zookeepr-home");
            assert!(!running_from(&root).is_empty(), "the core runs there");
            app.action("server.remove");
            let state = dialog(&mut app, &copy("confirm_title_remove_server"));
            let body = state["dialog"]["body"].as_str().must("the question");
            assert!(body.starts_with("1 agent and 1 terminal are still running on box"), "{body}");
            app.click_shown("dialog.option");
            press(&mut app, "action");
            until(&mut app, "the server gone from the rail", |state| {
                (state["rail"].as_array()?.len() == 1 && state["facts"]["env"] == "native").then_some(())
            });
            zookeepr_testkit::eventually("nothing runs there", zookeepr_testkit::PATIENCE, || {
                running_from(&root).is_empty()
            });
            let left: Vec<_> = std::fs::read_dir(&root).must("the parent of the test's own root").flatten().collect();
            assert!(left.is_empty(), "{left:?}");
            let config = std::fs::read_to_string(inst.path("config/config.toml")).must("config.toml");
            assert!(!config.contains("[servers.box]"), "{config}");
            assert!(!inst.path("state/envs/ssh-box.json").exists());
        });
    }
}
