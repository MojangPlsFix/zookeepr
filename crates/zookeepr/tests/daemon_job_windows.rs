//! The daemon's own kill-on-close job on Windows (D10): every process the daemon starts (ConPTY's
//! `OpenConsole.exe` hosts, the programs on them, the exec runner's git) ends with it. An orderly `core stop` waits
//! for them before the daemon exits; a killed daemon's job ends them. The app's bridge is no daemon child.
//! Testkit-instance tests: `test-hooks` builds only, run by `just test-int` after `just e2e-build` (the daemon
//! runs from `target/e2e/bin`). Each check covers its own daemon's descendants only, so tests can run together.
#![cfg(all(feature = "test-hooks", windows))]

mod git_fixture;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use git_fixture::{Repo, s};
use serde_json::json;
use zookeepr_proto::frame::{Frame, Kind};
use zookeepr_testkit::sys_windows::{alive, image_path, processes, start_time};
use zookeepr_testkit::{DaemonHandle, Hold, Instance, TestApp};

const TERMINALS: usize = 5;

/// Every live descendant of `root`: pid → (start time, image file name).
fn descendants(root: u32) -> BTreeMap<u32, (u64, String)> {
    let all = processes();
    let mut found = BTreeMap::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for &(pid, ppid) in &all {
            if ppid == parent && pid != root && !found.contains_key(&pid) {
                let (Some(start), Some(image)) = (start_time(pid), image_path(pid)) else {
                    continue;
                };
                // A recycled pid started after its parent is not that parent's child.
                if start_time(parent).is_some_and(|parent_start| start < parent_start) {
                    continue;
                }
                let name = image
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                found.insert(pid, (start, name));
                frontier.push(pid);
            }
        }
    }
    found
}

fn count(procs: &BTreeMap<u32, (u64, String)>, name: &str) -> usize {
    procs.values().filter(|(_, image)| image == name).count()
}

/// Waits until none of `procs` runs; panics with the survivors after `within`.
fn none_left(procs: &BTreeMap<u32, (u64, String)>, within: Duration) {
    let start = Instant::now();
    loop {
        let left: Vec<_> = procs.iter().filter(|(pid, (st, _))| alive(**pid, *st)).collect();
        if left.is_empty() {
            return;
        }
        assert!(start.elapsed() < within, "outlived the daemon: {left:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A git-shim daemon started directly (no breakaway from the runner's job needed) with `TERMINALS` pings running
/// on their consoles; returns the daemon and the app.
fn busy_daemon(inst: &Instance) -> (DaemonHandle, TestApp) {
    let daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(inst);
    for _ in 0..TERMINALS {
        app.terminal(&["ping", "-n", "120", "127.0.0.1"], None);
    }
    let start = Instant::now();
    while count(&descendants(daemon.pid), "ping.exe") < TERMINALS {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{:?}",
            descendants(daemon.pid)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    (daemon, app)
}

#[test]
fn core_stop_leaves_no_console_host_program_or_git_behind() {
    let inst = Instance::builder()
        .git_shim()
        .bootstrap_env("SHIM_GATE", "test/gate")
        .build();
    let (mut daemon, mut app) = busy_daemon(&inst);
    // A git the exec runner started, held open by the shim until the test releases it (it never does).
    let repo = Repo::new(&inst.path("t"));
    inst.cli().args(["project", "add", &s(&repo.root)]).run().assert_ok();
    let mut hold = Hold::new(inst.home());
    std::fs::write(inst.path("test").join("gate"), format!("{}\nworktree\n", hold.arg())).unwrap();
    let request = json!({"id": 9_000, "m": "worktree.list", "p": {"refresh": true}});
    app.send(&Frame::new(0, Kind::Msg, serde_json::to_vec(&request).unwrap()).unwrap());
    hold.wait_reached();

    let children = descendants(daemon.pid);
    assert!(count(&children, "openconsole.exe") >= TERMINALS, "{children:?}");
    assert_eq!(count(&children, "ping.exe"), TERMINALS, "{children:?}");
    assert!(count(&children, "git.exe") >= 1, "{children:?}");
    assert!(
        !children.contains_key(&app.pid()),
        "the app's bridge is a daemon child: {children:?}"
    );

    inst.cli().args(["core", "stop"]).run().assert_ok();
    daemon.wait_exit(Duration::from_secs(20));
    // Nothing is left by the time the daemon is gone: the stop waited for them, the job ended the rest.
    let log = inst.core_log();
    assert!(!log.contains("no daemon job"), "{log}");
    none_left(&children, Duration::from_millis(500));
    drop(hold);
}

#[test]
fn a_killed_daemon_leaves_no_console_host_or_program_behind() {
    let inst = Instance::builder().build();
    let (mut daemon, _app) = busy_daemon(&inst);
    let children = descendants(daemon.pid);
    assert!(count(&children, "openconsole.exe") >= TERMINALS, "{children:?}");
    daemon.kill9();
    daemon.wait_exit(Duration::from_secs(20));
    none_left(&children, Duration::from_secs(5));
}
