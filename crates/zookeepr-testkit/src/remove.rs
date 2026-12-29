//! Removing what a test made.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::instance::chmod;

/// Removes `dir`, first making every directory under it writable (sentinels, mode-000 test dirs; Windows: every
/// read-only file).
pub fn remove_tree(dir: &Path) {
    fn open_up(dir: &Path) {
        let _ = chmod(dir, 0o700);
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                open_up(&entry.path());
            } else if cfg!(windows) {
                let _ = chmod(&entry.path(), 0o600);
            }
        }
    }
    open_up(dir);
    let _ = fs::remove_dir_all(dir);
}

/// [`remove_tree`] of a directory whose programs were just ended: on Windows one holds its files and its working directory for
/// a moment longer, so the removal is tried again for a few seconds.
pub fn remove_left(dir: &Path) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        remove_tree(dir);
        if !dir.exists() || Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
