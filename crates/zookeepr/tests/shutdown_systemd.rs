//! A user manager of systemd that stops, as at a logout, a reboot or a shutdown, with a real core, its PTY holder and
//! programs that take the signal in their own ways (AC-RESUME-43): each terminal runs again after the next start. The
//! manager is one of its own in a scope of the user's, so nothing else is stopped; it needs the `systemd-user`
//! capability (testing/E2E.md §2.7).
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::Value;
use zookeepr_testkit::instance::remove_tree;
use zookeepr_testkit::{Instance, PATIENCE, procs, wait_for};

/// A user manager with its own runtime dir.
struct Manager {
    child: Child,
    runtime: PathBuf,
}

impl Manager {
    /// `None` where no user manager may start one.
    fn start(runtime: &Path) -> Option<Manager> {
        let outer = std::env::var("XDG_RUNTIME_DIR").ok()?;
        if !Path::new(&outer).join("systemd/private").exists() {
            return None;
        }
        fs::create_dir_all(runtime).unwrap();
        fs::set_permissions(runtime, fs::Permissions::from_mode(0o700)).unwrap();
        // In a scope, `systemd-run` becomes the program it runs: the child is the manager.
        let child = Command::new("systemd-run")
            .args(["--user", "--scope", "--quiet", "--collect", "-p", "Delegate=yes"])
            .args(["env", "-i", "PATH=/usr/bin:/bin", "LANG=C.UTF-8"])
            .arg(format!("HOME={}", runtime.display()))
            .arg(format!("XDG_RUNTIME_DIR={}", runtime.display()))
            .args(["/usr/lib/systemd/systemd", "--user", "--unit=basic.target"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let manager = Manager {
            child,
            runtime: runtime.to_owned(),
        };
        wait_for("the user manager", PATIENCE, || {
            runtime.join("systemd/private").exists().then_some(())
        });
        Some(manager)
    }

    /// What a logout and a shutdown do to a user's manager: it stops every unit, then ends.
    fn stop(mut self) {
        let pid = self.child.id();
        assert!(procs::sigterm(pid, procs::start_time(pid).expect("the manager runs")));
        self.child.wait().unwrap();
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // systemd leaves files there that nobody may open.
        let hidden = self.runtime.join("systemd/inaccessible");
        let _ = fs::set_permissions(&hidden, fs::Permissions::from_mode(0o700));
        for entry in fs::read_dir(hidden).into_iter().flatten().flatten() {
            let _ = fs::set_permissions(entry.path(), fs::Permissions::from_mode(0o700));
        }
        remove_tree(&self.runtime);
    }
}

fn terminals(inst: &Instance) -> Vec<Value> {
    let workspace = inst.workspace_json().expect("workspace.json");
    workspace["terminals"].as_array().expect("terminals").clone()
}

#[test]
fn a_manager_that_stops_loses_no_terminal() {
    // AC-RESUME-43
    let runtime = std::env::temp_dir().join(format!("zksd-{}", std::process::id()));
    let Some(mut manager) = Manager::start(&runtime) else {
        return zookeepr_testkit::skip_without("systemd-user", "no user systemd manager");
    };
    let inst = Instance::builder().fake_harnesses(&["claude", "codex"]).build();
    inst.fake().plan(
        "[[launch]]\nharness = \"codex\"\nscript = \"fails.zkfake\"\ntimes = 1000\n[default]\nscript = \"leaves.zkfake\"\n",
    );
    inst.fake()
        .script("leaves.zkfake", "print up\nwait signal TERM\nexit 0\n");
    inst.fake()
        .script("fails.zkfake", "print up\nwait signal TERM\nexit 3\n");
    let cli = |args: &[&str]| {
        let run = inst.cli().args(args.iter().copied());
        run.env("XDG_RUNTIME_DIR", runtime.to_string_lossy())
            .run()
            .assert_ok()
            .clone()
    };
    let dir = inst.path("src/w");
    fs::create_dir_all(&dir).unwrap();
    let cwd = dir.to_string_lossy().into_owned();
    cli(&["project", "add", "--folder", &cwd]);
    cli(&["agent", "spawn", "claude", "--cwd", &cwd]);
    cli(&["agent", "spawn", "codex", "--cwd", &cwd]);
    cli(&["terminal", "new", "--cwd", &cwd]);
    let slow = "trap 'sleep 1; exit 0' TERM HUP; while :; do sleep 0.05; done";
    cli(&["terminal", "new", "--cwd", &cwd, "--", "sh", "-c", slow]);
    let stops: u32 = std::env::var("ZK_STOPS").map_or(3, |n| n.parse().unwrap());
    for stop in 1..=stops {
        wait_for("every terminal runs", PATIENCE, || {
            let all = terminals(&inst);
            let kinds = |kind: &str| all.iter().filter(|t| t["kind"]["type"] == kind).count();
            let whole = (kinds("agent"), kinds("shell"), kinds("command")) == (2, 1, 1);
            assert!(whole, "stop {stop}: {all:#?}\n{}", inst.core_log());
            let fakes = inst.fake().launches().len() >= 2 * stop as usize;
            (fakes && all.iter().all(|t| t["state"]["type"] == "running")).then_some(())
        });
        // The scripts wait for the signal once they printed.
        std::thread::sleep(std::time::Duration::from_millis(100));
        let before = inst.core_log().len();
        manager.stop();
        eprintln!("{}", &inst.core_log()[before..]);
        let states: Vec<Value> = terminals(&inst).iter().map(|t| serde_json::json!([t["kind"]["harness"], t["state"], t["retry"]])).collect();
        eprintln!("stop {stop}: {}", serde_json::to_string(&states).unwrap());
        manager = Manager::start(&runtime).expect("it started before");
        cli(&["terminal", "list"]);
    }
    let log = inst.core_log();
    eprintln!("holder first: {}", log.matches("PTY holder lost").count());
    assert_eq!(
        cli(&["errors", "--json"])["errors"],
        serde_json::json!([]),
        "{}",
        inst.core_log()
    );
}
