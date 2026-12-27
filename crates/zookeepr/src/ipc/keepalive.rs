//! `zookeepr core keepalive` (D7, PLAN §WSL step 4, §Command table): the keeper's Linux half. Its daemon launches
//! it through `wsl.exe` on the Windows side, and that `wsl.exe` keeps the distro running while this process
//! lives. On a Linux server reached over SSH it keeps a login's session instead (`launch::keep_login`). It connects to
//! the instance socket (never autostarting a daemon), says `hello` as `keepalive`, and blocks until the daemon closes
//! the connection, then exits 0, unless a PTY holder of the instance still runs: then it waits up to 15 s for the next
//! core (a restart hands the terminals over) and keeps the distro up for it. A daemon that already has a keeper answers
//! `{"refused":{"code":"already",…}}`, printed on stdout; that and no reachable daemon exit 3.

use serde_json::json;
use zookeepr_proto::frame::{Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::msg::{DaemonMsg, decode_daemon_msg};

use std::time::{Duration, Instant};

use zookeepr_proto::layout::Layout;

use super::holder;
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

/// How long a keeper whose core went away waits for the next one while a PTY holder still runs terminals.
const NEXT_CORE: Duration = Duration::from_secs(15);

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
    if let Err(code) = handshake(&mut sock) {
        return code;
    }
    loop {
        // Events are never subscribed; anything else the daemon sends is read and dropped until it closes.
        while let Ok(Some(_)) = recv(&mut sock) {}
        // A restarting core hands its terminals to their holder; the distro must stay up for the next core, which
        // either takes this keeper or already has its own (then this one ends).
        let Some(next) = next_core(&layout) else {
            return 0;
        };
        sock = next;
        if handshake(&mut sock).is_err() {
            return 0;
        }
    }
}

/// Says `hello` as `keepalive`; `Err` is the exit code (a refusal is printed).
fn handshake(sock: &mut Stream) -> Result<(), i32> {
    let hello = json!({"hello":{"proto":PROTO,"client":"keepalive","build":VERSION}}).to_string();
    if let Err(err) = write_frame(sock, 0, Kind::Msg, hello.as_bytes()) {
        return Err(fail(&format!("cannot say hello: {err}")));
    }
    match recv(sock) {
        Ok(Some(DaemonMsg::Welcome(_))) => Ok(()),
        Ok(Some(DaemonMsg::Refused(refused))) => {
            println!("{}", json!({ "refused": refused }));
            Err(EXIT_FAIL)
        }
        Ok(other) => Err(fail(&format!("unexpected handshake reply {other:?}"))),
        Err(err) => Err(fail(&err)),
    }
}

/// The next core's socket, while a PTY holder of the instance still runs (within [`NEXT_CORE`]).
fn next_core(layout: &Layout) -> Option<Stream> {
    if !holder::any_live(layout) {
        return None;
    }
    let deadline = Instant::now() + NEXT_CORE;
    while Instant::now() < deadline {
        if let Ok(sock) = platform::sys_connect(&layout.socket) {
            return Some(sock);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}
