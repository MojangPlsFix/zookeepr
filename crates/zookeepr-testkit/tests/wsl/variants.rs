//! The WSL variants of E2E-03, E2E-04, E2E-14 and E2E-15 (testing/E2E.md §3.2, §3.3), `wsl` (WSL1 in CI, and WSL2):
//! the same observations through a real distro's core and `wsl.exe` bridge. Each test keeps the distro running with a
//! `wsl.exe` of its own (WSL1's keeper lives in the app's bridge session, §3.3).

use std::time::{Duration, Instant};

use serde_json::json;
use zookeepr_testkit::wsl::{Distro, WslSide};
use zookeepr_testkit::{Must, PATIENCE, wait_for, zk_journey};

use crate::app_steps::connected;
use crate::e2e_22::{HOLD_PLAN, resumed, running_again, shell_and_agent};
use crate::env_steps::{echo_product, live_shell, open_worktree, screen_has};
use crate::envs2_steps::rail;
use crate::git_steps::until;
use crate::steps::{Held, distro_repo, hold, launch_real, select_and_start};

/// The app connected to the distro, with a git project in it opened in the tree.
fn app_in_distro(
    inst: &zookeepr_testkit::Instance,
    distro: &Distro,
    side: &WslSide,
) -> (zookeepr_testkit::app_driver::AppDriver, Held, String) {
    let held = hold(distro);
    let mut app = launch_real(inst, &[distro]);
    connected(&mut app);
    select_and_start(&mut app, distro);
    let repo = distro_repo(side, "lib");
    let project = side.ok(&["project", "add", &repo]);
    let id = project["id"].as_str().must("project id").to_owned();
    let worktree = side
        .ok(&["worktree", "list", "--project", &id])
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["main"] == true))
        .and_then(|w| w["id"].as_str())
        .must("main worktree")
        .to_owned();
    open_worktree(&mut app, &worktree);
    (app, held, repo)
}

zk_journey! {
    id = "E2E-03", milestone = "M2", platforms = "wsl", tier = "full",
    fn e2e_03_wsl_close_reopen_full(j) {
        let inst = j.instance(|b| b);
        let distro = Distro::main();
        let side = WslSide::prepare(&inst, &distro, &[], &[]);
        let (mut app, _held, repo) = app_in_distro(&inst, &distro, &side);
        let tab = live_shell(&mut app);
        // The trap: a Ctrl+C that comes as a `sleep` ends finds nobody in front, and a bare loop goes on (bash alone: 10 of
        // 1200).
        app.type_text(
            "sh -c 'trap \"exit 130\" INT; i=0; while :; do i=$((i+1)); echo zk-tick-$i; sleep 0.05; done'\n",
        );
        until(&mut app, "the ticks", |s| screen_has(s, "zk-tick-").then_some(()));

        j.step("window closed: the WSL tab keeps running and a probe gets one reply per query", &[
            "AC-TRAY-01", "AC-CORE-01", "AC-VT-12",
        ], || {
            app.window_close();
            app.wait(json!({"path": "$.window_open", "eq": false}));
            let ticks = || side.ok(&["terminal", "read", &tab, "--lines", "5"]).to_string();
            let before = ticks();
            wait_for("the ticks go on with the window closed", PATIENCE, || (ticks() != before).then_some(()));
            let out = side.path("test/probe.txt");
            side.ok(&["terminal", "new", "--cwd", &repo, "--", &side.path("fakebin/zk-probe"), "--out", &out]);
            let text = wait_for("the probe's report", PATIENCE, || {
                let t = side.read("test/probe.txt");
                t.contains("result=").then_some(t)
            });
            assert!(text.contains("result=PASS"), "zk-probe:\n{text}");
        });

        j.step("reopened: the tab repaints and still takes input", &["AC-TRAY-01", "AC-CORE-01"], || {
            app.tray("open");
            app.wait(json!({"path": "$.window_open", "eq": true}));
            app.click_shown(&format!("tabs.tab:{tab}"));
            app.wait(json!({"path": "$.active_tab", "eq": tab}));
            until(&mut app, "the ticks repainted", |s| screen_has(s, "zk-tick-").then_some(()));
            app.keys("ctrl-c");
            echo_product(&mut app, 7, 9);
        });
    }
}

zk_journey! {
    id = "E2E-04", milestone = "M3", platforms = "wsl", tier = "full",
    fn e2e_04_wsl_crash_resume_full(j) {
        let inst = j.instance(|b| b);
        let distro = Distro::main();
        let side = WslSide::prepare(&inst, &distro, &["claude"], &[]);
        let (mut app, _held, repo) = app_in_distro(&inst, &distro, &side);
        let (shell, agent) = shell_and_agent(&side, &repo);

        j.step("kill -9 of the distro's core and its PTY holder (a loss, as a crash of both): the app's reconnect starts a new core, the shell and the agent resume", &[
            "AC-PERSIST-13", "AC-RESUME-01",
        ], || {
            let old = side.pids("core serve");
            assert_eq!(old.len(), 1, "{:?}", side.processes());
            let holders = side.pids("core holder");
            assert!(!holders.is_empty(), "a holder runs the terminals: {:?}", side.processes());
            side.kill9(old[0]);
            for holder in holders {
                side.kill9(holder);
            }
            wait_for("a new core", PATIENCE * 3, || {
                let now = side.pids("core serve");
                (now.len() == 1 && now[0] != old[0]).then_some(())
            });
            app.wait_within(json!({"path": "$.phase", "eq": "connected"}), Duration::from_secs(60));
            running_again(&side, &shell);
            running_again(&side, &agent);
            resumed(&side, &agent);
        });
    }
}

zk_journey! {
    id = "E2E-14", milestone = "M2", platforms = "wsl", tier = "full",
    fn e2e_14_wsl_flood_full(j) {
        let inst = j.instance(|b| b);
        let distro = Distro::main();
        let side = WslSide::prepare(&inst, &distro, &[], &[]);
        let (mut app, _held, _repo) = app_in_distro(&inst, &distro, &side);
        let flood = side.path("test/flood.bin");
        side.distro().sh(&format!("{} --ansi-mix 10485760 --seed 7 > {flood}", side.path("fakebin/zk-emit")));
        live_shell(&mut app);

        j.step("10 MB through the WSL tab: the app keeps answering, and the tab takes input afterwards", &["AC-PERF-09"], || {
            // Quoted, so that the typed line is not taken for the end: what is typed into the flood is echoed into its
            // escape sequences, and `ESC [` with the `c` of `echo` asks the terminal what it is.
            app.type_text(&format!("cat {flood}; echo zk-flood\"\"-done\n"));
            let start = Instant::now();
            loop {
                let state = app.query();
                if screen_has(&state, "zk-flood-done") {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(120), "the flood did not end: {state:#}");
                app.idle();
            }
            echo_product(&mut app, 8, 13);
        });
    }
}

zk_journey! {
    id = "E2E-15", milestone = "M3", platforms = "wsl", tier = "full",
    fn e2e_15_wsl_attention_full(j) {
        let inst = j.instance(|b| b);
        let distro = Distro::main();
        let side = WslSide::prepare(&inst, &distro, &["claude"], &[]);
        let (mut app, _held, repo) = app_in_distro(&inst, &distro, &side);
        side.fake_plan(HOLD_PLAN.0, &[("hold.zkfake", HOLD_PLAN.1)]);
        let agent = side.ok(&["agent", "spawn", "claude", "--cwd", &repo])["terminal"]["id"]
            .as_str()
            .must("agent id")
            .to_owned();
        let pid = side.launch_of(&agent)["pid"].as_u64().must("pid");
        app.click_shown("rail.env:native");
        app.wait(json!({"path": "$.facts.env", "eq": "native"}));

        j.step("the distro's blocked agent: Attention lists it, the title counts it, its rail badge reads 1", &[
            "AC-PANEL-20", "AC-RAIL-07", "AC-NOTIF-10",
        ], || {
            side.ctl(pid, "emit 7501 state=blocked app=claude msg=\"zk blocked\"");
            let id = distro.env_id();
            let state = until(&mut app, "the blocked agent counted", |s| {
                (s["title"] == "(1) zookeepr" && (rail(s, &id)["badge"] == "1" || rail(s, &id)["badge"] == 1)).then(|| s.clone())
            });
            let rows = state["attention"].as_array().must("attention");
            assert!(rows.iter().any(|r| r["env"] == id.as_str() && r["tab"] == agent.as_str()), "{state:#}");
        });
    }
}
