//! The CLI's one-request connection (D43, PLAN §Handshake, §Requests): connect through the launcher (which
//! autostarts the daemon only for an unmanaged caller and reports `sandbox_denied` / `unavailable`), send
//! `hello` as `cli` with the caller context and the request in one write, then wait for the final reply under
//! the method deadline while a reader thread decodes stream 0.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Instant;

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::frame::{Kind, Origin, encode_msg, read_frame};
use zookeepr_proto::handshake::{Caller, Handshake, Hello, Role};
use zookeepr_proto::layout::Layout;
use zookeepr_proto::msg::{Request, decode_daemon_msg};

use super::args::Call;
use super::outcome::{self, DEADLINE_HOOK, Inbound, REQUEST_ID};
use crate::core::info::{BUILD, PROTO_HOOK, proto_override};
use crate::ipc::daemon::hook;
use crate::ipc::launch;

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

/// Decodes stream-0 messages until the connection ends (passing on why) or nobody listens any more.
fn read_loop(mut sock: impl Read, tx: &Sender<Inbound>) {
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

/// Sends `call` to the daemon at `layout` and returns its final result.
pub fn call(layout: &Layout, call: &Call, caller: Caller, exe: &Path) -> Result<Value, ErrorBody> {
    let bytes = opening(call, caller)?;
    let mut sock = launch::connect(layout, &launch::caller_env(), exe).map_err(|err| err.body())?;
    let start = Instant::now();
    sock.write_all(&bytes)
        .map_err(|err| unavailable(format!("cannot send to the core: {err}")))?;
    let (tx, rx) = mpsc::channel();
    // The thread ends with the connection; the process may exit while it still blocks in a read.
    thread::Builder::new()
        .name("zk-cli-read".to_owned())
        .spawn(move || read_loop(sock, &tx))
        .map_err(|err| unavailable(format!("cannot start the reader: {err}")))?;
    let deadline = outcome::deadline_override(hook(DEADLINE_HOOK).as_deref(), super::deadline::deadline_for(call));
    outcome::await_reply(&rx, call.method, start, deadline)
}
