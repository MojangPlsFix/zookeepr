//! A reader racing a store's atomic replaces (D53, AC-PERSIST-05): [`race`] opens the state file in a loop on
//! another thread while the writer runs, and records every read that does not find a complete document.
//!
//! Windows: a filesystem filter (Defender real-time scanning) occasionally stalls a rename for 5–40 ms after the
//! old name is unlinked, so readers find the name absent meanwhile. Measured at about 1 in 30 000 renames for
//! `MoveFileExW`, POSIX-semantics and classic `FileRenameInfoEx` alike, with or without other open handles; it is
//! outside the store's control. Such a run of absent reads is counted in [`Race::missing_runs`], and `.bak` must
//! hold a complete document throughout it (D53: load recovers from `.bak`). `ReplaceFileW` makes a run on nearly
//! every replace and makes readers fail with sharing violations.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

/// What the reader saw.
#[derive(Debug, Default)]
pub struct Race {
    pub reads: usize,
    /// Runs of consecutive reads that found the name absent while `.bak` was complete.
    pub missing_runs: usize,
    /// Partial or unreadable documents, errors other than an absent name, an absent name without a complete
    /// `.bak`, and documents older than one read before.
    pub failures: Vec<String>,
}

/// Reads `file` in a loop while `write` runs. `index` returns a complete document's position in the writer's
/// sequence, `None` for a partial or unparsable one; positions read from `file` never go back.
pub fn race(file: &Path, bak: &Path, index: fn(&[u8]) -> Option<u64>, write: impl FnOnce()) -> Race {
    let done = Arc::new(AtomicBool::new(false));
    let reader = {
        let (done, file, bak): (_, PathBuf, PathBuf) = (done.clone(), file.to_owned(), bak.to_owned());
        thread::spawn(move || {
            let mut race = Race::default();
            let (mut last, mut absent) = (0, false);
            while !done.load(Ordering::Relaxed) {
                race.reads += 1;
                match std::fs::read(&file) {
                    Ok(bytes) => {
                        absent = false;
                        match index(&bytes) {
                            Some(i) if i >= last => last = i,
                            Some(i) => race.failures.push(format!("went back from {last} to {i}")),
                            None => race.failures.push(format!("partial: {} bytes", bytes.len())),
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        match std::fs::read(&bak).map(|b| index(&b)) {
                            Ok(Some(_)) => {}
                            other => race.failures.push(format!("absent, and .bak {other:?}")),
                        }
                        race.missing_runs += usize::from(!absent);
                        absent = true;
                    }
                    Err(e) => race.failures.push(format!("read: {e}")),
                }
            }
            race
        })
    };
    write();
    done.store(true, Ordering::Relaxed);
    reader.join().expect("the reader thread")
}
