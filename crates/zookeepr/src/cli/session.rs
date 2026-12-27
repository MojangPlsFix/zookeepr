//! The CLI's one-request connection (D43, PLAN §Handshake, §Requests): connect through the launcher (which
//! autostarts the daemon only for an unmanaged caller and reports `sandbox_denied` / `unavailable`), send
//! `hello` as `cli` with the caller context, send the request once the core answered it, then wait for the final
//! reply under the method deadline while a reader thread decodes stream 0.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::frame::{Kind, Origin, encode_msg, read_frame};
use zookeepr_proto::handshake::{Caller, Handshake, Hello, Role};
use zookeepr_proto::layout::{Env, Layout};
use zookeepr_proto::msg::{Request, decode_daemon_msg};

use super::args::{Call, WAIT_TIMEOUT_S};
use super::outcome::{self, DEADLINE_HOOK, Inbound, Opening, REQUEST_ID};
use crate::core::info::{PROTO_HOOK, VERSION, proto_override};
use crate::ipc::daemon::hook;
use crate::ipc::platform::{self, Stream};
use crate::ipc::{bridge_plan, launch};

fn unavailable(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(ErrorCode::Unavailable, message)
}

/// How long a wait that lost its core looks for the next one before it says so.
const SUCCESSOR: Duration = Duration::from_secs(30);

/// The framed `hello` and the framed request.
fn opening(call: &Call, caller: Caller) -> Result<(Vec<u8>, Vec<u8>), ErrorBody> {
    let hello = Handshake::Hello(Hello {
        // `test-hooks` builds take `ZOOKEEPR_TEST_PROTO` to force a mismatch (AC-CLI-06).
        proto: proto_override(hook(PROTO_HOOK).as_deref()),
        client: Role::Cli,
        build: VERSION.to_owned(),
        features: Vec::new(),
        caller: Some(caller),
        app: None,
    });
    let request = Request {
        id: REQUEST_ID,
        m: call.method.to_owned(),
        p: call.params.clone(),
    };
    let (mut hello_bytes, mut request_bytes) = (Vec::new(), Vec::new());
    encode_msg(&mut hello_bytes, &hello)
        .and_then(|()| encode_msg(&mut request_bytes, &request))
        .map_err(|err| ErrorBody::bad_request(format!("{}: {err}", call.method)))?;
    Ok((hello_bytes, request_bytes))
}

/// A reader that sets `answered` at the first byte it reads.
struct Marking<'a, R> {
    inner: R,
    answered: &'a AtomicBool,
}

impl<R: Read> Read for Marking<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.answered.store(true, Ordering::Release);
        }
        Ok(n)
    }
}

/// Decodes stream-0 messages until the connection ends (passing on why) or nobody listens any more; `answered`
/// is set at the first byte: a core that sent anything, even a broken frame, served the connection.
fn read_loop(sock: impl Read, tx: &Sender<Inbound>, answered: &AtomicBool) {
    let mut sock = Marking { inner: sock, answered };
    let end = loop {
        match read_frame(&mut sock, Origin::Daemon) {
            Ok(Some(frame)) if frame.kind() == Kind::Msg => {
                let msg = decode_daemon_msg(frame.payload()).map_err(|bad| bad.error.message);
                if tx.send(msg).is_err() {
                    return;
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => break "the core closed the connection".to_owned(),
            Err(err) => break format!("the connection to the core broke: {err}"),
        }
    };
    // Nobody may be listening any more.
    let _ = tx.send(Err(end));
}

/// Sends `call` to the daemon at `layout` and returns its final result. Only `hello` goes out until the core
/// answers it; the request follows on that connection alone. A core that closes the connection before answering
/// never served it (a killed core's listener, `launch::policy::relaunches`): the launcher runs again and `hello`
/// goes to the core it finds or starts, under the same deadline. Sending the request with `hello` instead would
/// let a core that recorded it and died before its first byte have it run again by its successor.
///
/// A wait only reads, so one whose core went away (`core restart`) is asked again of the next core, for the time it
/// has left.
pub fn call(layout: &Layout, call: &Call, caller: Caller, exe: &Path) -> Result<Value, ErrorBody> {
    let (hello, mut request) = opening(call, caller.clone())?;
    let env = launch::caller_env();
    let deadline = outcome::deadline_override(hook(DEADLINE_HOOK).as_deref(), super::deadline::deadline_for(call));
    let start = Instant::now();
    let mut conn = connect(layout, &env, exe, &hello)?;
    loop {
        let got = conn.rx.recv_timeout(deadline.saturating_sub(start.elapsed()));
        match outcome::opening(got, conn.answered.load(Ordering::Acquire), start.elapsed()) {
            Opening::Send => {
                let mut asked = write(&mut conn.sock, &request)
                    .and_then(|()| outcome::await_reply(&conn.rx, call.method, start, deadline));
                loop {
                    let cut = matches!(&asked, Err(err) if err.code == ErrorCode::Unavailable);
                    if !cut || !matches!(call.method, "terminal.wait" | "agent.wait") {
                        return asked;
                    }
                    let Some(mut next) = successor(layout, &env, &hello, start, deadline) else {
                        return asked;
                    };
                    (_, request) = opening(&remaining(call, start.elapsed()), caller.clone())?;
                    asked = write(&mut next.sock, &request)
                        .and_then(|()| outcome::await_reply(&next.rx, call.method, start, deadline));
                }
            }
            Opening::Relaunch => {
                // The old core is still going away: give it a poll interval, as the launcher's own waits do.
                thread::sleep(launch::policy::POLL);
                conn = connect(layout, &env, exe, &hello)?;
            }
            Opening::Unavailable(why) => return Err(unavailable(why)),
            Opening::TimedOut => return Err(outcome::timeout(call.method, deadline, None)),
        }
    }
}

/// `call` with the seconds of its wait that are left after `elapsed`.
fn remaining(call: &Call, elapsed: Duration) -> Call {
    let mut params = call.params.clone();
    let wait = params["timeout_s"].as_u64().unwrap_or(WAIT_TIMEOUT_S);
    params["timeout_s"] = wait.saturating_sub(elapsed.as_secs()).into();
    Call {
        method: call.method,
        params,
    }
}

/// A connection to the core that took the place of one that went away, its `hello` answered. Nothing is started here:
/// after `Quit zookeepr` there is none, and it stays so. `None` when none answers in time.
fn successor(layout: &Layout, env: &Env, hello: &[u8], start: Instant, deadline: Duration) -> Option<Conn> {
    let lost = Instant::now();
    while lost.elapsed() < SUCCESSOR && start.elapsed() < deadline {
        thread::sleep(launch::policy::POLL);
        let Ok(sock) = launch::connect_socket(env, &layout.socket) else {
            continue;
        };
        if let Ok(conn) = open_on(sock, hello)
            && let Ok(Ok(_)) = conn.rx.recv_timeout(deadline.saturating_sub(start.elapsed()))
        {
            return Some(conn);
        }
    }
    None
}

/// One connection: its socket's writing side, the reader thread's messages, and whether the core sent a byte.
struct Conn {
    sock: Stream,
    rx: mpsc::Receiver<Inbound>,
    answered: Arc<AtomicBool>,
}

/// Writes `bytes`; a core that went away shows as the connection's end, which the reader passes on.
fn write(sock: &mut impl Write, bytes: &[u8]) -> Result<(), ErrorBody> {
    match sock.write_all(bytes) {
        Err(err) if !bridge_plan::is_disconnect(err.kind()) => {
            Err(unavailable(format!("cannot send to the core: {err}")))
        }
        _ => Ok(()),
    }
}

/// Connects through the launcher, sends `hello` and starts the reader thread.
fn connect(layout: &Layout, env: &Env, exe: &Path, hello: &[u8]) -> Result<Conn, ErrorBody> {
    open_on(launch::connect(layout, env, exe).map_err(|err| err.body())?, hello)
}

/// Sends `hello` on `sock` and starts the reader thread.
fn open_on(mut sock: Stream, hello: &[u8]) -> Result<Conn, ErrorBody> {
    write(&mut sock, hello)?;
    let reader = platform::sys_try_clone(&sock).map_err(|err| unavailable(format!("cannot read the core: {err}")))?;
    let (tx, rx) = mpsc::channel();
    let answered = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&answered);
    // The thread ends with the connection; the process may exit while it still blocks in a read.
    thread::Builder::new()
        .name("zk-cli-read".to_owned())
        .spawn(move || read_loop(reader, &tx, &seen))
        .map_err(|err| unavailable(format!("cannot start the reader: {err}")))?;
    Ok(Conn { sock, rx, answered })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A core that sent bytes served the connection even when they are no frame: the CLI reports the broken
    /// connection instead of launching again.
    #[test]
    fn a_broken_first_frame_counts_as_answered() {
        let (tx, rx) = mpsc::channel();
        let answered = AtomicBool::new(false);
        read_loop(&[0xff_u8; 16][..], &tx, &answered);
        assert!(answered.load(Ordering::Acquire));
        let why = rx.recv().expect("the end").expect_err("no message");
        assert!(why.starts_with("the connection to the core broke"), "{why}");
    }

    /// A writer that fails every write with `kind`.
    struct Failing(std::io::ErrorKind);

    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(self.0.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A core gone under the write is left to the reader, which reports the connection's end (and may relaunch);
    /// any other write failure is `unavailable` at once.
    #[test]
    fn only_a_vanished_core_is_left_to_the_reader() {
        assert_eq!(write(&mut Failing(std::io::ErrorKind::BrokenPipe), b"x"), Ok(()));
        let err = write(&mut Failing(std::io::ErrorKind::PermissionDenied), b"x").expect_err("a failure");
        assert_eq!(err.code, ErrorCode::Unavailable);
        assert!(err.message.starts_with("cannot send to the core: "), "{}", err.message);
        assert_eq!(write(&mut Vec::new(), b"x"), Ok(()));
    }

    #[test]
    fn a_close_before_any_byte_is_unanswered() {
        let (tx, rx) = mpsc::channel();
        let answered = AtomicBool::new(false);
        read_loop(&[][..], &tx, &answered);
        assert!(!answered.load(Ordering::Acquire));
        assert_eq!(
            rx.recv().expect("the end"),
            Err("the core closed the connection".to_owned())
        );
    }
}
