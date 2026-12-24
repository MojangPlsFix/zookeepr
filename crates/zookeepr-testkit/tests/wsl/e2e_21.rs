//! E2E-21 · Headless start and keepalive with every WSL window closed (testing/E2E.md §3.3). The `wsl` test (WSL1 in
//! CI, and WSL2): a CLI spawn in a stopped distro with no app starts the core, which launches exactly one Windows-side
//! keeper before it reports the agent durable; a second keeper is refused; a killed keeper is relaunched; with
//! interop off everything is `degraded`; Quit and stop all stops the core and its keeper. The `wsl2` test: with every
//! `wsl.exe` the test started closed, the distro and the core outlive WSL's idle timeouts, and once everything is
//! stopped the distro stops within the idle timeout; what runs in a terminal, a Windows program too, outlives the app.

use std::path::Path;
use std::time::{Duration, Instant};

use zookeepr_testkit::procs::{self, ProcInfo};
use zookeepr_testkit::wsl::{Distro, WslSide};
use zookeepr_testkit::{Must, PATIENCE, wait_for, zk_journey};

use crate::app_steps::{connected, shows};
use crate::e2e_22::HOLD_PLAN;
use crate::git_steps::until;
use crate::steps::{distro_repo, hold, launch_real, quit_and_stop, select_and_start};

/// The Windows-side keepers (`wsl.exe … core keepalive`) of the side; a `wsl.exe` the keeper itself started (WSL1
/// runs it as a pair) is the same keeper.
fn keepers(side: &WslSide) -> Vec<ProcInfo> {
    let all: Vec<ProcInfo> = procs::scan(Path::new(side.root()), false)
        .into_iter()
        .filter(|p| p.cmdline.contains("keepalive"))
        .collect();
    let pids: Vec<u32> = all.iter().map(|p| p.pid).collect();
    all.into_iter().filter(|p| !pids.contains(&p.stat.ppid)).collect()
}

const POWERSHELL: &str = "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe";

/// The Windows programs the terminals of the side run ([`POWERSHELL`] with the side's root in a comment).
fn windows_programs(side: &WslSide) -> Vec<ProcInfo> {
    let mut all = procs::scan(Path::new(side.root()), false);
    all.retain(|p| p.cmdline.contains("Start-Sleep") && !p.cmdline.contains("wsl.exe"));
    all
}

/// Deploys the core into the side's distro with the app (select and start), then quits the app, stops the core and
/// terminates the distro: a deployed, stopped distro for a headless start.
fn deployed_and_stopped(inst: &zookeepr_testkit::Instance, distro: &Distro, side: &WslSide) {
    let held = hold(distro);
    let mut app = launch_real(inst, &[distro]);
    connected(&mut app);
    select_and_start(&mut app, distro);
    app.kill();
    side.ok(&["core", "stop"]);
    drop(held);
    distro.terminate();
}

zk_journey! {
    id = "E2E-21", milestone = "M3", platforms = "wsl", tier = "full",
    fn e2e_21_headless_keeper_full(j) {
        let inst = j.instance(|b| b);
        let distro = Distro::main();
        let side = WslSide::prepare(&inst, &distro, &["claude"], &[]);
        side.fake_plan(HOLD_PLAN.0, &[("hold.zkfake", HOLD_PLAN.1)]);
        deployed_and_stopped(&inst, &distro, &side);
        let mut agent = String::new();

        j.step("headless spawn in a stopped distro: durable once its one keeper runs; a second keeper is refused", &[
            "AC-WSL-37", "AC-WSL-38", "AC-WSL-40",
        ], || {
            let repo = distro_repo(&side, "lib");
            side.ok(&["project", "add", &repo]);
            let spawned = side.ok(&["agent", "spawn", "claude", "--cwd", &repo]);
            assert_eq!(spawned["persistence"], "durable", "{spawned:#}");
            agent = spawned["terminal"]["id"].as_str().must("terminal id").to_owned();
            let running = keepers(&side);
            assert_eq!(running.len(), 1, "exactly one keeper: {running:?}");
            let (code, out) = side.cli(&["core", "keepalive"]);
            assert_ne!(code, 0, "a second keeper is refused: {out}");
            assert_eq!(keepers(&side).len(), 1, "still one keeper");
        });

        j.step("a killed keeper is relaunched", &["AC-WSL-41"], || {
            let old = keepers(&side).pop().must("the keeper");
            assert!(procs::kill9(old.pid, old.stat.start), "kill the keeper");
            wait_for("a new keeper", PATIENCE * 3, || {
                let now = keepers(&side);
                (now.len() == 1 && now[0].pid != old.pid).then_some(())
            });
        });

        j.step("Quit and stop all stops the distro's core too, and its keeper exits", &["AC-CORE-43"], || {
            let mut app = launch_real(&inst, &[&distro]);
            connected(&mut app);
            select_and_start(&mut app, &distro);
            quit_and_stop(&mut app);
            wait_for("the core gone", PATIENCE, || side.pids("core serve").is_empty().then_some(()));
            wait_for("the keeper gone", PATIENCE, || keepers(&side).is_empty().then_some(()));
            assert!(!agent.is_empty());
        });

        let off = Distro::nointerop();
        let side_off = WslSide::prepare(&inst, &off, &["claude"], &[]);
        side_off.fake_plan(HOLD_PLAN.0, &[("hold.zkfake", HOLD_PLAN.1)]);
        let _held = hold(&off);

        j.step("with interop off every result is degraded and the app says not durable", &[
            "AC-WSL-09", "AC-WSL-39", "AC-WSL-58",
        ], || {
            let mut app = launch_real(&inst, &[&off]);
            connected(&mut app);
            select_and_start(&mut app, &off);
            let repo = distro_repo(&side_off, "lib");
            let project = side_off.ok(&["project", "add", &repo]);
            assert_eq!(side_off.ok(&["status"])["core"]["persistence"], "degraded");
            let t = side_off.ok(&["terminal", "new", "--cwd", &repo]);
            assert_eq!(t["persistence"], "degraded", "{t:#}");
            let a = side_off.ok(&["agent", "spawn", "claude", "--cwd", &repo]);
            assert_eq!(a["persistence"], "degraded", "{a:#}");
            let w = side_off.ok(&["worktree", "create", "feat", "--project", project["id"].as_str().must("id")]);
            assert_eq!(w["persistence"], "degraded", "{w:#}");
            assert!(keepers(&side_off).is_empty(), "no keeper without interop");
            until(&mut app, "the not-durable banner", |s| {
                s["banners"].as_array()?.iter().any(|b| b == "degraded").then_some(())
            });
            assert!(!shows(&app.query(), "term.banner:update"));
        });
    }
}

zk_journey! {
    id = "E2E-21", milestone = "M3", platforms = "wsl2", tier = "full",
    fn e2e_21_idle_wsl2_full(j) {
        let inst = j.instance(|b| b);
        let distro = Distro::main();
        let side = WslSide::prepare(&inst, &distro, &["claude"], &[]);
        side.fake_plan(HOLD_PLAN.0, &[("hold.zkfake", HOLD_PLAN.1)]);
        deployed_and_stopped(&inst, &distro, &side);
        let repo = distro_repo(&side, "lib");
        side.ok(&["project", "add", &repo]);
        let spawned = side.ok(&["agent", "spawn", "claude", "--cwd", &repo]);
        let agent = spawned["terminal"]["id"].as_str().must("terminal id").to_owned();
        let serve = side.pids("core serve");

        j.step("with every wsl.exe of the test closed the distro and the core outlive the idle timeouts", &[
            "AC-WSL-08", "AC-WSL-45",
        ], || {
            // An observation window (E2E.md §2.12): WSL's own timers (instanceIdleTimeout 15 s, vmIdleTimeout 60 s).
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(90) {
                assert!(distro.is_running(), "the distro stopped after {:?}", start.elapsed());
                std::thread::sleep(Duration::from_millis(100));
            }
            assert_eq!(side.pids("core serve"), serve, "the same core");
        });

        j.step("the app opened afterwards shows the agent running", &["AC-WSL-45"], || {
            let mut app = launch_real(&inst, &[&distro]);
            connected(&mut app);
            select_and_start(&mut app, &distro);
            let running = side.ok(&["terminal", "list"]);
            assert!(running.as_array().must("list").iter().any(|t| t["id"] == agent.as_str() && t["running"] == true));
            quit_and_stop(&mut app);
        });

        j.step("with everything stopped the distro stops within the idle timeout", &["AC-WSL-12"], || {
            wait_for("the distro stopped", Duration::from_secs(15 + 60 + 15), || {
                (!distro.is_running()).then_some(())
            });
        });
    }
}

zk_journey! {
    id = "E2E-21", milestone = "M3", platforms = "wsl2", tier = "full",
    fn e2e_21_app_kill_wsl2_full(j) {
        let inst = j.instance(|b| b);
        let distro = Distro::main();
        let side = WslSide::prepare(&inst, &distro, &[], &[]);
        let mut app = launch_real(&inst, &[&distro]);
        connected(&mut app);
        select_and_start(&mut app, &distro);
        let repo = distro_repo(&side, "lib");
        side.ok(&["project", "add", &repo]);
        side.ok(&["terminal", "new", "--cwd", &repo, "--", "sleep", "600"]);
        // The core was started through the app's bridge, a `wsl.exe` in the app's kill-on-close job.
        let windows = format!("Start-Sleep 600 # {}", side.root());
        side.ok(&["terminal", "new", "--cwd", &repo, "--", POWERSHELL, "-NoProfile", "-Command", &windows]);

        j.step("the app killed: 5 s later the core, its keeper and the terminals' programs are the same ones", &[
            "AC-WSL-10", "AC-WSL-60",
        ], || {
            let pids = || -> [Vec<u32>; 4] {
                let inside = side.processes();
                let sleeping = inside.iter().filter(|(_, c)| c.ends_with("/sleep 600")).map(|(p, _)| *p).collect();
                let of = |all: Vec<ProcInfo>| all.iter().map(|p| p.pid).collect();
                [side.pids("core serve"), of(keepers(&side)), sleeping, of(windows_programs(&side))]
            };
            let before = wait_for("a core, a keeper and both programs", PATIENCE, || {
                let now = pids();
                now.iter().all(|of| of.len() == 1).then_some(now)
            });
            app.kill();
            // An observation window (E2E.md §2.12): no wsl.exe of the test holds the distro meanwhile.
            let killed = Instant::now();
            while killed.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(100));
            }
            let left = windows_programs(&side);
            assert_eq!(pids(), before, "the core, its keeper, the Linux and the Windows program");
            side.ok(&["core", "stop"]);
            for program in left {
                procs::kill9(program.pid, program.stat.start);
            }
        });
    }
}
