//! `app.lock` (M1.U21; D9, D52, AC-CORE-39): the lock is an OS file lock in the app state dir, so a crashed app
//! (here a holder process killed with `Child::kill`, SIGKILL / `TerminateProcess`) frees it and the next launch is
//! primary; an app in another `ZOOKEEPR_HOME` is independent. The second launch itself (activation through the
//! core, exit 0) is the UI suite's `conn::ac_tray_25_second_launch_activates_the_first`, against a real core.
//!
//! The holder is this test binary re-run as [`hold_helper`] with [`HOLD_ENV`] set, so the test needs no shell
//! tools and runs on every OS.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use zookeepr_app::conn::instance::{self, Instance};

/// Set (to a state dir) only in the holder process: [`hold_helper`] takes the lock there and waits to be killed.
const HOLD_ENV: &str = "ZOOKEEPR_TEST_SINGLE_INSTANCE_HOLD";
/// What the holder prints once it holds the lock.
const HELD: &str = "zk-single-instance-held";

struct Home(PathBuf);

impl Home {
    fn new() -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zksi-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("state")).expect("state dir");
        Home(root)
    }

    fn state(&self) -> PathBuf {
        self.0.join("state")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The holder: with [`HOLD_ENV`] set, takes `app.lock` as an app would and keeps it until killed. A no-op test
/// otherwise.
#[test]
fn hold_helper() {
    let Some(state) = std::env::var_os(HOLD_ENV) else {
        // not-a-skip: this is the helper process's half
        return;
    };
    let lock = instance::acquire(Path::new(&state)).expect("holder: app.lock");
    assert!(matches!(lock, Instance::Primary(_)), "holder: the lock was not free");
    let mut out = std::io::stdout();
    writeln!(out, "{HELD}").expect("holder: stdout");
    out.flush().expect("holder: stdout");
    // sleep: killed by the test long before this ends; the deadline only bounds an orphaned holder.
    std::thread::sleep(Duration::from_secs(60));
    drop(lock);
}

/// Another process holding `app.lock` (an app that has not crashed yet); returns once it holds it.
fn hold(state: &Path) -> Child {
    let mut child = Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", "hold_helper", "--nocapture", "--test-threads=1"])
        .env(HOLD_ENV, state)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("holder");
    let stdout = child.stdout.take().expect("holder stdout");
    let held = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        // libtest prints `test hold_helper ... ` without a newline before the holder's own output.
        .any(|line| line.contains(HELD));
    if !held {
        let _ = child.kill();
        let status = child.wait();
        panic!("the holder never took the lock: {status:?}");
    }
    child
}

#[test]
fn lock_released_on_crash_and_per_home() {
    let (a, b) = (Home::new(), Home::new());
    let mut app_a = hold(&a.state());
    assert!(matches!(
        instance::acquire(&a.state()).expect("lock"),
        Instance::Secondary
    ));
    // Another home runs alongside A.
    assert!(matches!(
        instance::acquire(&b.state()).expect("lock"),
        Instance::Primary(_)
    ));
    // A crash of A (killed, no cleanup) frees the lock: the next launch is primary. Windows may release a dead
    // process's locks a moment after it exits, so this polls briefly.
    app_a.kill().expect("kill the holder");
    app_a.wait().expect("reap");
    let start = Instant::now();
    while matches!(instance::acquire(&a.state()).expect("lock"), Instance::Secondary) {
        assert!(start.elapsed() < Duration::from_secs(5), "the lock outlived its holder");
        std::thread::sleep(Duration::from_millis(10));
    }
}
