//! Real PTYs through the daemon over its socket in a temp `ZOOKEEPR_HOME` (M1.X1, INT-09): spawn, resize, kill and
//! exit codes; the raw-mode probe `zk-probe` gets exactly one valid DA1, DSR, CPR and `OSC 7501;?` reply each with no
//! client attached and with two attachments (AC-VT-12, AC-VT-13, RA-F23); OSC 52 writes and reads are ignored in
//! both modes (AC-VT-18, AC-SEC-10). The Windows half is `crates/zookeepr/tests/int_pty_windows.rs`.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use zookeepr_proto::frame::CloseReason;
use zookeepr_proto::msg::EventBody;
use zookeepr_proto::notify::ClipboardWrite;
use zookeepr_testkit::probe::{DA1_REPLY, field, hex};
use zookeepr_testkit::{BlockHandle, Hold, Instance, PATIENCE, TestApp, sh_quote, wait_for};

/// `zk-probe`, built with this test target.
const PROBE: &str = env!("CARGO_BIN_EXE_zk-probe");

/// libghostty-vt 1.1.0's `OSC 7501;?` reply (AC-VT-03), ST-terminated.
fn program_status_reply() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../zookeepr-vt/tests/fixtures/osc7501_probe_reply.bin");
    std::fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// The record of terminal `id` in `terminal.list`.
fn record(app: &mut TestApp, id: &str) -> Value {
    let list = app.ok("terminal.list", json!({}));
    list.as_array()
        .and_then(|all| all.iter().find(|t| t["id"] == id))
        .cloned()
        .unwrap_or_else(|| panic!("{id} is not listed: {list}"))
}

/// Waits until terminal `id` has exited; returns its exit code.
fn exit_code(app: &mut TestApp, id: &str) -> Option<i64> {
    wait_for(&format!("{id} to exit"), PATIENCE, || {
        let rec = record(app, id);
        (rec["running"] == false).then(|| rec["exit_code"].as_i64())
    })
}

/// A shell line running `zk-probe` with `args`, its report written to `out`.
fn probe_line(out: &Path, args: &str) -> String {
    format!(
        "{} --out {} {args}",
        sh_quote(PROBE),
        sh_quote(out.to_str().expect("UTF-8"))
    )
}

/// The report lines of a finished probe that passed (exit 0, `result=PASS`).
fn report(app: &mut TestApp, id: &str, out: &Path) -> Vec<String> {
    let code = exit_code(app, id);
    let text = std::fs::read_to_string(out).unwrap_or_else(|err| panic!("{}: {err}", out.display()));
    assert_eq!(code, Some(0), "zk-probe exit code; report:\n{text}");
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    assert_eq!(lines.last().map(String::as_str), Some("result=PASS"), "{text}");
    lines
}

/// The line of query `name`.
fn line<'a>(lines: &'a [String], name: &str) -> &'a str {
    lines
        .iter()
        .find(|l| field(l, "query") == Some(name))
        .unwrap_or_else(|| panic!("no {name} line in {lines:?}"))
}

/// Exactly one valid reply each: DA1 `CSI ? 62 ; 22 c`, `CSI 0 n`, the cursor after `abc` on row 1, and the
/// AC-VT-03 program-status reply in both terminator forms.
fn assert_exactly_one_reply_each(lines: &[String]) {
    let status = program_status_reply();
    let mut bel = status[..status.len() - 2].to_vec();
    bel.push(0x07);
    for (name, reply) in [
        ("da1", DA1_REPLY.to_vec()),
        ("dsr", b"\x1b[0n".to_vec()),
        ("cpr", b"\x1b[1;4R".to_vec()),
        ("osc7501", status),
        ("osc7501-bel", bel),
    ] {
        let l = line(lines, name);
        assert_eq!(
            (field(l, "replies"), field(l, "ok"), field(l, "reply")),
            (Some("1"), Some("1"), Some(hex(&reply).as_str())),
            "{l}"
        );
    }
}

const ALL: &str = "--queries da1,dsr,cpr,osc7501,osc7501-bel --print '\\e[2J\\e[Habc'";

/// Events other than terminal record upserts and activity (a clipboard, notify, bell or status event). The daemon's
/// `core` banner is no terminal's doing: a daemon still starting when the test subscribed announces it once its
/// resume plan is made.
fn foreign_events(app: &TestApp) -> Vec<String> {
    app.events
        .iter()
        .filter(|e| {
            !matches!(
                e.body,
                EventBody::Upsert { .. } | EventBody::Activity { .. } | EventBody::Core(_)
            )
        })
        .map(|e| format!("{:?}", e.body))
        .collect()
}

fn out_file(inst: &Instance, name: &str) -> PathBuf {
    inst.path(&format!("test/{name}-{}.txt", inst.next_id()))
}

#[test]
fn spawn_resize_kill_and_exit_codes() {
    let inst = Instance::builder().build();
    let mut app = TestApp::connect(&inst);
    assert!(
        inst.socket().starts_with(inst.root()),
        "the socket lives in the temp ZOOKEEPR_HOME"
    );
    app.subscribe();

    // Spawn and exit code: the output stays readable after the exit.
    let quick = app.terminal(&["sh", "-c", "printf 'spawned\\n'; exit 3"], None);
    assert_eq!(exit_code(&mut app, &quick), Some(3));
    let text = app.read(&quick, 5)["text"].as_str().unwrap_or_default().to_owned();
    assert!(text.starts_with("spawned"), "{text:?}");
    assert!(
        app.events.iter().any(|e| matches!(&e.body,
            EventBody::Upsert { value, .. } if value["id"] == quick.as_str() && value["exit_code"] == 3)),
        "an upsert carries the exit code"
    );

    // An attached stream sees the exit as `CLOSE exited` with the code.
    let gate = Hold::new(&inst);
    let script = format!("zk-test-block {}; exit 7", sh_quote(&gate.arg()));
    let gated = app.terminal(&["sh", "-c", &script], None);
    let s = app.attach(&gated, 80, 24, true);
    app.until_painted(s);
    gate.release();
    app.until("CLOSE exited 7", |a| a.mirror(s).closed.is_some());
    assert_eq!(app.mirror(s).closed, Some(Some(CloseReason::Exited { code: 7 })));
    assert_eq!(exit_code(&mut app, &gated), Some(7));

    // Resize: only the owner's RESIZE reaches the program, after SIZE_APPLIED.
    let shell = app.shell("");
    let s = app.attach(&shell, 80, 24, true);
    app.until_painted(s);
    assert_eq!(app.run_in_shell(s, "stty size").stdout, "24 80\n");
    app.resize(s, 1, 132, 43);
    app.until("SIZE_APPLIED 1", |a| !a.mirror(s).sizes.is_empty());
    assert_eq!(app.run_in_shell(s, "stty size").stdout, "43 132\n");
    let read = app.read(&shell, 1);
    assert_eq!((read["cols"].as_u64(), read["rows"].as_u64()), (Some(132), Some(43)));

    // Kill: SIGHUP ends a plain program; one that ignores SIGHUP is SIGKILLed after the grace.
    for ignore_hup in [false, true] {
        let block = BlockHandle::new(&inst);
        let flag = if ignore_hup { "--ignore-hup " } else { "" };
        let script = format!("exec zk-test-block {flag}{}", sh_quote(&block.arg()));
        let id = app.terminal(&["sh", "-c", &script], None);
        let s = app.attach(&id, 80, 24, true);
        app.until_painted(s);
        app.ok("terminal.kill", json!({"id": id}));
        app.until("CLOSE killed", |a| a.mirror(s).closed.is_some());
        assert_eq!(
            app.mirror(s).closed,
            Some(Some(CloseReason::Killed)),
            "ignore_hup {ignore_hup}"
        );
        let rec = record(&mut app, &id);
        assert_eq!(rec["running"], false, "{rec}");
        if ignore_hup {
            // SIGKILLed after the grace: a signal, not an exit code (zk-test-block exits 0 on SIGHUP).
            assert_eq!(rec["exit_code"], Value::Null, "{rec}");
        }
        drop(block);
    }
    inst.assert_sentinels_untouched();
}

#[test]
fn probe_detached_exactly_one_reply_each() {
    // AC-VT-12: the test's connection never attaches.
    let inst = Instance::builder().build();
    let mut app = TestApp::connect(&inst);
    let out = out_file(&inst, "probe");
    let id = app.terminal(&["sh", "-c", &probe_line(&out, ALL)], None);
    let lines = report(&mut app, &id, &out);
    assert_exactly_one_reply_each(&lines);
    assert!(app.mirrors.is_empty() && app.stray.is_empty(), "nothing was attached");
}

#[test]
fn probe_attached_still_exactly_one_reply_each() {
    // AC-VT-13: two attachments (the owner and a second app's viewer), each with a mirror that never answers.
    let inst = Instance::builder().build();
    let mut app = TestApp::connect(&inst);
    let mut other = TestApp::connect(&inst);
    let gate = Hold::new(&inst);
    let out = out_file(&inst, "probe");
    let script = format!("zk-test-block {}; {}", sh_quote(&gate.arg()), probe_line(&out, ALL));
    let id = app.terminal(&["sh", "-c", &script], None);
    let owner = app.attach(&id, 100, 30, true);
    app.until_painted(owner);
    let viewer = other.attach(&id, 90, 20, false);
    other.until_painted(viewer);
    gate.release();
    app.until("the probe's exit", |a| a.mirror(owner).closed.is_some());
    other.until("the probe's exit", |a| a.mirror(viewer).closed.is_some());
    let lines = report(&mut app, &id, &out);
    assert_exactly_one_reply_each(&lines);
    // The mirrors saw the queries go out and the screen the daemon has.
    let read = app.read(&id, 50);
    app.mirror(owner).assert_matches(&read);
    assert!(
        app.mirror(owner).text().starts_with("abc"),
        "{:?}",
        app.mirror(owner).text()
    );
}

#[test]
fn osc52_write_reaches_the_app_and_read_is_ignored() {
    // AC-VT-18, AC-SEC-10: a clipboard write and a clipboard read, fenced by DA1: the only bytes back are the DA1
    // reply, and the only stream-0 event beyond the terminal's record and activity is the write; detached, then
    // attached.
    let inst = Instance::builder().build();
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    for attached in [false, true] {
        let out = out_file(&inst, "osc52");
        let gate = Hold::new(&inst);
        let script = format!(
            "zk-test-block {}; {}",
            sh_quote(&gate.arg()),
            probe_line(&out, "--queries osc52,da1")
        );
        let id = app.terminal(&["sh", "-c", &script], None);
        let stream = attached.then(|| {
            let s = app.attach(&id, 80, 24, true);
            app.until_painted(s);
            s
        });
        gate.release();
        let lines = report(&mut app, &id, &out);
        let l = line(&lines, "osc52");
        assert_eq!(
            (field(l, "replies"), field(l, "raw")),
            (Some("0"), Some(hex(DA1_REPLY).as_str())),
            "attached {attached}: {l}"
        );
        if let Some(s) = stream {
            app.until("the probe's exit", |a| a.mirror(s).closed.is_some());
        }
        // `terminal.list` above orders every event of the run before its reply.
        let written = EventBody::Clipboard(ClipboardWrite {
            terminal: id.parse().expect("a terminal id"),
            text: "hello".to_owned(),
        });
        assert_eq!(foreign_events(&app), [format!("{written:?}")], "attached {attached}");
        app.events.clear();
    }
}
