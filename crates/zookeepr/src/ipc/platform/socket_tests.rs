//! Nothing waits on a socket whose connection is over, on every system.

use std::io::{Read, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use super::{Stream, sys_accept, sys_bind_owner_only, sys_connect, sys_shutdown, sys_try_clone};

/// Pairs whose ends meet a waiting call at every moment of its begin, on more threads than there are cores.
const THREADS: usize = 16;
const ROUNDS: usize = 50;

/// Runs `wait` on one end of a fresh pair while `end` ends the connection, [`ROUNDS`] times on each thread: `wait` returns.
/// What `end` returns stays open until then. The pairs of a thread are made over one listener: `Stream::pair` makes a
/// folder for each on Windows, which refused one among the hundreds.
fn always_ends(wait: fn(Stream), end: fn(&Stream, Stream) -> Option<Stream>) {
    let dir = std::env::temp_dir().join(format!("zk-pairs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let running: Vec<_> = (0..THREADS)
        .map(|n| {
            let path = dir.join(n.to_string());
            thread::spawn(move || {
                let listener = sys_bind_owner_only(&path).expect("a listener");
                let (hand, streams) = mpsc::channel::<Stream>();
                let (over, ended) = mpsc::channel();
                thread::spawn(move || {
                    for stream in streams {
                        wait(stream);
                        if over.send(()).is_err() {
                            return;
                        }
                    }
                });
                let mut lost = 0;
                for _ in 0..ROUNDS {
                    let own = sys_connect(&path).expect("connect");
                    let peer = sys_accept(&listener).expect("accept");
                    hand.send(sys_try_clone(&own).expect("clone")).expect("the waiter");
                    let _open = end(&own, peer);
                    if ended.recv_timeout(Duration::from_secs(10)) == Err(RecvTimeoutError::Timeout) {
                        lost += 1;
                        break;
                    }
                }
                lost
            })
        })
        .collect();
    let lost: usize = running.into_iter().map(|t| t.join().expect("a thread")).sum();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(lost, 0, "threads that wait on a connection that is over");
}

fn read_to_the_end(mut stream: Stream) {
    while stream.read(&mut [0; 9]).is_ok_and(|n| n > 0) {}
}

/// Fills the peer's buffer, which nobody reads, until the connection is over.
fn write_to_the_end(mut stream: Stream) {
    while stream.write_all(&[0; 1 << 16]).is_ok() {}
}

/// A moment that is another one each time, up to 50 µs.
fn a_moment() {
    let until = Instant::now();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.subsec_nanos() % 50_000);
    while until.elapsed() < Duration::from_nanos(nanos.into()) {
        std::hint::spin_loop();
    }
}

#[test]
fn a_reader_sees_the_peer_shut_down() {
    always_ends(read_to_the_end, |_, mut peer| {
        peer.write_all(b"last word").expect("write");
        a_moment();
        let _ = sys_shutdown(&peer);
        // Still open: only the shutdown tells the reader.
        Some(peer)
    });
}

#[test]
fn a_reader_sees_the_peer_close() {
    always_ends(read_to_the_end, |_, mut peer| {
        peer.write_all(b"last word").expect("write");
        a_moment();
        None
    });
}

#[test]
fn a_reader_sees_its_own_shutdown() {
    always_ends(read_to_the_end, |own, peer| {
        a_moment();
        let _ = sys_shutdown(own);
        Some(peer)
    });
}

#[test]
fn a_writer_sees_its_own_shutdown() {
    always_ends(write_to_the_end, |own, peer| {
        a_moment();
        let _ = sys_shutdown(own);
        Some(peer)
    });
}

#[test]
fn a_writer_sees_the_peer_close() {
    always_ends(write_to_the_end, |_, peer| {
        a_moment();
        drop(peer);
        None
    });
}
