//! A core that `zookeepr core connect` starts from inside a launcher's kill-on-close job leaves that job (D10;
//! AC-CORE-30, the native part of AC-WSL-10): closing the job ends the bridge and nothing else. The "launcher" is this
//! test binary run as [`launcher_probe`]. Testkit instance: `test-hooks` builds only, after `just e2e-build`.
#![cfg(all(feature = "test-hooks", windows))]

use std::io::{BufRead as _, BufReader};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use zookeepr_testkit::sys_windows::{app_job, assign_current, image_path, pid_in_job, processes};
use zookeepr_testkit::{Instance, PATIENCE, eventually, procs, wait_for};

/// The variable naming the `zookeepr` the launcher starts.
const LAUNCHER: &str = "ZK_DETACH_LAUNCHER";
const REPORT: &str = "zk-detach ";

/// The launcher half, only under [`LAUNCHER`]: joins a new app-like job, starts `core connect` in it on the test's
/// own stdin pipe (so only the job can end the bridge), reports `<bridge> <core> <bridge in job> <core in job>`
/// and holds the job's only handle until it is killed.
#[test]
fn launcher_probe() {
    let Some(zookeepr) = std::env::var_os(LAUNCHER) else {
        // not-a-skip: this is the re-executed launcher's half
        return;
    };
    let job = app_job().expect("the job");
    assign_current(&job).expect("join the job");
    let mut bridge = Command::new(&zookeepr)
        .args(["core", "connect"])
        .stdin(Stdio::inherit())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the bridge");
    let core = wait_for("the core the bridge starts", PATIENCE, || {
        let out = Command::new(&zookeepr).args(["core", "status"]).output().ok()?;
        let status: Value = serde_json::from_slice(&out.stdout).ok()?;
        status["result"]["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok())
    });
    let member = |pid| pid_in_job(pid, &job).expect("a live process");
    println!(
        "{REPORT}{} {core} {} {}",
        bridge.id(),
        member(bridge.id()),
        member(core)
    );
    // The bridge ends only with the job, whose handle this process holds until it is killed.
    bridge.wait().expect("the bridge");
}

/// The `ping.exe` running in one of `inst`'s terminals.
fn ping(inst: &Instance) -> Option<u32> {
    let table = processes();
    let holder = inst.home().holder_processes().first()?.pid;
    let below = |mut pid: u32| {
        for _ in 0..8 {
            let Some(&(_, parent)) = table.iter().find(|(p, _)| *p == pid) else {
                return false;
            };
            if parent == holder {
                return true;
            }
            pid = parent;
        }
        false
    };
    table.iter().map(|&(pid, _)| pid).find(|&pid| {
        image_path(pid).and_then(|p| p.file_name().map(|n| n.eq_ignore_ascii_case("ping.exe"))) == Some(true)
            && below(pid)
    })
}

fn live(pid: u32) -> (u32, u64) {
    (pid, procs::start_time(pid).expect("a live process"))
}

#[test]
fn a_bridge_started_core_and_its_terminals_outlive_the_launchers_job() {
    let inst = Instance::builder().build();
    let mut launcher = inst
        .command(std::env::current_exe().expect("this test binary"))
        .args(["--exact", "launcher_probe", "--nocapture", "--test-threads=1"])
        .env(LAUNCHER, inst.zookeepr())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the launcher");
    // Held to the end: the bridge sees no EOF when the launcher dies.
    let _stdin = launcher.stdin.take();
    let report = BufReader::new(launcher.stdout.take().expect("stdout"))
        .lines()
        .map_while(Result::ok)
        // libtest prints `test launcher_probe ... ` first, so the report continues that line.
        .find_map(|line| line.split_once(REPORT).map(|(_, report)| report.to_owned()))
        .expect("the launcher reports");
    let mut words = report.split(' ');
    let mut pid = || words.next().and_then(|w| w.parse::<u32>().ok()).expect("a pid");
    let (bridge, core) = (live(pid()), live(pid()));
    assert!(
        report.ends_with(" true false"),
        "bridge in the job, core outside it: {report}"
    );

    let project = inst.project();
    inst.cli()
        .args(["terminal", "new", "--cwd", project.to_str().expect("UTF-8")])
        .args(["--", "cmd", "/c", "ping", "-t", "127.0.0.1"])
        .run()
        .assert_ok();
    let ping = live(wait_for("ping", PATIENCE, || ping(&inst)));

    launcher.kill().expect("close the job with its holder");
    launcher.wait().expect("reap");
    eventually("the bridge ends with the job", Duration::from_secs(1), || {
        !procs::alive(bridge.0, bridge.1)
    });
    // An observation window (AC-WSL-10): still alive 5 s later.
    let closed = Instant::now();
    while closed.elapsed() < Duration::from_secs(5) {
        assert!(procs::alive(core.0, core.1), "the core outlives the job");
        assert!(procs::alive(ping.0, ping.1), "the terminal's program outlives the job");
        thread::sleep(Duration::from_millis(100));
    }
    let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
    assert_eq!(
        (&status["pid"], status["live_terminals"].as_u64()),
        (&Value::from(core.0), Some(1)),
        "{status}"
    );
}
