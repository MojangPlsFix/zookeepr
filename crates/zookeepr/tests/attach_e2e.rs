//! The VT side of attach over the daemon's socket with real PTYs (M1.T9): continuation tracking in the daemon's
//! VT from its first byte (a code point split across an attach), an over-bound OSC deferring the paint, the
//! 10 000-line scrollback cap in the paint and the mirror, a lagging viewer's recovery paint, and the VT version
//! in the handshake. AC-VT-20 (daemon part), AC-VT-21, AC-VT-22, AC-VT-27, AC-VT-29. Also the terminal record
//! the daemon publishes: the program's (coalesced) title and its exit.
#![cfg(target_os = "linux")]

mod attach_client;

use std::time::Duration;

use attach_client::{Client, Home, daemon, eventually, printf, screen, visible};
use serde_json::json;
use zookeepr_proto::frame::{CREDIT_WINDOW, Kind, Origin, read_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::msg::{DaemonMsg, EventBody, RecordKind, decode_daemon_msg};

#[test]
fn split_utf8_across_attach() {
    // AC-VT-20: `C3`, an attach, then `BC`.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "");
    let ctrl = app.attach(&id, 80, 24, true);
    app.until_painted(ctrl);
    app.run(ctrl, &printf(b"\xc3"), 1);
    let v = app.attach(&id, 80, 24, false);
    app.until_painted(v);
    app.run(ctrl, &printf(b"\xbc"), 1);
    app.until_live(v, 1);
    let mirror = screen(app.viewer(v).mirror());
    assert!(
        mirror.text.ends_with('ü') && !mirror.text.contains('\u{FFFD}'),
        "{:?}",
        mirror.text
    );
    assert_eq!(mirror, daemon(&server, &id));
}

#[test]
fn overbound_osc_defers_paint() {
    // AC-VT-21: a 2 MiB OSC 2 title in 64 KiB pieces; a viewer attaches mid-sequence.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "");
    let ctrl = app.attach(&id, 80, 24, true);
    app.until_painted(ctrl);
    app.run(ctrl, &printf(b"title next: \x1b]2;"), 16);
    let piece = "head -c 65536 /dev/zero | tr '\\0' t\n";
    let mut viewer = None;
    for i in 0..32 {
        app.run(ctrl, piece, 65536);
        if i == 5 {
            viewer = Some(app.attach(&id, 80, 24, false));
        }
        if let Some(v) = viewer {
            app.drain_for(Duration::from_millis(5));
            assert!(
                app.viewer(v).kinds.is_empty(),
                "PAINT_BEGIN before the terminator (piece {i})"
            );
        }
    }
    let v = viewer.expect("attached");
    app.run(ctrl, &printf(b"\x1b\\done"), 6);
    app.until_painted(v);
    let mirror = screen(app.viewer(v).mirror());
    assert!(!mirror.text.contains("tt"), "{:?}", mirror.text);
    assert!(mirror.text.ends_with("title next: done"), "{:?}", mirror.text);
    assert_eq!(mirror, daemon(&server, &id));
}

#[test]
fn scrollback_line_cap_10000() {
    // AC-VT-22.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "seq 1 20000; ");
    let s = app.attach(&id, 80, 24, true);
    app.until_painted(s);
    let paint = app.viewer(s).paints[0];
    assert!(paint.history_lines <= 10_000, "{}", paint.history_lines);
    let text = screen(app.viewer(s).mirror()).text;
    assert!(
        text.contains("\n19977\n") && !text.starts_with("1\n"),
        "{}",
        &text[..40]
    );
    let rows = server
        .terminals()
        .with_vt(&id, |vt| vt.scrollback_rows().unwrap())
        .unwrap();
    assert_eq!(app.viewer(s).mirror().scrollback_rows().unwrap(), rows);
    assert_eq!(rows, paint.history_lines as usize);
}

#[test]
fn lagging_viewer_gets_recovery_paint() {
    // AC-VT-27: no CREDIT while the child writes 12 MiB.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "seq 1 500; ");
    let s = app.attach(&id, 80, 24, true);
    app.viewer_mut(s).crediting = false;
    app.until_painted(s);
    app.input(s, b"head -c 12582912 /dev/zero | tr '\\0' a; printf '\\nDONE'\n");
    eventually("the burst", || daemon(&server, &id).text.ends_with("DONE"));
    app.until("a recovery paint", |c| {
        c.viewer(s).recoveries() > 0 && c.viewer(s).live_now()
    });
    let viewer = app.viewer(s);
    let recovery = viewer.paints.iter().position(|p| p.recovery).expect("a recovery paint");
    assert_eq!(viewer.paints[recovery].history_lines, 0);
    assert!(!viewer.paints[0].recovery && viewer.paints[0].history_lines > 0);
    assert!(viewer.live <= CREDIT_WINDOW, "{} uncredited live bytes", viewer.live);
    assert_eq!(viewer.paint_ends, viewer.paints.len());
    app.viewer_mut(s).crediting = true;
    app.credit_all(s);
    app.until("the mirror to catch up", |c| {
        c.viewer(s).live_now() && Some(visible(c.viewer(s).mirror())) == server.terminals().with_vt(&id, visible)
    });
    app.until("the history", |c| {
        c.viewer(s).live_now()
            && c.viewer(s)
                .paints
                .last()
                .is_some_and(|p| !p.recovery && p.history_lines > 0)
    });
    assert_eq!(screen(app.viewer(s).mirror()), daemon(&server, &id));
    let kinds = &app.viewer(s).kinds;
    let begins = kinds.iter().filter(|k| **k == Kind::PaintBegin).count();
    assert_eq!(begins, app.viewer(s).paints.len());
}

/// AC-VT-35: the user clears a terminal. Its program runs on and is not told, everyone who shows the terminal shows the same,
/// and who comes later gets no more. On the alternate screen nothing happens, and no command can do it.
#[test]
fn a_cleared_terminal_is_clear_for_everyone_and_runs_on() {
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "");
    let ctrl = app.attach(&id, 80, 24, true);
    app.until_painted(ctrl);
    let viewer = app.attach(&id, 80, 24, false);
    app.until_painted(viewer);
    let numbers: usize = (1..=200).map(|n: u32| n.to_string().len() + 2).sum();
    app.run(ctrl, "seq 1 200; printf '> '\n", numbers + 2);
    assert!(daemon(&server, &id).text.contains("\n7\n"));

    app.ok("terminal.clear", json!({"id": id}));
    // Its bytes are live ones too.
    app.until("the cleared screen", |app| {
        screen(app.viewer(ctrl).mirror()).text == ">"
    });
    app.run(ctrl, &printf(b"runs on"), 7);
    let cleared = daemon(&server, &id);
    assert_eq!(cleared.text, "> runs on");
    for stream in [ctrl, viewer] {
        app.until("the cleared screen", |app| {
            screen(app.viewer(stream).mirror()) == cleared
        });
    }
    let late = app.attach(&id, 80, 24, false);
    app.until_painted(late);
    assert_eq!(screen(app.viewer(late).mirror()), cleared);

    app.run(ctrl, &printf(b"\x1b[?1049hfull"), 12);
    app.ok("terminal.clear", json!({"id": id}));
    assert!(screen(app.viewer(ctrl).mirror()).text.ends_with("full"));
    app.run(ctrl, &printf(b"\x1b[?1049l"), 8);
    assert_eq!(daemon(&server, &id).text, "> runs on");

    let mut cli = Client::connect(&home, "cli");
    let refused = cli.call("terminal.clear", json!({"id": id}));
    assert!(
        matches!(&refused, zookeepr_proto::msg::Reply::Err(err) if err.message.contains("only the user")),
        "{refused:?}"
    );
}

#[test]
fn title_and_exit_reach_the_terminal_record() {
    let home = Home::new();
    let server = home.serve_daemon();
    let mut app = Client::connect(&home, "app");
    app.ok("events.subscribe", json!({}));
    let id = app.shell(&home, &server, "");
    let upserted = |c: &Client, want: &dyn Fn(&serde_json::Value) -> bool| {
        c.events.iter().any(|e| {
            matches!(&e.body, EventBody::Upsert { kind: RecordKind::Terminal, value } if value["id"] == json!(id) && want(value))
        })
    };
    app.until("the coalesced title", |c| upserted(c, &|v| v["title"] == "ready"));
    assert_eq!(app.ok("terminal.list", json!({}))[0]["title"], "ready");
    let s = app.attach(&id, 80, 24, true);
    app.until_painted(s);
    app.input(s, b"exit 4\n");
    app.until("the exit", |c| {
        upserted(c, &|v| v["running"] == false && v["exit_code"] == 4)
    });
    assert_eq!(app.ok("terminal.list", json!({}))[0]["exit_code"], 4);
    app.ok("terminal.close", json!({"id":id}));
    app.until("the remove", |c| {
        c.events
            .iter()
            .any(|e| matches!(&e.body, EventBody::Remove { kind: RecordKind::Terminal, id: gone } if *gone == id.to_string()))
    });
    assert_eq!(app.ok("terminal.list", json!({})), json!([]));
}

#[test]
fn a_bare_command_is_found_on_the_terminal_path() {
    // `terminal new -- cat`: argv[0] is looked up along the terminal's PATH; a miss names the command.
    let home = Home::new();
    let server = home.serve();
    let mut cli = Client::connect(&home, "cli");
    let made = cli.ok("terminal.new", json!({"argv":["cat"],"cwd":home.work()}));
    assert_eq!(
        (made["title"].clone(), made["running"].clone()),
        (json!("cat"), json!(true))
    );
    let id = serde_json::from_value(made["id"].clone()).unwrap();
    let s = cli.attach(&id, 80, 24, true);
    cli.until_painted(s);
    cli.input(s, b"meow\n");
    eventually("cat's echo", || daemon(&server, &id).text == "meow\nmeow");
    let missing = |c: &mut Client, p| match c.call("terminal.new", p) {
        zookeepr_proto::msg::Reply::Err(err) => err,
        other => panic!("expected an error, got {other:?}"),
    };
    let err = missing(&mut cli, json!({"argv":["zk-no-such-command","x"],"cwd":home.work()}));
    assert_eq!(err.code, zookeepr_proto::error::ErrorCode::SpawnFailed);
    assert!(err.message.contains("zk-no-such-command"), "{}", err.message);
    assert!(!err.message.contains(home.work().to_str().unwrap()), "{}", err.message);
    let gone = home.work().join("gone");
    let err = missing(&mut cli, json!({"argv":["cat"],"cwd":gone}));
    assert!(
        err.message.contains("working directory") && err.message.contains("gone"),
        "{}",
        err.message
    );
    assert_eq!(cli.ok("terminal.list", json!({})).as_array().map(Vec::len), Some(1));
}

#[test]
fn welcome_reports_ghostty_1_1_0() {
    // AC-VT-29.
    let home = Home::new();
    let _server = home.serve();
    let mut sock = std::os::unix::net::UnixStream::connect(&home.layout.socket).expect("connect");
    attach_client::write_msg(&mut sock, &json!({"hello":{"proto":PROTO,"client":"app","build":"t"}}));
    let frame = read_frame(&mut sock, Origin::Daemon).expect("read").expect("frame");
    let Ok(DaemonMsg::Welcome(welcome)) = decode_daemon_msg(frame.payload()) else {
        panic!("expected a welcome");
    };
    assert_eq!(welcome.ghostty, "1.1.0");
}
