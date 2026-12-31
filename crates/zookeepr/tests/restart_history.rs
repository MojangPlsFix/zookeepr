//! A restart of the core loses no line of history, whatever reaches the old core while it hands over: a resize (the
//! update bar of the app made one), keys, an attach of another size, a tab that closes, output without a pause. Both
//! from this build and from the released one (`ZOOKEEPR_PREVIOUS_BIN`, the nightly run), which cannot be changed.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::panic::{self, AssertUnwindSafe};
use std::process::Stdio;
use std::thread;
use std::time::Duration;

use serde_json::json;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

const ROUNDS: u64 = 12;
/// Lines the quiet program prints before the restart, and the loud one across it.
const QUIET: u32 = 300;
const LOUD: u32 = 1800;

/// The next of a repeatable row of numbers below `below`.
fn next(state: &mut u64, below: u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 33) % below
}

/// The numbers in the history and screen of `t`, in order.
fn numbers(app: &mut TestApp, t: &str) -> Vec<u32> {
    let text = app.read(t, 20_000);
    let lines = text["text"].as_str().expect("text").lines();
    lines.filter_map(|line| line.trim().parse().ok()).collect()
}

fn all_of(app: &mut TestApp, t: &str, count: u32, what: &str) {
    wait_for(what, PATIENCE, || {
        (numbers(app, t).last() == Some(&count)).then_some(())
    });
    let got = numbers(app, t);
    let missing: Vec<u32> = (1..=count).filter(|n| !got.contains(n)).collect();
    let ends = |v: &[u32]| (v.len(), v.first().copied(), v.last().copied());
    assert!(
        missing.is_empty(),
        "{what}: {count} printed, gone (count, first, last) {:?}",
        ends(&missing)
    );
    assert_eq!(got.len(), count as usize, "{what}: lines twice");
}

/// One restart of the core `previous` (this build's when none) with things going on at moments `random` picks.
fn round(previous: Option<&str>, random: &mut u64, name: &str) {
    let inst = Instance::builder().build();
    match previous {
        Some(bin) => {
            let mut command = inst.command(bin);
            command.args(["terminal", "list"]).stdout(Stdio::null());
            assert!(command.status().expect("the released build runs").success());
        }
        None => {
            inst.start_daemon_direct();
        }
    }
    let mut daemon = inst.daemon();
    let mut app = TestApp::connect(&inst);
    let quiet = app.terminal(&["sh", "-c", &format!("seq 1 {QUIET}; exec cat")], None);
    // It goes on printing while the core changes.
    let loud = format!("i=0; while [ $i -lt {LOUD} ]; do i=$((i+1)); echo $i; done; exec cat");
    let loud = app.terminal(&["sh", "-c", &loud], None);
    let other = app.terminal(&["cat"], None);
    // A full-screen program over its history, which is there again when it leaves.
    let full = format!("seq 1 {QUIET}; printf '\\033[?1049hfull'; read x; printf '\\033[?1049l'; exec cat");
    let full = app.terminal(&["sh", "-c", &full], None);
    wait_for("the full screen", PATIENCE, || {
        (app.read(&full, 100)["alt_screen"] == true).then_some(())
    });
    let rows = 20 + next(random, 30) as u16;
    let stream = app.attach(&quiet, 80, rows, true);
    app.until_painted(stream);
    all_of(&mut app, &quiet, QUIET, "before");

    let mut admin = RawConn::connect(inst.socket()).expect("the core");
    admin.send("core.restart", json!({"if_idle": false})).expect("asked");
    let mut seq = 0;
    let mut did = Vec::new();
    for _ in 0..1 + next(random, 12) {
        thread::sleep(Duration::from_micros(next(random, 6_000)));
        let rows = 16 + next(random, 40) as u16;
        let what = next(random, 8);
        did.push((what, rows));
        // The old core may be gone already: then nothing more reaches it, which is as good.
        let _ = panic::catch_unwind(AssertUnwindSafe(|| match what {
            0..=4 => {
                seq += 1;
                app.resize(stream, seq, 60 + u16::from(what == 4) * 40, rows);
            }
            5 => app.input(stream, b"typed\r"),
            6 => {
                let of = if rows.is_multiple_of(2) { &quiet } else { &full };
                let attach = json!({"id": of, "cols": 90, "rows": rows, "owner": true});
                let _ = admin.send("terminal.attach", attach);
            }
            _ => {
                let _ = admin.send("terminal.close", json!({"id": other, "force": true}));
            }
        }));
    }
    daemon.wait_exit(PATIENCE);
    drop(app);
    inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    let what = format!("{name}, attached at {rows} rows, then {did:?}");
    all_of(&mut app, &quiet, QUIET, &what);
    all_of(&mut app, &loud, LOUD, &what);
    app.ok("terminal.send", json!({"id": full, "text": "leave"}));
    all_of(&mut app, &full, QUIET, &what);
}

#[test]
fn a_restart_of_this_build_loses_no_history() {
    // AC-PERSIST-38
    let mut random = zookeepr_testkit::seed("a_restart_of_this_build_loses_no_history");
    for at in 0..ROUNDS {
        round(None, &mut random, &format!("round {at}"));
    }
}

#[test]
fn a_restart_of_the_released_core_loses_no_history() {
    // AC-PERSIST-38
    let Some(previous) = std::env::var_os("ZOOKEEPR_PREVIOUS_BIN") else {
        return zookeepr_testkit::skip_without("previous-release", "ZOOKEEPR_PREVIOUS_BIN names no released zookeepr");
    };
    let previous = previous.to_str().expect("a UTF-8 path").to_owned();
    let mut random = zookeepr_testkit::seed("a_restart_of_the_released_core_loses_no_history");
    for at in 0..ROUNDS {
        round(Some(&previous), &mut random, &format!("round {at}"));
    }
}

/// AC-PERSIST-38: alpha 7 lost which of the mouse's formats a program set last. Of the two btop sets the next core takes
/// the right one, so the mouse works on in a program that runs across the update.
#[test]
fn the_mouse_works_on_across_a_restart_of_the_released_core() {
    let Some(previous) = std::env::var_os("ZOOKEEPR_PREVIOUS_BIN") else {
        return zookeepr_testkit::skip_without("previous-release", "ZOOKEEPR_PREVIOUS_BIN names no released zookeepr");
    };
    let inst = Instance::builder().build();
    let mut command = inst.command(previous.to_str().expect("a UTF-8 path"));
    command.args(["terminal", "list"]).stdout(Stdio::null());
    assert!(command.status().expect("the released build runs").success());
    let mut daemon = inst.daemon();
    let mut app = TestApp::connect(&inst);
    let modes = "printf '\\033[?1049h\\033[?1002h\\033[?1015h\\033[?1006hready'; exec cat";
    let t = app.terminal(&["sh", "-c", modes], None);
    wait_for("the program", PATIENCE, || {
        app.read(&t, 100)["text"].as_str()?.contains("ready").then_some(())
    });
    app.ok("core.restart", json!({"if_idle": false}));
    daemon.wait_exit(PATIENCE);
    drop(app);
    inst.start_daemon_direct();
    let mut app = TestApp::connect(&inst);
    let stream = app.attach(&t, 80, 24, true);
    app.until_painted(stream);
    let paint = app.mirror(stream).vt().repaint(0).expect("a repaint").expect("at rest");
    let paint = String::from_utf8_lossy(&paint.bytes).into_owned();
    assert!(paint.contains("ready") && paint.contains("\x1b[?1002h"), "{paint:?}");
    assert!(paint.rfind("\x1b[?1006h") > paint.rfind("\x1b[?1015h"), "{paint:?}");
}
