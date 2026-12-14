//! `zookeepr core connect` as a process (M1.W3): the verbatim relay with a fake daemon and with a real one
//! (64 MiB of attach DATA through a PTY, byte-exact), autostart, EOF on either end, and the JSON error line.
//! AC-WSL-33, AC-WSL-34, AC-WSL-35 (and AC-PROTO-35 in `bridge_eof.rs`).
#![cfg(unix)]

mod bridge_support;

use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use bridge_support::{App, DEADLINE, Home, eventually, first_diff, noise, wait_exit};
use serde_json::Value;
#[cfg(feature = "test-hooks")]
use serde_json::json;
use zookeepr::layout::prepare_run_dir;
use zookeepr_proto::frame::{Frame, Kind, Payload};

const MIB: usize = 1 << 20;

/// Longest the spec allows an end's EOF to take to end the bridge (AC-WSL-33).
const ONE_SECOND: Duration = Duration::from_secs(1);

fn last_stderr_line(stderr: &[u8]) -> Value {
    let text = String::from_utf8_lossy(stderr);
    assert_eq!(text.lines().count(), 1, "stderr is exactly one line: {text:?}");
    serde_json::from_str(text.lines().next().expect("one line")).expect("stderr is JSON")
}

#[test]
fn verbatim_relay_any_version() {
    // AC-WSL-34: 64 MiB of random bytes, frame-shaped garbage included, in each direction; the bridge never
    // parses, so a protocol-N+1 bridge relays a protocol-N daemon's `welcome` untouched.
    const LEN: usize = 64 * MIB;
    let home = Home::new();
    prepare_run_dir(&home.layout).expect("run dir");
    let listener = UnixListener::bind(&home.layout.socket).expect("bind the fake daemon");

    let welcome = Frame::new(
        0,
        Kind::Msg,
        br#"{"welcome":{"proto":99,"future":[1,2,3],"x":"\u00e9"}}"#.to_vec(),
    )
    .expect("frame")
    .to_bytes();
    let mut down = welcome.clone();
    down.extend_from_slice(&noise(LEN, 11));
    let up = noise(LEN, 12);

    let (sent_down, expect_up) = (down.clone(), up.len());
    let daemon = thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut writer = sock.try_clone().expect("clone");
        let sender = thread::spawn(move || {
            writer.write_all(&sent_down).expect("daemon writes");
            writer
        });
        let mut got = vec![0u8; expect_up];
        sock.read_exact(&mut got).expect("daemon reads");
        let _keep_open = sender.join().expect("sender");
        got
    });

    let mut app = App::new(home.bridge(Stdio::piped()));
    let mut stdin = app.stdin.take().expect("stdin");
    let writer = thread::spawn(move || {
        for chunk in up.chunks(48_000) {
            stdin.write_all(chunk).expect("app writes");
        }
        (stdin, up)
    });
    let mut at_app = vec![0u8; down.len()];
    app.stdout.read_exact(&mut at_app).expect("app reads");
    assert_eq!(first_diff(&at_app, &down), None, "daemon → app bytes differ");
    assert_eq!(
        &at_app[..welcome.len()],
        &welcome[..],
        "the welcome is relayed byte for byte"
    );

    let (stdin, up) = writer.join().expect("app writer");
    let at_daemon = daemon.join().expect("daemon");
    assert_eq!(first_diff(&at_daemon, &up), None, "app → daemon bytes differ");
    drop(stdin);
    assert_eq!(wait_exit(&mut app.child, ONE_SECOND).code(), Some(0));
}

#[test]
fn attach_echo_64mib_byte_exact_through_a_real_daemon() {
    // A real daemon behind the bridge: handshake through the pipe, then 64 MiB of attach DATA into a raw-mode
    // `cat` and back, compared byte for byte. The sender keeps at most WINDOW bytes in flight.
    const TOTAL: usize = 64 * MIB;
    const CHUNK: usize = 32 << 10;
    const WINDOW: usize = 256 << 10;
    let home = Home::new();
    let mut daemon = home.serve();
    let mut app = App::connect(&home);
    let id = app.terminal(&home, "read -r line; stty raw -echo; printf GO; exec cat");
    let stream = app.attach(&id, 80, 24);

    // Phase 1: wake the shell in cooked mode; the live bytes then end with its `GO`, sent once raw mode is on.
    app.send_frame(&Frame::new(stream, Kind::Data, b"\n".to_vec()).expect("frame"));
    let mut live = Vec::new();
    let mut painting = false;
    while !live.ends_with(b"GO") {
        let frame = app.recv().expect("frames until GO");
        painting = apply(&mut app, &frame, stream, painting, &mut live);
    }
    assert!(!painting);

    // Phase 2: the echo. No ESC, ENQ or C1 byte: the daemon's VT would answer those and add to the echo.
    let data: Vec<u8> = noise(TOTAL, 21)
        .into_iter()
        .map(|b| {
            if b == 0x05 || b == 0x1b || (0x80..0xa0).contains(&b) {
                b'x'
            } else {
                b
            }
        })
        .collect();
    let mut echoed = Vec::with_capacity(TOTAL);
    let mut sent = 0;
    let start = Instant::now();
    while echoed.len() < TOTAL {
        assert!(
            start.elapsed() < Duration::from_secs(110),
            "stalled at {sent} sent, {} echoed",
            echoed.len()
        );
        if sent < TOTAL && sent - echoed.len() < WINDOW {
            let end = (sent + CHUNK).min(TOTAL);
            app.send_frame(&Frame::new(stream, Kind::Data, data[sent..end].to_vec()).expect("frame"));
            sent = end;
            continue;
        }
        let frame = app.recv().expect("echo frames");
        painting = apply(&mut app, &frame, stream, painting, &mut echoed);
    }
    assert_eq!(echoed.len(), TOTAL, "more bytes came back than were sent");
    assert_eq!(first_diff(&echoed, &data), None, "echoed bytes differ");

    app.close_stdin();
    assert_eq!(wait_exit(&mut app.child, ONE_SECOND).code(), Some(0));
    daemon.kill().expect("kill the daemon");
    daemon.wait().expect("reap");
}

/// Applies one daemon frame of a client that credits what it consumes: live DATA of `stream` is appended to
/// `live` and credited; paint DATA is skipped. Returns whether a paint is outstanding.
fn apply(app: &mut App, frame: &Frame, stream: u32, painting: bool, live: &mut Vec<u8>) -> bool {
    if frame.stream() != stream {
        return painting;
    }
    match frame.parse_payload().expect("payload") {
        Payload::PaintBegin(_) => true,
        Payload::PaintEnd(_) => false,
        Payload::Data(_) if painting => true,
        Payload::Data(bytes) => {
            live.extend_from_slice(bytes);
            let n = u32::try_from(bytes.len()).expect("chunk");
            app.send_frame(&Frame::credit(stream, n));
            false
        }
        _ => painting,
    }
}

#[test]
fn bridge_autostarts_the_daemon() {
    // The launcher runs inside the bridge: no daemon, an unmanaged caller, and the welcome still arrives.
    let home = Home::new();
    assert_eq!(home.status()["running"], false);
    let mut app = App::connect(&home);
    assert_eq!(home.status()["running"], true);
    assert_eq!(home.status()["app_attached"], true);
    app.close_stdin();
    assert_eq!(wait_exit(&mut app.child, ONE_SECOND).code(), Some(0));

    let out = home.command(&["core", "stop"]).output().expect("core stop");
    assert!(out.status.success(), "{out:?}");
    eventually("the daemon to release core.lock", || {
        zookeepr::ipc::server::CoreLock::try_acquire(&home.layout.core_lock())
            .expect("lock")
            .is_some()
    });
}

#[test]
fn eof_either_side_exits() {
    // AC-WSL-33 (a), (b).
    let home = Home::new();
    let mut daemon = home.serve();

    let mut app = App::connect(&home);
    assert_eq!(home.status()["app_attached"], true);
    let closed = Instant::now();
    app.close_stdin();
    assert_eq!(wait_exit(&mut app.child, ONE_SECOND).code(), Some(0));
    assert!(app.recv().is_none(), "stdout is closed at exit");
    eventually("the daemon to drop the app", || home.status()["app_attached"] == false);
    assert!(closed.elapsed() < DEADLINE);

    let mut app = App::connect(&home);
    daemon.kill().expect("SIGKILL the daemon");
    daemon.wait().expect("reap");
    assert!(app.recv().is_none(), "the daemon's close reaches stdout as EOF");
    assert_eq!(wait_exit(&mut app.child, ONE_SECOND).code(), Some(0));
}

#[cfg(feature = "test-hooks")]
#[test]
fn app_death_allows_idle_exit() {
    // AC-WSL-33 (c): the app dies (its end of the bridge's stdin pipe closes); the daemon counts 0 clients and
    // idle-exits at 60 s of injected time.
    use std::process::Command;
    use zookeepr_proto::handshake::PROTO;
    use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};

    let mut home = Home::new();
    home.extra_env.push(("ZOOKEEPR_TEST_CLOCK", "virtual".to_owned()));
    std::fs::create_dir_all(home.root.join("test")).expect("test dir");
    std::fs::write(home.root.join("test/clock.json"), r#"{"now_ms":1765612300000}"#).expect("clock");
    let mut daemon = home.serve();

    // The "app": a `cat` holding the write end of the bridge's stdin.
    let mut holder = Command::new("cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn the app stand-in");
    let bridge = home.bridge(Stdio::from(holder.stdout.take().expect("stdout")));
    let mut app = App::new(bridge);
    app.stdin = holder.stdin.take();
    app.hello("app");
    assert_eq!(home.status()["app_attached"], true);

    // A reporter (uncounted) drives the virtual clock.
    let mut reporter = std::os::unix::net::UnixStream::connect(&home.layout.socket).expect("connect");
    reporter.set_read_timeout(Some(DEADLINE)).expect("timeout");
    let send = |sock: &mut std::os::unix::net::UnixStream, msg: &Value| {
        zookeepr_proto::frame::write_frame(sock, 0, Kind::Msg, &serde_json::to_vec(msg).expect("json")).ok()
    };
    send(
        &mut reporter,
        &json!({"hello":{"proto":PROTO,"client":"reporter","build":"t"}}),
    );
    let mut advance = |ms: u64, id: u64| -> bool {
        send(&mut reporter, &json!({"id":id,"m":"test.clock","p":{"advance_ms":ms}}));
        loop {
            match zookeepr_proto::frame::read_frame(&mut reporter, zookeepr_proto::frame::Origin::Daemon) {
                Ok(Some(frame)) => {
                    if let Ok(DaemonMsg::Response(r)) = decode_daemon_msg(frame.payload())
                        && r.id == id
                    {
                        return matches!(r.reply, Reply::Ok(_));
                    }
                }
                _ => return false,
            }
        }
    };
    // With the app connected, two minutes pass and the daemon stays.
    assert!(advance(120_000, 1));
    assert!(daemon.try_wait().expect("try_wait").is_none());

    // SIGKILL the app: the bridge sees EOF, exits, and the daemon's counted clients drop to 0.
    holder.kill().expect("kill the app");
    holder.wait().expect("reap");
    assert_eq!(wait_exit(&mut app.child, ONE_SECOND).code(), Some(0));
    let start = Instant::now();
    let mut id = 1;
    while daemon.try_wait().expect("try_wait").is_none() {
        assert!(start.elapsed() < DEADLINE, "no idle exit after the app died");
        id += 1;
        let _ = advance(60_000, id);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(daemon.wait().expect("reap").code(), Some(0));
}

#[test]
fn error_one_json_line_exit_3() {
    // AC-WSL-35: the daemon cannot be started because the state dir cannot be made (a file is in its way).
    let home = Home::new();
    std::fs::create_dir_all(home.layout.state.parent().expect("parent")).expect("parent dir");
    std::fs::write(&home.layout.state, b"in the way").expect("blocker");
    let out = home.command(&["core", "connect"]).output().expect("run the bridge");
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(out.stdout.is_empty(), "nothing on stdout: {:?}", out.stdout);
    let line = last_stderr_line(&out.stderr);
    assert_eq!(line["code"], "unavailable", "{line}");
    assert!(line["message"].as_str().is_some_and(|m| !m.is_empty()), "{line}");
    // The failed autostart left no daemon behind.
    assert!(!home.layout.socket.exists());
}

#[test]
fn managed_caller_never_autostarts_and_fails_as_sandbox_denied() {
    // D43: with `ZOOKEEPR_SOCKET` set the bridge never spawns a daemon; exit 3 with one JSON line.
    let home = Home::new();
    let socket = home.root.join("nope.sock");
    let out = home
        .command(&["core", "connect"])
        .env("ZOOKEEPR_SOCKET", &socket)
        .output()
        .expect("run the bridge");
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(out.stdout.is_empty());
    let line = last_stderr_line(&out.stderr);
    assert_eq!(line["code"], "sandbox_denied", "{line}");
    assert!(line["hint"].is_string(), "{line}");
    assert!(!home.layout.spawn_lock().exists(), "no spawn.lock was taken");
}

#[test]
fn arguments_are_a_usage_error() {
    let home = Home::new();
    let out = home
        .command(&["core", "connect", "--bogus"])
        .output()
        .expect("run the bridge");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty());
    assert_eq!(last_stderr_line(&out.stderr)["code"], "bad_request");
}
