//! Shared helpers of the CLI tests (`cli_contract`, `fast_cli`): an isolated `ZOOKEEPR_HOME` and the real
//! `zookeepr` binary run with a cleared environment.
#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use zookeepr::ipc::server::CoreLock;
use zookeepr::layout::{RealFacts, current_platform};
use zookeepr_proto::layout::{Env, Facts, Inputs, Layout, resolve};

pub const DEADLINE: Duration = Duration::from_secs(10);
pub const POLL: Duration = Duration::from_millis(10);

pub struct Home {
    pub root: PathBuf,
    pub layout: Layout,
    /// Extra variables of every run.
    pub env: Vec<(String, String)>,
}

/// One CLI run.
pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    /// stdout as JSON.
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|err| panic!("stdout {:?}: {err}", self.stdout))
    }

    /// The `result` of a success, checking exit 0.
    pub fn ok(&self) -> Value {
        assert_eq!(self.code, 0, "stdout {} stderr {}", self.stdout, self.stderr);
        let json = self.json();
        assert_eq!(json["ok"], true, "{json}");
        json["result"].clone()
    }

    /// The `error` of a failure, checking the exit code.
    pub fn err(&self, code: i32) -> Value {
        assert_eq!(self.code, code, "stdout {} stderr {}", self.stdout, self.stderr);
        let json = self.json();
        assert_eq!(json["ok"], false, "{json}");
        json["error"].clone()
    }
}

impl From<Output> for Run {
    fn from(out: Output) -> Self {
        Run {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8(out.stdout).unwrap(),
            stderr: String::from_utf8(out.stderr).unwrap(),
        }
    }
}

impl Home {
    pub fn new() -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkcli-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("fakehome")).unwrap();
        let mut env = Env::new();
        env.insert("ZOOKEEPR_HOME", root.to_str().unwrap());
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: "/",
            facts: &RealFacts::new(),
        })
        .unwrap();
        Home {
            root,
            layout,
            env: Vec::new(),
        }
    }

    /// A 0700 dir for managed sockets; returns the path of `name` in it.
    pub fn run_dir_socket(&self, name: &str) -> PathBuf {
        let run = self.root.join("run");
        fs::create_dir_all(&run).unwrap();
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
        run.join(name)
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_zookeepr"));
        cmd.args(args)
            .env_clear()
            .env("ZOOKEEPR_HOME", &self.root)
            .env("HOME", self.root.join("fakehome"))
            .env("PATH", "/usr/bin:/bin")
            .envs(self.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .current_dir(&self.root)
            .stdin(Stdio::null());
        cmd
    }

    /// Adds `<root>/project` as a folder project and returns it: a terminal needs one (2026-12-14), and a CLI run
    /// [`Home::run_in`] it lands there.
    pub fn add_project(&self) -> PathBuf {
        let dir = self.root.join("project");
        fs::create_dir_all(&dir).unwrap();
        self.run(&["project", "add", "--folder", dir.to_str().unwrap()]).ok();
        dir
    }

    /// [`Home::run`] with `dir` as the caller's cwd.
    pub fn run_in(&self, dir: &Path, args: &[&str]) -> Run {
        self.command(args).current_dir(dir).output().unwrap().into()
    }

    pub fn run(&self, args: &[&str]) -> Run {
        self.command(args).output().unwrap().into()
    }

    /// Runs with extra variables.
    pub fn run_with(&self, args: &[&str], vars: &[(&str, &str)]) -> Run {
        let mut cmd = self.command(args);
        cmd.envs(vars.iter().copied());
        cmd.output().unwrap().into()
    }

    pub fn daemon_running(&self) -> bool {
        self.layout.core_lock().exists() && CoreLock::try_acquire(&self.layout.core_lock()).unwrap().is_none()
    }

    pub fn daemon_pid(&self) -> u64 {
        let text = fs::read_to_string(self.layout.state.join("core.json")).unwrap();
        serde_json::from_str::<Value>(&text).unwrap()["pid"].as_u64().unwrap()
    }

    /// SIGKILLs every PTY holder of this home (`core holder` from its versioned copy): its terminals die with it,
    /// as in a reboot.
    pub fn kill_holders(&self) {
        for pid in self.holders() {
            let _ = std::process::Command::new("kill")
                .args(["-9", &pid.to_string()])
                .status();
        }
    }

    /// The pids of this home's PTY holders.
    pub fn holders(&self) -> Vec<u32> {
        fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let pid = entry.file_name().to_string_lossy().parse::<u32>().ok()?;
                let exe = fs::read_link(entry.path().join("exe")).ok()?;
                let cmdline = fs::read(entry.path().join("cmdline")).ok()?;
                let holder = cmdline.windows(13).any(|w| w == b"\0core\0holder\0");
                (exe.starts_with(&self.layout.core) && holder).then_some(pid)
            })
            .collect()
    }

    /// Waits until no daemon holds `core.lock`.
    pub fn wait_gone(&self) {
        let start = Instant::now();
        while self.daemon_running() {
            assert!(start.elapsed() < DEADLINE, "the daemon did not exit");
            thread::sleep(POLL);
        }
    }

    /// Nothing was locked, copied, started or bound.
    pub fn assert_untouched(&self) {
        assert!(!self.layout.spawn_lock().exists(), "spawn.lock was created");
        assert!(!self.layout.core_lock().exists(), "core.lock was created");
        assert!(!self.layout.core.exists(), "a versioned copy was made");
        assert!(!self.layout.core_log().exists(), "a daemon was started");
        assert!(!self.layout.socket.exists(), "a socket was bound");
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        // A PTY holder outlives a killed core: `core stop` starts a core that adopts and stops its terminals.
        if self.daemon_running() || !self.holders().is_empty() {
            let _ = self.command(&["core", "stop"]).output();
            let start = Instant::now();
            while self.daemon_running() && start.elapsed() < DEADLINE {
                thread::sleep(POLL);
            }
        }
        for dir in [self.root.join("run"), self.layout.core.clone()] {
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn is_root() -> bool {
    RealFacts::new().uid() == 0
}

pub fn dir(path: &Path) {
    fs::create_dir_all(path).unwrap();
}
