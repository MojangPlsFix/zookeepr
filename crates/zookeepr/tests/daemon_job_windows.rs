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
use zookeepr::serving;
use zookeepr_proto::frame::{Frame, Kind};
use zookeepr_testkit::sys_windows::{alive, image_path, processes, start_time};
use zookeepr_testkit::{BlockHandle, DaemonHandle, Hold, Instance, PATIENCE, TestApp, procs, wait_for};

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
    daemon.kill9_with_holders();
    daemon.wait_exit(Duration::from_secs(20));
    none_left(&children, Duration::from_secs(5));
}

/// The Store's pwsh (a packaged app): the desktop app runtime starts its children outside every job.
fn store_pwsh() -> Option<String> {
    let alias = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\WindowsApps\pwsh.exe");
    alias.exists().then(|| alias.to_string_lossy().into_owned())
}

#[allow(unsafe_code)]
fn in_a_job(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::IsProcessInJob;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let mut result = 0;
    // SAFETY: plain calls; the handle is closed once.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        IsProcessInJob(process, std::ptr::null_mut(), &raw mut result);
        CloseHandle(process);
    }
    result != 0
}

/// A terminal whose Store pwsh starts a ping on a console of its own (only the job reaches it, never the console
/// close); returns the terminal and the ping (pid, start time) once it is in the terminal's job.
fn packaged_shell_ping(app: &mut TestApp, daemon: &DaemonHandle, pwsh: &str) -> (String, BTreeMap<u32, (u64, String)>) {
    let before: Vec<u32> = descendants(daemon.pid).into_keys().collect();
    let id = app.terminal(
        &[
            pwsh,
            "-NoLogo",
            "-NoProfile",
            "-NoExit",
            "-Command",
            "Start-Process ping -ArgumentList '-n','120','127.0.0.1' -WindowStyle Hidden",
        ],
        None,
    );
    let start = Instant::now();
    loop {
        let ping: BTreeMap<_, _> = descendants(daemon.pid)
            .into_iter()
            .filter(|(pid, (_, image))| image == "ping.exe" && !before.contains(pid))
            .collect();
        if ping.len() == 1 && ping.keys().all(|&pid| in_a_job(pid)) {
            return (id, ping);
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{ping:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn what_a_packaged_shell_started_ends_with_its_tab_and_with_a_killed_daemon() {
    let Some(pwsh) = store_pwsh() else {
        let why = "no pwsh from the Store: nothing starts outside the terminal's job";
        return zookeepr_testkit::skip_without("pwsh-store", why);
    };
    let inst = Instance::builder().build();
    let mut daemon = inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    let (closed, first) = packaged_shell_ping(&mut app, &daemon, &pwsh);
    let (_, second) = packaged_shell_ping(&mut app, &daemon, &pwsh);
    inst.cli().args(["terminal", "close", &closed]).run().assert_ok();
    none_left(&first, Duration::from_secs(10));
    assert!(
        second.iter().all(|(pid, (st, _))| alive(*pid, *st)),
        "the other tab's ping ended too"
    );
    daemon.kill9_with_holders();
    daemon.wait_exit(Duration::from_secs(20));
    none_left(&second, Duration::from_secs(5));
}

#[test]
fn what_the_terminals_zookeepr_starts_ends_with_it() {
    // AC-UPG-15: Windows has no `exec`, so the terminals' copy stays as the parent of the build it hands over to.
    // A caller that ends only what it started (a hook's timeout) must not leave that build running.
    let inst = Instance::builder().build();
    let block = BlockHandle::new(&inst);
    let state = inst.path("test/forward");
    std::fs::create_dir_all(&state).expect("state dir");
    // The copy is this build; what it hands over to is a program that runs until its pipe closes.
    serving::install(&state, &inst.zookeepr()).expect("publish");
    serving::install(&state, &inst.helper("zk-test-block")).expect("point");
    let mut forwarder = inst
        .command(serving::exe(&state))
        .arg(block.arg())
        .spawn()
        .expect("spawn the copy");
    procs::own(forwarder.id());
    let (pid, started) = wait_for("the program the copy hands over to", PATIENCE, || {
        processes().into_iter().find_map(|(pid, parent)| {
            let image = image_path(pid).filter(|_| parent == forwarder.id())?;
            (image.file_name()? == "zk-test-block.exe").then_some((pid, start_time(pid)?))
        })
    });
    forwarder.kill().expect("end the copy");
    forwarder.wait().expect("wait for the copy");
    procs::disown(forwarder.id());
    wait_for("the program to end with the copy", PATIENCE, || {
        (!alive(pid, started)).then_some(())
    });
}
