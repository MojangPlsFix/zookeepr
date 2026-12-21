//! IO shell of the statusline reporter (M4.Q10): stdin, the chained command, the throttle stamp and the post to
//! a running daemon (never autostarted). Silent: nothing it does is reported, and it always exits 0. The
//! decisions are [`super::reporter`].

use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Instant, SystemTime};

use serde_json::json;
use zookeepr_proto::frame::{Kind, Origin, read_frame, write_frame};
use zookeepr_proto::msg::{DaemonMsg, decode_daemon_msg};
use zookeepr_proto::usage::USAGE_CLAUDE_STATUSLINE;

use super::reporter;
use crate::core::info::{PROTO_HOOK, VERSION, proto_override};
use crate::ipc::daemon::hook;
use crate::ipc::platform::{self, Stream};

/// The next stream-0 message; `None` at EOF.
fn recv(sock: &mut Stream) -> io::Result<Option<DaemonMsg>> {
    loop {
        match read_frame(sock, Origin::Daemon) {
            Ok(Some(frame)) if frame.kind() == Kind::Msg => {
                return decode_daemon_msg(frame.payload())
                    .map(Some)
                    .map_err(|bad| io::Error::other(bad.error.message));
            }
            Ok(Some(_)) => {}
            Ok(None) => return Ok(None),
            Err(err) => return Err(io::Error::other(err.to_string())),
        }
    }
}

fn send(sock: &mut Stream, msg: &serde_json::Value) -> io::Result<()> {
    write_frame(sock, 0, Kind::Msg, msg.to_string().as_bytes()).map_err(|err| io::Error::other(err.to_string()))
}

/// One `method` request with `params` on a connection of role `reporter` to the daemon at `socket`, answered or
/// not (the statusline reporter, the session hook).
pub(crate) fn request(socket: &Path, method: &str, params: &impl serde::Serialize) -> io::Result<()> {
    let mut sock = platform::sys_connect(socket)?;
    send(
        &mut sock,
        &json!({"hello":{"proto":proto_override(hook(PROTO_HOOK).as_deref()),"client":"reporter","build":VERSION}}),
    )?;
    if !matches!(recv(&mut sock)?, Some(DaemonMsg::Welcome(_))) {
        return Ok(());
    }
    send(&mut sock, &json!({"id":1,"m":method,"p":params}))?;
    recv(&mut sock).map(drop)
}

/// The user's statusline `command` with `input` on its stdin; its stdout, byte for byte. Its stderr is ours.
fn run_chain(command: &str, input: &[u8]) -> Vec<u8> {
    let mut cmd = if cfg!(windows) {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", command]);
        cmd
    } else {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", command]);
        cmd
    };
    let Ok(mut child) = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
    else {
        return Vec::new();
    };
    let feed = child.stdin.take().map(|mut stdin| {
        let input = input.to_vec();
        thread::spawn(move || {
            // The command may not read its input at all.
            let _ = stdin.write_all(&input);
        })
    });
    let out = child.wait_with_output().map(|o| o.stdout).unwrap_or_default();
    if let Some(feed) = feed {
        let _ = feed.join();
    }
    out
}

/// Takes this terminal's throttle slot: `false` when the last post is under [`reporter::THROTTLE`] old. A stamp
/// that cannot be written (no run dir: no daemon either) lets the post go.
fn take_slot(stamp: &Path) -> bool {
    let age = std::fs::metadata(stamp)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|at| SystemTime::now().duration_since(at).ok());
    if reporter::throttled(age) {
        return false;
    }
    let _ = std::fs::File::create(stamp);
    true
}

/// Runs `zookeepr usage report-claude`; `args` follow `report-claude`. Always returns 0.
pub fn run(args: &[String]) -> i32 {
    let mut input = Vec::new();
    let _ = io::stdin().lock().read_to_end(&mut input);
    let terminal = std::env::var("ZOOKEEPR_TERMINAL_ID").ok();
    let config_dir = std::env::var("CLAUDE_CONFIG_DIR").ok();
    let posted = reporter::post(&input, terminal.as_deref(), config_dir.as_deref())
        .zip(crate::layout::resolve_current().ok())
        .filter(|(post, layout)| take_slot(&layout.reporter_stamp(post.terminal.as_str())))
        .map(|(post, layout)| {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = tx.send(request(&layout.socket, USAGE_CLAUDE_STATUSLINE, &post));
            });
            (rx, Instant::now())
        });
    if let Some(command) = reporter::chain(args) {
        let out = run_chain(&command, &input);
        let mut stdout = io::stdout().lock();
        let _ = stdout.write_all(&out);
        let _ = stdout.flush();
    }
    if let Some((rx, at)) = posted {
        // The result changes nothing: the post either reached the daemon or the next tick will.
        let _ = rx.recv_timeout(reporter::TIMEOUT.saturating_sub(at.elapsed()));
    }
    0
}
