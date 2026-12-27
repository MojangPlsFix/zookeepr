//! The kit against the real `test-hooks` daemon (`target/e2e/bin/`): direct `core serve`, the virtual clock across
//! a restart, the leak check, the sentinel fingerprint and the CLI's environments.
#![cfg(target_os = "linux")]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::time::Duration;

use serde_json::json;
use zookeepr_testkit::clock::VIRTUAL_EPOCH_MS;
use zookeepr_testkit::journey::panic_text;
use zookeepr_testkit::{Cli, Instance, PATIENCE, TestApp, procs, wait_for};

#[test]
fn layout_bootstrap_and_fake_home() {
    let inst = Instance::builder()
        .virtual_clock()
        .bootstrap_env("ZOOKEEPR_TEST_FAULT", "none")
        .build();
    let root = inst.root();
    let parent = zookeepr_testkit::instance::roots_parent(&zookeepr_testkit::workspace_target(), None);
    assert_eq!(root.parent(), Some(parent.as_path()), "{}", root.display());
    assert_eq!(root.file_name().unwrap().len(), 8);
    // Installed by link, never by copy: the same inode (hard link) or a symlink to the built binary.
    use std::os::unix::fs::MetadataExt;
    let built = std::fs::metadata(zookeepr_testkit::bin("zookeepr")).unwrap();
    let installed = std::fs::metadata(inst.zookeepr()).unwrap();
    assert_eq!((installed.dev(), installed.ino()), (built.dev(), built.ino()));
    assert_eq!(inst.socket(), root.join("run/core.sock"));
    assert!(inst.socket().as_os_str().len() < 106);
    let bootstrap = std::fs::read_to_string(root.join("test/bootstrap.toml")).unwrap();
    for line in [
        "ZOOKEEPR_TEST_CLOCK = \"virtual\"",
        "ZOOKEEPR_TEST_FAULT = \"none\"",
        "TZ = \"UTC\"",
    ] {
        assert!(bootstrap.contains(line), "{bootstrap}");
    }
    assert!(bootstrap.contains(&format!("PATH = \"{}/fakebin:/usr/bin:/bin\"", root.display())));
    assert_eq!(inst.clock().now_ms(), VIRTUAL_EPOCH_MS);
    assert!(inst.zookeepr().is_file() && inst.helper("zk-test-block").is_file());
    // No hook reaches the CLI's own environment; only the bootstrap carries them.
    assert!(inst.env().iter().all(|(k, _)| !k.starts_with("ZOOKEEPR_TEST_")));
    inst.assert_sentinels_untouched();
    let named = Instance::builder().home_name("zk home/тест-🦒").build();
    assert!(named.root().ends_with("zk home/тест-🦒"));
}

#[test]
fn sentinel_change_is_detected() {
    let inst = Instance::builder().build();
    let dir = inst.path("home/.config");
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(dir.join("written-by-a-bug"), "x").unwrap();
    let err = catch_unwind(AssertUnwindSafe(|| inst.assert_sentinels_untouched())).unwrap_err();
    assert!(panic_text(err.as_ref()).contains("under the fake HOME"));
}

#[test]
fn direct_daemon_virtual_clock_and_exit() {
    let inst = Instance::builder().virtual_clock().log_clients().build();
    let mut daemon = inst.start_daemon_direct();
    assert!(daemon.is_alive());
    assert_eq!(daemon.exe(), std::fs::canonicalize(inst.zookeepr()).ok());
    assert_eq!(daemon.core_status()["start_class"], "clean");
    wait_for("the CLI calls gone", PATIENCE, || {
        (inst.clients_since(0) == 0).then_some(())
    });
    let clock = inst.clock();
    assert_eq!(clock.advance(Duration::from_secs(30)), VIRTUAL_EPOCH_MS + 30_000);
    // No client and no terminal: idle exit after 60 s of virtual time.
    assert_eq!(clock.advance(Duration::from_secs(30)), VIRTUAL_EPOCH_MS + 60_000);
    assert_eq!(daemon.wait_exit(PATIENCE), Some(0));
    assert!(!daemon.is_alive());
    // The next daemon starts where the clock was left.
    let again = inst.start_daemon_direct();
    assert!(!again.same_process(&daemon));
    assert_eq!(
        inst.clock().advance(Duration::from_millis(1)),
        VIRTUAL_EPOCH_MS + 60_001
    );
    again.sigterm();
}

#[test]
fn cli_environments() {
    let inst = Instance::builder().build();
    assert!(inst.try_daemon().is_none(), "core status never autostarts");
    let out = inst.cli().args(["project", "list"]).run();
    assert_eq!(out.assert_ok(), &json!([]));
    let mut app = TestApp::connect(&inst);
    let t = app.shell("");
    let env = app.terminal_env(&t);
    assert_eq!(env.get("ZOOKEEPR_TERMINAL_ID"), Some(t.as_str()));
    assert_eq!(env.get("ZOOKEEPR_SOCKET").map(Path::new), Some(inst.socket()));
    // Managed with the live socket works; it never needs ZOOKEEPR_HOME.
    let managed = Cli::managed(&inst, &env).args(["project", "list"]).run();
    let projects = managed.assert_ok().as_array().expect("projects");
    assert_eq!(projects.len(), 1, "the shell's own project: {projects:?}");
    let usage = inst.cli().args(["project", "nope"]).run();
    assert_eq!(usage.exit, 2);
    // A run that outlives its deadline is killed and reported (and logged with exit -1). It talks to a socket
    // that accepts nothing and never answers, so it cannot finish before its deadline however loaded the host is.
    let silent_path = inst.path("test/silent.sock");
    let silent = std::os::unix::net::UnixListener::bind(&silent_path).unwrap();
    let late = Cli::managed(&inst, &env)
        .socket(&silent_path)
        .args(["project", "list"])
        .deadline(Duration::from_millis(300))
        .try_run()
        .unwrap_err();
    assert!(late.contains("still running after"), "{late}");
    drop(silent);
    let cli_log: Vec<serde_json::Value> = std::fs::read_to_string(inst.path("artifacts/cli.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        cli_log.len(),
        6,
        "core status, two project lists, the shell's project add, the usage error, the late run: {cli_log:?}"
    );
    assert_eq!(cli_log[1]["env_diff"], json!({}), "unmanaged: the base environment");
    let managed = &cli_log[3]["env_diff"];
    assert_eq!(managed["ZOOKEEPR_HOME"], serde_json::Value::Null);
    assert_eq!(managed["ZOOKEEPR_TERMINAL_ID"], t.as_str());
    assert_eq!(cli_log[4]["exit"], 2);
    assert_eq!(cli_log[5]["exit"], -1);
}

#[test]
fn leaked_processes_fail_the_test_and_are_killed() {
    let inst = Instance::builder().test_name("kit_leak").build();
    let artifacts = zookeepr_testkit::journey::artifacts_dir("kit_leak", zookeepr_testkit::seed("kit_leak"))
        .join(inst.base().file_name().unwrap());
    let block = inst.helper("zk-test-block");
    // A stray child the test forgot: its cwd is in `<h>`.
    let stray = inst.command(&block).spawn().unwrap();
    let pid = stray.id();
    let start = procs::start_time(pid).unwrap();
    std::mem::forget(stray);
    let err = catch_unwind(AssertUnwindSafe(move || drop(inst))).unwrap_err();
    let text = panic_text(err.as_ref());
    assert!(text.starts_with("leaked processes: 1\n"), "{text}");
    assert!(text.contains(&pid.to_string()));
    procs::reap_orphans();
    assert!(!procs::alive(pid, start), "the leak was killed");
    let report = std::fs::read_to_string(artifacts.join("leak-check.txt")).expect("artefacts of the leak");
    assert!(report.starts_with("leaked processes: 1\n"), "{report}");
    assert!(artifacts.join("home.txt").is_file());
    std::fs::remove_dir_all(artifacts.parent().unwrap()).unwrap();
}

#[test]
fn fake_harnesses_are_on_the_daemon_path() {
    let inst = Instance::builder().fake_harnesses(&["claude", "omp"]).build();
    // The daemon's `PATH` (bootstrap) finds them, as a managed terminal's login shell would.
    let path = inst.bootstrap().iter().find(|(k, _)| k == "PATH").unwrap().1.clone();
    let run = |program: &str| {
        let mut cmd = inst.command(program);
        cmd.env("PATH", &path).arg("--version").output()
    };
    assert_eq!(
        String::from_utf8_lossy(&run("claude").unwrap().stdout),
        "2.1.295 (Claude Code)\n"
    );
    inst.fake().plan("[omp]\nversion = \"19.0.0\"\n");
    assert_eq!(String::from_utf8_lossy(&run("omp").unwrap().stdout), "19.0.0\n");
    assert!(run("codex").is_err(), "only the named harnesses are installed");
    let launches = inst.fake().launches();
    assert_eq!(launches.len(), 2);
    assert_eq!(launches[1]["env"]["PATH"], json!(path));
}
