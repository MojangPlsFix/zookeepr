//! The systemd detach path (AC-CORE-25, M1.D5): on a host with a user systemd manager, an autostart runs the
//! daemon as a transient service whose environment holds only the allowlisted keys, with control-group cleanup;
//! and no daemon ever registers itself for autostart (AC-WSL-55, D42). Skips without a manager unless
//! `ZOOKEEPR_REQUIRE_SYSTEMD=1`, which turns the skip into a failure.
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

/// `$XDG_RUNTIME_DIR` when a user systemd manager runs; `None` (a skip) otherwise, unless
/// `ZOOKEEPR_REQUIRE_SYSTEMD=1` makes that a failure.
fn manager_runtime() -> Option<String> {
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let manager = !runtime.is_empty() && Path::new(&runtime).join("systemd/private").exists();
    if !manager {
        assert_ne!(
            std::env::var("ZOOKEEPR_REQUIRE_SYSTEMD").as_deref(),
            Ok("1"),
            "no user systemd manager"
        );
        return None;
    }
    Some(runtime)
}

#[test]
fn systemd_service_env_and_unit_isolated() {
    let Some(runtime) = manager_runtime() else { return };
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
    wait_inactive(&unit.name, &runtime);
}

#[track_caller]
fn wait_inactive(unit: &str, runtime: &str) {
    wait_inactive_while(unit, runtime, || {});
}

/// Waits until `unit` is inactive, calling `each` before every look at it.
#[track_caller]
fn wait_inactive_while(unit: &str, runtime: &str, mut each: impl FnMut()) {
    let start = Instant::now();
    loop {
        each();
        let state = systemctl(&["show", unit, "-p", "ActiveState", "--value"], runtime);
        if state.trim() == "inactive" || state.trim().is_empty() {
            break;
        }
        assert!(start.elapsed() < DEADLINE, "the unit is still {state}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// The file names in `dir` (none when it does not exist).
fn names(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

/// AC-WSL-55 (Linux half): after an autostart through `systemd-run --user` (deploy and connect), a terminal, an
/// idle exit and a second autostart ended by `core stop`, no unit of this instance was registered: no file under
/// the user's `systemd/user` config dirs, no enabled unit file, and `/etc/wsl.conf` unchanged. The real user's
/// unit dir is checked for this instance's unit prefix only (testkit isolation); the instance's own (fake) home for
/// any `*zookeepr*`.
#[test]
fn no_persistent_unit_registered() {
    let Some(runtime) = manager_runtime() else { return };
    let root = std::env::temp_dir().join(format!("zkpu-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("fakehome")).unwrap();
    fs::create_dir_all(root.join("test")).unwrap();
    // An idle exit on demand (`test.clock`), as the bootstrap channel gives every autostarted daemon (AC-CORE-47).
    fs::write(
        root.join("test/bootstrap.toml"),
        "[env]\nZOOKEEPR_TEST_CLOCK = \"virtual\"\n",
    )
    .unwrap();
    fs::write(root.join("test/clock.json"), r#"{"now_ms":1765612300000}"#).unwrap();
    let s = |p: &Path| p.to_str().unwrap().to_owned();
    let vars = [
        ("ZOOKEEPR_HOME", s(&root)),
        ("HOME", s(&root.join("fakehome"))),
        ("XDG_RUNTIME_DIR", runtime.clone()),
        ("PATH", "/usr/bin:/bin".to_owned()),
    ];
    let env = vars.iter().fold(Env::new(), |env, (k, v)| env.with(k, v));
    let layout = resolve(&Inputs {
        platform: current_platform(),
        env: &env,
        cwd: "/",
        facts: &RealFacts::new(),
    })
    .unwrap();
    let wsl_conf = fs::read("/etc/wsl.conf").ok();
    let cli = |args: &[&str]| -> serde_json::Value {
        // The `test-hooks` copy from `just e2e-build`: it honours the bootstrap clock.
        let out = Command::new(zookeepr_testkit::bin("zookeepr"))
            .args(args)
            .env_clear()
            .envs(vars.iter().map(|(k, v)| (*k, v.as_str())))
            .current_dir(&root)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{args:?}: {out:?}"))
    };
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();
    let project = project.to_str().unwrap();
    let added = cli(&["project", "add", "--folder", project]);
    assert_eq!(added["ok"], true, "{added}");
    let created = cli(&["terminal", "new", "--cwd", project, "--", "sh", "-c", "exit 0"]);
    assert_eq!(created["ok"], true, "{created}");
    let pattern = format!("{}*", layout.unit_prefix());
    let units = systemctl(&["list-units", "--all", "--plain", "--no-legend", &pattern], &runtime);
    let unit = Unit {
        name: units.split_whitespace().next().unwrap_or_default().to_owned(),
        runtime: &runtime,
        root: root.clone(),
    };
    assert!(
        unit.name.starts_with(&layout.unit_prefix()),
        "the daemon runs as a transient unit: {units}"
    );
    // Idle exit: no client and nothing running for 60 s on the virtual clock.
    let mut clock = zookeepr_testkit::wire::RawConn::connect_as(&layout.socket, "reporter").unwrap();
    let start = Instant::now();
    while cli(&["core", "status"])["result"]["live_terminals"] != 0 {
        assert!(start.elapsed() < DEADLINE, "the command did not end");
        thread::sleep(Duration::from_millis(20));
    }
    // The daemon sees the last `core status` leave on its own thread, maybe only after an advance, and is idle from
    // then on: each advance runs out a minute after it. The one that ends the daemon may go unanswered.
    wait_inactive_while(&unit.name, &runtime, || {
        let _ = clock.call("test.clock", serde_json::json!({"advance_ms": 60_000}));
    });
    drop(clock);
    // A second autostart, ended by `core stop`.
    assert_eq!(cli(&["terminal", "list"])["ok"], true);
    assert_eq!(cli(&["core", "stop"])["ok"], true);
    wait_inactive(&unit.name, &runtime);

    let real_config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")))
        .unwrap();
    let mine = names(&real_config.join("systemd/user"));
    assert!(
        mine.iter().all(|n| !n.starts_with(&layout.unit_prefix())),
        "a unit file of this instance: {mine:?}"
    );
    let fake = names(&root.join("fakehome/.config/systemd/user"));
    assert!(fake.iter().all(|n| !n.contains("zookeepr")), "{fake:?}");
    let files = systemctl(&["list-unit-files", "--no-legend", &pattern], &runtime);
    assert!(!files.contains("enabled"), "{files}");
    assert_eq!(fs::read("/etc/wsl.conf").ok(), wsl_conf, "/etc/wsl.conf unchanged");
}
