//! The bridge pump in process (M1.W3): socket pairs stand in for the app's stdio and the daemon, so every case
//! is hermetic and fast. EOF on either end shuts down both directions (AC-WSL-33, AC-PROTO-35), bytes pass
//! verbatim whatever they contain (AC-WSL-34), and a broken transport is a failure (AC-WSL-35's exit 3).
#![cfg(unix)]

use std::io::{self, BufWriter, Read, Write};
use std::os::unix::net::UnixStream;
use std::thread;
use std::time::Duration;

use std::process::ExitCode;

use zookeepr::ipc::bridge::{finish, pump, relay, run};
use zookeepr::ipc::bridge_plan::Verdict;
use zookeepr_proto::error::{ErrorBody, ErrorCode};

const PATIENCE: Duration = Duration::from_secs(10);

/// A connected pair whose reads give up after [`PATIENCE`] instead of hanging the suite.
fn pair() -> (UnixStream, UnixStream) {
    let (a, b) = UnixStream::pair().expect("pair");
    for end in [&a, &b] {
        end.set_read_timeout(Some(PATIENCE)).expect("timeout");
    }
    (a, b)
}

/// The ends of one bridge: the app's stdin writer and stdout reader, the daemon's end, and the pump's verdict.
struct Rig {
    app_in: UnixStream,
    app_out: UnixStream,
    daemon: UnixStream,
    verdict: thread::JoinHandle<Verdict>,
}

fn rig_with<O: Write + Send + 'static>(wrap: impl FnOnce(UnixStream) -> O) -> Rig {
    let (app_in, stdin) = pair();
    let (stdout, app_out) = pair();
    let (daemon, sock) = pair();
    let stdout = wrap(stdout);
    let verdict = thread::spawn(move || pump(stdin, stdout, sock));
    Rig {
        app_in,
        app_out,
        daemon,
        verdict,
    }
}

fn rig() -> Rig {
    rig_with(|stdout| stdout)
}

/// Bytes the pump must not interpret: valid frame headers, a bad kind, lengths past the cap, ESC, NUL, 0xff.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out: Vec<u8> = (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[3]
        })
        .collect();
    let head = [0, 0, 0, 0, 7, 0xff, 0xff, 0xff, 0xff, 0x1b, 0, 0xff, 9, 9];
    let n = head.len().min(out.len());
    out[..n].copy_from_slice(&head[..n]);
    out
}

fn read_exact_len(from: &mut UnixStream, len: usize) -> Vec<u8> {
    let mut got = vec![0u8; len];
    from.read_exact(&mut got).expect("read the relayed bytes");
    got
}

fn read_to_end(from: &mut UnixStream) -> Vec<u8> {
    let mut got = Vec::new();
    from.read_to_end(&mut got).expect("read to EOF");
    got
}

#[test]
fn stdin_eof_closes_the_socket_and_exits_clean() {
    let Rig {
        app_in,
        mut app_out,
        mut daemon,
        verdict,
    } = rig();
    drop(app_in);
    assert_eq!(verdict.join().expect("pump"), Verdict::Closed);
    // The daemon end sees EOF, and the app's stdout is closed: both directions are down.
    assert_eq!(read_to_end(&mut daemon), b"");
    assert_eq!(read_to_end(&mut app_out), b"");
}

#[test]
fn socket_eof_closes_stdout_and_exits_clean() {
    let Rig {
        app_in: _app_in,
        mut app_out,
        daemon,
        verdict,
    } = rig();
    drop(daemon);
    assert_eq!(verdict.join().expect("pump"), Verdict::Closed);
    assert_eq!(read_to_end(&mut app_out), b"");
}

#[test]
fn bytes_in_flight_are_delivered_before_the_close() {
    let Rig {
        app_in: _app_in,
        mut app_out,
        mut daemon,
        verdict,
    } = rig();
    let down = noise(300_000, 4);
    daemon.write_all(&down).expect("daemon writes");
    drop(daemon);
    // Everything the daemon wrote before closing reaches stdout, then stdout reaches EOF.
    assert_eq!(read_to_end(&mut app_out), down);
    assert_eq!(verdict.join().expect("pump"), Verdict::Closed);
}

#[test]
fn relays_verbatim_in_both_directions_at_once() {
    const LEN: usize = 8 << 20;
    let Rig {
        app_in,
        app_out,
        daemon,
        verdict,
    } = rig();
    let up = noise(LEN, 1);
    let down = noise(LEN, 2);
    let (mut daemon_r, mut daemon_w) = (daemon.try_clone().expect("clone"), daemon);
    let (mut app_in_w, mut app_out_r) = (app_in, app_out);

    let up_send = up.clone();
    let app_writer = thread::spawn(move || {
        for chunk in up_send.chunks(1000) {
            app_in_w.write_all(chunk).expect("app writes");
        }
        app_in_w
    });
    let down_send = down.clone();
    let daemon_writer = thread::spawn(move || {
        for chunk in down_send.chunks(70_000) {
            daemon_w.write_all(chunk).expect("daemon writes");
        }
        daemon_w
    });
    let at_daemon = thread::spawn(move || read_exact_len(&mut daemon_r, LEN));
    let at_app = read_exact_len(&mut app_out_r, LEN);
    assert!(at_app == down, "daemon → app bytes differ");
    assert!(
        at_daemon.join().expect("daemon reader") == up,
        "app → daemon bytes differ"
    );
    // Still open: nothing ended the bridge.
    let app_in_w = app_writer.join().expect("app writer");
    let _daemon_w = daemon_writer.join().expect("daemon writer");
    assert!(!verdict.is_finished());
    drop(app_in_w);
    assert_eq!(verdict.join().expect("pump"), Verdict::Closed);
}

/// A block-buffered stdout holds everything back until `flush`.
#[test]
fn every_chunk_is_flushed_to_stdout() {
    let Rig {
        app_in: _app_in,
        mut app_out,
        mut daemon,
        verdict,
    } = rig_with(|stdout| BufWriter::with_capacity(1 << 20, stdout));
    daemon.write_all(b"welcome").expect("daemon writes");
    // Without a flush the 7 bytes would sit in the 1 MiB buffer and this read would time out.
    assert_eq!(read_exact_len(&mut app_out, 7), b"welcome");
    drop(daemon);
    assert_eq!(verdict.join().expect("pump"), Verdict::Closed);
}

#[test]
fn a_dead_daemon_under_a_write_is_a_close() {
    let Rig {
        mut app_in,
        mut app_out,
        daemon,
        verdict,
    } = rig();
    drop(daemon);
    let _ = app_in.write_all(b"request");
    assert_eq!(verdict.join().expect("pump"), Verdict::Closed);
    assert_eq!(read_to_end(&mut app_out), b"");
}

/// A killed core's listener queued the connect, then reset it without a byte: the next connection gets what the
/// app sent on the dead one and serves it; the app sees only the new core's answer.
#[test]
fn a_core_that_closes_unanswered_is_replaced_and_gets_the_bytes_again() {
    let (mut app_in, stdin) = pair();
    let (stdout, mut app_out) = pair();
    let (mut corpse, sock) = pair();
    let (mut core, next) = pair();
    let mut next = Some(next);
    let verdict = thread::spawn(move || relay(stdin, stdout, sock, move || next.take().map(Ok)));
    app_in.write_all(b"hello").expect("app writes");
    assert_eq!(read_exact_len(&mut corpse, 5), b"hello");
    drop(corpse);
    assert_eq!(
        read_exact_len(&mut core, 5),
        b"hello",
        "sent again on the new connection"
    );
    core.write_all(b"welcome").expect("core answers");
    assert_eq!(read_exact_len(&mut app_out, 7), b"welcome");
    app_in.write_all(b"req").expect("app writes");
    assert_eq!(read_exact_len(&mut core, 3), b"req", "answered: nothing is sent twice");
    drop(core);
    assert_eq!(
        verdict.join().expect("relay"),
        Verdict::Closed,
        "an answered core's close ends the bridge"
    );
    assert_eq!(read_to_end(&mut app_out), b"");
}

/// One byte from the core and the connection is served: its close ends the bridge, nothing is launched again and
/// nothing is sent twice.
#[test]
fn a_core_that_answered_one_byte_is_never_relaunched_or_replayed() {
    let (mut app_in, stdin) = pair();
    let (stdout, mut app_out) = pair();
    let (mut core, sock) = pair();
    let relaunched = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let asked = std::sync::Arc::clone(&relaunched);
    let verdict = thread::spawn(move || {
        relay(stdin, stdout, sock, move || {
            asked.store(true, std::sync::atomic::Ordering::SeqCst);
            None
        })
    });
    app_in.write_all(b"hello").expect("app writes");
    assert_eq!(read_exact_len(&mut core, 5), b"hello");
    core.write_all(b"w").expect("core answers one byte");
    assert_eq!(read_exact_len(&mut app_out, 1), b"w");
    drop(core);
    assert_eq!(verdict.join().expect("relay"), Verdict::Closed);
    assert!(
        !relaunched.load(std::sync::atomic::Ordering::SeqCst),
        "an answered core is never replaced"
    );
    assert_eq!(read_to_end(&mut app_out), b"");
}

#[test]
fn an_unanswered_close_the_launcher_cannot_replace_fails_with_its_error() {
    let (_app_in, stdin) = pair();
    let (stdout, mut app_out) = pair();
    let (corpse, sock) = pair();
    let body = ErrorBody::new(
        ErrorCode::Unavailable,
        "the core did not answer within 15 s of its start",
    );
    let failure = body.clone();
    let verdict = thread::spawn(move || relay(stdin, stdout, sock, move || Some(Err(failure.clone()))));
    drop(corpse);
    assert_eq!(verdict.join().expect("relay"), Verdict::Unreachable(body));
    assert_eq!(read_to_end(&mut app_out), b"");
}

/// A stdin that fails the way a broken pipe handle does.
struct FailingIn(io::ErrorKind);

impl Read for FailingIn {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::new(self.0, "stdin broke"))
    }
}

#[test]
fn a_read_error_is_a_transport_failure_and_still_shuts_down() {
    let (stdout, mut app_out) = pair();
    let (mut daemon, sock) = pair();
    let verdict = thread::spawn(move || pump(FailingIn(io::ErrorKind::PermissionDenied), stdout, sock))
        .join()
        .expect("pump");
    assert_eq!(
        verdict,
        Verdict::Failed("stdin to socket failed: stdin broke".to_owned())
    );
    assert_eq!(read_to_end(&mut daemon), b"");
    assert_eq!(read_to_end(&mut app_out), b"");
}

#[test]
fn an_interrupted_read_is_retried() {
    struct Flaky {
        interrupted: bool,
        sent: bool,
    }
    impl Read for Flaky {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !self.interrupted {
                self.interrupted = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            if self.sent {
                return Ok(0);
            }
            self.sent = true;
            buf[..4].copy_from_slice(b"ping");
            Ok(4)
        }
    }
    let (stdout, _app_out) = pair();
    let (mut daemon, sock) = pair();
    let verdict = pump(
        Flaky {
            interrupted: false,
            sent: false,
        },
        stdout,
        sock,
    );
    assert_eq!(verdict, Verdict::Closed);
    assert_eq!(read_to_end(&mut daemon), b"ping");
}

#[test]
fn exit_codes_follow_the_verdict() {
    assert!(finish(&Verdict::Closed) == ExitCode::SUCCESS);
    assert!(finish(&Verdict::Failed("the socket broke".to_owned())) == ExitCode::from(3));
}

#[test]
fn arguments_are_a_usage_error_before_anything_is_connected() {
    assert!(run(&["--bogus".to_owned()]) == ExitCode::from(2));
}
