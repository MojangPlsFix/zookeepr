//! E2E-22 · Distro stop and start (testing/E2E.md §3.3). The `wsl` test (WSL1 in CI, and WSL2): `wsl --terminate`
//! of the unselected distro ends its bridge, the app draws it stopped from its snapshot and boots nothing; selecting
//! and starting it connects a new core whose start class is `crash` and which resumes the shell and the fake agent.
//! The `wsl2` test: after `wsl --shutdown` (a new kernel boot id) the start class is `reboot` and both resume.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_testkit::fake_harness::launch_argv;
use zookeepr_testkit::wsl::{Distro, WslSide, shutdown};
use zookeepr_testkit::{Must, PATIENCE, wait_for, zk_journey};

use crate::app_steps::connected;
use crate::env_steps::select_env;
use crate::envs2_steps::rail;
use crate::git_steps::until;
use crate::steps::{distro_repo, hold, launch_real, observe, select_and_start};

/// The fake `claude` of these journeys: it prints `ready` and waits for its control channel.
pub const HOLD_PLAN: (&str, &str) = ("[default]\nscript = \"hold.zkfake\"\n", "print ready\nwait ctl\n");

/// A shell and a fake `claude` in the distro's repository; their terminal ids.
pub fn shell_and_agent(side: &WslSide, repo: &str) -> (String, String) {
    side.fake_plan(HOLD_PLAN.0, &[("hold.zkfake", HOLD_PLAN.1)]);
    let shell = side.ok(&["terminal", "new", "--cwd", repo])["id"]
        .as_str()
        .must("shell id")
        .to_owned();
    let agent = side.ok(&["agent", "spawn", "claude", "--cwd", repo])["terminal"]["id"]
        .as_str()
        .must("agent id")
        .to_owned();
    side.launch_of(&agent);
    (shell, agent)
}

/// Waits until the side's core runs terminal `id` again after a restart; a failure says what the core has of it.
#[track_caller]
pub fn running_again(side: &WslSide, id: &str) {
    let start = Instant::now();
    loop {
        let list = side.ok(&["terminal", "list"]);
        let row = list.as_array().and_then(|rows| rows.iter().find(|row| row["id"] == id));
        if row.is_some_and(|row| row["running"] == true) {
            return;
        }
        assert!(
            start.elapsed() < PATIENCE,
            "{id} does not run again: {list:#}\nrecords: {}\nprocesses: {:?}\ncore log:\n{}",
            side.read("state/workspace.json"),
            side.processes(),
            side.read("state/core.log"),
        );
        std::thread::sleep(zookeepr_testkit::POLL);
    }
}

/// The newest launch of the agent `id` resumes its session (`claude --resume <uuid>`).
pub fn resumed(side: &WslSide, id: &str) -> Vec<String> {
    let launch: Value = wait_for(&format!("{id} relaunched"), PATIENCE, || {
        let mine: Vec<Value> = side
            .launches()
            .into_iter()
            .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == id)
            .collect();
        (mine.len() >= 2).then(|| mine[mine.len() - 1].clone())
    });
    let argv = launch_argv(&launch);
    assert_eq!(argv.first().map(String::as_str), Some("--resume"), "{launch}");
    argv
}

zk_journey! {
    id = "E2E-22", milestone = "M3", platforms = "wsl", tier = "full",
    fn e2e_22_terminate_full(j) {
        let inst = j.instance(|b| b);
        let distro = Distro::main();
        let side = WslSide::prepare(&inst, &distro, &["claude"], &[]);
        let held = hold(&distro);
        let mut app = launch_real(&inst, &[&distro]);
        connected(&mut app);
        select_and_start(&mut app, &distro);
        let repo = distro_repo(&side, "lib");
        side.ok(&["project", "add", &repo]);
        let (shell, agent) = shell_and_agent(&side, &repo);
        select_env(&mut app, "native");
        let id = distro.env_id();
        let boot = distro.sh("cat /proc/sys/kernel/random/boot_id");

        j.step("terminate the unselected distro: its bridge ends, it is drawn stopped from its snapshot, and stays down", &[
            "AC-STATE-06", "AC-STATE-25", "AC-WSL-21",
        ], || {
            drop(held);
            distro.terminate();
            wait_for("the distro's bridge gone", PATIENCE, || {
                (!app.bridges().iter().any(|(e, _)| *e == id)).then_some(())
            });
            until(&mut app, "the distro drawn stopped", |s| (rail(s, &id)["state"] == "Stopped").then_some(()));
            observe(&mut app, "the unselected distro stays stopped", Duration::from_secs(10), || !distro.is_running());
        });

        j.step("selected and started: a new core of the same boot (crash) resumes the shell and the agent", &[
            "AC-STATE-07",
        ], || {
            app.click_shown(&format!("rail.env:{id}"));
            app.wait(json!({"path": "$.facts.env", "eq": id}));
            let state = app.query();
            assert!(!distro.is_running(), "selecting asks before it boots: {state:#}");
            select_and_start(&mut app, &distro);
            // The class follows how the core ended and the kernel boot id: under WSL2 with systemd the terminate
            // stops the core's unit with SIGTERM, a planned resumable shutdown (`clean`); without systemd the core is
            // killed (`crash`), and WSL1 gives every start of a distro a new boot id (`reboot`).
            let class = side.ok(&["core", "status"])["start_class"].clone();
            let same_boot = distro.sh("cat /proc/sys/kernel/random/boot_id") == boot;
            let systemd = distro.exec("systemctl --user is-system-running", false).status.code().is_some_and(|c| c <= 1);
            let want = match (same_boot, systemd) {
                (false, _) => "reboot",
                (true, true) => "clean",
                (true, false) => "crash",
            };
            assert_eq!(class, want, "same boot {same_boot}, systemd {systemd}");
            running_again(&side, &shell);
            running_again(&side, &agent);
            resumed(&side, &agent);
        });
    }
}

zk_journey! {
    id = "E2E-22", milestone = "M3", platforms = "wsl2", tier = "full",
    fn e2e_22_shutdown_wsl2_full(j) {
        let inst = j.instance(|b| b);
        let distro = Distro::main();
        let side = WslSide::prepare(&inst, &distro, &["claude"], &[]);
        let held = hold(&distro);
        let mut app = launch_real(&inst, &[&distro]);
        connected(&mut app);
        select_and_start(&mut app, &distro);
        let repo = distro_repo(&side, "lib");
        side.ok(&["project", "add", &repo]);
        let (shell, agent) = shell_and_agent(&side, &repo);
        select_env(&mut app, "native");

        j.step("after wsl --shutdown the start class is reboot, and the shell and the agent resume", &["AC-RESUME-26"], || {
            drop(held);
            shutdown();
            wait_for("the distro stopped", PATIENCE, || (!distro.is_running()).then_some(()));
            select_and_start(&mut app, &distro);
            assert_eq!(side.ok(&["core", "status"])["start_class"], "reboot");
            running_again(&side, &shell);
            running_again(&side, &agent);
            resumed(&side, &agent);
        });
    }
}
