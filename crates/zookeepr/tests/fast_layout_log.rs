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
    let Ok(mode) = std::env::var("ZKG_CHILD") else { return };
    match mode.as_str() {
        "cli" => init_cli().expect("init_cli"),
        "daemon" => init_daemon(Path::new("state")).expect("init_daemon"),
        _ => return,
    }
    tracing::warn!("zk-warn-line");
    tracing::info!("zk-info-line");
    tracing::debug!("zk-debug-line");
    let caught = std::panic::catch_unwind(|| panic!("zk-panic-sentinel"));
    assert!(caught.is_err());
    assert!(init_cli().is_err(), "a second init is refused");
}

fn child(mode: &str, cwd: &Path, filter: Option<&str>) -> Output {
    let mut cmd = Command::new(std::env::current_exe().expect("exe"));
    cmd.args(["--exact", "child_probe", "--nocapture", "--test-threads=1"])
        .env_remove("ZOOKEEPR_LOG")
        .env("ZKG_CHILD", mode)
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
