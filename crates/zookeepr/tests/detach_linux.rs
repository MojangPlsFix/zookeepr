//! Detaching on Linux (D10, PLAN §Detaching per OS): the daemon's start-time checks of the bootstrap env it was
//! given.
#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

/// A temp `ZOOKEEPR_HOME`, removed on drop.
struct Home(PathBuf);

impl Home {
    fn new() -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkdl-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("fakehome")).expect("home");
        Home(root)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// AC-CORE-28: `core serve` given a `ZOOKEEPR_SOCKET` other than the socket its `ZOOKEEPR_HOME` resolves to exits
/// non-zero before binding; neither socket path is created and stderr names both.
#[test]
fn socket_self_check_mismatch_refuses() {
    let home = Home::new();
    let own = home.0.join("run").join("core.sock");
    let given = home.0.join("elsewhere").join("core.sock");
    let out = Command::new(env!("CARGO_BIN_EXE_zookeepr"))
        .args(["core", "serve"])
        .env_clear()
        .env("ZOOKEEPR_HOME", &home.0)
        .env("ZOOKEEPR_SOCKET", &given)
        .env("HOME", home.0.join("fakehome"))
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .output()
        .expect("run core serve");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "core serve served a foreign socket: {stderr}");
    assert!(
        stderr.contains(given.to_str().unwrap()) && stderr.contains(own.to_str().unwrap()),
        "stderr names both sockets: {stderr}"
    );
    assert!(!given.exists() && !given.parent().unwrap().exists());
    assert!(!own.exists());
}
