//! INT-16 · the AF_UNIX transport on Windows (D45, the S6 gate of docs/spikes/e-uds.md): one reader and one writer
//! thread on the same `uds_windows` stream (AC-WSL-15), and a socket under a non-ASCII directory (AC-WSL-16 b). The
//! DACLs are checked in `core_windows.rs`.
#![cfg(windows)]

use std::io::{Read, Write};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use uds_windows::{UnixListener, UnixStream};

const DEADLINE: Duration = Duration::from_secs(120);

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let path = std::env::temp_dir().join(format!("zk-uds-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn two_thread_echo_1gib() {
    const TOTAL: usize = 1 << 30;
    const CHUNK: usize = 64 * 1024;
    const PERIOD: usize = 251;
    // Byte `i` of the stream is `i % 251`, so a lost, repeated or reordered chunk shows.
    let pattern: Vec<u8> = (0..CHUNK + PERIOD).map(|i| (i % PERIOD) as u8).collect();
    let temp = Temp::new("echo");
    let path = temp.0.join("echo.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(DEADLINE)).unwrap();
        stream.set_write_timeout(Some(DEADLINE)).unwrap();
        let mut buf = vec![0; CHUNK];
        let mut echoed = 0;
        while echoed < TOTAL {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0, "server: closed after {echoed} bytes");
            stream.write_all(&buf[..n]).unwrap();
            echoed += n;
        }
    });

    let mut reader = UnixStream::connect(&path).unwrap();
    reader.set_read_timeout(Some(DEADLINE)).unwrap();
    let mut writer = reader.try_clone().unwrap();
    writer.set_write_timeout(Some(DEADLINE)).unwrap();
    thread::scope(|scope| {
        scope.spawn(|| {
            for at in (0..TOTAL).step_by(CHUNK) {
                let len = CHUNK.min(TOTAL - at);
                writer.write_all(&pattern[at % PERIOD..][..len]).unwrap();
            }
        });
        let mut buf = vec![0; CHUNK];
        let mut read = 0;
        while read < TOTAL {
            let n = reader.read(&mut buf).unwrap();
            assert!(n > 0, "closed after {read} bytes");
            assert!(buf[..n] == pattern[read % PERIOD..][..n], "bytes differ after {read}");
            read += n;
        }
        assert_eq!(read, TOTAL);
    });
    server.join().unwrap();
}

#[test]
fn non_ascii_profile_binds() {
    let temp = Temp::new("path");
    let dir = temp.0.join("Zoë-Δοκιμή");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("core.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let mut client = UnixStream::connect(&path).unwrap();
    let (mut server, _) = listener.accept().unwrap();
    server.set_read_timeout(Some(DEADLINE)).unwrap();
    client.write_all(b"hi").unwrap();
    let mut got = [0; 2];
    server.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"hi");
    assert!(path.exists(), "the socket is at {}", path.display());
}
