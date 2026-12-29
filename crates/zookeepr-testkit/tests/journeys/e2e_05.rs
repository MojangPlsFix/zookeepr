//! E2E-05 · Reboot simulation (M3): the instance's boot comes from `<h>/test/boot_id` (`InstanceBuilder::boot_id`),
//! and `Instance::simulate_reboot` is the power cut. After it the app starts as the login registration starts it,
//! tray-only; its reconnect autostarts the daemon, which classifies the start `reboot` (the crash window of the
//! old boot cleared, so no safe mode) and resumes the shell and the agent with no window. The resumed agent's
//! blocked report raises a toast, and clicking it opens the window on that tab. Then the duplicate guard: a crash
//! that leaves the agent's process alive resumes nothing (Linux: the process catches the PTY's SIGHUP).

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{PATIENCE, wait_for, zk_journey};

use crate::app_steps::{connected, new_shell_tab};
use crate::git_steps::{ok, s, until};
use crate::life_steps::{argv, ctl, kill9, launch, login_command, reconnected, record, running, spawn_claude};

/// Every launch, the resumed claude's included, waits for its control channel.
const PLAN: &str = "[default]\nscript = \"ctl.zkfake\"\n";
const BLOCKED: &str = "emit 7501 state=blocked app=claude-code msg=\"Allow edit?\"";

/// The crash window's entries of `core.json`.
fn crash_window(inst: &zookeepr_testkit::Instance) -> Vec<u64> {
    let core = inst.core_json().expect("core.json");
    serde_json::from_value(core["unclean_starts_ms"].clone()).unwrap_or_default()
}

/// Waits until terminal `t`'s status word is `word` (`terminal list`).
#[track_caller]
fn status_word(inst: &zookeepr_testkit::Instance, t: &str, word: &str) {
    wait_for(&format!("{t} {word}"), PATIENCE, || {
        ok(inst, &["terminal", "list"])
            .as_array()?
            .iter()
            .any(|x| x["id"] == t && x["status"]["word"] == word)
            .then_some(())
    });
}

zk_journey! {
    id = "E2E-05", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_05_reboot_tray_only_resume(j) {
        let inst = j.instance(|b| b.virtual_clock().boot_id("A").fake_harnesses(&["claude"]));
        inst.start_at_login();
        inst.fake().plan(PLAN);
        inst.fake().script("ctl.zkfake", "wait ctl\n");
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        let dir = app.add_folder_project("app");
        let shell = new_shell_tab(&mut app);
        app.check_invariants();
        // Two unclean starts in this boot's crash window.
        for _ in 0..2 {
            let old = kill9(&inst);
            let daemon = reconnected(&mut app, &inst, &old);
            assert_eq!(daemon.core_status()["start_class"], "crash");
        }
        assert_eq!(crash_window(&inst).len(), 2, "two unclean starts recorded");
        let (agent, session) = spawn_claude(&inst, s(&dir));
        ctl(&inst, &agent, BLOCKED);
        status_word(&inst, &agent, "blocked");
        // The crash starts lie before the next boot (booted 30 s before the cut), inside the 5 minute window.
        inst.clock().advance(std::time::Duration::from_secs(60));

        j.step("power off: everything of <h> is killed; the next boot is B", &[], || {
            assert_eq!(inst.simulate_reboot(), "B");
            assert!(app.wait_exit(PATIENCE).is_some(), "the app died with the power");
            assert!(inst.try_daemon().is_none(), "no daemon survives the power cut");
        });
        drop(app);

        let mut app = j.step(
            "login start: the registration's exact command line starts the app tray-only, with the tray",
            &["AC-CORE-45", "AC-PKG-20", "AC-TRAY-24"],
            || {
                let (exe, args) = login_command(&inst);
                let installed = inst.path("install").join(format!("zookeepr-app{}", std::env::consts::EXE_SUFFIX));
                assert_eq!(exe, installed, "the registration starts the installed app");
                assert_eq!(args, ["--background"], "the login arguments");
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                let mut app = AppDriver::launch_with(&inst, &args);
                let state = connected(&mut app);
                assert_eq!((&state["window_open"], &state["window"]), (&json!(false), &Value::Null), "{state:#}");
                assert_eq!((&state["tray"]["host"], &state["tray"]["icon"]), (&json!(true), &json!(true)), "{state:#}");
                let log = state["platform_log"].as_array().expect("platform_log");
                assert!(!log.contains(&json!({"window": "shown"})), "{state:#}");
                assert_eq!(state["core_pid"], inst.daemon().pid, "the app's reconnect autostarted the daemon");
                app
            },
        );

        j.step(
            "classification: reboot, the old crash window cleared, no safe mode; resumes with no window",
            &["AC-PERSIST-12", "AC-RESUME-21", "AC-RESUME-01"],
            || {
                let status = inst.daemon().core_status();
                assert_eq!((&status["start_class"], &status["safe_mode"]), (&json!("reboot"), &json!(false)), "{status}");
                assert_eq!(crash_window(&inst).len(), 1, "only this start is in the window");
                running(&inst, &shell);
                running(&inst, &agent);
                assert_eq!(record(&inst, &agent)["state"], json!({"type": "running"}), "durable before the window");
                let resumed = launch(&inst, &agent, 1);
                assert_eq!(argv(&resumed), ["--resume", session.as_str()], "{resumed}");
                assert_eq!((&resumed["prompt"], &resumed["stdin_bytes_first_50ms"]), (&Value::Null, &json!(0)), "{resumed}");
                let state = app.query();
                assert_eq!(state["window_open"], false, "{state:#}");
            },
        );

        let toast = j.step("the resumed agent's blocked report raises a toast while tray-only", &["AC-NOTIF-08"], || {
            // An attention reaches only an app that has subscribed, never a later one (D30), and the daemon resumes
            // before a login start's app subscribes: the agent reports once the app lists it (it lists after its
            // snapshot), not at its launch.
            until(&mut app, "the app lists the resumed agent", |state| {
                state["facts"]["terminals"].as_array()?.iter().any(|t| t["id"] == agent.as_str()).then_some(())
            });
            ctl(&inst, &agent, BLOCKED);
            status_word(&inst, &agent, "blocked");
            let toast = until(&mut app, "a toast for the resumed agent", |state| {
                state["toasts"].as_array()?.iter().find(|t| t["terminal"] == agent.as_str()).map(|t| t["id"].clone())
            });
            assert_eq!(app.query()["window_open"], false);
            toast.as_str().expect("toast id").to_owned()
        });

        j.step("clicking the toast opens the window on that tab; the resumed shell is live", &["AC-NOTIF-08"], || {
            app.toast_activate(&toast).expect("toast activate");
            let state = app.wait(json!({"path": "$.window_open", "eq": true}));
            assert_eq!(state["active_tab"], agent.as_str(), "{state:#}");
            let strip = state["facts"]["strip"].as_array().expect("strip");
            assert!(strip.contains(&json!(shell)) && strip.contains(&json!(agent)), "both resumed tabs: {state:#}");
            app.click_shown(&format!("tabs.tab:{shell}"));
            app.wait(json!({"path": "$.active_tab", "eq": shell}));
            app.check_invariants();
        });

        #[cfg(target_os = "linux")]
        j.step(
            "duplicate guard: a crash that leaves the agent's process alive resumes nothing",
            &["AC-RESUME-13"],
            || {
                let first = launch(&inst, &agent, 1);
                let pid = u32::try_from(first["pid"].as_u64().expect("pid")).expect("pid");
                let start = first["start_time"].as_u64().expect("start_time");
                // The fake catches the hangup the daemon's death sends through the PTY, and lives on.
                ctl(&inst, &agent, "wait signal HUP");
                wait_for("the fake catches SIGHUP", PATIENCE, || catches_hup(pid).then_some(()));
                let old = kill9(&inst);
                let daemon = reconnected(&mut app, &inst, &old);
                assert_eq!(daemon.core_status()["start_class"], "crash", "the same boot");
                wait_for("the agent stopped", PATIENCE, || {
                    (record(&inst, &agent)["state"] == json!({"type": "stopped", "reason": "still_running"})).then_some(())
                });
                assert!(zookeepr_testkit::procs::alive(pid, start), "the old process still runs");
                assert_eq!(crate::life_steps::launches(&inst, &agent).len(), 2, "no second resume launch");
                ctl(&inst, &agent, "exit 0");
                wait_for("the old process ends", PATIENCE, || {
                    zookeepr_testkit::procs::reap_orphans();
                    (!zookeepr_testkit::procs::alive(pid, start)).then_some(())
                });
            },
        );
        drop(app);
        inst.assert_sentinels_untouched();
    }
}

/// Whether `pid` has a SIGHUP handler installed (`SigCgt` of `/proc/<pid>/status`).
#[cfg(target_os = "linux")]
fn catches_hup(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|l| l.strip_prefix("SigCgt:"))
                .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        })
        .is_some_and(|mask| mask & 1 != 0)
}
