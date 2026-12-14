//! The bridge's end-of-stream and back-pressure semantics against a real daemon (M1.W3, D46, RA-F20):
//! either end closing, or the app process dying, ends the bridge within 1 s (AC-PROTO-35), and an app that stops
//! reading the bridge's stdout while a terminal emits 20 MB deadlocks nothing (AC-PROTO-36).
#![cfg(unix)]

mod bridge_support;

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use bridge_support::{App, DEADLINE, Home, eventually, wait_exit};
use serde_json::json;
use zookeepr_proto::frame::{Frame, Kind, Payload};
use zookeepr_vt::{Hooks, Terminal};

const ONE_SECOND: Duration = Duration::from_secs(1);

#[test]
fn eof_either_side_ends_bridge() {
    let home = Home::new();
    let mut daemon = home.serve();

    // (a) stdin EOF: exit 0 within 1 s, and the daemon counts the app gone within 1 s.
    let mut app = App::connect(&home);
    assert_eq!(home.status()["app_attached"], true);
    let closed = Instant::now();
    app.close_stdin();
    assert_eq!(wait_exit(&mut app.child, ONE_SECOND).code(), Some(0));
    while home.status()["app_attached"] == true {
        assert!(closed.elapsed() < ONE_SECOND, "the daemon still counts the closed app");
    }

    // (c) the app process is SIGKILLed: its end of the bridge's stdin closes with it.
    let mut parent = Command::new("cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn the app stand-in");
    let mut app = App::new(home.bridge(Stdio::from(parent.stdout.take().expect("stdout"))));
    app.stdin = parent.stdin.take();
    app.hello("app");
    assert_eq!(home.status()["app_attached"], true);
    parent.kill().expect("SIGKILL the app");
    parent.wait().expect("reap");
    assert_eq!(wait_exit(&mut app.child, ONE_SECOND).code(), Some(0));
    eventually("the daemon to drop the killed app", || {
        home.status()["app_attached"] == false
    });

    // (b) the daemon is killed: stdout reaches EOF and the bridge exits within 1 s.
    let mut app = App::connect(&home);
    daemon.kill().expect("SIGKILL the daemon");
    daemon.wait().expect("reap");
    let killed = Instant::now();
    assert!(app.recv().is_none(), "stdout reaches EOF");
    assert_eq!(wait_exit(&mut app.child, ONE_SECOND).code(), Some(0));
    assert!(killed.elapsed() < ONE_SECOND + ONE_SECOND);

    // (d) no daemon and no way to start one: exit 3, stderr exactly one JSON line with a `code`.
    std::fs::remove_dir_all(&home.layout.state).expect("remove the state dir");
    std::fs::write(&home.layout.state, b"in the way").expect("blocker");
    let out = home.command(&["core", "connect"]).output().expect("run the bridge");
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    let stderr = String::from_utf8(out.stderr).expect("utf-8");
    assert_eq!(stderr.lines().count(), 1, "{stderr:?}");
    let line: serde_json::Value = serde_json::from_str(stderr.trim_end()).expect("JSON");
    assert!(line["code"].is_string(), "{line}");
    assert!(out.stdout.is_empty());
}

/// One attach stream as the app keeps it: the mirror, whether a paint is outstanding and the recovery paints.
struct Mirror {
    stream: u32,
    term: Option<Terminal>,
    painting: bool,
    recovery_paints: usize,
    recovered: bool,
}

impl Mirror {
    fn new(stream: u32) -> Mirror {
        Mirror {
            stream,
            term: None,
            painting: false,
            recovery_paints: 0,
            recovered: false,
        }
    }

    /// Applies a daemon frame; live DATA is credited back through `app`.
    fn apply(&mut self, app: &mut App, frame: &Frame) {
        if frame.stream() != self.stream {
            return;
        }
        match frame.parse_payload().expect("payload") {
            Payload::PaintBegin(begin) => {
                self.term = Some(Terminal::new(begin.cols, begin.rows, Hooks::new()).expect("mirror"));
                self.painting = true;
                self.recovery_paints += usize::from(begin.recovery);
            }
            Payload::PaintEnd(_) => {
                self.painting = false;
                self.recovered |= self.recovery_paints > 0;
            }
            Payload::Data(bytes) => {
                self.term.as_mut().expect("a paint precedes DATA").write(bytes);
                if !self.painting {
                    let n = u32::try_from(bytes.len()).expect("chunk");
                    app.send_frame(&Frame::credit(self.stream, n));
                }
            }
            Payload::SizeApplied(size) => {
                self.term
                    .as_mut()
                    .expect("painted")
                    .resize(size.cols, size.rows, 0, 0)
                    .expect("resize");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// The screen rows as text: trailing blanks and blank trailing rows dropped.
    fn rows(&self, last: usize) -> Vec<String> {
        let text = self.term.as_ref().expect("painted").read_text(1_000_000).expect("text");
        rows_of(&text, last)
    }
}

fn rows_of(text: &str, last: usize) -> Vec<String> {
    let mut rows: Vec<String> = text.lines().map(|l| l.trim_end().to_owned()).collect();
    while rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    rows.split_off(rows.len().saturating_sub(last))
}

#[test]
fn slow_app_reader_recovers() {
    // AC-PROTO-36: the app reads nothing from the bridge while the terminal emits 20 MB.
    let home = Home::new();
    let mut daemon = home.serve();
    let mut slow = App::connect(&home);
    let id = slow.terminal(
        &home,
        "read -r l; seq 1 2800000; printf DONE; exec cat", // 21 MB of output
    );
    let stream = slow.attach(&id, 80, 24);
    let mut mirror = Mirror::new(stream);
    while mirror.term.is_none() || mirror.painting {
        let frame = slow.recv().expect("the first paint");
        mirror.apply(&mut slow, &frame);
    }
    slow.send_frame(&Frame::new(stream, Kind::Data, b"\n".to_vec()).expect("frame"));

    // A second client watches the daemon's screen until the program is done: the slow app's pipe stays unread.
    let mut watcher = App::connect(&home);
    let started = Instant::now();
    loop {
        let text = watcher.ok("terminal.read", json!({"id":id,"lines":24}));
        if text["text"].as_str().is_some_and(|t| t.trim_end().ends_with("DONE")) {
            break;
        }
        assert!(
            started.elapsed() < DEADLINE,
            "the terminal never finished while the app did not read: {text}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        slow.child.try_wait().expect("try_wait").is_none(),
        "the bridge stayed up"
    );

    // The app wakes up: frames flow again, credits resume the stream, a recovery paint brings the mirror level.
    let deadline = Instant::now() + DEADLINE;
    while !(mirror.recovered && !mirror.painting && mirror.rows(1).last().is_some_and(|r| r.ends_with("DONE"))) {
        assert!(
            Instant::now() < deadline,
            "no recovery: {} recovery paints",
            mirror.recovery_paints
        );
        let frame = slow.recv().expect("frames resume");
        mirror.apply(&mut slow, &frame);
    }
    assert!(mirror.recovery_paints >= 1);
    let daemon_rows = {
        let text = watcher.ok("terminal.read", json!({"id":id,"lines":24}));
        rows_of(text["text"].as_str().expect("text"), 24)
    };
    assert_eq!(mirror.rows(24), daemon_rows, "the mirror equals the daemon screen");
    assert!(
        slow.child.try_wait().expect("try_wait").is_none(),
        "the bridge has not exited"
    );

    slow.close_stdin();
    wait_exit(&mut slow.child, ONE_SECOND);
    watcher.close_stdin();
    wait_exit(&mut watcher.child, ONE_SECOND);
    daemon.kill().expect("kill");
    daemon.wait().expect("reap");
}
