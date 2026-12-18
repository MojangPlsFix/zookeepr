//! `zookeepr core keepalive` (D7, PLAN §WSL step 4, §Command table): the keeper's Linux half. Its daemon launches
//! it through `wsl.exe` on the Windows side, and that `wsl.exe` keeps the distro running while this process
//! lives. It connects to the instance socket (never autostarting a daemon), says `hello` as `keepalive`, and blocks
//! until the daemon closes the connection, then exits 0. A daemon that already has a keeper answers
//! `{"refused":{"code":"already",…}}`, printed on stdout; that and no reachable daemon exit 3.

use serde_json::json;
use zookeepr_proto::frame::{Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::msg::{DaemonMsg, decode_daemon_msg};

use super::platform::{self, Stream};
use crate::core::info::VERSION;

/// Exit code of every failure.
const EXIT_FAIL: i32 = 3;

fn fail(message: &str) -> i32 {
    println!(
        "{}",
        json!({"ok":false,"error":{"code":"unavailable","message":message}})
    );
    EXIT_FAIL
}

/// The next stream-0 message; `Ok(None)` at EOF.
fn recv(sock: &mut Stream) -> Result<Option<DaemonMsg>, String> {
    loop {
        match read_frame(sock, Origin::Daemon) {
            Ok(Some(frame)) if frame.kind() == Kind::Msg => {
                return decode_daemon_msg(frame.payload())
                    .map(Some)
                    .map_err(|bad| bad.error.message);
            }
            Ok(Some(_)) => {}
            Ok(None) => return Ok(None),
            Err(err) => return Err(err.to_string()),
        }
    }
}

/// Runs `zookeepr core keepalive`; returns the exit code.
pub fn run() -> i32 {
    let layout = match crate::layout::resolve_current() {
        Ok(layout) => layout,
        Err(err) => return fail(&format!("cannot resolve the instance: {err}")),
    };
    let mut sock = match platform::sys_connect(&layout.socket) {
        Ok(sock) => sock,
        Err(err) => return fail(&format!("no core is running at {} ({err})", layout.socket.display())),
    };
    let hello = json!({"hello":{"proto":PROTO,"client":"keepalive","build":VERSION}}).to_string();
    if let Err(err) = write_frame(&mut sock, 0, Kind::Msg, hello.as_bytes()) {
        return fail(&format!("cannot say hello: {err}"));
    }
    match recv(&mut sock) {
        Ok(Some(DaemonMsg::Welcome(_))) => {}
        Ok(Some(DaemonMsg::Refused(refused))) => {
            println!("{}", json!({ "refused": refused }));
            return EXIT_FAIL;
        }
        Ok(other) => return fail(&format!("unexpected handshake reply {other:?}")),
        Err(err) => return fail(&err),
    }
    // Events are never subscribed; anything else the daemon sends is read and dropped until it closes.
    loop {
        match recv(&mut sock) {
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return 0,
        }
    }
}
