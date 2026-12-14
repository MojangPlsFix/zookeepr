//! `app.lock` (M1.U21; D9, D52, AC-CORE-39): the lock is an OS file lock in the app state dir, so a crashed app
//! (here a `flock` holder killed with SIGKILL) frees it and the next launch is primary; an app in another
//! `ZOOKEEPR_HOME` is independent. The second launch itself (activation through the core, exit 0) is the UI
//! suite's `conn::ac_tray_25_second_launch_activates_the_first`, against a real core.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use zookeepr_app::conn::instance::{self, Instance, LOCK_FILE};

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

/// Another process holding `app.lock` (an app that has not crashed yet): one process, so `kill -9` of it is a
/// crash of the holder.
fn hold(state: &Path) -> Child {
    let child = Command::new("sh")
        .args(["-c", "exec 9>>\"$1\" && flock 9 && exec sleep 30", "sh"])
        .arg(state.join(LOCK_FILE))
        .stdin(Stdio::null())
        .spawn()
        .expect("sh + flock (util-linux)");
    let start = Instant::now();
    while matches!(instance::acquire(state).expect("probe"), Instance::Primary(_)) {
        assert!(start.elapsed() < Duration::from_secs(5), "flock never took the lock");
        std::thread::sleep(Duration::from_millis(10));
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
    // kill -9 of A frees the lock: the next launch is primary.
    app_a.kill().expect("kill -9");
    app_a.wait().expect("reap");
    assert!(matches!(
        instance::acquire(&a.state()).expect("lock"),
        Instance::Primary(_)
    ));
}
