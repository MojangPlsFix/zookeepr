//! E2E-03 · Close, keep running, reopen: repaint, scrollback, split escape (wire level, M1).
//!
//! "Close" is the app detaching its streams and reporting itself hidden; "reopen" is a new attach at another size;
//! the app crash is its connection's end (the bridge's stdin reaching EOF, as when the app process dies).

use std::time::Duration;

use serde_json::json;
use zookeepr_testkit::emit::{BEFORE_HOLD, split_hold_mid_csi};
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{BlockHandle, Hold, Instance, Mirror, PATIENCE, TestApp, eventually, wait_for, zk_journey};
use zookeepr_vt::Color;

const ONE_SECOND: Duration = Duration::from_secs(1);

/// The lines `1` … `5000` appear in order and contiguously in `text`.
fn assert_numbered_history(text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let first = lines.iter().position(|l| *l == "1").expect("line 1 in the history");
    let expected: Vec<String> = (1..=5000).map(|n| n.to_string()).collect();
    assert!(
        lines.len() >= first + 5000,
        "history holds {} lines after `1`",
        lines.len() - first
    );
    assert_eq!(
        &lines[first..first + 5000],
        expected.as_slice(),
        "lines 1…5000 in order"
    );
}

/// The released tail painted as red `Hello`, and no orphaned fragment anywhere.
fn assert_red_hello(mirror: &Mirror) {
    let text = mirror.text();
    for fragment in ["mHello", "31m", "[3", "\u{fffd}"] {
        assert!(!text.contains(fragment), "orphaned {fragment:?} in the mirror");
    }
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(
        &lines[lines.len() - 2..],
        [BEFORE_HOLD, "Hello"],
        "the tail of the stream"
    );
    // The last row starting with `H` is the released `Hello`.
    let rows = mirror.screen(1).rows;
    let row = (0..u32::from(rows))
        .rev()
        .find(|&row| mirror.cell(0, row).text == "H")
        .expect("a `Hello` row on the screen");
    assert_eq!(mirror.cell(0, row).fg, Color::Palette(1), "red `Hello`");
}

/// Tab A: `zk-emit --lines 5000`, then the split corpus held mid-CSI, then `zk-test-block` (Linux `sh`, Windows
/// PowerShell 7: the "pwsh tabs" of the journey's Windows column).
fn tab_a(inst: &Instance, hold: &Hold, block: &BlockHandle) -> Vec<String> {
    let path = |name: &str| inst.helper(name).to_str().expect("UTF-8").to_owned();
    let (emit, at, block_exe) = (path("zk-emit"), split_hold_mid_csi(), path("zk-test-block"));
    #[cfg(unix)]
    {
        use zookeepr_testkit::sh_quote;
        let script = format!(
            "{emit} --lines 5000 && {emit} --split-corpus --hold-at {at} --release {hold} && exec {block_exe} {pipe}",
            emit = sh_quote(&emit),
            hold = sh_quote(&hold.arg()),
            block_exe = sh_quote(&block_exe),
            pipe = sh_quote(&block.arg()),
        );
        vec!["sh".to_owned(), "-c".to_owned(), script]
    }
    #[cfg(windows)]
    {
        use zookeepr_testkit::ps_quote;
        let script = format!(
            "& {emit} --lines 5000; if ($LASTEXITCODE) {{ exit 1 }}; \
             & {emit} --split-corpus --hold-at {at} --release {hold}; if ($LASTEXITCODE) {{ exit 1 }}; \
             & {block_exe} {pipe}",
            emit = ps_quote(&emit),
            hold = ps_quote(&hold.arg()),
            block_exe = ps_quote(&block_exe),
            pipe = ps_quote(&block.arg()),
        );
        let pwsh = zookeepr_testkit::instance::pwsh().to_str().expect("UTF-8").to_owned();
        vec![
            pwsh,
            "-NoLogo".to_owned(),
            "-NoProfile".to_owned(),
            "-Command".to_owned(),
            script,
        ]
    }
}

zk_journey! {
    id = "E2E-03", milestone = "M1", platforms = "linux,windows,wsl", tier = "fast",
    fn e2e_03_close_reopen_repaint(j) {
        let inst = j.instance(|b| b);
        let project = inst.path("src/proj");
        std::fs::create_dir_all(&project).expect("project dir");

        let mut app = TestApp::connect(&inst);
        app.subscribe();
        app.ok("project.add", json!({"path": project, "folder": true}));
        let mut hold = Hold::new(&inst);
        let block = BlockHandle::new(&inst);
        let a_argv = tab_a(&inst, &hold, &block);
        let a_argv: Vec<&str> = a_argv.iter().map(String::as_str).collect();
        let a = app.terminal(&a_argv, Some(&project));
        let b = app.shell("");
        let a_stream = app.attach(&a, 120, 32, true);
        app.until_painted(a_stream);
        app.ok("app.view", json!({"visible": true, "focused": true, "visible_terminal": a}));

        j.step("close: terminals keep running without a viewer", &["AC-CORE-01"], || {
            app.detach(a_stream);
            app.ok("app.view", json!({"visible": false, "focused": false}));
            wait_for("A's output parsed by the daemon", PATIENCE, || {
                let read = app.read(&a, 5);
                read["text"].as_str().is_some_and(|t| t.contains(BEFORE_HOLD)).then_some(())
            });
            assert!(app.ok("terminal.list", json!({})).as_array().expect("list").iter().any(|t| t["id"] == a.as_str() && t["running"] == true));
        });

        j.step("hold mid-sequence after ESC [ 3", &["AC-PROTO-18"], || {
            hold.wait_reached();
            let text = app.read(&a, 3)["text"].as_str().expect("text").to_owned();
            assert!(!text.contains("Hello\n") || text.trim_end().ends_with(BEFORE_HOLD), "nothing after the hold: {text:?}");
        });

        let reopened = j.step(
            "reopen at another size: ordered paint, history, mirror equals the daemon, owner-only resize",
            &["AC-PROTO-16", "AC-PROTO-17", "AC-CORE-01", "AC-VT-22", "AC-PROTO-27"],
            || {
                let s = app.attach(&a, 100, 30, true);
                app.until_painted(s);
                let mirror = app.mirror(s);
                let begin = mirror.paints[0];
                assert_eq!((begin.paint_seq, begin.cols, begin.rows, begin.recovery), (1, 100, 30, false));
                assert!(begin.history_lines >= 5000 - 30, "history_lines {}", begin.history_lines);
                assert_eq!(mirror.kinds.first(), Some(&zookeepr_proto::frame::Kind::PaintBegin));
                assert_eq!(mirror.kinds.last(), Some(&zookeepr_proto::frame::Kind::PaintEnd));
                assert_numbered_history(&mirror.text());
                let read = app.read(&a, 2000);
                app.mirror(s).assert_matches(&read);

                app.resize(s, 1, 110, 28);
                app.until("SIZE_APPLIED", |a| !a.mirror(s).sizes.is_empty());
                let applied = app.mirror(s).sizes[0];
                assert_eq!((applied.seq, applied.cols, applied.rows), (1, 110, 28));
                let read = app.read(&a, 2000);
                assert_eq!((read["cols"].as_u64(), read["rows"].as_u64()), (Some(110), Some(28)));
                app.mirror(s).assert_matches(&read);

                // A viewer that is not the owner cannot resize; the read after it orders the check.
                let before = app.read(&b, 1);
                let viewer = app.attach(&b, 80, 20, false);
                app.until_painted(viewer);
                app.resize(viewer, 1, 70, 15);
                let after = app.read(&b, 1);
                assert_eq!((after["cols"].clone(), after["rows"].clone()), (before["cols"].clone(), before["rows"].clone()));
                app.drain_for(Duration::from_millis(20));
                assert!(app.mirror(viewer).sizes.is_empty(), "SIZE_APPLIED on a non-owner stream");
                app.detach(viewer);
                s
            },
        );

        j.step("release the held sequence: red Hello, never a fragment", &["AC-PROTO-18", "AC-VT-20"], || {
            hold.release();
            app.until("the released tail", |a| a.mirror(reopened).text().lines().any(|l| l == "Hello") && a.mirror(reopened).text().trim_end().ends_with("Hello"));
            assert_red_hello(app.mirror(reopened));
            let read = app.read(&a, 2000);
            app.mirror(reopened).assert_matches(&read);
        });

        let app_attached = |inst: &zookeepr_testkit::Instance| inst.daemon().core_status()["app_attached"].clone();
        j.step("app crash: the bridge exits, the client count drops, app.view is cleared", &["AC-PROTO-35", "AC-PROTO-37"], || {
            assert_eq!(app_attached(&inst), true);
            let mut status = RawConn::connect_as(inst.socket(), "cli").expect("status connection");
            let ok = |r| match r {
                zookeepr_proto::msg::Reply::Ok(v) => v,
                other => panic!("status: {other:?}"),
            };
            let before = ok(status.call("status", json!({})).expect("status"));
            assert_eq!(before["app"]["focused"], false, "{before}");
            let bridge = std::mem::replace(&mut app, TestApp::connect_as(&inst, "cli"));
            assert_eq!(bridge.close(ONE_SECOND), Some(0), "the bridge exits 0 on stdin EOF");
            eventually("app_attached false", ONE_SECOND, || app_attached(&inst) == false);
            let after = ok(status.call("status", json!({})).expect("status"));
            assert!(after.get("app").is_none(), "status still has an app: {after}");
        });

        j.step("relaunch: the repaint and the released tail are the same", &["AC-PROTO-16", "AC-PROTO-17", "AC-PROTO-18"], || {
            let mut relaunched = TestApp::connect(&inst);
            relaunched.subscribe();
            let s = relaunched.attach(&a, 90, 25, true);
            relaunched.until_painted(s);
            assert_numbered_history(&relaunched.mirror(s).text());
            assert_red_hello(relaunched.mirror(s));
            let read = relaunched.read(&a, 2000);
            relaunched.mirror(s).assert_matches(&read);
        });
        drop(block);
        inst.assert_sentinels_untouched();
    }
}
