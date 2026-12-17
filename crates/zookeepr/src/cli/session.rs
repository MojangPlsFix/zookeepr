//! The CLI's one-request connection (D43, PLAN §Handshake, §Requests): connect through the launcher (which
//! autostarts the daemon only for an unmanaged caller and reports `sandbox_denied` / `unavailable`), send
//! `hello` as `cli` with the caller context and the request in one write, then wait for the final reply under
//! the method deadline while a reader thread decodes stream 0.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Instant;

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::frame::{Kind, Origin, encode_msg, read_frame};
use zookeepr_proto::handshake::{Caller, Handshake, Hello, Role};
use zookeepr_proto::layout::{Env, Layout};
use zookeepr_proto::msg::{Request, decode_daemon_msg};

use super::args::Call;
use super::outcome::{self, DEADLINE_HOOK, Inbound, REQUEST_ID};
use crate::core::info::{BUILD, PROTO_HOOK, proto_override};
use crate::ipc::daemon::hook;
use crate::ipc::{bridge_plan, launch};

fn unavailable(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(ErrorCode::Unavailable, message)
}

/// `hello` and the request, framed back to back.
fn opening(call: &Call, caller: Caller) -> Result<Vec<u8>, ErrorBody> {
    let hello = Handshake::Hello(Hello {
        // `test-hooks` builds take `ZOOKEEPR_TEST_PROTO` to force a mismatch (AC-CLI-06).
        proto: proto_override(hook(PROTO_HOOK).as_deref()),
        client: Role::Cli,
        build: BUILD.to_owned(),
        features: Vec::new(),
        caller: Some(caller),
    });
    let request = Request {
        id: REQUEST_ID,
        m: call.method.to_owned(),
        p: call.params.clone(),
    };
    let mut out = Vec::new();
    encode_msg(&mut out, &hello)
        .and_then(|()| encode_msg(&mut out, &request))
        .map_err(|err| ErrorBody::bad_request(format!("{}: {err}", call.method)))?;
    Ok(out)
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

/// Sends `call` to the daemon at `layout` and returns its final result. A core that closes the connection before
/// answering never served it (a killed core's listener, `launch::policy::relaunches`): the launcher runs again
/// and the call goes to the core it finds or starts, under the same deadline.
pub fn call(layout: &Layout, call: &Call, caller: Caller, exe: &Path) -> Result<Value, ErrorBody> {
    let bytes = opening(call, caller)?;
    let env = launch::caller_env();
    let deadline = outcome::deadline_override(hook(DEADLINE_HOOK).as_deref(), super::deadline::deadline_for(call));
    let (mut rx, mut answered) = send(layout, &env, exe, &bytes)?;
    let start = Instant::now();
    loop {
        // The first message is the handshake's answer, which `await_reply` skips.
        match rx.recv_timeout(deadline.saturating_sub(start.elapsed())) {
            Ok(Err(_)) if !answered.load(Ordering::Acquire) && launch::policy::relaunches(start.elapsed()) => {
                // The old core is still going away: give it a poll interval, as the launcher's own waits do.
                thread::sleep(launch::policy::POLL);
                (rx, answered) = send(layout, &env, exe, &bytes)?;
            }
            Ok(Err(why)) => return Err(unavailable(why)),
            Ok(Ok(_)) | Err(_) => return outcome::await_reply(&rx, call.method, start, deadline),
        }
    }
}

/// Connects through the launcher and sends `bytes`; returns the reader thread's messages and whether the core
/// answered at all.
fn send(
    layout: &Layout,
    env: &Env,
    exe: &Path,
    bytes: &[u8],
) -> Result<(Receiver<Inbound>, Arc<AtomicBool>), ErrorBody> {
    let mut sock = launch::connect(layout, env, exe).map_err(|err| err.body())?;
    match sock.write_all(bytes) {
        // A core that went away shows as the connection's end, which the reader passes on.
        Err(err) if !bridge_plan::is_disconnect(err.kind()) => {
            return Err(unavailable(format!("cannot send to the core: {err}")));
        }
        _ => {}
    }
    let (tx, rx) = mpsc::channel();
    let answered = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&answered);
    // The thread ends with the connection; the process may exit while it still blocks in a read.
    thread::Builder::new()
        .name("zk-cli-read".to_owned())
        .spawn(move || read_loop(sock, &tx, &seen))
        .map_err(|err| unavailable(format!("cannot start the reader: {err}")))?;
    Ok((rx, answered))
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
