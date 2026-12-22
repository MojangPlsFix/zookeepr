//! Logging init (M1.D2) in re-executed child processes, so each child owns its global subscriber, panic hook and
//! a controlled `ZOOKEEPR_LOG`. AC-PERSIST-19 (CLI stderr-only part). Part of the mutation suite.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

use zookeepr::log::{LOG_FILE, init_cli, init_daemon};

struct TempRoot(PathBuf);

impl TempRoot {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zkg-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp root");
        Self(dir)
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Child half: runs only when re-executed with `ZKG_CHILD` set.
#[test]
fn child_probe() {
    // not-a-skip: this is the re-executed child's half
    let Ok(mode) = std::env::var("ZKG_CHILD") else { return };
    match mode.as_str() {
        "cli" => init_cli().expect("init_cli"),
        "daemon" => {
            let layout = zookeepr::layout::resolve_current().expect("layout");
            init_daemon(Path::new("state"), Some(zookeepr::errors::start(&layout))).expect("init_daemon");
        }
        // not-a-skip: no other mode exists
        _ => return,
    }
    tracing::warn!("zk-warn-line");
    tracing::info!("zk-info-line");
    tracing::debug!("zk-debug-line");
    for name in ["first", "second"] {
        tracing::error!(err = "/home/mira/acme: gone", detail = "acme", name, "zk-error-line");
    }
    let caught = std::panic::catch_unwind(|| panic!("zk-panic-sentinel"));
    assert!(caught.is_err());
    assert!(init_cli().is_err(), "a second init is refused");
}

fn child(mode: &str, cwd: &Path, filter: Option<&str>) -> Output {
    let mut cmd = Command::new(std::env::current_exe().expect("exe"));
    cmd.args(["--exact", "child_probe", "--nocapture", "--test-threads=1"])
        .env_remove("ZOOKEEPR_LOG")
        .env("ZKG_CHILD", mode)
        .env("ZOOKEEPR_HOME", cwd)
        .env("HOME", "/home/mira")
        .env("USERPROFILE", "/home/mira")
        .current_dir(cwd);
    if let Some(f) = filter {
        cmd.env("ZOOKEEPR_LOG", f);
    }
    let out = cmd.output().expect("child");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    out
}

fn entries(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn cli_logs_stderr_only() {
    let t = TempRoot::new();
    let out = child("cli", &t.0, None);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("zk-warn-line"), "{err}");
    assert!(!err.contains("zk-info-line"), "CLI default is warn: {err}");
    assert!(err.contains("panicked: zk-panic-sentinel"), "{err}");
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains("zk-warn-line"),
        "stdout carries no logs"
    );
    assert!(entries(&t.0).is_empty(), "the CLI writes no file: {:?}", entries(&t.0));

    let out = child("cli", &t.0, Some("debug"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("zk-info-line") && err.contains("zk-debug-line"), "{err}");

    let out = child("cli", &t.0, Some("zookeepr=loud"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("ignoring invalid ZOOKEEPR_LOG=\"zookeepr=loud\"; using warn"),
        "{err}"
    );
    assert!(!err.contains("zk-info-line"), "{err}");

    // The real CLI installs that logger: `ZOOKEEPR_LOG=debug` shows its debug record on stderr, stdout stays the
    // bare envelope, and the isolated home gains no log file.
    let home = TempRoot::new();
    let out = Command::new(env!("CARGO_BIN_EXE_zookeepr"))
        .args(["core", "status"])
        .env("ZOOKEEPR_HOME", &home.0)
        .env("ZOOKEEPR_LOG", "debug")
        .env_remove("ZOOKEEPR_SOCKET")
        .current_dir(&home.0)
        .output()
        .expect("zookeepr core status");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");
    assert!(
        err.contains("DEBUG") && err.contains("core management command"),
        "{err}"
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "{\"ok\":true,\"result\":{\"running\":false}}\n"
    );
    assert_eq!(log_files(&home.0), Vec::<PathBuf>::new(), "the CLI writes no log file");

    let out = Command::new(env!("CARGO_BIN_EXE_zookeepr"))
        .args(["core", "status"])
        .env("ZOOKEEPR_HOME", &home.0)
        .env_remove("ZOOKEEPR_LOG")
        .env_remove("ZOOKEEPR_SOCKET")
        .current_dir(&home.0)
        .output()
        .expect("zookeepr core status");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !err.contains("core management command"),
        "the CLI default is warn: {err}"
    );
}

/// Every `*.log` file under `dir`, recursively.
fn log_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for entry in fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                todo.push(path);
            } else if path.extension().is_some_and(|e| e == "log") {
                found.push(path);
            }
        }
    }
    found
}

/// AC-ERR-01, AC-ERR-02: what the daemon logs as an error, a panic included, is kept before the process goes on.
#[test]
fn the_daemon_keeps_its_errors() {
    let t = TempRoot::new();
    child("daemon", &t.0, None);
    let kept = zookeepr::errors::Files::new(&t.0.join("state"))
        .read("errors.json")
        .expect("errors.json");
    let [error, crash] = &kept.errors[..] else {
        panic!("one error counted twice and a crash: {kept:?}");
    };
    assert_eq!((error.message.as_str(), error.count), ("zk-error-line: ~/…: gone", 2));
    assert!(
        error.place.starts_with("crates/zookeepr/tests/fast_layout_log.rs:"),
        "{error:?}"
    );
    assert!(
        error.build.starts_with(env!("CARGO_PKG_VERSION")) && error.system.contains('('),
        "{error:?}"
    );
    assert!(
        crash.crash && crash.message.ends_with(" panicked: zk-panic-sentinel"),
        "{crash:?}"
    );
    assert!(!error.crash && crash.place.contains("fast_layout_log.rs:"), "{crash:?}");
}

#[test]
fn daemon_logs_to_core_log() {
    let t = TempRoot::new();
    let out = child("daemon", &t.0, None);
    let text = fs::read_to_string(t.0.join("state").join(LOG_FILE)).expect("core.log");
    assert!(text.contains("zk-info-line") && text.contains("zk-warn-line"), "{text}");
    assert!(!text.contains("zk-debug-line"), "daemon default is info: {text}");
    assert!(text.contains("panicked: zk-panic-sentinel"), "{text}");
    assert!(
        text.contains(" panic: ") && text.contains("fast_layout_log.rs"),
        "target and location: {text}"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !err.contains("zk-info-line") && !err.contains("zk-panic-sentinel"),
        "nothing on stderr: {err}"
    );

    let t = TempRoot::new();
    child("daemon", &t.0, Some("warn"));
    let text = fs::read_to_string(t.0.join("state").join(LOG_FILE)).expect("core.log");
    assert!(
        text.contains("zk-warn-line") && !text.contains("zk-info-line"),
        "{text}"
    );
}
