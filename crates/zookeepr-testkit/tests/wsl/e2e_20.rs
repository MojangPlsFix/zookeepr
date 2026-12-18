//! E2E-20 · Deploy, bridge, mixed environments (testing/E2E.md §3.3) on a real distro. The `wsl` test runs under WSL1
//! (CI) and WSL2: discovery without booting, the fresh deploy and its checks, the bridge, state and shells in the
//! distro, the core without systemd, projects and git, a native and a WSL tab side by side, and a newer app meeting
//! an old core. The `wsl2` test adds what needs WSL2: the systemd service and the WSLg socket rule.

use std::time::Duration;

use serde_json::json;
use zookeepr_testkit::wsl::{Distro, WslSide};
use zookeepr_testkit::{GitFixture, Must, PATIENCE, sh_quote, wait_for, zk_journey};

use crate::app_steps::{connected, copy, shows};
use crate::env_steps::{echo_product, live_shell, open_worktree, screen_has, select_env};
use crate::envs2_steps::rail;
use crate::git_steps::until;
use crate::steps::{
    core_status, distro_repo, hold, identity, launch_real, observe, select_and_start, sha256, versioned_dirs,
};

/// The deployed core's path: `<root>/core/<ver>-<hash8>/zookeepr`, the one versioned dir.
fn deployed(side: &WslSide) -> String {
    let dirs = versioned_dirs(side);
    assert_eq!(dirs.len(), 1, "one versioned dir: {dirs:?}");
    side.path(&format!("core/{}/zookeepr", dirs[0]))
}

/// The worktree id of the distro project at `path` (its main checkout).
fn main_worktree_of(side: &WslSide, path: &str) -> String {
    let added = side.ok(&["project", "add", path]);
    let id = added["id"].as_str().must("project id").to_owned();
    let listed = side.ok(&["worktree", "list", "--project", &id]);
    listed
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["main"] == true))
        .and_then(|w| w["id"].as_str())
        .must("main worktree")
        .to_owned()
}

zk_journey! {
    id = "E2E-20", milestone = "M3", platforms = "wsl", tier = "full",
    fn e2e_20_deploy_bridge_full(j) {
        let inst = j.instance(|b| b.git_fixture());
        let distro = Distro::main();
        let side = WslSide::prepare(&inst, &distro, &[], &[]);
        let bundle = zookeepr_testkit::wsl::linux_path(&inst.path("install/linux/zookeepr"));
        distro.terminate();
        let mut app = launch_real(&inst, &[&distro]);
        connected(&mut app);

        j.step("discovery lists the stopped distro and boots nothing", &["AC-WSL-21"], || {
            let state = app.query();
            assert_eq!(rail(&state, &distro.env_id())["state"], "Stopped", "{state:#}");
            observe(&mut app, "the distro stays stopped", Duration::from_secs(10), || !distro.is_running());
        });

        j.step("the skills page with the distro stopped: its section cannot install, and nothing boots it", &[
            "AC-SKILL-19",
        ], || {
            app.action("skills.open");
            let id = distro.env_id();
            until(&mut app, "the distro's skills section", |s| {
                s["skills"].as_array()?.iter().find(|sec| sec["env"] == id.as_str()).map(|_| ())
            });
            let state = app.query();
            let section = state["skills"].as_array().must("skills").iter().find(|sec| sec["env"] == id.as_str()).cloned();
            let rows = section.as_ref().and_then(|s| s["rows"].as_array().cloned()).unwrap_or_default();
            assert!(rows.iter().all(|r| r["action"].is_null()), "no install for a stopped distro: {section:?}");
            observe(&mut app, "the page boots nothing", Duration::from_secs(5), || !distro.is_running());
            app.keys("escape");
        });

        j.step("selected and started, the core is deployed into the fresh instance root and checked", &[
            "AC-WSL-01", "AC-WSL-31",
        ], || {
            select_and_start(&mut app, &distro);
            zookeepr_testkit::journey::record("wsl", json!({"core_log": side.read("state/core.log")}));
            let core = deployed(&side);
            assert_eq!(sha256(&side, &core), sha256(&side, &bundle), "the deployed core is the bundle");
            let link = distro.sh(&format!("readlink -f {}", sh_quote(&side.path("bin/zookeepr"))));
            assert_eq!(link.trim(), core, "bin/zookeepr links the versioned core");
            assert!(side.root().contains("/.zookeepr-home/"), "the isolated root of this <h>: {}", side.root());
        });

        // Under WSL1 a keeper launched from the bridge's session dies with the app, and the distro with its last
        // wsl.exe: the test keeps it running itself while it kills and relaunches the app (E2E.md §3.3).
        let _held = hold(&distro);

        j.step("the bridge is wsl.exe … core connect; the core is this distro's, its socket on the Linux side", &[
            "AC-PROTO-09", "AC-ENV-17", "AC-ENV-10",
        ], || {
            let core = core_status(&side);
            assert_eq!(core["env"]["id"], distro.env_id(), "{core:#}");
            let socket = core["paths"]["socket"].as_str().must("socket");
            assert!(socket.starts_with(side.root()) && !socket.starts_with("/mnt/"), "socket {socket}");
        });

        j.step("either side's end ends the bridge: a killed core takes its bridge, the app reconnects", &["AC-WSL-33"], || {
            let old_bridge = wait_for("the distro's bridge pid", PATIENCE, || {
                app.bridges().into_iter().find(|(e, _)| *e == distro.env_id()).map(|b| b.1)
            });
            let serve = side.pids("core serve");
            assert_eq!(serve.len(), 1, "one core: {:?}", side.processes());
            side.kill9(serve[0]);
            let new_bridge = wait_for("a new bridge to the distro", PATIENCE, || {
                app.bridges().into_iter().find(|(e, p)| *e == distro.env_id() && *p != old_bridge).map(|b| b.1)
            });
            assert_ne!(new_bridge, old_bridge);
            app.wait_within(json!({"path": "$.phase", "eq": "connected"}), Duration::from_secs(60));
        });

        j.step("started, the skills page installs into the distro only", &["AC-SKILL-19"], || {
            app.action("skills.open");
            let action = format!("skills.row.action:{}:claude", distro.env_id());
            until(&mut app, "the distro's Install", |s| shows(s, &action).then_some(()));
            app.click(&action);
            // An isolated ZOOKEEPR_HOME keeps the skill roots under the instance root (D52).
            let stub = side.path("skills/claude/zookeepr/SKILL.md");
            wait_for("the stub in the distro", PATIENCE, || {
                distro.exec(&format!("test -f {}", sh_quote(&stub)), false).status.success().then_some(())
            });
            assert!(!inst.path("skills/claude/zookeepr").exists(), "nothing written for native");
            app.keys("escape");
        });

        let repo = distro_repo(&side, "lib");
        let worktree = main_worktree_of(&side, &repo);
        let bashrc = sha256(&side, &format!("{}/.bashrc", distro.home()));
        let mut tab = String::new();

        j.step("a bash tab in the distro: OSC 7, the required variables, rc files untouched", &[
            "AC-SHELL-01", "AC-SHELL-11", "AC-SHELL-18",
        ], || {
            open_worktree(&mut app, &worktree);
            tab = live_shell(&mut app);
            app.type_text("cd /tmp && printf 'zk:%s:%s\\n' \"$ZOOKEEPR_TERMINAL_ID\" \"${ZOOKEEPR_SOCKET:+set}\"\n");
            let want = format!("zk:{tab}:set");
            until(&mut app, "the variables on screen", |s| screen_has(s, &want).then_some(()));
            wait_for("the cwd from OSC 7", PATIENCE, || {
                side.ok(&["terminal", "list"]).as_array()?.iter().any(|t| t["id"] == tab.as_str() && t["cwd"] == "/tmp").then_some(())
            });
            assert_eq!(sha256(&side, &format!("{}/.bashrc", distro.home())), bashrc, "~/.bashrc untouched");
        });

        j.step("the distro's state holds Linux paths only", &["AC-PERSIST-22", "AC-WSL-51"], || {
            let state_dir = core_status(&side)["paths"]["state"].as_str().must("state dir").to_owned();
            let text = side.distro().sh(&format!("cat {}/workspace.json", sh_quote(&state_dir)));
            assert!(text.contains(&repo), "workspace.json names the project: {text}");
            assert!(!text.contains(":\\\\") && !text.contains("\\\\\\\\"), "no Windows path: {text}");
        });

        j.step("with no app attached, zk-probe gets exactly one reply per query", &["AC-VT-12"], || {
            let out = side.path("test/probe.txt");
            let probe = side.path("fakebin/zk-probe");
            app.window_close();
            app.wait(json!({"path": "$.window_open", "eq": false}));
            side.ok(&["terminal", "new", "--cwd", &repo, "--", &probe, "--out", &out]);
            let text = wait_for("the probe's report", PATIENCE, || {
                let text = side.read("test/probe.txt");
                text.contains("result=").then_some(text)
            });
            assert!(text.contains("result=PASS"), "zk-probe:\n{text}");
            app.tray("open");
            app.wait(json!({"path": "$.window_open", "eq": true}));
        });

        j.step("projects and git in the distro: a worktree by Linux git; selectors stay in their environment", &[
            "AC-GIT-05", "AC-PROJ-31",
        ], || {
            let created = side.ok(&["worktree", "create", "feat", "--project", "lib"]);
            let path = created["worktree"]["path"].as_str().must("worktree path").to_owned();
            assert!(path.starts_with('/'), "a Linux path: {path}");
            let listed = side.distro().sh(&format!("git -C {} worktree list", sh_quote(&repo)));
            assert!(listed.contains(&path), "git knows it: {listed}");
            let native = inst.cli().args(["worktree", "list", "--project", "lib"]).run();
            assert_ne!(native.exit, 0, "native does not resolve the distro's project: {native:?}");
        });

        j.step("a native and a WSL tab stay live across window close and open", &[], || {
            echo_product(&mut app, 6, 7);
            select_env(&mut app, "native");
            app.ensure_project();
            let native_tab = live_shell(&mut app);
            app.window_close();
            app.wait(json!({"path": "$.window_open", "eq": false}));
            app.tray("open");
            app.wait(json!({"path": "$.window_open", "eq": true}));
            app.wait(json!({"path": "$.active_tab", "eq": native_tab}));
            echo_product(&mut app, 5, 11);
            select_env(&mut app, &distro.env_id());
            app.click_shown(&format!("tabs.tab:{tab}"));
            app.wait(json!({"path": "$.active_tab", "eq": tab}));
            echo_product(&mut app, 3, 19);
        });

        j.step("without systemd the core runs in its own session (setsid)", &[], || {
            let serve = side.pids("core serve");
            assert_eq!(serve.len(), 1, "{:?}", side.processes());
            let sid = side.distro().sh(&format!("ps -o sid= -p {}", serve[0]));
            assert_eq!(sid.trim(), serve[0].to_string(), "the core leads its session");
            app.kill();
        });

        j.step("a second start does not deploy again; a corrupted core is deployed again", &["AC-WSL-26", "AC-WSL-04"], || {
            let core = deployed(&side);
            let before = identity(&side, &core);
            app.relaunch();
            connected(&mut app);
            select_and_start(&mut app, &distro);
            assert_eq!(identity(&side, &core), before, "the second start reused the deployed core");
            app.kill();
            side.ok(&["core", "stop"]);
            side.distro().sh(&format!("truncate -s 4096 {}", sh_quote(&core)));
            app.relaunch();
            connected(&mut app);
            select_and_start(&mut app, &distro);
            assert_eq!(sha256(&side, &core), sha256(&side, &bundle), "the corrupted core was deployed again");
        });

        j.step("a newer app replaces an idle old core silently, and offers the restart when terminals run", &[
            "AC-WSL-26",
        ], || {
            // An old core: the deployed binary with one byte more, in its own versioned dir, so it reports another
            // build (as an installed upgrade leaves the previous core running).
            let mut old = start_old_core(&mut app, &side);
            app.relaunch();
            connected(&mut app);
            select_env(&mut app, &distro.env_id());
            app.wait(json!({"path": "$.core_pid", "ne": old}));
            let state = app.wait_within(json!({"path": "$.phase", "eq": "connected"}), Duration::from_secs(60));
            assert!(!shows(&state, "term.banner:update"), "{state:#}");
            wait_for("the old core gone", PATIENCE, || (!side.pids("core serve").contains(&old)).then_some(()));
            assert_eq!(core_status(&side)["build"], deployed_build(&side), "the bundled build runs");

            old = start_old_core(&mut app, &side);
            side.ok(&["terminal", "new", "--cwd", &repo, "--", "sleep", "600"]);
            app.relaunch();
            connected(&mut app);
            select_env(&mut app, &distro.env_id());
            let id = format!("term.banner.action:{}", copy("restart_core_action").replace("{n}", "1"));
            let state = until(&mut app, "the update banner", |s| shows(s, &id).then(|| s.clone()));
            assert_eq!(state["core_pid"], old, "the busy old core is kept: {state:#}");
            assert!(shows(&state, "term.banner:update"), "{state:#}");
        });
        drop(app);
    }
}

/// The versioned dir suffix of the "old" core [`start_old_core`] makes.
const OLD: &str = "-01d01d01";

/// `<ver>+<hash8>` of the deployed core (its versioned dir with `+`).
fn deployed_build(side: &WslSide) -> serde_json::Value {
    let dir = versioned_dirs(side)
        .into_iter()
        .find(|d| !d.ends_with(OLD))
        .must("the bundled versioned dir");
    json!(dir.replacen('-', "+", 1))
}

/// Kills the app, stops the side's core, and starts an "old" core: the deployed binary plus one byte in
/// `<root>/core/<ver>-<fnv8>/`, run detached with `ZOOKEEPR_HOME=<root>`; its pid.
fn start_old_core(app: &mut zookeepr_testkit::app_driver::AppDriver, side: &WslSide) -> u32 {
    app.kill();
    let _ = side.cli(&["core", "stop"]);
    wait_for("no core", PATIENCE, || side.pids("core serve").is_empty().then_some(()));
    let current = versioned_dirs(side)
        .into_iter()
        .find(|d| !d.ends_with(OLD))
        .must("versioned dir");
    let ver = current.split('-').next().must("version").to_owned();
    let dir = side.path(&format!("core/{ver}{OLD}"));
    let r = sh_quote(side.root());
    side.distro().sh(&format!(
        "set -e; mkdir -p {d}; cat {r}/core/{current}/zookeepr > {d}/zookeepr; printf x >> {d}/zookeepr; \
         chmod 755 {d}/zookeepr; cd {d}; ZOOKEEPR_HOME={r} setsid nohup ./zookeepr core serve >/dev/null 2>&1 &",
        d = sh_quote(&dir)
    ));
    let pid = wait_for("the old core serving", PATIENCE, || {
        let pids = side.pids("core serve");
        (pids.len() == 1 && side.cli(&["status"]).0 == 0).then(|| pids[0])
    });
    let build = core_status(side)["build"].clone();
    assert_ne!(build, deployed_build_of(&current), "the old core reports another build");
    pid
}

fn deployed_build_of(dir: &str) -> serde_json::Value {
    json!(dir.replacen('-', "+", 1))
}

zk_journey! {
    id = "E2E-20", milestone = "M3", platforms = "wsl2", tier = "full",
    fn e2e_20_systemd_wslg_wsl2_full(j) {
        let inst = j.instance(|b| b);
        let distro = Distro::main();
        let side = WslSide::prepare(&inst, &distro, &[], &[]);
        let _held = hold(&distro);
        let mut app = launch_real(&inst, &[&distro]);
        connected(&mut app);
        select_and_start(&mut app, &distro);

        j.step("with systemd the core is the instance's transient service with the allowlisted environment", &[
            "AC-CORE-25", "AC-WSL-13",
        ], || {
            let units = distro.sh("systemctl --user list-units --type=service --no-legend 'zookeepr-core-*' | awk '{print $1}'");
            let unit = units.lines().next().must("a zookeepr-core unit").to_owned();
            let env = distro.sh(&format!("systemctl --user show -p Environment {}", sh_quote(&unit)));
            assert!(env.contains(&format!("ZOOKEEPR_HOME={}", side.root())), "{env}");
            let serve = side.pids("core serve");
            let cgroup = distro.sh(&format!("cat /proc/{}/cgroup", serve.first().must("core serve")));
            assert!(cgroup.contains(&unit), "the core runs in its unit: {cgroup}");
        });

        j.step("core stop ends a re-sessioned child: the unit takes its whole cgroup", &["AC-PTY-13"], || {
            let repo = distro_repo(&side, "lib");
            side.ok(&["project", "add", &repo]);
            side.ok(&["terminal", "new", "--cwd", &repo, "--", "setsid", "sleep", "600"]);
            let sleeping = || side.processes().iter().any(|(_, c)| c.starts_with("sleep 600"));
            wait_for("the re-sessioned sleep", PATIENCE, || sleeping().then_some(()));
            app.kill();
            side.ok(&["core", "stop"]);
            wait_for("the re-sessioned sleep gone with its core", PATIENCE, || (!sleeping()).then_some(()));
        });

        j.step("the socket is not under /mnt/wslg", &["AC-ENV-05"], || {
            let socket = core_status(&side)["paths"]["socket"].as_str().must("socket").to_owned();
            assert!(!socket.starts_with("/mnt/wslg"), "socket {socket}");
        });
    }
}
