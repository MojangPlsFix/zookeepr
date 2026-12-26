//! Shared temp-home helpers of the launcher tests (`fast_launch`, `launch`).
#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use zookeepr::ipc::client::{self, CoreCmd};
use zookeepr::ipc::launch::{self, LaunchError};
use zookeepr::ipc::server::CoreLock;
use zookeepr::layout::{RealFacts, current_platform};
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::layout::{Env, Facts, Inputs, Layout, resolve};

pub const DEADLINE: Duration = Duration::from_secs(10);
pub const POLL: Duration = Duration::from_millis(10);

pub struct Home {
    pub root: PathBuf,
    pub env: Env,
    pub layout: Layout,
}

impl Home {
    /// An isolated home; `socket` sets `ZOOKEEPR_SOCKET` (a managed caller) relative to it.
    pub fn new(socket: Option<&str>) -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkl-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("fakehome")).unwrap();
        let s = |p: &Path| p.to_str().unwrap().to_owned();
        let mut env = Env::new()
            .with("ZOOKEEPR_HOME", &s(&root))
            .with("HOME", &s(&root.join("fakehome")))
            .with("ZOOKEEPR_TEST_CANARY", "leak");
        if let Some(socket) = socket {
            let run = root.join("run");
            fs::create_dir_all(&run).unwrap();
            fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
            env.insert("ZOOKEEPR_SOCKET", &s(&run.join(socket)));
        }
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: "/",
            facts: &RealFacts::new(),
        })
        .unwrap();
        Home { root, env, layout }
    }

    pub fn connect(&self) -> Result<std::os::unix::net::UnixStream, LaunchError> {
        launch::connect(&self.layout, &self.env, Path::new(env!("CARGO_BIN_EXE_zookeepr")))
    }

    /// Nothing was locked, copied or started.
    pub fn assert_untouched(&self) {
        assert!(!self.layout.spawn_lock().exists(), "spawn.lock was created");
        assert!(!self.layout.core_lock().exists(), "core.lock was created");
        assert!(!self.layout.core.exists(), "a versioned copy was made");
        assert!(!self.layout.core_log().exists(), "a daemon was started");
    }

    pub fn daemon_pid(&self) -> u32 {
        let text = fs::read_to_string(self.layout.state.join("core.json")).unwrap();
        let core: serde_json::Value = serde_json::from_str(&text).unwrap();
        u32::try_from(core["pid"].as_u64().unwrap()).unwrap()
    }

    /// Stops the daemon and waits until it released `core.lock`.
    pub fn stop(&self) {
        assert_eq!(client::run(&self.layout, CoreCmd::Stop(client::Then::Resume)), 0);
        let start = Instant::now();
        while CoreLock::try_acquire(&self.layout.core_lock()).unwrap().is_none() {
            assert!(start.elapsed() < DEADLINE, "the daemon did not exit");
            thread::sleep(POLL);
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::set_permissions(self.root.join("run"), fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn assert_sandbox_denied(result: Result<impl Sized, LaunchError>, case: &str) {
    let Err(err) = result else {
        panic!("{case}: connected");
    };
    let body = err.body();
    assert_eq!(body.code, ErrorCode::SandboxDenied, "{case}: {err}");
    assert!(body.hint.unwrap().contains("escalated permissions"), "{case}");
    assert_eq!(launch::policy::EXIT_TRANSPORT, 3);
}

pub fn is_root() -> bool {
    RealFacts::new().uid() == 0
}

pub fn source_file(dir: &Path, bytes: &[u8]) -> PathBuf {
    let source = dir.join("install").join("zookeepr");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, bytes).unwrap();
    source
}

pub fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

pub fn version_dir(home: &Home, name: &str, age_s: u64, exe: &[u8]) -> PathBuf {
    let dir = home.layout.core.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("zookeepr"), exe).unwrap();
    fs::set_permissions(dir.join("zookeepr"), fs::Permissions::from_mode(0o755)).unwrap();
    let when = SystemTime::now() - Duration::from_secs(age_s);
    fs::File::open(&dir).unwrap().set_modified(when).unwrap();
    dir
}
