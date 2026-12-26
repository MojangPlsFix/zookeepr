//! The end of the computer or the login against real daemons, in each order in which it ends a core and its PTY holder
//! (AC-ERR-08, AC-ERR-09, AC-RESUME-42, AC-RESUME-43): it leaves no error and every terminal comes back, while a holder that crashed
//! is an error. The boot file stands in for the boot and for a system that says it stops. Helpers come from
//! `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use std::fs;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::instance::boot::BOOT_ID_FILE;
use zookeepr_testkit::{Instance, PATIENCE, wait_for};
#[cfg(target_os = "linux")]
use zookeepr_testkit::{TestApp, procs};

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
fn record(inst: &Instance, terminal: &str) -> Value {
    let workspace = inst.workspace_json().expect("workspace.json");
    let records = workspace["terminals"].as_array().expect("terminals").clone();
    let record = records.into_iter().find(|rec| rec["id"] == terminal);
    record.expect("its record")
}

fn state(inst: &Instance, terminal: &str) -> Value {
    record(inst, terminal)["state"]["type"].clone()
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

/// Three agents that quit at once on their signal: claude with 0, omp with an error, and a claude typed into a shell.
/// Their terminals, in this order.
#[cfg(target_os = "linux")]
fn quitting_agents(inst: &Instance) -> [String; 3] {
    let dir = inst.path("src/w");
    let cwd = dir.to_string_lossy().into_owned();
    let mut app = TestApp::connect(inst);
    app.set_up_agents();
    let mut spawn = |harness: &str| {
        let new = app.ok("agent.spawn", json!({"harness": harness, "cwd": cwd}));
        new["terminal"]["id"].as_str().unwrap().to_owned()
    };
    let (claude, omp) = (spawn("claude"), spawn("omp"));
    let typed = app.terminal(&[], None);
    let program = inst.path("fakebin/claude").display().to_string();
    app.ok("terminal.send", json!({"id": typed, "text": program, "enter": true}));
    wait_for("the typed session on the record", PATIENCE, || {
        (record(inst, &typed)["typed_agent"]["session_id"] == TYPED).then_some(())
    });
    [claude, omp, typed]
}

/// The session of the claude typed by hand.
#[cfg(target_os = "linux")]
const TYPED: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";

#[cfg(target_os = "linux")]
fn agents_instance() -> Instance {
    let inst = Instance::builder()
        .virtual_clock()
        .boot_id("A")
        .fake_harnesses(&["claude", "omp"])
        .build();
    inst.fake().plan(
        "[default]\nscript = \"leaves.zkfake\"\n[[launch]]\nharness = \"omp\"\nscript = \"fails.zkfake\"\n\
         [[launch]]\nharness = \"claude\"\nargv = []\nscript = \"typed.zkfake\"\n",
    );
    inst.fake()
        .script("leaves.zkfake", "print up\nwait signal TERM\nexit 0\n");
    inst.fake()
        .script("fails.zkfake", "print up\nwait signal TERM\nexit 3\n");
    inst.fake().script(
        "typed.zkfake",
        &format!("session hook {TYPED}\nwait signal TERM\nexit 0\n"),
    );
    inst.start_daemon_direct();
    inst.add_folder(&inst.path("src/w"));
    inst
}

#[cfg(target_os = "linux")]
fn launches(inst: &Instance, t: &str) -> Vec<Value> {
    let all = inst.fake().launches().into_iter();
    all.filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
        .collect()
}

/// The signal reaches the agents of `terminals`, and the core records the end of each.
#[cfg(target_os = "linux")]
fn signal_agents(inst: &Instance, terminals: &[String; 3]) {
    for t in terminals {
        let pid = u32::try_from(launches(inst, t)[0]["pid"].as_u64().unwrap()).unwrap();
        assert!(procs::sigterm(pid, procs::start_time(pid).expect("the agent runs")));
    }
    wait_for("the ends on the records", PATIENCE, || {
        let [claude, omp, typed] = terminals.each_ref().map(|t| record(inst, t));
        (claude["kind"]["type"] == "shell" && omp["state"]["type"] == "exited" && typed["typed_agent"].is_null())
            .then_some(())
    });
}

/// The core gets its signal, then the computer restarts.
#[cfg(target_os = "linux")]
fn restart_the_computer(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.sigterm();
    daemon.wait_exit(PATIENCE);
    inst.simulate_reboot();
    inst.start_daemon_direct();
}

#[cfg(target_os = "linux")]
#[test]
fn an_agent_that_quits_before_the_core_is_told_comes_back() {
    // AC-RESUME-43: every process gets its signal at the same time, and an agent may be the faster one.
    let inst = agents_instance();
    let terminals = quitting_agents(&inst);
    signal_agents(&inst, &terminals);
    restart_the_computer(&inst);
    assert_resumed(&inst, &terminals);
}

/// Each agent runs again with its own session: the one it was started with, or its hook reported.
#[cfg(target_os = "linux")]
#[track_caller]
fn assert_resumed(inst: &Instance, terminals: &[String; 3]) {
    let argv = zookeepr_testkit::fake_harness::launch_argv;
    for t in terminals {
        let session = argv(&launches(inst, t)[0]).last().cloned();
        let again = wait_for("the agent again", PATIENCE, || {
            // Two agents start at a time, by the core's clock.
            inst.clock().advance(Duration::from_millis(500));
            launches(inst, t).get(1).cloned()
        });
        let session = session.unwrap_or_else(|| TYPED.to_owned());
        assert_eq!(argv(&again).last(), Some(&session), "{again}");
    }
    assert_eq!(errors(inst), Vec::<Value>::new());
}

#[cfg(target_os = "linux")]
#[test]
fn a_system_without_systemd_signals_every_process_at_once() {
    // AC-RESUME-43: as `init` does at a reboot, and a stand-in for `wsl --terminate`.
    let inst = agents_instance();
    let terminals = quitting_agents(&inst);
    let mut daemon = inst.daemon();
    let core = daemon.pid;
    let mut all = procs::scan(inst.base(), false);
    // The programs before what watches them.
    all.sort_by_key(|p| (p.pid == core, p.cmdline.contains("core holder")));
    for p in &all {
        procs::sigterm(p.pid, p.stat.start);
    }
    daemon.wait_exit(PATIENCE);
    inst.simulate_reboot();
    inst.start_daemon_direct();
    assert_resumed(&inst, &terminals);
}

#[cfg(target_os = "linux")]
#[test]
fn an_agent_the_user_quit_before_a_shutdown_stays_away() {
    // AC-RESUME-43
    let inst = agents_instance();
    let terminals = quitting_agents(&inst);
    signal_agents(&inst, &terminals);
    inst.clock().advance(Duration::from_secs(1));
    restart_the_computer(&inst);
    let [claude, omp, typed] = &terminals;
    wait_for("the shells again", PATIENCE, || {
        (state(&inst, claude) == "running" && state(&inst, typed) == "running").then_some(())
    });
    assert_eq!(record(&inst, claude)["kind"]["type"], "shell");
    assert_eq!(state(&inst, omp), "exited");
    for t in &terminals {
        assert_eq!(launches(&inst, t).len(), 1);
    }
}

/// AC-RESUME-43: an agent that takes the console's end as a goodbye ends with 0, as if the user had quit it.
#[cfg(windows)]
#[test]
fn an_agent_that_ends_with_0_at_a_windows_shutdown_comes_back() {
    let inst = Instance::builder().boot_id("A").fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"goodbye.zkfake\"\n");
    inst.fake().script("goodbye.zkfake", "print up\nwait ctl\nexit 0\n");
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let spawn = inst
        .cli()
        .args(["agent", "spawn", "claude", "--cwd"])
        .arg(dir.to_string_lossy());
    let agent = spawn.run().assert_ok()["terminal"]["id"].as_str().unwrap().to_owned();
    let first = inst.fake().wait_launches(1).remove(0);
    system_stops(&inst);
    inst.fake().ctl(first["pid"].as_u64().unwrap()).next();
    wait_for("the agent lost", PATIENCE, || {
        (state(&inst, &agent) == "lost").then_some(())
    });
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    assert_back_without_an_error(&inst, &agent);
    assert_eq!(record(&inst, &agent)["kind"]["type"], "agent");
}
