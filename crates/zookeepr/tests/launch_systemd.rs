//! The systemd detach path (AC-CORE-25, M1.D5): on a host with a user systemd manager, an autostart runs the
//! daemon as a transient service whose environment holds only the allowlisted keys, with control-group cleanup.
//! Skips without a manager unless `ZOOKEEPR_REQUIRE_SYSTEMD=1`, which turns the skip into a failure.
#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use zookeepr::ipc::client::{self, CoreCmd};
use zookeepr::ipc::launch::{self, copy};
use zookeepr::layout::{RealFacts, current_platform};
use zookeepr_proto::layout::{Env, Inputs, resolve};

const DEADLINE: Duration = Duration::from_secs(10);

fn systemctl(args: &[&str], runtime: &str) -> String {
    let out = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .env("XDG_RUNTIME_DIR", runtime)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Stops the unit if the test failed before the daemon did.
struct Unit<'a> {
    name: String,
    runtime: &'a str,
    root: PathBuf,
}

impl Drop for Unit<'_> {
    fn drop(&mut self) {
        let _ = systemctl(&["stop", &self.name], self.runtime);
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn systemd_service_env_and_unit_isolated() {
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let manager = !runtime.is_empty() && Path::new(&runtime).join("systemd/private").exists();
    if !manager {
        assert_ne!(
            std::env::var("ZOOKEEPR_REQUIRE_SYSTEMD").as_deref(),
            Ok("1"),
            "no user systemd manager"
        );
        return;
    }
    let root = std::env::temp_dir().join(format!("zkls-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("fakehome")).unwrap();
    let s = |p: &Path| p.to_str().unwrap().to_owned();
    let env = Env::new()
        .with("ZOOKEEPR_HOME", &s(&root))
        .with("HOME", &s(&root.join("fakehome")))
        .with("XDG_RUNTIME_DIR", &runtime)
        .with("ZOOKEEPR_TEST_CANARY", "leak");
    let layout = resolve(&Inputs {
        platform: current_platform(),
        env: &env,
        cwd: "/",
        facts: &RealFacts::new(),
    })
    .unwrap();
    let source = Path::new(env!("CARGO_BIN_EXE_zookeepr"));
    let key = copy::ensure(&layout, launch::VERSION, source).unwrap().key;
    let unit = Unit {
        name: layout.unit_name(&key),
        runtime: &runtime,
        root,
    };
    launch::connect(&layout, &env, source).unwrap();

    let show = systemctl(
        &[
            "show",
            &unit.name,
            "-p",
            "ActiveState",
            "-p",
            "KillMode",
            "-p",
            "Environment",
        ],
        &runtime,
    );
    assert!(show.contains("ActiveState=active"), "{show}");
    assert!(show.contains("KillMode=control-group"), "{show}");
    let environment = show.lines().find_map(|l| l.strip_prefix("Environment=")).unwrap();
    let mut keys: Vec<&str> = environment
        .split_whitespace()
        .map(|kv| kv.split('=').next().unwrap())
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "HOME",
            "XDG_RUNTIME_DIR",
            "ZOOKEEPR_ENV",
            "ZOOKEEPR_HOME",
            "ZOOKEEPR_SOCKET",
            "ZOOKEEPR_STATE_DIR"
        ],
        "{environment}"
    );
    assert!(unit.name.starts_with(&layout.unit_prefix()));

    // The same build again right after a stop: the launcher waits for the old unit before reusing its name.
    assert_eq!(client::run(&layout, CoreCmd::Stop), 0);
    launch::connect(&layout, &env, source).unwrap();
    let state = systemctl(&["show", &unit.name, "-p", "ActiveState", "--value"], &runtime);
    assert_eq!(state.trim(), "active");

    assert_eq!(client::run(&layout, CoreCmd::Stop), 0);
    let start = Instant::now();
    loop {
        let state = systemctl(&["show", &unit.name, "-p", "ActiveState", "--value"], &runtime);
        if state.trim() == "inactive" || state.trim().is_empty() {
            break;
        }
        assert!(start.elapsed() < DEADLINE, "the unit is still {state}");
        thread::sleep(Duration::from_millis(20));
    }
}
