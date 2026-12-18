//! E2E-23 · D42 boot rule at login start (testing/E2E.md §3.3), `wsl` (WSL1 in CI, and WSL2). Two distros: the main
//! one runs a fake `claude`, the second only a shell, `native` is selected. With the app killed and both distros
//! terminated, the login launch (`--background`) boots only the distro whose snapshot had live agents: its bridge
//! starts and it runs, the second has no bridge and stays stopped (`AppDriver::bridges` and `wsl -l --running`), no
//! window opens, and `tray open` shows the agent resumed with `claude --resume <uuid>`.

use std::time::Duration;

use serde_json::json;
use zookeepr_testkit::wsl::{Distro, WslSide};
use zookeepr_testkit::{PATIENCE, wait_for, zk_journey};

use crate::app_steps::connected;
use crate::e2e_22::{resumed, running_again, shell_and_agent};
use crate::env_steps::select_env;
use crate::steps::{distro_repo, hold, launch_real, launch_real_with, observe, select_and_start};

zk_journey! {
    id = "E2E-23", milestone = "M3", platforms = "wsl", tier = "full",
    fn e2e_23_boot_rule_full(j) {
        let inst = j.instance(|b| b);
        let (main, second) = (Distro::main(), Distro::second());
        let side = WslSide::prepare(&inst, &main, &["claude"], &[]);
        let side2 = WslSide::prepare(&inst, &second, &[], &[]);
        let (held, held2) = (hold(&main), hold(&second));
        let mut agent = String::new();

        j.step("the app saved snapshots of both distros, with and without live agents", &["AC-WSL-54"], || {
            let mut app = launch_real(&inst, &[&main, &second]);
            connected(&mut app);
            select_and_start(&mut app, &main);
            let repo = distro_repo(&side, "app");
            side.ok(&["project", "add", &repo]);
            agent = shell_and_agent(&side, &repo).1;
            select_and_start(&mut app, &second);
            let repo2 = distro_repo(&side2, "lib");
            side2.ok(&["project", "add", &repo2]);
            side2.ok(&["terminal", "new", "--cwd", &repo2]);
            select_env(&mut app, "native");
            // Quit (not a kill): the snapshots are saved on the way out.
            app.tray("quit");
            assert!(app.wait_exit(PATIENCE).is_some(), "Quit exits the app");
            let snapshot = |env: &str| -> serde_json::Value {
                std::fs::read_dir(inst.state().join("envs"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(e.path()).ok()?).ok())
                    .find(|v| v["env"] == env)
                    .unwrap_or_default()
            };
            assert_eq!(snapshot(&main.env_id())["had_live_agents"], true, "{}", snapshot(&main.env_id()));
            assert_eq!(snapshot(&second.env_id())["had_live_agents"], false, "{}", snapshot(&second.env_id()));
        });

        j.step("login start after both stopped: only the distro with live agents boots, no window", &[
            "AC-WSL-53", "AC-CORE-54", "AC-WSL-56",
        ], || {
            drop(held);
            drop(held2);
            main.terminate();
            second.terminate();
            let mut app = launch_real_with(&inst, &["--background"], &[&main, &second]);
            wait_for("the main distro running", Duration::from_secs(120), || main.is_running().then_some(()));
            wait_for("the main distro's bridge", PATIENCE, || {
                app.bridges().iter().any(|(e, _)| *e == main.env_id()).then_some(())
            });
            observe(&mut app, "the second distro stays stopped and unbridged", Duration::from_secs(10), || {
                !second.is_running()
            });
            assert!(!app.bridges().iter().any(|(e, _)| *e == second.env_id()), "no bridge to the second distro");
            assert_eq!(app.query()["window_open"], false, "the login start opens no window");

            app.tray("open");
            app.wait(json!({"path": "$.window_open", "eq": true}));
            running_again(&side, &agent);
            resumed(&side, &agent);
            assert!(!second.is_running(), "opening the window boots nothing either");
        });
    }
}
