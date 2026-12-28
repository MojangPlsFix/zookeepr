//! Every hook fires with the right payload (AC-VT-03, AC-VT-15, AC-VT-16, AC-VT-19; OSC 52 per D44).

mod common;

use common::{Event, Prompt, Recorder, Status, recorded, row_text};
use std::panic::{AssertUnwindSafe, catch_unwind};
use zookeepr_vt::{Hooks, OscTerminator, PromptKind, StatusKind, StatusState, Terminal, UNKNOWN_OSC_MAX_PAYLOAD};

const REPORT: &[u8] = include_bytes!("fixtures/osc7501_report.bin");
const PROBE_REPLY: &[u8] = include_bytes!("fixtures/osc7501_probe_reply.bin");

fn blocked_terraform() -> Event {
    Event::Status(Status {
        state: StatusState::Blocked,
        kind: Some(StatusKind::Permission),
        progress: None,
        id: String::new(),
        app: "terraform".into(),
        title: String::new(),
        message: "Apply?".into(),
    })
}

#[test]
fn osc7501_callback_and_probe_reply() {
    let (mut t, rec) = recorded();
    // One complete report (ST-terminated fixture): exactly one program-status callback and no PTY bytes.
    t.write(REPORT);
    assert_eq!(rec.take(), vec![blocked_terraform()]);

    // The probe: exactly one WRITE_PTY reply equal to the fixture, and no program-status callback.
    t.write(b"\x1b]7501;?\x1b\\");
    assert_eq!(rec.take(), vec![Event::Pty(PROBE_REPLY.to_vec())]);

    // The reply's terminator follows the query's.
    t.write(b"\x1b]7501;?\x07");
    let mut bel = PROBE_REPLY[..PROBE_REPLY.len() - 2].to_vec();
    bel.push(0x07);
    assert_eq!(rec.take(), vec![Event::Pty(bel)]);

    // A truncated report ended by ST fires nothing; the next printable text renders normally.
    let (mut t, rec) = recorded();
    t.write(b"\x1b]7501;state=bl\x1b\\ok");
    assert_eq!(rec.take(), vec![]);
    assert_eq!(row_text(&t, 0), "ok");
}

#[test]
fn osc7501_report_split_across_writes_fires_once() {
    let (mut t, rec) = recorded();
    for chunk in REPORT.chunks(7) {
        t.write(chunk);
    }
    assert_eq!(rec.take(), vec![blocked_terraform()]);
}

/// AC-PTY-36 (the terminal's half): a cell's size is told once it is known, on the question and on a change.
#[test]
fn size_queries_have_the_cells_in_pixels() {
    let (mut t, rec) = recorded();
    let ask = b"\x1b[14t\x1b[16t\x1b[18t";
    t.write(ask);
    assert_eq!(rec.take(), vec![]);
    t.resize(100, 30, 9, 18).expect("a size");
    t.write(ask);
    let pty = |text: &str| Event::Pty(text.as_bytes().to_vec());
    let sizes = vec![pty("\x1b[4;540;900t"), pty("\x1b[6;18;9t"), pty("\x1b[8;30;100t")];
    assert_eq!(rec.take(), sizes);
    t.write(b"\x1b[?2048h");
    rec.take();
    t.resize(100, 30, 18, 36).expect("a size");
    assert_eq!(rec.take(), vec![pty("\x1b[48;30;100;1080;1800t")]);
}

#[test]
fn osc7501_probe_unanswered_without_program_status_hook() {
    let rec = Recorder::default();
    let r = rec.clone();
    let mut t = Terminal::new(
        80,
        24,
        Hooks::new().on_write_pty(move |b| r.push(Event::Pty(b.to_vec()))),
    )
    .unwrap();
    t.write(b"\x1b]7501;?\x1b\\");
    t.write(REPORT);
    assert_eq!(rec.take(), vec![]);
    // The same terminal still answers other queries.
    t.write(b"\x1b[5n");
    assert_eq!(rec.take(), vec![Event::Pty(b"\x1b[0n".to_vec())]);
}

#[test]
fn osc7501_working_progress_and_ris_clear() {
    let (mut t, rec) = recorded();
    // id "build", app "cargo", progress 42; title "Build" and msg "Compiling" in base64.
    t.write(b"\x1b]7501;state=working:id=build:app=cargo:progress=42:title=QnVpbGQ=:msg=Q29tcGlsaW5n\x1b\\");
    t.write(b"\x1bc");
    let clear = Status {
        state: StatusState::Clear,
        kind: None,
        progress: None,
        id: String::new(),
        app: String::new(),
        title: String::new(),
        message: String::new(),
    };
    assert_eq!(
        rec.take(),
        vec![
            Event::Status(Status {
                state: StatusState::Working,
                kind: None,
                progress: Some(42),
                id: "build".into(),
                app: "cargo".into(),
                title: "Build".into(),
                message: "Compiling".into(),
            }),
            Event::Status(clear),
            Event::Reset,
        ]
    );
}

// `/proc` hostname: the OSC 7 local-host cases run on Linux only.
#[cfg(target_os = "linux")]
fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .unwrap()
        .trim()
        .to_owned()
}

#[test]
#[cfg(target_os = "linux")]
fn osc7_9_9_1337_cwd_decoding() {
    let host = hostname();
    let (mut t, rec) = recorded();
    let cwd = |host: Option<&str>, path: &str| {
        Event::Cwd(zookeepr_vt::ReportedCwd {
            host: host.map(str::to_owned),
            path: path.to_owned(),
        })
    };
    t.write(format!("\x1b]7;file://{host}/tmp/a%20b\x1b\\").as_bytes());
    assert_eq!(rec.take(), vec![cwd(Some(&host), "/tmp/a b")]);
    t.write(format!("\x1b]7;file://{host}/tmp/zk-%C3%BC\x07").as_bytes());
    assert_eq!(rec.take(), vec![cwd(Some(&host), "/tmp/zk-ü")]);
    t.write(b"\x1b]9;9;C:\\x\x1b\\");
    assert_eq!(rec.take(), vec![cwd(None, "C:\\x")]);
    t.write(b"\x1b]1337;CurrentDir=/srv\x1b\\");
    assert_eq!(rec.take(), vec![cwd(None, "/srv")]);
    // A malformed OSC 7 leaves the cwd unchanged: no event at all.
    t.write(b"\x1b]7;not a url\x1b\\");
    assert_eq!(rec.take(), vec![]);
    // Nothing printed on the way.
    assert_eq!(row_text(&t, 0), "");
}

#[test]
fn osc133_order_and_exit_codes() {
    let (mut t, rec) = recorded();
    t.write(b"\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\ls\r\n\x1b]133;C\x1b\\out\r\n\x1b]133;D;1\x1b\\\x1b]133;D\x1b\\");
    assert_eq!(
        rec.take(),
        vec![
            Event::Prompt(Prompt::Start(PromptKind::Primary)),
            Event::Prompt(Prompt::Input),
            Event::Prompt(Prompt::Output(String::new())),
            Event::Prompt(Prompt::End(Some(1))),
            Event::Prompt(Prompt::End(None)),
        ]
    );
    assert_eq!(row_text(&t, 0), "$ ls");
    assert_eq!(row_text(&t, 1), "out");
}

#[test]
fn title_and_notifications() {
    let (mut t, rec) = recorded();
    t.write(b"\x1b]2;t1\x1b\\");
    t.write(b"\x1b]0;zk \xc3\xbc\x07");
    t.write(b"\x07");
    t.write(b"\x1b]9;hello\x1b\\");
    t.write(b"\x1b]777;notify;T;B\x1b\\");
    assert_eq!(
        rec.take(),
        vec![
            Event::Title("t1".into()),
            Event::Title("zk ü".into()),
            Event::Notify {
                title: String::new(),
                body: "hello".into()
            },
            Event::Notify {
                title: "T".into(),
                body: "B".into()
            },
        ]
    );
    assert_eq!(t.title().unwrap(), "zk ü");
}

#[test]
fn unknown_osc_bounded() {
    let osc = |len: usize| {
        let mut s = b"\x1b]7577;".to_vec();
        s.extend((0..len).map(|i| b'a' + (i % 26) as u8));
        s.extend_from_slice(b"\x1b\\ok");
        s
    };
    let payload = |len: usize| osc(len)[7..7 + len].to_vec();

    let (mut t, rec) = recorded();
    t.write(&osc(UNKNOWN_OSC_MAX_PAYLOAD));
    assert_eq!(
        rec.take(),
        vec![Event::UnknownOsc {
            code: 7577,
            payload: payload(UNKNOWN_OSC_MAX_PAYLOAD),
            terminator: OscTerminator::St,
        }]
    );
    assert_eq!(row_text(&t, 0), "ok");

    let (mut t, rec) = recorded();
    t.write(&osc(UNKNOWN_OSC_MAX_PAYLOAD + 1));
    assert_eq!(rec.take(), vec![]);
    assert_eq!(row_text(&t, 0), "ok");

    // Split across 4 KiB writes, BEL-terminated.
    let (mut t, rec) = recorded();
    let mut s = osc(100);
    let at = s.len() - 4;
    s.splice(at..at + 2, [0x07]);
    for chunk in s.chunks(3) {
        t.write(chunk);
    }
    assert_eq!(
        rec.take(),
        vec![Event::UnknownOsc {
            code: 7577,
            payload: payload(100),
            terminator: OscTerminator::Bel
        }]
    );
    assert_eq!(row_text(&t, 0), "ok");
}

/// A write of the clipboard is reported; a query is never answered and the other selections, an empty write and
/// one that is no text are ignored.
#[test]
fn osc52_writes_the_clipboard_and_is_never_read() {
    // AC-VT-18
    let (mut t, rec) = recorded();
    t.write(b"\x1b]52;c;aGVsbG8=\x07");
    t.write(b"\x1b]52;;d29ybGQ=\x1b\\");
    assert_eq!(
        rec.take(),
        vec![Event::Clipboard("hello".into()), Event::Clipboard("world".into())]
    );
    t.write(b"\x1b]52;c;?\x07\x1b]52;p;?\x1b\\");
    t.write(b"\x1b]52;p;aGVsbG8=\x07\x1b]52;s;aGVsbG8=\x07");
    t.write(b"\x1b]52;c;\x07\x1b]52;c;not base64!\x07\x1b]52;c;//8=\x07ok");
    assert_eq!(rec.take(), vec![], "no reply either");
    assert_eq!(row_text(&t, 0), "ok");
}

#[test]
fn a_clipboard_write_over_the_limit_is_ignored() {
    // AC-VT-18
    let (mut t, rec) = recorded();
    let write = |t: &mut Terminal, bytes: usize| {
        // Base64 of `bytes` times "a", three at a time: "YWFh".
        t.write(b"\x1b]52;c;");
        t.write("YWFh".repeat(bytes / 3).as_bytes());
        t.write(["", "YQ==", "YWE="][bytes % 3].as_bytes());
        t.write(b"\x07");
    };
    write(&mut t, zookeepr_vt::CLIPBOARD_MAX);
    let got = rec.take();
    assert!(matches!(&got[..], [Event::Clipboard(text)] if text.len() == zookeepr_vt::CLIPBOARD_MAX));
    write(&mut t, zookeepr_vt::CLIPBOARD_MAX + 1);
    assert_eq!(rec.take(), vec![]);
}

#[test]
fn queries_reply_through_write_pty() {
    let (mut t, rec) = recorded();
    t.write(b"\x1b[c");
    t.write(b"\x1b[5n");
    t.write(b"abc\x1b[6n");
    assert_eq!(
        rec.take_pty(),
        vec![b"\x1b[?62;22c".to_vec(), b"\x1b[0n".to_vec(), b"\x1b[1;4R".to_vec()]
    );
}

#[test]
fn hook_panic_resumes_after_write_and_terminal_stays_usable() {
    let rec = Recorder::default();
    let r = rec.clone();
    let hooks = rec.hooks().on_write_pty(move |b| {
        if b == b"\x1b[0n" {
            panic!("hook boom");
        }
        r.push(Event::Pty(b.to_vec()));
    });
    let mut t = Terminal::new(80, 24, hooks).unwrap();
    let err = catch_unwind(AssertUnwindSafe(|| t.write(b"\x1b[5nA\x1b]2;skipped\x1b\\B"))).unwrap_err();
    assert_eq!(err.downcast_ref::<&str>(), Some(&"hook boom"));
    // The rest of the write was parsed, its hooks skipped.
    assert_eq!(rec.take(), vec![]);
    assert_eq!(row_text(&t, 0), "AB");
    assert_eq!(t.title().unwrap(), "skipped");
    // Hooks run again on the next write.
    t.write(b"\x1b[c\x1b]2;t2\x1b\\");
    assert_eq!(
        rec.take(),
        vec![Event::Pty(b"\x1b[?62;22c".to_vec()), Event::Title("t2".into())]
    );
}

#[test]
fn terminals_are_send() {
    fn send<T: Send>(_: &T) {}
    let (mut t, rec) = recorded();
    send(&t);
    let t2 = std::thread::spawn(move || {
        t.write(b"\x1b]2;from thread\x1b\\");
        t
    })
    .join()
    .unwrap();
    assert_eq!(t2.title().unwrap(), "from thread");
    assert_eq!(rec.take(), vec![Event::Title("from thread".into())]);
}
