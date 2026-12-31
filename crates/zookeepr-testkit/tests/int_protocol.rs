//! The attach protocol end to end through `zookeepr core connect` and the daemon's socket, with real PTYs (M1.X4,
//! INT-03; D46, RA-F1, RA-F2, RA-F9, RA-F20): repeated stream overflow while output continues with split sequences
//! (AC-PROTO-21), resize with queued output (AC-PROTO-28), all-or-nothing logical input and `input_rejected`
//! including a 1 MiB paste (AC-PROTO-31, AC-PROTO-32), XOFF from the program (AC-PROTO-32), the bridge's EOF
//! semantics with a slow reader (AC-PROTO-35, AC-PROTO-36), and abrupt GUI death: the bridge exits, the client
//! count drops and idle exit still happens (AC-PROTO-35).
#![cfg(target_os = "linux")]

use std::io::{BufReader, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_proto::frame::{CREDIT_WINDOW, Frame, Kind, MAX_INPUT, Origin, read_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::msg::{DaemonMsg, EventBody, InputRejected, RejectReason, Reply, decode_daemon_msg};
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{
    BlockHandle, Hold, Instance, Mirror, Must, PATIENCE, Rng, Scale, Screen, TestApp, eventually, procs, scale, seed,
    sh_quote, wait_for,
};

const ONE_SECOND: Duration = Duration::from_secs(1);

/// The daemon's input queue cap (D46): 8 MiB of admitted, unwritten input per terminal.
const INPUT_CAP: usize = 8 << 20;

/// Slack for what the PTY line discipline takes from the queue before the program stops reading.
const PTY_SLACK: usize = 64 << 10;

const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// A bracketed paste of `body` bytes of `fill`.
fn paste(fill: u8, body: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(body + 12);
    out.extend_from_slice(PASTE_START);
    out.resize(PASTE_START.len() + body, fill);
    out.extend_from_slice(PASTE_END);
    out
}

/// Credits everything stream `s` received and turns its crediting back on.
fn credit_all(app: &mut TestApp, s: u32) {
    let mirror = app.mirror_mut(s);
    mirror.crediting = true;
    let n = std::mem::take(&mut mirror.uncredited);
    if n > 0 {
        app.send(&Frame::credit(s, u32::try_from(n).must("credit")));
    }
}

/// The `input_rejected` events of terminal `id`.
fn rejections(app: &TestApp, id: &str) -> Vec<InputRejected> {
    app.events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::InputRejected(r) if r.terminal.as_str() == id => Some(r.clone()),
            _ => None,
        })
        .collect()
}

/// Waits until `path` holds `len` bytes; returns them.
fn wait_file(path: &std::path::Path, len: usize) -> Vec<u8> {
    wait_for(&format!("{len} bytes in {}", path.display()), PATIENCE, || {
        std::fs::read(path).ok().filter(|b| b.len() >= len)
    })
}

/// `sh -c` text that turns the terminal raw, marks itself ready with `ready`, then runs `then`.
fn raw_then(ready: &std::path::Path, then: &str) -> String {
    format!("stty raw -echo; : > {}; {then}", sh_quote(ready.to_str().must("UTF-8")))
}

fn wait_ready(ready: &std::path::Path) {
    wait_for("the program's raw mode", PATIENCE, || ready.exists().then_some(()));
}

#[test]
fn repeated_overflow_while_output_continues() {
    // AC-PROTO-21, RA-F2: the viewer stops crediting while the program never stops writing; each cycle ends in a
    // recovery paint, then crediting resumes. The output repeats an SGR, 2/3/4-byte UTF-8, an OSC 2 title and an
    // unfinished CSI, so every dropped backlog and every paint boundary cuts sequences.
    let cycles = match scale() {
        Scale::Pr => 20,
        Scale::Nightly => 100,
    };
    let inst = Instance::builder().build();
    let mut app = TestApp::connect(&inst);
    let stop = inst.path("test/stop");
    let block = BlockHandle::new(&inst);
    let script = format!(
        "p=$(printf '\\033[31m€🦒é\\033[0m\\033]2;zk-t\\007\\033[3'); while [ ! -e {stop} ]; do yes \"$p\" | head -n 100003; done; \
         printf '\\030\\033[0m\\nDONE\\n'; exec zk-test-block {block}",
        stop = sh_quote(stop.to_str().must("UTF-8")),
        block = sh_quote(&block.arg()),
    );
    let id = app.terminal(&["sh", "-c", &script], None);
    let s = app.attach(&id, 80, 24, true);
    app.until_painted(s);
    for cycle in 1..=cycles {
        app.mirror_mut(s).crediting = false;
        let before = app.mirror(s).paints.len();
        app.until(&format!("cycle {cycle}: a recovery paint"), |a| {
            let m = a.mirror(s);
            m.paints[before..].last().is_some_and(|p| p.recovery) && m.live_now()
        });
        let new = &app.mirror(s).paints[before..];
        // The history of the last recovery may still be on its way once the credit stops, and only that.
        let late = usize::from(!new[0].recovery);
        assert!(
            late < new.len() && new[late..].iter().all(|p| p.recovery && p.history_lines == 0),
            "cycle {cycle}: {new:?}"
        );
        credit_all(&mut app, s);
        let live = app.mirror(s).live;
        app.until(&format!("cycle {cycle}: live output again"), |a| {
            a.mirror(s).live >= live + (256 << 10)
        });
    }
    let m = app.mirror(s);
    assert!(
        m.peak_uncredited <= CREDIT_WINDOW,
        "uncredited peak {}",
        m.peak_uncredited
    );

    std::fs::write(&stop, "").must("stop the output");
    app.until("DONE", |a| {
        let m = a.mirror(s);
        m.live_now() && m.text().trim_end().ends_with("DONE")
    });
    let read = app.read(&id, 24);
    app.mirror(s).assert_matches(&read);
    let text = app.mirror(s).text();
    for fragment in ["\u{fffd}", "[3", "31m", "2;zk-t", "zk-t"] {
        assert!(!text.contains(fragment), "orphaned {fragment:?} in {text:?}");
    }
    drop(block);
}

#[test]
fn resize_with_queued_output() {
    // AC-PROTO-28, RA-F9: seeded RESIZEs while the shell's output waits behind withheld credit and its input
    // waits in the PTY behind the running command. The mirror, resized only at each SIZE_APPLIED, equals the
    // daemon at the end.
    let steps = match scale() {
        Scale::Pr => 40,
        Scale::Nightly => 400,
    };
    let inst = Instance::builder().build();
    let mut app = TestApp::connect(&inst);
    let mut rng = Rng::new(seed("resize_with_queued_output"));
    let id = app.shell("");
    let s = app.attach(&id, 80, 24, true);
    app.until_painted(s);
    // The whole history is compared at the end, so no recovery paint may reset it: output not yet known to be
    // delivered stays under the 4 MiB backlog. Past this budget the test credits and waits for a marker first.
    const UNSYNCED_MAX: usize = 3 << 20;
    let (mut seq, mut unsynced, mut syncs) = (0u32, 0usize, 0u32);
    let mut last = (80u16, 24u16);
    for n in 0..steps {
        match rng.below(3) {
            0 => {
                let size = 10_000 + rng.below(90_000) as usize;
                if unsynced + size > UNSYNCED_MAX {
                    syncs += 1;
                    credit_all(&mut app, s);
                    let marker = format!("zk-resize-sync-{syncs}");
                    app.input(s, format!("printf '\\033[0m\\n{marker}\\n'\n").as_bytes());
                    app.until(&marker, |a| a.mirror(s).text().lines().any(|l| l == marker));
                    unsynced = 0;
                }
                unsynced += size;
                app.input(s, format!("zk-emit --ansi-mix {size} --seed {n}\n").as_bytes());
            }
            1 => {
                seq += 1;
                last = (20 + rng.below(141) as u16, 5 + rng.below(46) as u16);
                app.resize(s, seq, last.0, last.1);
            }
            _ => {
                if app.mirror(s).crediting {
                    app.mirror_mut(s).crediting = false;
                } else {
                    credit_all(&mut app, s);
                }
            }
        }
        app.drain_for(Duration::from_millis(1));
    }
    credit_all(&mut app, s);
    // `zk-emit` ends mid-line: the marker gets a line of its own.
    app.input(s, b"printf '\\033[0m\\nzk-resize-end\\n'\n");
    app.until("the end marker at the last size", |a| {
        let m = a.mirror(s);
        m.live_now() && m.text().lines().any(|l| l == "zk-resize-end") && m.sizes.len() == seq as usize
    });
    let m = app.mirror(s);
    assert_eq!(m.paints.len(), 1, "no recovery paint");
    let seqs: Vec<u32> = m.sizes.iter().map(|z| z.seq).collect();
    assert_eq!(seqs, (1..=seq).collect::<Vec<_>>(), "SIZE_APPLIED in order");
    let read = app.read(&id, 20_000);
    assert_eq!(
        (read["cols"].as_u64(), read["rows"].as_u64()),
        (Some(u64::from(last.0)), Some(u64::from(last.1)))
    );
    app.mirror(s).assert_matches(&read);
}

#[test]
fn all_or_nothing_input_and_input_rejected() {
    // AC-PROTO-31, AC-PROTO-32, RA-F20: a program that does not read yet; raw DATA inputs are admitted or refused
    // whole, each refusal an `input_rejected` naming the stream and the size; the program then reads exactly the
    // admitted inputs, in order, every paste with both markers.
    let inst = Instance::builder().build();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let ready = inst.path("test/ready");
    let out = inst.path("test/in.bin");
    let mut gate = Hold::new(&inst);
    let then = format!(
        "zk-test-block {}; exec cat > {}",
        sh_quote(&gate.arg()),
        sh_quote(out.to_str().must("UTF-8"))
    );
    let id = app.terminal(&["sh", "-c", &raw_then(&ready, &then)], None);
    let s = app.attach(&id, 80, 24, true);
    app.until_painted(s);
    wait_ready(&ready);
    gate.wait_reached();

    // Over the cap: refused whole; exactly the cap (a 1 MiB paste): admitted.
    app.input(s, &vec![b'x'; MAX_INPUT + 1]);
    let large = paste(b'L', MAX_INPUT - PASTE_START.len() - PASTE_END.len());
    assert_eq!(large.len(), MAX_INPUT);
    app.input(s, &large);
    // 40 pastes of 512 KiB + n (the size names the paste) fill the 8 MiB queue.
    let pastes: Vec<Vec<u8>> = (0..40u8)
        .map(|n| paste(b'a' + n % 26, (512 << 10) + usize::from(n)))
        .collect();
    for p in &pastes {
        app.input(s, p);
    }
    // A request after the inputs orders every refusal before its reply.
    app.ok("terminal.list", json!({}));
    let rejected = rejections(&app, &id);
    assert_eq!(
        (rejected[0].stream, rejected[0].bytes, rejected[0].reason),
        (s, MAX_INPUT as u64 + 1, RejectReason::TooLarge)
    );
    let overflow: Vec<u64> = rejected[1..]
        .iter()
        .map(|r| {
            assert_eq!((r.stream, r.reason), (s, RejectReason::Overflow), "{r:?}");
            r.bytes
        })
        .collect();
    let mut admitted = large.clone();
    let mut refused_sizes = Vec::new();
    for p in &pastes {
        if overflow.contains(&(p.len() as u64)) {
            refused_sizes.push(p.len());
        } else {
            admitted.extend_from_slice(p);
        }
    }
    assert_eq!(refused_sizes.len(), overflow.len(), "every refusal names one paste");
    assert!(!refused_sizes.is_empty(), "the queue filled");
    assert!(
        admitted.len() <= INPUT_CAP + PTY_SLACK,
        "admitted {} bytes",
        admitted.len()
    );
    assert!(
        admitted.len() + refused_sizes[0] > INPUT_CAP,
        "a paste was refused with room left: admitted {}, refused {}",
        admitted.len(),
        refused_sizes[0]
    );

    gate.release();
    let read = wait_file(&out, admitted.len());
    assert_eq!(read.len(), admitted.len(), "nothing beyond the admitted inputs");
    assert!(
        read == admitted,
        "the program read the admitted inputs whole and in order"
    );
}

#[test]
fn xoff_from_the_program_never_wedges_the_daemon() {
    // RA-F20, AC-PROTO-32: the program's output is stopped by XOFF (`stty ixon`, then Ctrl-S), so it blocks writing
    // and stops reading. Pastes are admitted or refused whole, the daemon keeps serving (another terminal, a new
    // attachment's paint, reads), and a kill still ends the stopped program.
    let inst = Instance::builder().build();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let seen = inst.path("test/seen");
    let script = format!(
        "stty -icanon -echo ixon -ixany; while IFS= read -r l; do printf '%s\\n' \"$l\" >> {seen}; printf 'out-%s\\n' \"$l\"; done",
        seen = sh_quote(seen.to_str().must("UTF-8"))
    );
    let id = app.terminal(&["sh", "-c", &script], None);
    let s = app.attach(&id, 80, 24, true);
    app.until_painted(s);
    // The loop works before the XOFF.
    app.input(s, b"zero\n");
    app.until("out-zero", |a| a.mirror(s).text().lines().any(|l| l == "out-zero"));

    app.input(s, b"\x13");
    app.input(s, b"one\n");
    wait_for("the program read `one`", PATIENCE, || {
        std::fs::read_to_string(&seen)
            .ok()
            .filter(|t| t.lines().any(|l| l == "one"))
    });
    let mut refused = 0;
    for n in 0..40u8 {
        app.input(s, &paste(b'a' + n % 26, (512 << 10) + usize::from(n)));
        app.ok("terminal.list", json!({}));
        refused = rejections(&app, &id).len();
        if refused > 0 {
            break;
        }
    }
    let rejected = rejections(&app, &id);
    assert!(refused > 0, "the stopped program's queue never filled");
    assert!(
        rejected
            .iter()
            .all(|r| r.stream == s && r.reason == RejectReason::Overflow),
        "{rejected:?}"
    );

    // The daemon keeps serving while the program is stopped.
    let text = app.read(&id, 24)["text"].as_str().must("text").to_owned();
    assert!(!text.contains("out-one"), "the output was stopped: {text:?}");
    let shell = app.shell("");
    let t = app.attach(&shell, 80, 24, true);
    app.until_painted(t);
    assert_eq!(app.run_in_shell(t, "echo alive").stdout, "alive\n");
    let mut other = TestApp::connect(&inst);
    let v = other.attach(&id, 100, 30, false);
    other.until_painted(v);
    let read = other.read(&id, 30);
    other.mirror(v).assert_matches(&read);

    // A kill ends the stopped program.
    app.ok("terminal.kill", json!({"id": id}));
    app.until("CLOSE killed", |a| a.mirror(s).closed.is_some());
    other.until("CLOSE killed", |a| a.mirror(v).closed.is_some());
    eventually("not running", PATIENCE, || {
        app.ok("terminal.list", json!({}))
            .as_array()
            .is_some_and(|all| all.iter().any(|r| r["id"] == id.as_str() && r["running"] == false))
    });
}

/// `zookeepr core connect` driven frame by frame: its stdout is read only while the test asks for frames (a reader
/// thread hands over one frame at a time), so the test can stop reading like a stalled app.
struct Bridge {
    child: Child,
    stdin: Option<ChildStdin>,
    frames: Option<Receiver<Frame>>,
    next_id: u64,
    mirror: Option<Mirror>,
}

impl Bridge {
    fn spawn(inst: &Instance) -> Bridge {
        let mut child = inst
            .command(inst.zookeepr())
            .args(["core", "connect"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .must("spawn core connect");
        procs::own(child.id());
        let stdout = child.stdout.take().must("bridge stdout");
        let (tx, rx) = sync_channel(0);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Ok(Some(frame)) = read_frame(&mut reader, Origin::Daemon) {
                if tx.send(frame).is_err() {
                    return;
                }
            }
        });
        let mut bridge = Bridge {
            stdin: child.stdin.take(),
            child,
            frames: Some(rx),
            next_id: 0,
            mirror: None,
        };
        bridge.send(
            &Frame::new(
                0,
                Kind::Msg,
                msg(&json!({"hello": {"proto": PROTO, "client": "app", "build": "int_protocol"}})),
            )
            .must("hello"),
        );
        match bridge.next_msg() {
            DaemonMsg::Welcome(_) => bridge,
            other => panic!("expected welcome, got {other:?}"),
        }
    }

    fn send(&mut self, frame: &Frame) {
        self.stdin
            .as_mut()
            .must("stdin closed")
            .write_all(&frame.to_bytes())
            .must("write to the bridge");
    }

    fn recv(&mut self) -> Frame {
        match self.frames.as_ref().must("frames").recv_timeout(PATIENCE) {
            Ok(frame) => frame,
            Err(RecvTimeoutError::Timeout) => panic!("no frame within {PATIENCE:?}"),
            Err(RecvTimeoutError::Disconnected) => panic!("the bridge's stdout ended"),
        }
    }

    /// Applies stream frames (crediting them) until a stream-0 message arrives.
    fn next_msg(&mut self) -> DaemonMsg {
        loop {
            let frame = self.recv();
            if frame.kind() == Kind::Msg {
                return decode_daemon_msg(frame.payload()).must("decode a message");
            }
            self.apply(&frame);
        }
    }

    fn apply(&mut self, frame: &Frame) {
        let Some(mirror) = self.mirror.as_mut() else { return };
        if frame.stream() != mirror.stream {
            return;
        }
        if let Some(n) = mirror.apply(frame).unwrap_or_else(|err| panic!("protocol: {err}")) {
            let stream = mirror.stream;
            self.send(&Frame::credit(stream, n));
        }
    }

    fn call(&mut self, m: &str, p: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&Frame::new(0, Kind::Msg, msg(&json!({"id": id, "m": m, "p": p}))).must("request"));
        loop {
            if let DaemonMsg::Response(r) = self.next_msg()
                && r.id == id
            {
                match r.reply {
                    Reply::Ok(v) => return v,
                    other => panic!("{m}: {other:?}"),
                }
            }
        }
    }

    /// Reads and applies frames until `done` holds for the mirror.
    fn until(&mut self, what: &str, mut done: impl FnMut(&Mirror) -> bool) {
        let start = Instant::now();
        while !done(self.mirror.as_ref().must("no mirror")) {
            assert!(start.elapsed() < PATIENCE, "timed out waiting for {what}");
            let frame = self.recv();
            if frame.kind() != Kind::Msg {
                self.apply(&frame);
            }
        }
    }

    fn wait_exit(&mut self, within: Duration) -> Option<i32> {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().must("try_wait the bridge") {
                procs::disown(self.child.id());
                return status.code();
            }
            assert!(start.elapsed() < within, "the bridge still runs after {within:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        // Unblocks the reader thread.
        self.frames = None;
        self.stdin = None;
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        procs::disown(self.child.id());
    }
}

fn msg(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).must("encode a message")
}

/// `core status`'s `app_attached`.
fn app_attached(inst: &Instance) -> bool {
    inst.daemon().core_status()["app_attached"] == true
}

#[test]
fn slow_bridge_reader_recovers_and_eof_still_ends_the_bridge() {
    // AC-PROTO-36: the app stops reading the bridge while the terminal writes 21 MB; nothing deadlocks, reading
    // again brings a recovery paint equal to the daemon screen, and the bridge kept running. AC-PROTO-35 (a) with
    // the bridge blocked writing to the stalled app: stdin EOF still ends it within 1 s and the app is uncounted.
    let inst = Instance::builder().build();
    let mut bridge = Bridge::spawn(&inst);
    let mut gate = Hold::new(&inst);
    let flood = Hold::new(&inst);
    let script = format!(
        "zk-test-block {}; seq 1 2800000; echo END; zk-test-block {}; exec yes flood",
        sh_quote(&gate.arg()),
        sh_quote(&flood.arg()),
    );
    let made = bridge.call(
        "terminal.new",
        json!({"argv": ["sh", "-c", script], "cwd": inst.project()}),
    );
    let id = made["id"].as_str().must("terminal id").to_owned();
    let attached = bridge.call(
        "terminal.attach",
        json!({"id": id, "cols": 80, "rows": 24, "owner": true}),
    );
    let s = u32::try_from(attached["stream"].as_u64().must("stream")).must("stream");
    bridge.mirror = Some(Mirror::new(s));
    bridge.until("the first paint", Mirror::live_now);
    gate.wait_reached();

    // Stop reading; the program writes 21 MB of numbered lines and finishes.
    gate.release();
    let mut ctl = RawConn::connect(inst.socket()).must("control connection");
    let read = |ctl: &mut RawConn, lines: u32| match ctl.call("terminal.read", json!({"id": id, "lines": lines})) {
        Ok(Reply::Ok(v)) => v,
        other => panic!("terminal.read: {other:?}"),
    };
    wait_for("the 21 MB to be written", PATIENCE, || {
        read(&mut ctl, 3)["text"]
            .as_str()
            .is_some_and(|t| t.trim_end().ends_with("END"))
            .then_some(())
    });
    assert!(matches!(bridge.child.try_wait(), Ok(None)), "the bridge exited");

    // Reading again: a recovery paint, then the mirror equals the daemon.
    bridge.until("the recovery paint and END", |m| {
        m.paints.iter().any(|p| p.recovery) && m.live_now() && m.text().trim_end().ends_with("END")
    });
    // The recovery paint has no history: compare as many lines as the mirror's screen holds.
    let ours = bridge.mirror.as_ref().must("mirror").screen(24);
    let lines = u32::try_from(ours.text.lines().count()).must("lines");
    assert_eq!(
        ours,
        Screen::from_read(&read(&mut ctl, lines)),
        "the mirror equals the daemon screen"
    );
    assert!(matches!(bridge.child.try_wait(), Ok(None)), "the bridge exited");
    assert!(app_attached(&inst));

    // Stalled again under endless output, then the app closes its end: the bridge exits anyway.
    flood.release();
    wait_for("the flood", PATIENCE, || {
        read(&mut ctl, 2)["text"]
            .as_str()
            .is_some_and(|t| t.contains("flood"))
            .then_some(())
    });
    bridge.stdin = None;
    assert_eq!(bridge.wait_exit(ONE_SECOND), Some(0), "stdin EOF ends the bridge");
    eventually("the app uncounted", ONE_SECOND, || !app_attached(&inst));
    assert!(matches!(ctl.call("terminal.kill", json!({"id": id})), Ok(Reply::Ok(_))));
}

#[test]
fn abrupt_gui_death_ends_the_bridge_and_idle_exit_follows() {
    // AC-PROTO-35 (c), RA-F20: a GUI stand-in process holds both ends of the bridge's pipes and dies by SIGKILL
    // while the bridge is blocked writing a stream to it. The bridge exits within 1 s, the daemon counts no app,
    // and once the terminal has ended the daemon idle-exits on virtual time.
    let inst = Instance::builder().virtual_clock().log_clients().build();
    let clock = inst.clock();
    let (stdin_r, mut stdin_w) = std::io::pipe().must("pipe");
    let (mut stdout_r, stdout_w) = std::io::pipe().must("pipe");
    let mut bridge = inst
        .command(inst.zookeepr())
        .args(["core", "connect"])
        .stdin(Stdio::from(stdin_r))
        .stdout(Stdio::from(stdout_w))
        .stderr(Stdio::null())
        .spawn()
        .must("spawn core connect");
    procs::own(bridge.id());
    let mut next_id = 0u64;
    let mut call = |w: &mut std::io::PipeWriter, r: &mut std::io::PipeReader, m: &str, p: Value| -> Value {
        next_id += 1;
        let frame = Frame::new(0, Kind::Msg, msg(&json!({"id": next_id, "m": m, "p": p}))).must("request");
        w.write_all(&frame.to_bytes()).must("write");
        loop {
            let frame = read_frame(&mut *r, Origin::Daemon).must("read").must("EOF");
            if frame.kind() == Kind::Msg
                && let Ok(DaemonMsg::Response(resp)) = decode_daemon_msg(frame.payload())
                && resp.id == next_id
            {
                match resp.reply {
                    Reply::Ok(v) => return v,
                    other => panic!("{m}: {other:?}"),
                }
            }
        }
    };
    let hello = Frame::new(
        0,
        Kind::Msg,
        msg(&json!({"hello": {"proto": PROTO, "client": "app", "build": "int_protocol"}})),
    );
    stdin_w.write_all(&hello.must("hello").to_bytes()).must("hello");
    let welcome = read_frame(&mut stdout_r, Origin::Daemon).must("welcome").must("EOF");
    assert!(matches!(
        decode_daemon_msg(welcome.payload()),
        Ok(DaemonMsg::Welcome(_))
    ));
    let mut gate = Hold::new(&inst);
    let script = format!("zk-test-block {}; exec zk-emit --lines 300000", sh_quote(&gate.arg()));
    let made = call(
        &mut stdin_w,
        &mut stdout_r,
        "terminal.new",
        json!({"argv": ["sh", "-c", script], "cwd": inst.project()}),
    );
    let id = made["id"].as_str().must("terminal id").to_owned();
    call(
        &mut stdin_w,
        &mut stdout_r,
        "terminal.attach",
        json!({"id": id, "cols": 80, "rows": 24, "owner": true}),
    );
    gate.wait_reached();

    // The GUI stand-in takes over both pipe ends; the test keeps none.
    let block = BlockHandle::new(&inst);
    let mut gui = inst
        .command(inst.helper("zk-test-block"))
        .arg(block.arg())
        .stdin(Stdio::from(stdin_w))
        .stdout(Stdio::from(stdout_r))
        .spawn()
        .must("spawn the GUI stand-in");
    procs::own(gui.id());
    assert!(app_attached(&inst));

    // The terminal writes 300 000 lines that nobody reads; the bridge blocks on its stdout.
    gate.release();
    let mut ctl = RawConn::connect(inst.socket()).must("control connection");
    let running = |ctl: &mut RawConn| match ctl.call("terminal.list", json!({})) {
        Ok(Reply::Ok(v)) => v
            .as_array()
            .is_some_and(|all| all.iter().any(|t| t["id"] == id.as_str() && t["running"] == true)),
        other => panic!("terminal.list: {other:?}"),
    };
    eventually("the terminal's end", PATIENCE, || !running(&mut ctl));

    gui.kill().must("SIGKILL the GUI stand-in");
    gui.wait().must("reap the GUI stand-in");
    procs::disown(gui.id());
    let died = Instant::now();
    loop {
        if let Some(status) = bridge.try_wait().must("try_wait the bridge") {
            procs::disown(bridge.id());
            assert!(
                status.code().is_some(),
                "the bridge exits by itself, not by a signal: {status}"
            );
            break;
        }
        assert!(died.elapsed() < ONE_SECOND, "the bridge outlived the GUI by 1 s");
        std::thread::sleep(Duration::from_millis(2));
    }
    eventually("the app uncounted", ONE_SECOND, || !app_attached(&inst));

    let mut daemon = inst.daemon();
    eventually("only the control connection", PATIENCE, || inst.clients_since(0) == 1);
    clock.advance(Duration::from_secs(60));
    daemon.wait_exit(PATIENCE);
    assert!(!daemon.is_alive());
    drop(block);
}
