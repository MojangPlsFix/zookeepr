//! A Windows daemon and its terminals keep the session essentials (M1.D5, D22): a daemon under a temp
//! `ZOOKEEPR_HOME` with no test bootstrap runs a `cmd.exe /c set` terminal, whose environment has `SystemRoot`,
//! `PATH`, `USERPROFILE` and `TEMP`; the daemon reports the caller's `USERPROFILE` as its home.
//!
//! The daemon is started with `core serve` directly: cargo runs tests in a kill-on-close job without
//! `BREAKAWAY_OK`, so an autostart from here fails with `breakaway_denied` by design (PLAN §Detaching per OS).
//! The block an autostart passes (the caller's environment plus the instance overrides) is pinned by
//! `platform::windows::tests::daemon_env_block_carries_the_session_essentials`.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

const DEADLINE: Duration = Duration::from_secs(20);

struct Home(PathBuf);

impl Home {
    fn cli(&self, args: &[&str]) -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_zookeepr"))
            .args(args)
            .env("ZOOKEEPR_HOME", &self.0)
            .env_remove("ZOOKEEPR_SOCKET")
            .output()
            .expect("run the cli");
        let text = String::from_utf8_lossy(&out.stdout);
        serde_json::from_str(text.trim()).unwrap_or_else(|_| panic!("{args:?} printed {text:?}"))
    }
}

impl Home {
    /// Starts `core serve` with this test's environment and waits until it answers `core status`.
    fn serve(&self) -> Child {
        let child = Command::new(env!("CARGO_BIN_EXE_zookeepr"))
            .args(["core", "serve"])
            .env("ZOOKEEPR_HOME", &self.0)
            .env_remove("ZOOKEEPR_SOCKET")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("core serve");
        let start = Instant::now();
        while self.cli(&["core", "status"])["result"]["running"] != true {
            assert!(start.elapsed() < DEADLINE, "core serve did not come up");
            thread::sleep(Duration::from_millis(50));
        }
        child
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.cli(&["core", "stop"]);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `NAME=value` lines of a `set` listing, by case-insensitive name.
fn var<'a>(listing: &'a str, key: &str) -> Option<&'a str> {
    listing
        .lines()
        .filter_map(|line| line.trim_end().split_once('='))
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value)
}

#[test]
fn daemon_and_terminals_keep_session_essentials() {
    let home = Home(std::env::temp_dir().join(format!("zklw-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&home.0);
    let work = home.0.join("work");
    std::fs::create_dir_all(&work).expect("home");
    let cwd = work.to_str().expect("utf-8 temp dir");
    let mut daemon = home.serve();
    let added = home.cli(&["project", "add", "--folder", cwd]);
    assert_eq!(added["ok"], true, "{added}");

    let created = home.cli(&[
        "terminal",
        "new",
        "--cwd",
        cwd,
        "--",
        "cmd.exe",
        "/c",
        "set & ping -n 30 127.0.0.1 >nul",
    ]);
    assert_eq!(created["ok"], true, "{created}");
    let id = created["result"]["id"].as_str().expect("terminal id").to_owned();

    let start = Instant::now();
    let listing = loop {
        let read = home.cli(&["terminal", "read", &id, "--lines", "500"]);
        let text = read["result"]["text"].as_str().unwrap_or_default().to_owned();
        if var(&text, "USERPROFILE").is_some() && var(&text, "TEMP").is_some() {
            break text;
        }
        assert!(start.elapsed() < DEADLINE, "no `set` output: {read}");
        thread::sleep(Duration::from_millis(50));
    };
    for key in ["SystemRoot", "PATH", "USERPROFILE", "TEMP"] {
        let value = var(&listing, key).unwrap_or_default();
        assert!(!value.is_empty(), "{key} is missing in the terminal:\n{listing}");
    }
    assert!(
        Path::new(var(&listing, "SystemRoot").unwrap_or_default())
            .join("System32")
            .is_dir(),
        "SystemRoot points at Windows"
    );

    let status = home.cli(&["core", "status"]);
    let profile = std::env::var("USERPROFILE").expect("USERPROFILE");
    assert_eq!(status["result"]["env"]["home"], profile.as_str(), "{status}");
    let _ = home.cli(&["terminal", "close", &id, "--force"]);
    let _ = home.cli(&["core", "stop"]);
    let _ = daemon.wait();
}
