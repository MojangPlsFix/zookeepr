//! The end of the computer or the login against real daemons, in each order in which it ends a core and its PTY holder
//! (AC-ERR-08, AC-ERR-09, AC-RESUME-42): it leaves no error and every terminal comes back, while a holder that crashed
//! is an error. The boot file stands in for the boot and for a system that says it stops. Helpers come from
//! `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::fs;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::instance::boot::BOOT_ID_FILE;
use zookeepr_testkit::{Instance, PATIENCE, wait_for};

/// An instance in boot `A` with a daemon and a running shell; returns the shell's id.
fn instance() -> (Instance, String) {
    let inst = Instance::builder().virtual_clock().boot_id("A").build();
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let new = inst
        .cli()
        .args(["terminal", "new", "--cwd"])
        .arg(dir.to_string_lossy())
        .run();
    let shell = new.assert_ok()["id"].as_str().unwrap().to_owned();
    wait_for("the shell's holder", PATIENCE, || {
        (!inst.home().holder_processes().is_empty()).then_some(())
    });
    (inst, shell)
}

/// The terminal's record on disk.
fn state(inst: &Instance, terminal: &str) -> Value {
    let workspace = inst.workspace_json().expect("workspace.json");
    let records = workspace["terminals"].as_array().expect("terminals").clone();
    let record = records.into_iter().find(|rec| rec["id"] == terminal);
    record.expect("its record")["state"]["type"].clone()
}

fn errors(inst: &Instance) -> Vec<Value> {
    let out = inst.cli().args(["errors", "--json"]).run();
    out.assert_ok()["errors"].as_array().unwrap().clone()
}

fn wait_log(inst: &Instance, text: &str) {
    wait_for(text, PATIENCE, || inst.core_log().contains(text).then_some(()));
}

/// Whether a lost holder waits in `core.json` for the core or the next start to judge it.
fn noted(inst: &Instance) -> bool {
    let text = fs::read_to_string(inst.state().join("core.json")).expect("core.json");
    text.contains("holder_losses")
}

fn system_stops(inst: &Instance) {
    let file = inst.path(BOOT_ID_FILE);
    let mut boot: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    boot["ending"] = json!(true);
    fs::write(&file, boot.to_string()).unwrap();
}

/// The next boot's core: the shell runs again, and nothing is an error.
#[track_caller]
fn assert_back_without_an_error(inst: &Instance, shell: &str) {
    inst.simulate_reboot();
    inst.start_daemon_direct();
    wait_for("the shell runs again", PATIENCE, || {
        (state(inst, shell) == "running").then_some(())
    });
    assert_eq!(errors(inst), Vec::<Value>::new(), "{}", inst.core_log());
    assert!(!noted(inst));
}

/// The one error kept: the lost holder, with its lines of the log.
#[track_caller]
fn assert_the_loss_is_an_error(inst: &Instance) {
    let kept = errors(inst);
    let [error] = &kept[..] else {
        panic!("{kept:?}\n{}", inst.core_log());
    };
    let message = error["message"].as_str().unwrap();
    assert!(message.starts_with("PTY holder lost: "), "{error}");
    let log = error["log"].as_array().unwrap();
    assert!(
        log.iter()
            .any(|line| line.as_str().unwrap().contains("PTY holder lost")),
        "the log around it: {error}"
    );
}

#[test]
fn a_shutdown_that_ends_the_holder_first_is_no_error() {
    // AC-ERR-08: Windows ends the core without a word, whenever it likes.
    let (inst, shell) = instance();
    let mut daemon = inst.daemon();
    inst.home().kill_holders();
    wait_for("the loss noted", PATIENCE, || noted(&inst).then_some(()));
    assert_eq!(errors(&inst), Vec::<Value>::new(), "not known yet");
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    assert_back_without_an_error(&inst, &shell);
    assert!(inst.core_log().contains("ended with its login"));
}

#[cfg(target_os = "linux")]
#[test]
fn systemd_may_stop_the_holder_and_the_core_in_either_order() {
    // AC-ERR-08: 27 ms lay between the two on 2026-12-25.
    let (inst, shell) = instance();
    let mut daemon = inst.daemon();
    inst.home().kill_holders();
    wait_for("the loss noted", PATIENCE, || noted(&inst).then_some(()));
    daemon.sigterm();
    daemon.wait_exit(PATIENCE);
    assert_back_without_an_error(&inst, &shell);

    let mut daemon = inst.daemon();
    daemon.sigterm();
    daemon.wait_exit(PATIENCE);
    inst.home().kill_holders();
    assert_back_without_an_error(&inst, &shell);
}

#[test]
fn nothing_starts_while_the_system_stops() {
    // AC-RESUME-42: a program started now would only be ended again, and count as a failed resume.
    let (inst, shell) = instance();
    system_stops(&inst);
    let mut daemon = inst.daemon();
    inst.home().kill_holders();
    wait_log(&inst, "nothing resumes now");
    assert_eq!(state(&inst, &shell), "lost");
    assert!(!noted(&inst));
    inst.clock().advance(Duration::from_secs(20));
    assert_eq!(state(&inst, &shell), "lost");
    assert!(inst.home().holder_processes().is_empty());
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    assert_back_without_an_error(&inst, &shell);
}

#[cfg(target_os = "linux")]
#[test]
fn systemd_is_asked_whether_it_stops() {
    // AC-ERR-08, without the boot file: `systemctl` says so.
    use std::os::unix::fs::PermissionsExt;
    let inst = Instance::builder().build();
    let systemctl = inst.path("fakebin/systemctl");
    fs::write(&systemctl, "#!/bin/sh\necho stopping\n").unwrap();
    fs::set_permissions(&systemctl, fs::Permissions::from_mode(0o755)).unwrap();
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let new = inst.cli().args(["terminal", "new", "--cwd"]).arg(dir.to_string_lossy());
    new.run().assert_ok();
    inst.home().kill_holders();
    wait_log(&inst, "nothing resumes now");
    assert!(!noted(&inst));
}

#[test]
fn a_holder_that_crashes_is_an_error_once_its_core_outlives_it() {
    // AC-ERR-08.
    let (inst, shell) = instance();
    inst.home().kill_holders();
    wait_for("the loss noted", PATIENCE, || noted(&inst).then_some(()));
    wait_for("the shell runs again", PATIENCE, || {
        (state(&inst, &shell) == "running").then_some(())
    });
    inst.clock().advance(Duration::from_secs(9));
    assert!(noted(&inst), "too early to tell");
    inst.clock().advance(Duration::from_secs(1));
    assert!(!noted(&inst));
    wait_for("the error kept", PATIENCE, || (!errors(&inst).is_empty()).then_some(()));
    assert_the_loss_is_an_error(&inst);
}

#[test]
fn a_holder_and_a_core_that_crash_in_one_login_are_an_error_at_the_next_start() {
    // AC-ERR-08.
    let (inst, _) = instance();
    let mut daemon = inst.daemon();
    inst.home().kill_holders();
    wait_for("the loss noted", PATIENCE, || noted(&inst).then_some(()));
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
    assert_the_loss_is_an_error(&inst);
    assert!(!noted(&inst));
}

#[test]
fn what_fails_while_the_system_stops_is_only_in_the_log() {
    // AC-ERR-08.
    let inst = Instance::builder().boot_id("A").build();
    system_stops(&inst);
    fs::create_dir_all(inst.state()).unwrap();
    for name in ["workspace.json", "workspace.json.bak"] {
        fs::write(inst.state().join(name), "{ torn").unwrap();
    }
    inst.start_daemon_direct();
    wait_log(&inst, "no error to keep");
    assert!(inst.core_log().contains("state file unusable; starting empty"));
    assert_eq!(errors(&inst), Vec::<Value>::new());
}

#[test]
fn a_shutdown_an_older_build_kept_as_an_error_is_forgotten() {
    // AC-ERR-09: the user's files of 2026-12-25.
    let inst = Instance::builder().build();
    fs::create_dir_all(inst.state()).unwrap();
    let log = "\
2026-12-25T21:14:50.006493Z ERROR zk-hold-7a0806 zookeepr::ipc::holder::link: PTY holder lost holder=7a0806 build=0.1.0-alpha.4+a18c8c44 ended=EOF terminals=5
2026-12-25T21:14:50.033816Z  INFO           main zookeepr::ipc::daemon: core serve draining kind=Signal
";
    let error = |message: &str| {
        json!({"message": message, "count": 1, "first_ms": 1_798_233_290_006_u64, "last_ms": 1_798_233_290_006_u64,
               "build": "0.1.0-alpha.5+cbd4895d", "system": "WSL (x86_64)"})
    };
    let kept = json!({"version": 1, "errors": [error("PTY holder lost: EOF"), error("cannot record the exit")]});
    fs::write(inst.state().join("core.log"), log).unwrap();
    fs::write(inst.state().join("errors.json"), kept.to_string()).unwrap();
    inst.start_daemon_direct();
    let left = errors(&inst);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0]["message"], "cannot record the exit");
}

/// AC-RESUME-42: at a shutdown Windows may end a program before the core, with this exit code.
#[cfg(windows)]
#[test]
fn a_program_that_windows_ended_comes_back_after_the_shutdown() {
    let (inst, shell) = instance();
    let sent = inst
        .cli()
        .args(["terminal", "send", &shell, "[Environment]::Exit(1073807364)"])
        .run();
    sent.assert_ok();
    wait_for("the shell lost", PATIENCE, || {
        (state(&inst, &shell) == "lost").then_some(())
    });
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    assert_back_without_an_error(&inst, &shell);
}
