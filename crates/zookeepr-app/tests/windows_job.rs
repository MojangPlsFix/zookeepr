//! The app's bridge job (M1.T13, AC-CORE-34): every `core connect` bridge runs in one job whose limit flags are
//! exactly `KILL_ON_JOB_CLOSE | BREAKAWAY_OK`; terminating the app ends its bridges within 2 s while the daemon
//! they autostarted (with explicit breakaway, M1.D5) keeps running with the same pid.
//!
//! The "app" is this test binary re-executed with `ZK_JOB_APP` set: it starts a native bridge the way the app does
//! (`Link::spawn`), waits for `welcome`, checks the job from the inside and reports the bridge pid on stdout.
//! The `zookeepr` under test is `ZOOKEEPR_TEST_BIN_DIR`'s, else the one `cargo test --workspace` builds beside
//! this test (`target/<profile>/`).
#![cfg(windows)]

use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use zookeepr_app::conn::{Inbox, Item, Launch, Link};
use zookeepr_app::win_job::{self, BRIDGE_LIMITS};
use zookeepr_proto::msg::DaemonMsg;

const APP_VAR: &str = "ZK_JOB_APP";
const PID_PREFIX: &str = "zk-bridge-pid=";

/// The `zookeepr.exe` under test.
fn zookeepr_bin() -> PathBuf {
    let path = match std::env::var_os("ZOOKEEPR_TEST_BIN_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir).join("zookeepr.exe"),
        None => {
            let profile = if cfg!(debug_assertions) { "debug" } else { "release" };
            zookeepr_testkit::workspace_target().join(profile).join("zookeepr.exe")
        }
    };
    assert!(
        path.is_file(),
        "{} is missing: run `cargo build -p zookeepr --bin zookeepr` (or set ZOOKEEPR_TEST_BIN_DIR)",
        path.display()
    );
    path
}

/// The app half: runs only when re-executed with `ZK_JOB_APP=<home>`.
#[test]
fn app_probe() {
    // not-a-skip: this is the re-executed app's half
    let Some(home) = std::env::var_os(APP_VAR) else { return };
    let mut launch = Launch::native(zookeepr_bin());
    launch.env = vec![("ZOOKEEPR_HOME".into(), home)];
    let inbox = Inbox::default();
    let link = Link::spawn(&launch, &inbox, 0, 1).expect("spawn the bridge");
    link.wire.hello_app("native");
    let deadline = Instant::now() + Duration::from_secs(30);
    'welcome: loop {
        assert!(Instant::now() < deadline, "no welcome");
        for item in gpui::block_on(inbox.next()) {
            match item.item {
                Item::Msg(DaemonMsg::Welcome(_)) => break 'welcome,
                Item::Ended(why) => panic!("the bridge ended: {why}"),
                _ => {}
            }
        }
    }
    let job = win_job::bridge().expect("the bridge job");
    assert_eq!(win_job::limits(job).expect("limits"), BRIDGE_LIMITS);
    assert!(
        win_job::contains(job, link.pid().expect("a native bridge has a pid")).expect("IsProcessInJob"),
        "the bridge is in the job"
    );
    println!("{PID_PREFIX}{}", link.pid().expect("a native bridge has a pid"));
    // Stay up until the parent terminates this process (it never writes to our stdin).
    let _ = std::io::stdin().read_line(&mut String::new());
    drop(link);
}

/// Whether `pid` is a running process (`tasklist`, which prints the pid only when it exists).
fn alive(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .expect("tasklist");
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

/// `zookeepr core status` in `home`: the running daemon's pid.
fn daemon_pid(zookeepr: &Path, home: &Path) -> Option<u64> {
    let out = zookeepr_testkit::outside_terminal(&mut Command::new(zookeepr))
        .args(["core", "status"])
        .env("ZOOKEEPR_HOME", home)
        .output()
        .expect("core status");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("status JSON");
    json["result"]["pid"].as_u64()
}

#[test]
fn bridge_job_flags_and_daemon_survival() {
    if std::env::var_os(APP_VAR).is_some() {
        // not-a-skip: the app half is `app_probe`; the outer assertions ran in the parent
        return;
    }
    for tree in [false, true] {
        an_ended_app_leaves_its_core(tree);
    }
}

/// The app is ended alone, or with `tree` with every process below it, as "End process tree" of the Task Manager does.
fn an_ended_app_leaves_its_core(tree: bool) {
    let zookeepr = zookeepr_bin();
    let home = std::env::temp_dir().join(format!("zk-winjob-{tree}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("home");

    let mut app = zookeepr_testkit::outside_terminal(&mut Command::new(std::env::current_exe().expect("exe")))
        .args(["--exact", "app_probe", "--nocapture", "--test-threads=1"])
        .env(APP_VAR, &home)
        .env("ZOOKEEPR_HOME", &home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the app");
    let stdout = app.stdout.take().expect("stdout");
    let bridge: u32 = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        // With one test thread libtest prints `test app_probe ... ` before the test runs, so the pid line
        // continues that line rather than starting its own.
        .find_map(|line| {
            let (_, pid) = line.split_once(PID_PREFIX)?;
            pid.trim().parse().ok()
        })
        .expect("the app reported its bridge");
    let daemon = daemon_pid(&zookeepr, &home).expect("the bridge autostarted the daemon");

    // TerminateProcess(app): the job's last handle closes with it.
    if tree {
        let pid = app.id().to_string();
        let ended = Command::new("taskkill").args(["/F", "/T", "/PID", &pid]).output();
        assert!(ended.is_ok_and(|out| out.status.success()), "taskkill");
    } else {
        app.kill().expect("terminate the app");
    }
    let _ = app.wait();
    let killed = Instant::now();
    zookeepr_testkit::eventually("the bridge died with the app", Duration::from_secs(2), || {
        !alive(bridge)
    });
    assert!(killed.elapsed() <= Duration::from_secs(2));
    assert_eq!(
        daemon_pid(&zookeepr, &home),
        Some(daemon),
        "the daemon survived with its pid"
    );

    let _ = zookeepr_testkit::outside_terminal(&mut Command::new(&zookeepr))
        .args(["core", "stop"])
        .env("ZOOKEEPR_HOME", &home)
        .output();
    let _ = std::fs::remove_dir_all(PathBuf::from(&home));
}
