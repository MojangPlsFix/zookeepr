//! `DaemonHandle` (testing/E2E.md §2.2): one `zookeepr core serve`, identified by pid **and** process start time so
//! pid reuse is never mistaken for survival.

#[cfg(target_os = "linux")]
use std::fs;
use std::fs::{OpenOptions, TryLockError};
use std::process::Child;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::cli::Cli;
use crate::instance::TestHome;
use crate::wire::RawConn;
use crate::{Must, PATIENCE, POLL, journey, procs};

/// One daemon process of an instance.
pub struct DaemonHandle {
    pub pid: u32,
    /// Start time in clock ticks since boot (`/proc/<pid>/stat` field 22); Windows: the creation time.
    pub start_time: u64,
    pub build: String,
    pub proto: u64,
    /// The `env` record of `core status`.
    pub env: Value,
    home: TestHome,
    /// Set for a direct `core serve` child of the harness.
    child: Option<Child>,
}

impl DaemonHandle {
    /// The daemon `core status` reports, if one runs.
    pub fn from_status(home: &TestHome) -> Option<DaemonHandle> {
        let status = Cli::new(home).args(["core", "status"]).run().assert_ok().clone();
        if status["running"] != Value::Bool(true) {
            return None;
        }
        let pid = u32::try_from(status["pid"].as_u64().must("core status pid")).must("pid");
        let start_time = procs::start_time(pid).must(format!("daemon {pid} is not a live process"));
        Some(DaemonHandle {
            pid,
            start_time,
            build: status["build"].as_str().unwrap_or_default().to_owned(),
            proto: status["proto"].as_u64().unwrap_or_default(),
            env: status["env"].clone(),
            home: home.clone(),
            child: None,
        })
    }

    /// `zookeepr core serve` as a child of the harness, with the base and bootstrap variables, once it serves.
    pub fn start_direct(home: &TestHome) -> DaemonHandle {
        DaemonHandle::start_direct_with(home, &[])
    }

    /// [`DaemonHandle::start_direct`] with variables only this daemon's own environment carries (no file under `<h>`
    /// names them).
    pub fn start_direct_with(home: &TestHome, extra: &[(&str, &str)]) -> DaemonHandle {
        let n = home.next_id();
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(home.path(&format!("test/serve-{n}.log")))
            .must("open the direct serve log");
        let mut child = home
            .command(home.zookeepr())
            .args(["core", "serve"])
            .envs(home.bootstrap().iter().map(|(k, v)| (k, v)))
            .envs(extra.iter().copied())
            .stdout(log.try_clone().must("clone log"))
            .stderr(log)
            .spawn()
            .must("spawn core serve");
        procs::own(child.id());
        journey::record(
            "spawn",
            serde_json::json!({"pid": child.id(), "argv": ["zookeepr", "core", "serve"]}),
        );
        let start = Instant::now();
        while !RawConn::welcomes(home.socket()) {
            if let Some(status) = child.try_wait().must("try_wait core serve") {
                panic!("core serve exited early ({status}): {}", home.core_log());
            }
            assert!(start.elapsed() < PATIENCE, "core serve did not come up");
            std::thread::sleep(POLL);
        }
        let mut handle = DaemonHandle::from_status(home).must("core status after a direct start");
        assert_eq!(handle.pid, child.id(), "the serving daemon is not the one started");
        handle.child = Some(child);
        handle
    }

    /// Whether this exact process (pid and start time) still runs.
    pub fn is_alive(&self) -> bool {
        procs::alive(self.pid, self.start_time)
    }

    /// Whether `other` is the same process.
    pub fn same_process(&self, other: &DaemonHandle) -> bool {
        self.pid == other.pid && self.start_time == other.start_time
    }

    /// SIGKILL (Windows: `TerminateProcess`), and until it has exited: a dying core still holds `core.lock`, so a test
    /// that ends at once would send `core stop` to a core that is gone, which starts another for the holder's terminals.
    #[track_caller]
    pub fn kill9(&self) {
        assert!(
            procs::kill9(self.pid, self.start_time),
            "daemon {} is not running",
            self.pid
        );
        journey::record("kill9", serde_json::json!({"pid": self.pid}));
        let start = Instant::now();
        while self.is_alive() {
            assert!(start.elapsed() < PATIENCE, "daemon {} survives SIGKILL", self.pid);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// SIGKILL of the core, then of every PTY holder of its home: the terminals are lost as in a reboot or a holder
    /// crash, so the next core resumes them (D41). [`DaemonHandle::kill9`] alone leaves them running in the holder.
    /// `spawn.lock` is held meanwhile: an app that reconnects at once would start a core that still finds the holders.
    #[track_caller]
    pub fn kill9_with_holders(&self) {
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.home.layout().spawn_lock())
            .must("open spawn.lock");
        match lock.try_lock() {
            // A test that holds it already keeps every launcher waiting as well.
            Ok(()) | Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(err)) => panic!("take spawn.lock: {err}"),
        }
        self.kill9();
        self.home.kill_holders();
    }

    /// SIGTERM (the resumable planned shutdown).
    #[cfg(target_os = "linux")]
    #[track_caller]
    pub fn sigterm(&self) {
        assert!(
            procs::sigterm(self.pid, self.start_time),
            "daemon {} is not running",
            self.pid
        );
        journey::record("sigterm", serde_json::json!({"pid": self.pid}));
    }

    /// Waits until the process has exited; panics after `deadline`. Returns the exit code of a direct child.
    #[track_caller]
    pub fn wait_exit(&mut self, deadline: Duration) -> Option<i32> {
        let start = Instant::now();
        loop {
            if let Some(child) = self.child.as_mut() {
                if let Some(status) = child.try_wait().must("try_wait core serve") {
                    procs::disown(self.pid);
                    self.child = None;
                    journey::record("exit", serde_json::json!({"pid": self.pid, "code": status.code()}));
                    return status.code();
                }
            } else {
                procs::reap_orphans();
                if !self.is_alive() {
                    journey::record("exit", serde_json::json!({"pid": self.pid}));
                    return None;
                }
            }
            assert!(
                start.elapsed() < deadline,
                "daemon {} still runs after {deadline:?}",
                self.pid
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// `zookeepr core status`'s `result`.
    pub fn core_status(&self) -> Value {
        Cli::new(&self.home).args(["core", "status"]).run().assert_ok().clone()
    }

    pub fn workspace_json(&self) -> Option<Value> {
        self.home.workspace_json()
    }

    pub fn core_json(&self) -> Option<Value> {
        self.home.core_json()
    }

    /// `core.log` (shared by every daemon of the instance).
    pub fn log(&self) -> String {
        self.home.core_log()
    }

    /// The executable the daemon runs.
    pub fn exe(&self) -> Option<std::path::PathBuf> {
        #[cfg(target_os = "linux")]
        return fs::read_link(format!("/proc/{}/exe", self.pid)).ok();
        #[cfg(windows)]
        return crate::sys_windows::image_path(self.pid);
    }
}

impl Drop for DaemonHandle {
    fn drop(&mut self) {
        // A direct child left running is the instance's to stop; it is reaped like an orphan from now on.
        if let Some(child) = self.child.take() {
            procs::disown(child.id());
        }
    }
}
