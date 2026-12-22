//! `applog::init` (M1.D2) in re-executed child processes, so each child owns its global subscriber, panic hook and
//! a controlled `ZOOKEEPR_LOG`: records, the filter and panics reach `<state>/app.log`, and nothing reaches stderr.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use zookeepr_app::applog::{LOG_FILE, init, set_level};

struct TempRoot(PathBuf);

impl TempRoot {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zk-applog-init-{}-{}",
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

/// Child half: runs only when re-executed with `ZK_APPLOG_CHILD` set.
#[test]
fn child_probe() {
    if std::env::var_os("ZK_APPLOG_CHILD").is_none() {
        // not-a-skip: this is the re-executed child's half
        return;
    }
    init(Path::new("state"), None).expect("init");
    tracing::warn!("zk-warn-line");
    tracing::info!("zk-info-line");
    tracing::debug!("zk-debug-line");
    // `[log] level` as `config.toml` and a reload of it give it.
    set_level("debug");
    tracing::debug!("zk-debug-by-config");
    set_level("error");
    tracing::warn!("zk-warn-by-config");
    set_level("info");
    let caught = std::panic::catch_unwind(|| panic!("zk-panic-sentinel"));
    assert!(caught.is_err());
    assert!(init(Path::new("state"), None).is_err(), "a second init is refused");
}

/// Runs the child in `cwd` with `ZOOKEEPR_LOG` = `filter`; returns its `app.log` and stderr.
fn child(cwd: &Path, filter: Option<&str>) -> (String, String) {
    let mut cmd = Command::new(std::env::current_exe().expect("exe"));
    cmd.args(["--exact", "child_probe", "--nocapture", "--test-threads=1"])
        .env_remove("ZOOKEEPR_LOG")
        .env("ZK_APPLOG_CHILD", "1")
        .current_dir(cwd);
    if let Some(f) = filter {
        cmd.env("ZOOKEEPR_LOG", f);
    }
    let out = cmd.output().expect("child");
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{err}");
    let log = fs::read_to_string(cwd.join("state").join(LOG_FILE)).expect("app.log");
    (log, err)
}

#[test]
fn init_logs_to_app_log_with_filter_and_panic_hook() {
    let t = TempRoot::new();
    let (log, err) = child(&t.0, None);
    assert!(log.contains("zk-warn-line") && log.contains("zk-info-line"), "{log}");
    assert!(!log.contains("zk-debug-line"), "the default is info: {log}");
    assert!(log.contains("zk-debug-by-config"), "the config raises it: {log}");
    assert!(!log.contains("zk-warn-by-config"), "a reload lowers it: {log}");
    assert!(
        log.contains("panicked: zk-panic-sentinel") && log.contains(" panic: "),
        "{log}"
    );
    assert!(
        !err.contains("zk-info-line") && !err.contains("zk-panic-sentinel"),
        "nothing on stderr: {err}"
    );

    let t = TempRoot::new();
    let (log, _) = child(&t.0, Some("debug"));
    assert!(log.contains("zk-debug-line"), "{log}");
    assert!(log.contains("zk-warn-by-config"), "the variable wins: {log}");

    let t = TempRoot::new();
    let (log, _) = child(&t.0, Some("app=loud"));
    assert!(
        log.contains("ignoring invalid ZOOKEEPR_LOG=\"app=loud\"; using info"),
        "{log}"
    );
    assert!(!log.contains("zk-debug-line"), "{log}");
    assert!(
        log.contains("zk-debug-by-config") && !log.contains("zk-warn-by-config"),
        "an invalid variable leaves it to the config: {log}"
    );
}
