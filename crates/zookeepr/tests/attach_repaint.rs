//! Attach and ordered repaint over the daemon's socket, with real PTYs and a mirror per stream (M1.T9):
//! frame order, mirror equal to the daemon after a paint (10 000-line history, alternate screen), split
//! sequences at every byte offset of the attach boundary, the over-bound continuation, the 1 MiB credit window
//! with an uncredited paint, repeated overflow recovery, a non-reading viewer, live chunk size and the `CLOSE`
//! reasons. AC-PROTO-05, AC-PROTO-16 to AC-PROTO-22, AC-PROTO-26.
//!
//! Programs that must wait read a line from their terminal (`stty -echo`), and the test writes that line as
//! input on an attach stream; a control stream counts the live bytes, so the test knows what the daemon parsed.
#![cfg(target_os = "linux")]

mod attach_client;

use std::ffi::OsString;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use attach_client::{Client, Home, Viewer, daemon, eventually, printf, screen, visible};
use serde_json::{Value, json};
use zookeepr::pty::{Exit, Size, Spawn};
use zookeepr::term::attach::{Key, Outlet};
use zookeepr::term::{Session, Sink, VtEvent};
use zookeepr_proto::base64;
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::frame::{CREDIT_WINDOW, CloseReason, Decoder, Kind, Origin};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{InputRejected, Reply, Scrollback};
use zookeepr_proto::picture::{PictureFormat, PictureKey, PicturePart};
use zookeepr_vt::render::RenderState;
use zookeepr_vt::{CONTINUATION_MAX_BYTES, Hooks};

#[test]
fn attach_frame_order() {
    // AC-PROTO-16.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "seq 1 100; ");
    eventually("seq output", || daemon(&server, &id).text.contains("\n100"));
    let s = app.attach(&id, 130, 48, true);
    app.until_painted(s);
    app.input(s, b"echo live\n");
    app.until_live(s, b"live\r\n".len());
    let viewer = app.viewer(s);
    let begin = viewer.paints[0];
    assert_eq!(
        (begin.paint_seq, begin.cols, begin.rows, begin.recovery),
        (1, 130, 48, false)
    );
    let end = viewer
        .kinds
        .iter()
        .position(|k| *k == Kind::PaintEnd)
        .expect("PAINT_END");
    assert_eq!(viewer.kinds[0], Kind::PaintBegin);
    assert!(viewer.kinds[1..end].iter().all(|k| *k == Kind::Data));
    assert!(
        viewer.kinds[end + 1..].iter().all(|k| *k == Kind::Data),
        "{:?}",
        viewer.kinds
    );
    assert_eq!(screen(viewer.mirror()), daemon(&server, &id));
}

#[test]
fn mirror_equals_daemon_after_paint() {
    // AC-PROTO-17: a 10 000-line history, then an alternate-screen program and its exit.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "seq 1 10500; ");
    eventually("seq output", || daemon(&server, &id).text.contains("\n10500"));
    let s = app.attach(&id, 80, 24, false);
    app.until_painted(s);
    let paint = app.viewer(s).paints[0];
    assert!(
        paint.history_lines > 9000 && paint.history_lines <= 10_000,
        "{}",
        paint.history_lines
    );
    assert_eq!(screen(app.viewer(s).mirror()), daemon(&server, &id));
    let vt_rows = server
        .terminals()
        .with_vt(&id, |vt| vt.scrollback_rows().unwrap())
        .unwrap();
    assert_eq!(app.viewer(s).mirror().scrollback_rows().unwrap(), vt_rows);

    let vim: &[u8] = b"\x1b[?1049h\x1b[2J\x1b[H\x1b[1;31mvim-like\x1b[0m\x1b[5;3H~\x1b[24;1H-- INSERT --\x1b[3;7H";
    app.run(s, &printf(vim), vim.len());
    let fresh = app.attach(&id, 80, 24, false);
    app.until_painted(fresh);
    assert!(daemon(&server, &id).alt);
    assert_eq!(screen(app.viewer(fresh).mirror()), daemon(&server, &id));
    app.run(s, &printf(b"\x1b[?1049l$ "), 10);
    app.until_live(fresh, 10);
    assert_eq!(screen(app.viewer(fresh).mirror()), daemon(&server, &id));
    assert_eq!(screen(app.viewer(s).mirror()), daemon(&server, &id));
}

/// The AC-PROTO-18 corpus (the DCS asks for no reply, so the program's input stays clean).
const CORPUS: [&[u8]; 8] = [
    b"\x1b[31mHello",
    b"\x1b]2;a title\x1b\\",
    b"\x1b]7501;report;state=working\x1b\\",
    b"\x1bP0|17/41\x1b\\",
    "é€🦒".as_bytes(),
    b"\x1b[?1049halt\x1b[?1049l",
    b"\x1b[?2004h",
    b"\xc3\xbc",
];

#[test]
fn split_sequences_never_orphaned() {
    // AC-PROTO-18: two writes split at every byte offset, an attach between them.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "");
    let ctrl = app.attach(&id, 40, 6, true);
    app.until_painted(ctrl);
    for entry in CORPUS {
        for k in 0..=entry.len() {
            let what = format!("{:?} split at {k}", String::from_utf8_lossy(entry));
            app.run(ctrl, &printf(&entry[..k]), k);
            let v = app.attach(&id, 40, 6, false);
            app.until_painted(v);
            app.run(ctrl, &printf(&entry[k..]), entry.len() - k);
            app.until_live(v, entry.len() - k);
            let mirror = screen(app.viewer(v).mirror());
            assert_eq!(mirror, daemon(&server, &id), "{what}");
            for fragment in ["mHello", "31m", "\u{FFFD}", ";a title", "|17"] {
                assert!(
                    !mirror.text.contains(fragment),
                    "{what}: {fragment:?} in {:?}",
                    mirror.text
                );
            }
            app.detach(v);
            app.run(ctrl, &printf(b"\x1bc"), 2);
        }
    }
}

#[test]
fn over_bound_continuation_waits_for_boundary() {
    // AC-PROTO-19.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "");
    let ctrl = app.attach(&id, 40, 6, true);
    app.until_painted(ctrl);
    app.run(ctrl, &printf(b"before\x1b]2;"), 10);
    let payload = CONTINUATION_MAX_BYTES + 4096;
    app.run(ctrl, &format!("head -c {payload} /dev/zero | tr '\\0' x\n"), payload);
    let v = app.attach(&id, 40, 6, false);
    app.drain_for(Duration::from_millis(50));
    assert!(
        app.viewer(v).kinds.is_empty(),
        "no PAINT_BEGIN while the OSC is unterminated"
    );
    app.run(ctrl, "printf xx\n", 2);
    assert!(app.viewer(v).kinds.is_empty());
    app.run(ctrl, &printf(b"\x1b\\after"), 7);
    app.until_painted(v);
    let mirror = screen(app.viewer(v).mirror());
    assert_eq!(mirror, daemon(&server, &id));
    assert!(
        !mirror.text.contains('x') && mirror.text.ends_with("beforeafter"),
        "{:?}",
        mirror.text
    );
}

/// A line of 60 cells, each in its own colour, as a shell word.
const COLOURFUL: &str = "line=$(i=0; while [ $i -lt 60 ]; do printf '\\033[3%dm#' $((i % 8)); i=$((i + 1)); done)";

#[test]
fn credit_window_1mib_paint_uncredited() {
    // AC-PROTO-20.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let prefix = format!("{COLOURFUL}; yes \"$line\" | head -n 9000; echo HISTORY; ");
    let id = app.shell(&home, &server, &prefix);
    let s = app.attach(&id, 80, 24, true);
    app.viewer_mut(s).crediting = false;
    app.until_painted(s);
    assert!(
        app.viewer(s).paint_bytes > CREDIT_WINDOW,
        "{}",
        app.viewer(s).paint_bytes
    );
    app.input(s, b"head -c 9000000 /dev/zero | tr '\\0' a; echo; echo DONE\n");
    eventually("the burst", || daemon(&server, &id).text.ends_with("DONE"));
    app.until("a recovery paint", |c| {
        c.viewer(s).recoveries() > 0 && c.viewer(s).live_now()
    });
    let viewer = app.viewer(s);
    assert!(viewer.live <= CREDIT_WINDOW, "{} live bytes uncredited", viewer.live);
    assert_eq!(viewer.peak_uncredited, viewer.live);
    assert_eq!(
        viewer.paint_ends,
        viewer.paints.len(),
        "every paint completes without a credit"
    );
    app.viewer_mut(s).crediting = true;
    app.credit_all(s);
    app.until("the final screen", |c| {
        c.viewer(s).live_now() && Some(visible(c.viewer(s).mirror())) == server.terminals().with_vt(&id, visible)
    });
}

#[test]
fn repeated_overflow_recovers_exactly() {
    // AC-PROTO-21: 20 overflow cycles; each burst cuts its pattern of escapes and 2/3/4-byte UTF-8 anywhere.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "");
    let s = app.attach(&id, 60, 12, true);
    app.until_painted(s);
    let pattern = "pattern=$(printf '\\033[31m€🦒é\\033[0m\\033[3')";
    app.run(s, &format!("{pattern}\n"), 0);
    for cycle in 1..=20 {
        app.viewer_mut(s).crediting = false;
        let paints = app.viewer(s).paints.len();
        let cut = 6_000_000 + cycle * 7;
        // CAN ends whatever sequence the cut left open, so the sentinel prints as text.
        let burst = format!("yes \"$pattern\" | head -c {cut}; printf '\\030\\033[0m\\nEND{cycle}'\n");
        app.input(s, burst.as_bytes());
        let end = format!("END{cycle}");
        eventually("the burst", || daemon(&server, &id).text.ends_with(&end));
        app.until(&format!("cycle {cycle}: a recovery paint"), |c| {
            c.viewer(s).paints.len() > paints && c.viewer(s).live_now()
        });
        let viewer = app.viewer(s);
        assert!(
            viewer.paints[paints..]
                .iter()
                .all(|p| p.recovery && p.history_lines == 0)
        );
        assert!(
            viewer.uncredited <= CREDIT_WINDOW,
            "cycle {cycle}: {}",
            viewer.uncredited
        );
        app.viewer_mut(s).crediting = true;
        app.credit_all(s);
        app.until("the mirror to catch up, with its history", |c| {
            let whole = c.viewer(s).paints.last().is_some_and(|p| !p.recovery);
            whole
                && c.viewer(s).live_now()
                && Some(visible(c.viewer(s).mirror())) == server.terminals().with_vt(&id, visible)
        });
    }
}

#[test]
fn pty_reader_never_blocked_by_viewer() {
    // AC-PROTO-22: a viewer that never reads its socket nor credits.
    let home = Home::new();
    let server = home.serve();
    let mut ctl = Client::connect(&home, "cli");
    let gate = home.work().join("gate");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &gate,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .expect("fifo");
    let id = ctl.terminal(
        &home,
        "cat gate >/dev/null; head -c 104857600 /dev/zero | tr '\\0' a; echo END",
    );
    let mut stuck = home.raw("app");
    attach_client::write_msg(
        &mut stuck,
        &json!({"id":1,"m":"terminal.attach","p":{"id":id,"cols":80,"rows":24,"owner":true}}),
    );
    let started = Instant::now();
    drop(
        std::fs::OpenOptions::new()
            .write(true)
            .open(&gate)
            .expect("open the gate"),
    );
    eventually("the program's exit", || {
        ctl.ok("terminal.list", json!({}))[0]["running"] == json!(false)
    });
    assert!(started.elapsed() < Duration::from_secs(30), "{:?}", started.elapsed());
    let read = ctl.ok("terminal.read", json!({"id":id,"lines":5}));
    assert!(read["text"].as_str().is_some_and(|t| t.contains("END")), "{read}");
    drop(stuck);
    drop(server);
}

#[test]
fn live_chunks_le_64k() {
    // AC-PROTO-05: the viewer asserts every live DATA payload is at most 64 KiB. 10 MB come in bursts the core keeps
    // whole for a viewer that stands still, which this one does until each is over: a whole window goes out at once.
    const BURST: usize = 2_500_000;
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "");
    let s = app.attach(&id, 80, 24, true);
    app.until_painted(s);
    for n in 1..=4 {
        let before = app.viewer(s).live;
        let end = format!("END{n}");
        app.viewer_mut(s).crediting = false;
        let fill = BURST - end.len();
        app.input(
            s,
            format!("head -c {fill} /dev/zero | tr '\\0' a; printf {end}\n").as_bytes(),
        );
        eventually("the burst", || daemon(&server, &id).text.ends_with(&end));
        app.until_live(s, before + CREDIT_WINDOW);
        app.viewer_mut(s).crediting = true;
        app.credit_all(s);
        app.until_live(s, before + BURST);
    }
}

/// The display of an app whose cells are `cell` pixels.
fn display(cell: [u16; 2]) -> Value {
    json!({"fg":"#ffffff","bg":"#000000","cursor":"#ffffff","cell":cell,"grid":[80,24]})
}

/// The pictures a viewer shows: their keys and cells.
fn pictures(c: &mut Client, s: u32) -> Vec<(PictureKey, [i32; 4])> {
    let mirror = c.viewer_mut(s).mirror.as_mut().expect("painted");
    let mut render = RenderState::new().expect("a render state");
    let frame = render.render(mirror, Instant::now()).expect("a frame");
    frame
        .pictures
        .iter()
        .map(|picture| (picture.key, picture.cells))
        .collect()
}

#[test]
fn a_picture_of_5_mb_passes_a_viewer_by() {
    // AC-PROTO-49: 7.5 MB of commands are a stamp to a viewer; its app asks for the picture part by part.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    app.ok("display.set", display([10, 20]));
    let id = app.shell(&home, &server, "");
    let s = app.attach(&id, 80, 24, true);
    app.until_painted(s);
    let pixels: Vec<u8> = (0..1250u32 * 1100 * 4).map(|n| (n * 7 / 5) as u8).collect();
    let mut command = b"\x1b[3;5H".to_vec();
    for (n, part) in pixels.chunks(3072).enumerate() {
        let keys = if n == 0 {
            "a=T,s=1250,v=1100,c=40,r=10,i=1,q=2,"
        } else {
            ""
        };
        command.extend(format!("\x1b_G{keys}m=1;{}\x1b\\", base64::encode(part)).as_bytes());
    }
    command.extend(b"\x1b_Gm=0;\x1b\\after");
    std::fs::write(home.work().join("picture"), &command).expect("the picture");
    app.input(s, b"cat picture\n");
    eventually("the picture", || daemon(&server, &id).text.contains("after"));
    app.until("the picture", |c| screen(c.viewer(s).mirror()).text.contains("after"));
    assert_eq!(app.viewer(s).paints.len(), 1, "no repaint took its place");
    let shown = pictures(&mut app, s);
    let [(key, [4, 2, 40, 10])] = shown[..] else {
        panic!("{shown:?}")
    };

    let mut got = Vec::new();
    loop {
        let part = app.ok("terminal.picture", json!({"id":id,"key":key,"from":got.len()}));
        let part: PicturePart = serde_json::from_value(part).expect("a part");
        assert_eq!(
            (part.format, part.width, part.height),
            (PictureFormat::Rgba, 1250, 1100)
        );
        got.extend(base64::decode(&part.data).expect("base64"));
        if got.len() == part.size as usize {
            break;
        }
    }
    assert!(got == pixels, "not the picture that was sent");
    let missing = app.call("terminal.picture", json!({"id":id,"key":"0".repeat(32),"from":0}));
    assert!(
        matches!(&missing, Reply::Err(err) if err.code == ErrorCode::NotAvailable),
        "{missing:?}"
    );

    // Another viewer, and one of the alternate screen that then goes.
    let late = app.attach(&id, 80, 24, false);
    app.until_painted(late);
    assert_eq!(pictures(&mut app, late), shown);
    app.input(s, printf(b"\x1b[?1049hfull").as_bytes());
    app.until("the alternate screen", |c| {
        screen(c.viewer(s).mirror()).text.contains("full")
    });
    assert_eq!(pictures(&mut app, s), []);
    let other = app.attach(&id, 80, 24, false);
    app.until_painted(other);
    assert_eq!(pictures(&mut app, other), []);
    app.input(s, printf(b"\x1b[?1049lback").as_bytes());
    for viewer in [s, other] {
        app.until("the main screen", |c| {
            screen(c.viewer(viewer).mirror()).text.contains("back")
        });
        assert_eq!(pictures(&mut app, viewer), shown);
    }
}

#[test]
fn programs_know_how_large_a_cell_is() {
    // AC-PTY-36: from the kernel and from the terminal, also after the app's cells change.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    app.ok("display.set", display([9, 18]));
    let id = app.shell(&home, &server, "echo $$ >pid; ");
    let s = app.attach(&id, 80, 24, true);
    app.until_painted(s);
    let pid = attach_client::read(&home.work().join("pid"));
    let tty = std::fs::File::open(format!("/proc/{}/fd/0", pid.trim())).expect("its terminal");
    let sizes = || {
        let size = rustix::termios::tcgetwinsize(&tty).expect("its size");
        (size.ws_col, size.ws_row, size.ws_xpixel, size.ws_ypixel)
    };
    eventually("the size", || sizes() == (80, 24, 720, 432));
    app.ok("display.set", display([18, 36]));
    assert_eq!(sizes(), (80, 24, 1440, 864));
    // The cells of a grid it does not have yet come with that grid.
    app.ok(
        "display.set",
        json!({"cell":[9,18],"fg":"#ffffff","bg":"#000000","cursor":"#ffffff","grid":[100,30]}),
    );
    assert_eq!(sizes(), (80, 24, 1440, 864));
    app.ok("display.set", display([18, 36]));
    app.resize(s, 1, 100, 30);
    eventually("the new size", || sizes() == (100, 30, 1800, 1080));
    let ask = "stty raw; printf '\\033[14t\\033[16t\\033[18t'; head -c 35 >answers; stty cooked -echo\n";
    app.input(s, ask.as_bytes());
    let answers = home.work().join("answers");
    eventually("the answers", || {
        std::fs::metadata(&answers).is_ok_and(|file| file.len() == 35)
    });
    assert_eq!(
        attach_client::read(&answers),
        "\x1b[4;1080;1800t\x1b[6;36;18t\x1b[8;30;100t"
    );
}

/// Collects the frames of one test stream; the writer's notices run when the test calls [`Frames::written`].
#[derive(Default)]
struct Frames {
    bytes: Mutex<Vec<u8>>,
    notices: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

impl Frames {
    fn written(&self) {
        let notices = std::mem::take(&mut *self.notices.lock().unwrap());
        for notice in notices {
            notice();
        }
    }
}

impl Outlet for Frames {
    fn send(&self, frames: Vec<u8>) -> bool {
        self.bytes.lock().unwrap().extend(frames);
        true
    }

    fn after_written(&self, done: Box<dyn FnOnce() + Send>) -> bool {
        self.notices.lock().unwrap().push(done);
        true
    }
}

#[derive(Default)]
struct Quiet(Mutex<Option<Exit>>);

impl Sink for Quiet {
    fn input_rejected(&self, _rejected: InputRejected) {}
    fn exited(&self, _terminal: &TerminalId, exit: Exit) {
        *self.0.lock().unwrap() = Some(exit);
    }
    fn event(&self, _terminal: &TerminalId, _event: VtEvent) {}
    fn flush_at(&self, _terminal: &TerminalId, _at: Instant) {}
}

#[test]
fn close_reasons() {
    // AC-PROTO-26.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");

    let exits = app.terminal(&home, "stty -echo; read x; exit 3");
    let s = app.attach(&exits, 80, 24, true);
    app.until_painted(s);
    app.input(s, b"\n");
    app.until("CLOSE exited", |c| c.viewer(s).closed.is_some());
    assert_eq!(app.viewer(s).closed, Some(Some(CloseReason::Exited { code: 3 })));

    let killed = app.terminal(&home, "exec cat");
    let s = app.attach(&killed, 80, 24, true);
    app.until_painted(s);
    app.ok("terminal.kill", json!({"id":killed}));
    app.until("CLOSE killed", |c| c.viewer(s).closed.is_some());
    assert_eq!(app.viewer(s).closed, Some(Some(CloseReason::Killed)));
    assert_eq!(app.ok("terminal.list", json!({}))[1]["running"], json!(false));

    let shared = app.shell(&home, &server, "");
    let stale = app.attach(&shared, 80, 24, true);
    app.until_painted(stale);
    let mut second = Client::connect(&home, "app");
    let fresh = second.attach(&shared, 80, 24, true);
    second.until_painted(fresh);
    app.until("CLOSE superseded", |c| c.viewer(stale).closed.is_some());
    assert_eq!(app.viewer(stale).closed, Some(Some(CloseReason::Superseded)));

    // After the app's CLOSE the daemon sends nothing more on that stream.
    let gone = app.attach(&shared, 80, 24, false);
    app.until_painted(gone);
    app.detach(gone);
    // The daemon reads one connection's frames in order: its reply means it has read the CLOSE, which the other
    // connection's input could otherwise overtake.
    app.ok("terminal.list", json!({}));
    second.input(fresh, b"echo after\n");
    second.until_live(fresh, b"after\r\n".len());
    app.ok("terminal.list", json!({}));
    assert!(app.stray.iter().all(|(stream, _)| *stream != gone), "{:?}", app.stray);

    // `terminal.close` removes the tab: its streams get `killed` at once.
    let closing = second.attach(&exits, 80, 24, false);
    second.until("the exited terminal's paint and CLOSE", |c| {
        c.viewer(closing).closed.is_some()
    });
    let s = second.attach(&shared, 80, 24, false);
    second.until_painted(s);
    second.ok("terminal.close", json!({"id":shared}));
    second.until("CLOSE after terminal.close", |c| c.viewer(s).closed.is_some());
    assert_eq!(second.viewer(s).closed, Some(Some(CloseReason::Killed)));
    assert_eq!(second.viewer(fresh).closed, Some(Some(CloseReason::Killed)));
    drop(server);

    // A reader panic ends only that terminal, with `lost` (the fault comes from a hook the test installs).
    let spec = Spawn {
        argv: [
            "sh",
            "-c",
            "stty -echo; read x; printf '\\033]7577;boom\\007'; exec cat",
        ]
        .iter()
        .map(OsString::from)
        .collect(),
        cwd: home.work(),
        env: std::env::vars_os().collect(),
        size: Size::new(80, 24),
    };
    let hooks = Hooks::new().on_unknown_osc(|_: zookeepr_vt::UnknownOsc<'_>| panic!("injected reader fault"));
    let sink = Arc::new(Quiet::default());
    let session = Session::spawn(
        TerminalId::from_u32(7),
        &spec,
        Scrollback::default(),
        hooks,
        sink.clone(),
    )
    .expect("spawn");
    let frames = Arc::new(Frames::default());
    let key = Key { conn: 1, stream: 1 };
    session.attach(key, frames.clone(), true, Size::new(80, 24));
    frames.written();
    session.send(b"\n".to_vec()).expect("input");
    let mut viewer = Viewer::new(1);
    let mut decoder = Decoder::new(Origin::Daemon);
    eventually("CLOSE lost", || {
        decoder.feed(&std::mem::take(&mut *frames.bytes.lock().unwrap()));
        while let Some(frame) = decoder.next_frame().unwrap() {
            viewer.apply(&frame);
        }
        viewer.closed.is_some()
    });
    assert_eq!(viewer.closed, Some(Some(CloseReason::Lost)));
    // The sink hears the exit before the streams close, never after.
    assert!(sink.0.lock().unwrap().is_some());
}
