//! Pipes the test holds to release helper programs (testing/E2E.md §2.9): `BlockHandle` for `zk-test-block <pipe>`
//! (dropping the handle releases every reader with EOF) and `Hold` for `zk-emit --hold-at … --release <pipe>`
//! (the test sees when the emitter reached its hold point, then releases it).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, Mode};

use crate::instance::TestHome;
use crate::{Must, PATIENCE, wait_for};

/// Creates a FIFO at `path` (mode 0600).
pub fn mkfifo(path: &Path) -> std::io::Result<()> {
    rustix::fs::mkfifoat(CWD, path, Mode::from_raw_mode(0o600)).map_err(std::io::Error::from)
}

/// Opens `path` for writing without blocking; fails (`ENXIO`) while no reader has it open.
pub fn open_writer_nonblocking(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .write(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(path)
}

/// A FIFO under `<h>/test/` that keeps `zk-test-block <pipe>` blocked until the handle is dropped.
pub struct BlockHandle {
    path: PathBuf,
    holder: Option<File>,
}

impl BlockHandle {
    pub fn new(home: &TestHome) -> BlockHandle {
        let path = home.path(&format!("test/block-{}.pipe", home.next_id()));
        mkfifo(&path).must(format!("mkfifo {}", path.display()));
        // Read+write never blocks on a FIFO and makes this handle a writer: readers see EOF only when it closes.
        let holder = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .must("open the block pipe");
        BlockHandle {
            path,
            holder: Some(holder),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The path as a shell word.
    pub fn arg(&self) -> String {
        self.path.to_str().must("UTF-8").to_owned()
    }

    /// Releases every reader now.
    pub fn release(mut self) {
        self.holder = None;
    }
}

/// A FIFO an emitter opens for reading at its hold point.
pub struct Hold {
    path: PathBuf,
    writer: Option<File>,
}

impl Hold {
    pub fn new(home: &TestHome) -> Hold {
        let path = home.path(&format!("test/hold-{}.pipe", home.next_id()));
        mkfifo(&path).must(format!("mkfifo {}", path.display()));
        Hold { path, writer: None }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn arg(&self) -> String {
        self.path.to_str().must("UTF-8").to_owned()
    }

    /// Waits until the emitter opened the pipe (it is at its hold point) and keeps it waiting.
    #[track_caller]
    pub fn wait_reached(&mut self) {
        let path = self.path.clone();
        let writer = wait_for("the emitter's hold point", PATIENCE, || {
            open_writer_nonblocking(&path).ok()
        });
        self.writer = Some(writer);
    }

    /// Lets the emitter go on.
    #[track_caller]
    pub fn release(mut self) {
        if self.writer.is_none() {
            self.wait_reached();
        }
        if let Some(mut writer) = self.writer.take() {
            writer.write_all(b"go\n").must("release the hold");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn fifo_writer_needs_a_reader() {
        let dir = std::env::temp_dir().join(format!("zk-fifo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p");
        mkfifo(&path).unwrap();
        assert!(mkfifo(&path).is_err(), "exists");
        assert!(open_writer_nonblocking(&path).is_err(), "no reader yet");
        let reader_path = path.clone();
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            File::open(reader_path).unwrap().read_to_string(&mut text).unwrap();
            text
        });
        let mut writer = wait_for("reader", PATIENCE, || open_writer_nonblocking(&path).ok());
        writer.write_all(b"hi").unwrap();
        drop(writer);
        assert_eq!(reader.join().unwrap(), "hi");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
