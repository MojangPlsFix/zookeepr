//! Pipes the test holds to release helper programs (testing/E2E.md §2.9): `BlockHandle` for `zk-test-block <pipe>`
//! (dropping the handle releases every reader with EOF) and `Hold` for `zk-emit --hold-at … --release <pipe>`
//! (the test sees when the emitter reached its hold point, then releases it).
//!
//! Linux: FIFOs under `<h>/test/`. Windows: named pipes `\\.\pipe\zk-<8 hex>-…` of which the test is the server; a
//! helper opens one as a plain file for reading, and the server closing its end is the reader's EOF.

use std::fs::File;
#[cfg(unix)]
use std::fs::OpenOptions;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use rustix::fs::{CWD, Mode};

use crate::instance::TestHome;
#[cfg(unix)]
use crate::wait_for;
use crate::{Must, PATIENCE};

/// Creates a FIFO at `path` (mode 0600).
#[cfg(unix)]
pub fn mkfifo(path: &Path) -> std::io::Result<()> {
    rustix::fs::mkfifoat(CWD, path, Mode::from_raw_mode(0o600)).map_err(std::io::Error::from)
}

/// Opens `path` for writing without blocking; fails (`ENXIO`) while no reader has it open.
#[cfg(unix)]
pub fn open_writer_nonblocking(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .write(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(path)
}

/// Where the pipe `kind`-`n` of `home` lives.
fn pipe_path(home: &TestHome, kind: &str) -> PathBuf {
    let n = home.next_id();
    #[cfg(unix)]
    return home.path(&format!("test/{kind}-{n}.pipe"));
    #[cfg(windows)]
    {
        let base = home.base().file_name().unwrap_or_default().to_string_lossy();
        PathBuf::from(format!(r"\\.\pipe\zk-{base}-{kind}-{n}"))
    }
}

/// The server side of one named pipe on Windows: a listening instance is always there for the next reader, and
/// every connected reader is held until the server drops.
#[cfg(windows)]
mod server {
    use std::fs::File;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::Instant;

    use crate::sys_windows::{pipe_accept, pipe_instance};
    use crate::{Must, PATIENCE, POLL};

    pub struct Server {
        name: String,
        stop: Arc<AtomicBool>,
        readers: Arc<Mutex<Vec<File>>>,
        thread: Option<JoinHandle<()>>,
    }

    impl Server {
        pub fn new(name: &str) -> Server {
            // Created before returning, so a reader started right after finds it.
            let mut current = pipe_instance(name).must(format!("create the pipe {name}"));
            let stop = Arc::new(AtomicBool::new(false));
            let readers = Arc::new(Mutex::new(Vec::new()));
            let (pipe, stop_, readers_) = (name.to_owned(), stop.clone(), readers.clone());
            let thread = std::thread::spawn(move || {
                // A second instance listens while the first waits, so a reader never finds none.
                let Ok(mut next) = pipe_instance(&pipe) else { return };
                while pipe_accept(&current).is_ok() && !stop_.load(Ordering::SeqCst) {
                    readers_.lock().unwrap_or_else(|e| e.into_inner()).push(current);
                    current = next;
                    match pipe_instance(&pipe) {
                        Ok(pipe) => next = pipe,
                        Err(_) => return,
                    }
                }
            });
            Server {
                name: name.to_owned(),
                stop,
                readers,
                thread: Some(thread),
            }
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            self.readers.lock().unwrap_or_else(|e| e.into_inner()).clear();
            let Some(thread) = self.thread.take() else { return };
            // The accept loop wakes on a connection: connect until it has ended (at most both listening instances).
            let mut wake = Vec::new();
            let start = Instant::now();
            while !thread.is_finished() && start.elapsed() < PATIENCE {
                if let Ok(client) = File::open(&self.name) {
                    wake.push(client);
                } else {
                    std::thread::sleep(POLL);
                }
            }
            let _ = thread.join();
        }
    }
}

/// A pipe that keeps `zk-test-block <pipe>` blocked until the handle is dropped.
pub struct BlockHandle {
    path: PathBuf,
    #[cfg(unix)]
    holder: Option<File>,
    #[cfg(windows)]
    server: Option<server::Server>,
}

impl BlockHandle {
    pub fn new(home: &TestHome) -> BlockHandle {
        let path = pipe_path(home, "block");
        #[cfg(unix)]
        {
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
        #[cfg(windows)]
        {
            let server = server::Server::new(path.to_str().must("UTF-8"));
            BlockHandle {
                path,
                server: Some(server),
            }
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
        #[cfg(unix)]
        {
            self.holder = None;
        }
        #[cfg(windows)]
        {
            self.server = None;
        }
    }
}

/// A pipe an emitter opens for reading at its hold point.
pub struct Hold {
    path: PathBuf,
    writer: Option<File>,
    /// The listening instance the emitter will open (Windows).
    #[cfg(windows)]
    instance: Option<File>,
}

impl Hold {
    pub fn new(home: &TestHome) -> Hold {
        let path = pipe_path(home, "hold");
        #[cfg(unix)]
        {
            mkfifo(&path).must(format!("mkfifo {}", path.display()));
            Hold { path, writer: None }
        }
        #[cfg(windows)]
        {
            let instance = crate::sys_windows::pipe_instance(path.to_str().must("UTF-8"))
                .must(format!("create the pipe {}", path.display()));
            Hold {
                path,
                writer: None,
                instance: Some(instance),
            }
        }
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
        #[cfg(unix)]
        {
            let path = self.path.clone();
            let writer = wait_for("the emitter's hold point", PATIENCE, || {
                open_writer_nonblocking(&path).ok()
            });
            self.writer = Some(writer);
        }
        #[cfg(windows)]
        if let Some(pipe) = self.instance.take() {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(crate::sys_windows::pipe_accept(&pipe).map(|()| pipe));
            });
            let pipe = rx
                .recv_timeout(PATIENCE)
                .must("the emitter's hold point")
                .must("accept the emitter on the hold pipe");
            self.writer = Some(pipe);
        }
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

    #[cfg(unix)]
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

    /// Several readers block on one pipe, each on its own instance, and all see EOF when the server drops.
    #[cfg(windows)]
    #[test]
    fn every_reader_blocks_until_the_server_drops() {
        let name = format!(r"\\.\pipe\zk-block-test-{}", std::process::id());
        let server = server::Server::new(&name);
        let (tx, rx) = std::sync::mpsc::channel();
        for _ in 0..3 {
            let (name, tx) = (name.clone(), tx.clone());
            std::thread::spawn(move || {
                // ERROR_PIPE_BUSY while the server is between two listening instances.
                let mut file = crate::wait_for("a listening instance", PATIENCE, || File::open(&name).ok());
                tx.send(()).unwrap();
                let mut sink = Vec::new();
                file.read_to_end(&mut sink).unwrap();
                tx.send(()).unwrap();
            });
        }
        for _ in 0..3 {
            rx.recv_timeout(PATIENCE).expect("each reader opened the pipe");
        }
        assert!(
            rx.recv_timeout(std::time::Duration::from_millis(50)).is_err(),
            "no reader is released while the server holds the pipe"
        );
        drop(server);
        for _ in 0..3 {
            rx.recv_timeout(PATIENCE).expect("each reader saw EOF");
        }
    }
}
