//! E2E-03 · Close, keep running, reopen: repaint, scrollback, split escape.
//!
//! `e2e_03_close_reopen_repaint` (wire level, M1): "close" is the app detaching its streams and reporting itself
//! hidden; "reopen" is a new attach at another size; the app crash is its connection's end (the bridge's stdin
//! reaching EOF, as when the app process dies).
//!
//! `e2e_03_window_tray_relaunch` (M2.X4, `AppDriver`): the same story through the real app: `window close` to the
//! tray while the held sequence is released, `tray open`, then `AppDriver::kill` and a relaunch on the same home.

use std::time::Duration;

use serde_json::json;
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::emit::{BEFORE_HOLD, split_hold_mid_csi};
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{
    BlockHandle, Hold, Instance, Mirror, PATIENCE, TestApp, eventually, procs, wait_for, zk_journey,
};
use zookeepr_vt::Color;

use super::app_steps::{connected, logged, new_shell_tab, shell_exe};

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

/// `zk-probe` (this test target's) with the default queries after printing `abc` on row 1, its report to `out`;
/// `wait` holds the queries until any input arrives.
fn probe_argv(out: &std::path::Path, wait: bool) -> Vec<&'static str> {
    let mut argv = vec![
        env!("CARGO_BIN_EXE_zk-probe").to_owned(),
        "--out".to_owned(),
        out.to_str().expect("UTF-8").to_owned(),
        "--queries".to_owned(),
        "da1,dsr,cpr,osc7501,osc10,osc11".to_owned(),
        "--print".to_owned(),
        "\\e[2J\\e[Habc".to_owned(),
    ];
    if wait {
        argv.push("--wait-input".to_owned());
    }
    argv.into_iter().map(|a| &*Box::leak(a.into_boxed_str())).collect()
}

/// The probe exited 0 and its report ends `result=PASS` (one valid reply per query); returns the colour replies
/// (OSC 10, OSC 11) as hex.
fn assert_probe_passed(out: &std::path::Path) -> (String, String) {
    wait_for("the probe's report", PATIENCE, || {
        std::fs::read_to_string(out)
            .ok()
            .filter(|t| t.lines().last() == Some("result=PASS"))
            .map(|_| ())
            .or_else(|| {
                let text = std::fs::read_to_string(out).unwrap_or_default();
                assert!(!text.contains("result=FAIL"), "zk-probe failed:\n{text}");
                None
            })
    });
    let text = std::fs::read_to_string(out).expect("the probe's report");
    let reply = |name: &str| {
        text.lines()
            .find(|l| zookeepr_testkit::probe::field(l, "query") == Some(name))
            .and_then(|l| zookeepr_testkit::probe::field(l, "reply"))
            .unwrap_or_else(|| panic!("no {name} reply in\n{text}"))
            .to_owned()
    };
    (reply("osc10"), reply("osc11"))
}

/// The app's screen shows the released tail as its own `Hello` line and no orphaned fragment of it.
fn assert_screen_hello(state: &serde_json::Value) {
    let lines: Vec<&str> = state["screen"]
        .as_array()
        .expect("a screen")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(lines.contains(&"Hello"), "no `Hello` line: {lines:?}");
    for fragment in ["mHello", "31m", "[3", "\u{fffd}"] {
        assert!(
            lines.iter().all(|l| !l.contains(fragment)),
            "orphaned {fragment:?} on the screen: {lines:?}"
        );
    }
}

zk_journey! {
    id = "E2E-03", milestone = "M2", platforms = "linux,windows,wsl", tier = "fast",
    fn e2e_03_window_tray_relaunch(j) {
        let inst = j.instance(|b| b);
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        let add_folder = |name: &str| {
            let folder = inst.path(&format!("src/{name}"));
            std::fs::create_dir_all(&folder).expect("project dir");
            inst.cli().args(["project", "add", "--folder", folder.to_str().expect("UTF-8")]).run().assert_ok();
        };
        add_folder("proj");
        app.wait(json!({"path": "$.selected_worktree", "ne": null}));
        let tab = new_shell_tab(&mut app);
        let hold = Hold::new(&inst);
        let emit = shell_exe(&inst, "zk-emit");
        app.type_text(&format!("{emit} --lines 3000\n"));
        app.wait(json!({"path": "$.screen", "contains": "3000"}));
        app.type_text(&format!("{emit} --split-corpus --hold-at {} --release {}\n", split_hold_mid_csi(), hold.arg()));
        app.wait(json!({"path": "$.screen", "contains": BEFORE_HOLD}));
        let bridges = app.bridges();
        let mut cli = TestApp::connect_as(&inst, "cli");

        j.step(
            "window close: the window goes, the process and its connection stay and still get events",
            &["AC-TRAY-01", "AC-CORE-01"],
            || {
                app.window_close();
                let state = app.wait(json!({"path": "$.window_open", "eq": false}));
                assert_eq!(state["window"], serde_json::Value::Null, "{state:#}");
                assert_eq!(state["ids"], json!([]), "nothing is drawn: {state:#}");
                assert_eq!(state["tray"]["icon"], true, "{state:#}");
                assert_eq!(logged(&state, &json!({"window": "close"})), 1, "{state:#}");
                assert!(app.wait_exit(Duration::ZERO).is_none(), "the app keeps running");
                assert_eq!(app.bridges(), bridges, "the same bridge, no reconnect");
                // The core's events still reach the windowless app.
                add_folder("while-closed");
                app.wait(json!({"path": "$.projects", "len": 2}));
                // The terminal keeps running with no window: the held sequence is released and parsed.
                hold.release();
                wait_for("the released tail parsed by the core", PATIENCE, || {
                    let read = cli.read(&tab, 5);
                    read["text"].as_str().is_some_and(|t| t.lines().any(|l| l == "Hello")).then_some(())
                });
            },
        );

        let colours = j.step(
            "window closed: zk-probe gets exactly one DA1, DSR, CPR, OSC 7501 and colour reply each",
            &["AC-VT-12", "AC-VT-14"],
            || {
                let out = inst.path("test/probe-closed.txt");
                cli.terminal(&probe_argv(&out, false), None);
                assert_probe_passed(&out)
            },
        );

        j.step(
            "tray open: the window comes back on the same tab, repainted, with red Hello and no fragment",
            &["AC-TRAY-03", "AC-PROTO-16", "AC-PROTO-18", "AC-VT-20"],
            || {
                app.tray("open");
                let state = app.wait(json!({"path": "$.window_open", "eq": true}));
                assert_eq!(state["active_tab"], tab.as_str(), "the previous selection: {state:#}");
                assert_eq!(logged(&state, &json!({"tray": "open"})), 1, "{state:#}");
                let state = app.wait(json!({"path": "$.screen", "contains": "Hello"}));
                assert_screen_hello(&state);
                assert_eq!(app.bridges(), bridges, "the same bridge, no reconnect");
            },
        );

        j.step(
            "window open: with the app's mirror attached the probe still gets one reply each; titles coalesce; \
             the LRU-hidden tab parses but does not paint, frees its render state after 10 s hidden and comes \
             back intact",
            &["AC-VT-13", "AC-VT-17", "AC-TERM-09", "AC-PERF-12"],
            || {
                let hidden = |state: &serde_json::Value| {
                    state["tabs"]
                        .as_array()
                        .and_then(|tabs| tabs.iter().find(|t| t["id"] == tab.as_str()))
                        .cloned()
                        .unwrap_or_else(|| panic!("no tab {tab}: {state:#}"))
                };
                // Output for `tab` that waits for a release, which comes once the probe tab hides it.
                let lru_hold = Hold::new(&inst);
                app.type_text(&format!("{emit} --text 'zk-lru-out\\n' --hold-at 0 --release {}\n", lru_hold.arg()));
                let out = inst.path("test/probe-open.txt");
                let probe = cli.terminal(&probe_argv(&out, true), Some(&inst.path("src/proj")));
                app.wait(json!({"path": "$.tabs", "len": 2}));
                app.click(&format!("tabs.tab:{probe}"));
                app.wait(json!({"path": "$.active_tab", "eq": probe}));
                let state = app.wait(json!({"path": "$.screen", "contains": "zk-probe-ready"}));

                // AC-TERM-09: the hidden tab's mirror parses the released output; its paint count does not move.
                let before = hidden(&state)["paints"]
                    .as_u64()
                    .unwrap_or_else(|| panic!("the hidden tab keeps its mirror (LRU-attached): {state:#}"));
                lru_hold.release();
                let state = wait_for("the hidden tab's mirror to parse its output", PATIENCE, || {
                    let state = app.query();
                    let parsed = hidden(&state)["screen"]
                        .as_array()
                        .is_some_and(|lines| lines.contains(&json!("zk-lru-out")));
                    parsed.then_some(state)
                });
                assert_eq!(hidden(&state)["paints"], json!(before), "a hidden tab issues no paint calls: {state:#}");

                // AC-PERF-12: hidden for more than 10 s, the tab frees its render state; it stays attached and its
                // mirror keeps what it parsed.
                app.advance(Duration::from_secs(11));
                let state = app.query();
                assert_eq!(hidden(&state)["render"], false, "hidden 11 s, the render state is freed: {state:#}");
                assert_eq!(hidden(&state)["paints"], json!(before), "{state:#}");
                assert!(
                    hidden(&state)["screen"]
                        .as_array()
                        .is_some_and(|lines| lines.contains(&json!("zk-lru-out"))),
                    "the mirror keeps its screen: {state:#}"
                );
                assert!(
                    state["facts"]["envs"][0]["attached"]
                        .as_array()
                        .is_some_and(|ids| ids.contains(&json!(tab))),
                    "the tab stays attached (D8): {state:#}"
                );

                // The probe reads this key and exits: its tab closes and `tab` is shown again.
                app.type_text("x");
                assert_eq!(assert_probe_passed(&out), colours, "the same display facts, window open or closed");

                // 100 OSC 2 titles in one burst: the final title reaches the tab, through at most 4 title upserts.
                let mut events = TestApp::connect_as(&inst, "cli");
                events.subscribe();
                let titles: String = (1..=100).map(|n| format!("\\e]2;zk-t{n}\\x07")).collect();
                let raw_len: usize = (1..=100).map(|n| 4 + format!("zk-t{n}").len() + 1).sum::<usize>() + 10;
                let title_hold = Hold::new(&inst);
                let emit = inst.helper("zk-emit");
                let text = format!("{titles}zk-titled\\n");
                let at = raw_len.to_string();
                let hold_arg = title_hold.arg();
                let argv = [emit.to_str().expect("UTF-8"), "--text", &text, "--hold-at", &at, "--release", &hold_arg];
                let titled = events.terminal(&argv, None);
                eventually("the final title", PATIENCE, || {
                    events.drain_for(Duration::from_millis(20));
                    events.ok("terminal.list", json!({})).to_string().contains("\"zk-t100\"")
                });
                events.drain_for(Duration::from_millis(50));
                let upserts = events
                    .events
                    .iter()
                    .filter(|e| matches!(&e.body, zookeepr_proto::msg::EventBody::Upsert { value, .. }
                        if value["title"].as_str().is_some_and(|t| t.starts_with("zk-t"))))
                    .count();
                assert!((1..=4).contains(&upserts), "{upserts} title upserts for 100 changes");
                drop(title_hold);
                let _ = titled;
                app.click(&format!("tabs.tab:{tab}"));
                app.wait(json!({"path": "$.active_tab", "eq": tab}));
                // Shown again, the tab paints, with the output it parsed while hidden.
                let shown = app.wait(json!({"path": "$.screen", "contains": "zk-lru-out"}));
                let after = hidden(&shown)["paints"].as_u64().unwrap_or(0);
                assert!(after > before, "shown, the tab paints again ({before} → {after}): {shown:#}");
                // AC-PERF-12: with a fresh render state, its screen and the scrollback above it are the core's.
                assert_eq!(hidden(&shown)["render"], true, "shown, the tab renders again: {shown:#}");
                let core = cli.read(&tab, 200);
                let mut lines: Vec<String> = core["text"]
                    .as_str()
                    .expect("text")
                    .lines()
                    .map(|l| l.trim_end().to_owned())
                    .collect();
                while lines.last().is_some_and(String::is_empty) {
                    lines.pop();
                }
                assert_eq!(shown["screen"], json!(lines), "screen and scrollback come back intact: {shown:#}");
            },
        );

        let (_, bridge) = bridges.first().cloned().expect("a bridge");
        let bridge_start = procs::start_time(bridge).expect("the bridge runs");
        j.step(
            "app crash: the bridge exits within 1 s, the core no longer counts an app, colours stay answered",
            &["AC-PROTO-35", "AC-PROTO-37", "AC-PROTO-42"],
            || {
                assert_eq!(inst.daemon().core_status()["app_attached"], true);
                app.kill();
                eventually("the bridge exits", ONE_SECOND, || !procs::alive(bridge, bridge_start));
                eventually("app_attached false", ONE_SECOND, || {
                    inst.daemon().core_status()["app_attached"] == false
                });
                // With no app, a colour query is still answered from the cached display facts.
                let out = inst.path("test/probe-no-app.txt");
                cli.terminal(&probe_argv(&out, false), None);
                assert_eq!(assert_probe_passed(&out), colours, "the cached display facts after the app's crash");
            },
        );

        j.step(
            "relaunch: the new app is primary, reconnects and repaints the same tab",
            &["AC-CORE-39", "AC-PROTO-16", "AC-PROTO-17"],
            || {
                let core = inst.daemon();
                app.relaunch();
                connected(&mut app);
                assert_eq!(inst.daemon().pid, core.pid, "the same core");
                let state = app.wait(json!({"path": "$.tabs[0].id", "eq": tab}));
                assert_eq!(logged(&state, &json!({"tray": "open"})), 0, "a fresh process: {state:#}");
                app.click(&format!("tabs.tab:{tab}"));
                let state = app.wait(json!({"path": "$.screen", "contains": "Hello"}));
                assert_screen_hello(&state);
            },
        );
        drop(cli);
        drop(app);
        inst.assert_sentinels_untouched();
    }
}
