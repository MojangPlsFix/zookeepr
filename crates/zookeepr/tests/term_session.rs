//! Real-PTY tests of the daemon's terminal session (M1.T7): output into the VT, replies through the PTY, input
//! admission, exit. AC-PTY-18, 19, 31 … 34, AC-PROTO-31 … 33 and AC-VT-28 at the `zookeepr::term` level (the
//! daemon-level halves need the protocol server).
//!
//! A program that must not read its input yet blocks opening a FIFO (`: < fifo`) until the test opens it for
//! writing. Input is read back from a file the program's `cat` writes, never from the screen. "Within N" waits
//! poll the screen or that file in 5 ms steps up to a deadline; sink events are waited on a condvar.
#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{CWD, FileType, Mode};
use zookeepr::pty::{Exit, Size, Spawn};
use zookeepr::term::queue::{INPUT_CAP, MAX_INPUT, send_error};
use zookeepr::term::{Session, Sink};
use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{InputRejected, RejectReason, Scrollback, Settings};
use zookeepr_vt::Hooks;

const SIZE: Size = Size { cols: 80, rows: 24 };
/// Deadline for events whose timing is not under test.
const PATIENCE: Duration = Duration::from_secs(10);
const SIGHUP: i32 = 1;
/// The VT's answer to `OSC 7501;?` (ST-terminated, as the query).
const PROBE_REPLY: &[u8] = b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";
const DA1_REPLY: &[u8] = b"\x1b[?62;22c";
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// A per-test directory: the terminal's cwd, `HOME` and `ZOOKEEPR_HOME`.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("zk-term-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Temp(fs::canonicalize(path).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// A FIFO nobody writes yet: a program opening it for reading blocks until [`Temp::release`].
    fn fifo(&self) -> PathBuf {
        let path = self.file("gate");
        rustix::fs::mknodat(CWD, &path, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
        path
    }

    /// Lets the program blocked on [`Temp::fifo`] go on.
    fn release(&self) {
        drop(OpenOptions::new().write(true).open(self.file("gate")).unwrap());
    }

    fn spec(&self, script: &str, extra: &[(&str, &str)]) -> Spawn {
        let own = ["HOME", "ZOOKEEPR_HOME", "PWD", "OLDPWD", "LC_ALL", "TERM"];
        let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(key, _)| !own.contains(&key.to_str().unwrap_or("")))
            .collect();
        env.push(("HOME".into(), self.0.clone().into()));
        env.push(("ZOOKEEPR_HOME".into(), self.0.join("zk-home").into()));
        env.push(("LC_ALL".into(), "C".into()));
        env.push(("TERM".into(), "xterm-256color".into()));
        env.extend(extra.iter().map(|(key, value)| (key.into(), value.into())));
        Spawn {
            argv: ["sh", "-c", script].iter().map(OsString::from).collect(),
            cwd: self.0.clone(),
            env,
            size: SIZE,
        }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    Rejected(InputRejected),
    Exited(TerminalId, Exit),
}

/// Records what the session reports.
#[derive(Default)]
struct Events {
    log: Mutex<Vec<Event>>,
    changed: Condvar,
}

impl Sink for Events {
    fn input_rejected(&self, rejected: InputRejected) {
        self.push(Event::Rejected(rejected));
    }

    fn exited(&self, terminal: &TerminalId, exit: Exit) {
        self.push(Event::Exited(terminal.clone(), exit));
    }

    fn event(&self, _: &TerminalId, _: zookeepr::term::VtEvent) {}

    fn flush_at(&self, _: &TerminalId, _: std::time::Instant) {}
}

impl Events {
    fn push(&self, event: Event) {
        self.log.lock().unwrap().push(event);
        self.changed.notify_all();
    }

    fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }

    fn wait_exit(&self, terminal: &TerminalId) -> Exit {
        let log = self.log.lock().unwrap();
        let (log, timeout) = self
            .changed
            .wait_timeout_while(log, PATIENCE, |log| {
                !log.iter().any(|event| matches!(event, Event::Exited(..)))
            })
            .unwrap();
        assert!(!timeout.timed_out(), "no exit within {PATIENCE:?}: {log:?}");
        let exits: Vec<&Event> = log.iter().filter(|event| matches!(event, Event::Exited(..))).collect();
        match exits[..] {
            [Event::Exited(id, exit)] => {
                assert_eq!(id, terminal);
                *exit
            }
            _ => panic!("exactly one exit expected: {log:?}"),
        }
    }
}

struct Term {
    session: Session,
    events: Arc<Events>,
}

impl Term {
    fn start(temp: &Temp, script: &str) -> Term {
        Term::with_hooks(temp, script, &[], Hooks::new())
    }

    fn with_hooks(temp: &Temp, script: &str, extra: &[(&str, &str)], hooks: Hooks) -> Term {
        Term::spawn(temp, script, extra, Scrollback::default(), hooks)
    }

    fn spawn(temp: &Temp, script: &str, extra: &[(&str, &str)], scrollback: Scrollback, hooks: Hooks) -> Term {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let id = TerminalId::from_u32(NEXT.fetch_add(1, Ordering::Relaxed));
        let events = Arc::new(Events::default());
        let session = Session::spawn(id, &temp.spec(script, extra), scrollback, hooks, events.clone()).unwrap();
        Term { session, events }
    }

    /// The active screen, one line per row, blank cells as spaces and trailing blanks trimmed.
    fn screen(&self) -> String {
        let vt = self.session.vt();
        let (cols, rows) = vt.size().unwrap();
        let mut text = String::new();
        for y in 0..rows {
            let mut line = String::new();
            for x in 0..cols {
                let cell = vt.cell(x, u32::from(y)).unwrap();
                line.push_str(if cell.text.is_empty() { " " } else { &cell.text });
            }
            text.push_str(line.trim_end());
            text.push('\n');
        }
        text
    }

    fn wait_screen(&self, what: &str, done: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let screen = self.screen();
            if done(&screen) {
                return screen;
            }
            assert!(
                Instant::now() < deadline,
                "{what} not on screen within {PATIENCE:?}:\n{screen}"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn exit(&self) -> Exit {
        self.events.wait_exit(self.session.terminal())
    }
}

/// Waits until `path` holds `len` bytes and returns them; a file growing past `len` fails.
fn wait_file(path: &Path, len: usize) -> Vec<u8> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let size = fs::metadata(path).map_or(0, |meta| meta.len() as usize);
        assert!(size <= len, "{} grew past {len} bytes: {size}", path.display());
        if size == len {
            return fs::read(path).unwrap();
        }
        assert!(
            Instant::now() < deadline,
            "{} has {size} of {len} bytes after {PATIENCE:?}",
            path.display()
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn count(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .filter(|window| *window == needle)
        .count()
}

fn paste(fill: u8, body: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(body + PASTE_START.len() + PASTE_END.len());
    bytes.extend_from_slice(PASTE_START);
    bytes.resize(PASTE_START.len() + body, fill);
    bytes.extend_from_slice(PASTE_END);
    bytes
}

/// Splits what the program read into pastes and checks each is whole: both markers and one fill byte between.
fn assert_pastes(read: &[u8], admitted: &[(u8, usize)]) {
    let mut rest = read;
    for (n, &(fill, body)) in admitted.iter().enumerate() {
        assert!(rest.starts_with(PASTE_START), "paste {n} lacks its start marker");
        let inner = &rest[PASTE_START.len()..];
        assert!(inner.len() >= body + PASTE_END.len(), "paste {n} cut short");
        assert!(
            inner[..body].iter().all(|&byte| byte == fill),
            "paste {n} body interleaved"
        );
        assert_eq!(
            &inner[body..body + PASTE_END.len()],
            PASTE_END,
            "paste {n} lacks its end marker"
        );
        rest = &inner[body + PASTE_END.len()..];
    }
    assert!(rest.is_empty(), "{} bytes after the last paste", rest.len());
    assert_eq!(count(read, PASTE_START), admitted.len());
    assert_eq!(count(read, PASTE_END), admitted.len());
}

/// A program in raw mode that reports `ready`, waits on the gate, runs `then`, and copies its input to `in.bin`.
fn gated_reader(temp: &Temp, then: &str) -> Term {
    let gate = temp.fifo();
    let script = format!(
        "stty raw -echo; printf 'ready\\n'; : < '{}'; {then} exec cat > in.bin",
        gate.display()
    );
    let term = Term::start(temp, &script);
    term.wait_screen("ready", |screen| screen.starts_with("ready\n"));
    term
}

#[test]
fn printf_output_reaches_the_vt() {
    let temp = Temp::new();
    let term = Term::start(
        &temp,
        "printf 'hello \\033[1;31mworld\\033[0m\\r\\n'; printf 'line two'; exec cat",
    );
    let screen = term.wait_screen("both lines", |screen| screen.contains("line two"));
    assert!(screen.starts_with("hello world\nline two\n"), "{screen}");
    assert_eq!(term.session.vt().cursor().unwrap(), (8, 1));
    assert_eq!(term.session.exit(), None);
}

#[test]
fn probe_7501_reply_is_written_back_through_the_pty() {
    let temp = Temp::new();
    let hooks = Hooks::new().on_program_status(|_| {});
    let term = Term::with_hooks(
        &temp,
        "stty raw -echo; printf '\\033]7501;?\\033\\\\'; exec cat > in.bin",
        &[],
        hooks,
    );
    // No client is attached: the session alone answers.
    assert_eq!(wait_file(&temp.file("in.bin"), PROBE_REPLY.len()), PROBE_REPLY);
    assert!(term.events.take().is_empty());
}

/// AC-PTY-31, AC-PTY-33 (`too_large`), AC-PROTO-31 (cap inclusive, over-cap send).
#[test]
fn oversized_input_is_rejected_whole_with_an_event() {
    let temp = Temp::new();
    let term = Term::start(&temp, "stty raw -echo; printf 'ready\\n'; exec cat > in.bin");
    term.wait_screen("ready", |screen| screen.starts_with("ready\n"));
    let id = term.session.terminal().clone();

    let send = term.session.send(vec![b'x'; MAX_INPUT + 1]);
    assert_eq!(send, Err(RejectReason::TooLarge));
    assert_eq!(send_error(send.unwrap_err()), ErrorCode::InputOverflow);
    assert!(
        term.events.take().is_empty(),
        "a refused send is an error, not an event"
    );

    assert_eq!(
        term.session.input(7, vec![b'y'; MAX_INPUT + 1]),
        Err(RejectReason::TooLarge)
    );
    assert_eq!(
        term.events.take(),
        [Event::Rejected(InputRejected {
            terminal: id,
            stream: 7,
            bytes: 1_048_577,
            reason: RejectReason::TooLarge,
        })]
    );

    // Exactly the cap is written whole, then the next input follows it.
    term.session.input(7, vec![b'a'; MAX_INPUT]).unwrap();
    term.session.send(b"Z".to_vec()).unwrap();
    let read = wait_file(&temp.file("in.bin"), MAX_INPUT + 1);
    assert!(read[..MAX_INPUT].iter().all(|&byte| byte == b'a'));
    assert_eq!(read[MAX_INPUT], b'Z');
    assert!(term.events.take().is_empty());
}

/// AC-PTY-32, AC-PTY-33 (`overflow`), AC-PROTO-31 (full queue refuses whole).
#[test]
fn full_queue_admits_or_rejects_each_paste_whole() {
    let temp = Temp::new();
    let term = gated_reader(&temp, "");
    let body = 900 << 10;
    let mut admitted = Vec::new();
    for n in 0.. {
        let fill = b'a' + (n % 26) as u8;
        match term.session.send(paste(fill, body)) {
            Ok(()) => admitted.push((fill, body)),
            Err(reason) => {
                assert_eq!(reason, RejectReason::Overflow);
                break;
            }
        }
    }
    let total: usize = admitted
        .iter()
        .map(|(_, body)| body + PASTE_START.len() + PASTE_END.len())
        .sum();
    assert!(total <= INPUT_CAP, "admitted {total} bytes");
    assert_eq!(admitted.len(), 9, "8 MiB holds nine 900 KiB pastes");

    // A raw input while full: refused whole with an event.
    assert_eq!(term.session.input(3, paste(b'!', body)), Err(RejectReason::Overflow));
    let rejected = term.events.take();
    assert_eq!(
        rejected,
        [Event::Rejected(InputRejected {
            terminal: term.session.terminal().clone(),
            stream: 3,
            bytes: (body + 12) as u64,
            reason: RejectReason::Overflow,
        })]
    );

    temp.release();
    assert_pastes(&wait_file(&temp.file("in.bin"), total), &admitted);
}

/// AC-PROTO-32: 40 bracketed 512 KiB pastes as raw input against a program that is not reading.
#[test]
fn raw_pastes_under_backpressure_are_never_split() {
    let temp = Temp::new();
    let term = gated_reader(&temp, "");
    let body = 512 << 10;
    let mut admitted = Vec::new();
    for n in 0..40u8 {
        let fill = b'a' + n % 26;
        if term.session.input(1, paste(fill, body)).is_ok() {
            admitted.push((fill, body));
        }
    }
    let rejected = term.events.take();
    assert_eq!(admitted.len() + rejected.len(), 40);
    assert_eq!(admitted.len(), 15, "8 MiB holds fifteen 512 KiB pastes with markers");
    for event in &rejected {
        assert!(
            matches!(event, Event::Rejected(InputRejected { stream: 1, reason: RejectReason::Overflow, bytes, .. })
                if *bytes == (body + 12) as u64),
            "{event:?}"
        );
    }
    temp.release();
    let total = admitted.len() * (body + 12);
    assert_pastes(&wait_file(&temp.file("in.bin"), total), &admitted);
}

/// AC-PTY-34, AC-PROTO-33: a DA1 reply gets in although input filled the queue to its cap.
#[test]
fn reply_reservation_holds_under_a_full_queue() {
    let temp = Temp::new();
    let term = gated_reader(&temp, "printf '\\033[c';");
    let mut admitted = 0;
    loop {
        match term.session.send(vec![b'a'; MAX_INPUT]) {
            Ok(()) => admitted += MAX_INPUT,
            Err(reason) => {
                assert_eq!(reason, RejectReason::Overflow);
                break;
            }
        }
    }
    assert_eq!(admitted, INPUT_CAP);
    // The program asks for DA1 only now, with the input queue full, and then starts reading.
    temp.release();
    let read = wait_file(&temp.file("in.bin"), admitted + DA1_REPLY.len());
    assert_eq!(count(&read, DA1_REPLY), 1);
    assert_eq!(
        read.iter().filter(|&&byte| byte == b'a').count(),
        admitted,
        "the reply displaced no input"
    );
    assert!(term.events.take().is_empty());
}

/// AC-PTY-18, AC-PTY-33 (`not_running`), AC-PROTO-31 (exited terminal).
#[test]
fn exit_keeps_the_screen_and_the_code() {
    let temp = Temp::new();
    let term = Term::start(&temp, "echo done-marker; exit 7");
    assert_eq!(
        term.exit(),
        Exit {
            code: Some(7),
            signal: None
        }
    );
    assert_eq!(term.session.exit().map(|exit| exit.code), Some(Some(7)));
    // The exit is reported after the last output: the screen is final and stays readable.
    assert!(term.screen().starts_with("done-marker\n"), "{}", term.screen());

    assert_eq!(term.session.send(b"x".to_vec()), Err(RejectReason::NotRunning));
    assert_eq!(send_error(RejectReason::NotRunning), ErrorCode::NotRunning);
    assert_eq!(term.session.input(5, b"late".to_vec()), Err(RejectReason::NotRunning));
    assert_eq!(
        term.events.take(),
        [
            Event::Exited(term.session.terminal().clone(), term.session.exit().unwrap()),
            Event::Rejected(InputRejected {
                terminal: term.session.terminal().clone(),
                stream: 5,
                bytes: 4,
                reason: RejectReason::NotRunning,
            }),
        ]
    );
    assert!(term.screen().starts_with("done-marker\n"));
}

/// AC-PTY-19: a panic while parsing (here a VT hook) ends only that terminal; its screen stays readable.
#[test]
fn reader_panic_ends_only_its_terminal() {
    let temp = Temp::new();
    let healthy = Term::start(&temp, "exec cat");
    // The session owns the title hook (M1.T8); the unknown-OSC hook stays the caller's.
    let hooks = Hooks::new().on_unknown_osc(|osc| assert_ne!(osc.payload, b"zk-panic", "hook panics on purpose"));
    let broken = Term::with_hooks(&temp, "printf 'before\\033]7577;zk-panic\\007'; exec cat", &[], hooks);
    assert_eq!(broken.exit().signal, Some(SIGHUP));
    assert!(broken.screen().starts_with("before\n"), "{}", broken.screen());
    assert_eq!(broken.session.send(b"x".to_vec()), Err(RejectReason::NotRunning));

    healthy.session.send(b"ping\n".to_vec()).unwrap();
    healthy.wait_screen("echo and copy", |screen| screen.matches("ping").count() == 2);
    assert_eq!(healthy.session.exit(), None);
}

/// M1.D9: the `core.settings` scrollback limit is the VT's. Of 3000 printed lines the default keeps every one;
/// `scrollback.lines = 1000` keeps at most 1000; `scrollback.lines = 100` keeps at most one libghostty page (its
/// floor for the line limit, 215×215 cells: under 600 rows at 80 columns).
#[test]
fn settings_scrollback_lines_cap_the_vt() {
    const PAGE_ROWS_AT_80_COLS: usize = 215 * 215 / 80;
    let temp = Temp::new();
    let script = "i=0; while [ $i -lt 3000 ]; do echo line-$i; i=$((i+1)); done";
    let pushed = |lines: u32| {
        let settings: Settings = serde_json::from_value(serde_json::json!({"scrollback":{"lines":lines}})).unwrap();
        settings.scrollback
    };
    let default = Term::start(&temp, script);
    let thousand = Term::spawn(&temp, script, &[], pushed(1000), Hooks::new());
    let hundred = Term::spawn(&temp, script, &[], pushed(100), Hooks::new());
    let rows = |term: &Term| {
        assert_eq!(term.exit().code, Some(0));
        assert!(term.screen().contains("line-2999"), "{}", term.screen());
        term.session.vt().scrollback_rows().unwrap()
    };
    let (default, thousand, hundred) = (rows(&default), rows(&thousand), rows(&hundred));
    assert!(default >= 2900, "{default} scrollback rows under the default limit");
    assert!(
        (1000 - PAGE_ROWS_AT_80_COLS..=1000).contains(&thousand),
        "{thousand} scrollback rows under a 1000-line limit"
    );
    assert!(
        hundred <= PAGE_ROWS_AT_80_COLS,
        "{hundred} scrollback rows under a 100-line limit"
    );
}

/// AC-VT-28 (session level): screen and scrollback stay in memory; the session writes no file.
#[test]
fn screens_never_reach_disk() {
    let temp = Temp::new();
    fs::create_dir_all(temp.file("zk-home")).unwrap();
    let sentinel = format!("ZK-SCROLLBACK-SENTINEL-{}", std::process::id());
    let term = Term::with_hooks(
        &temp,
        "i=0; while [ $i -lt 100 ]; do echo \"$ZOOKEEPR_TEST_SENTINEL\"; i=$((i+1)); done",
        &[("ZOOKEEPR_TEST_SENTINEL", &sentinel)],
        Hooks::new(),
    );
    assert_eq!(term.exit().code, Some(0));
    assert!(term.screen().contains(&sentinel));
    assert!(term.session.vt().scrollback_rows().unwrap() > 0);
    drop(term);

    let mut dirs = vec![temp.path().to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let bytes = fs::read(&path).unwrap_or_default();
                assert_eq!(count(&bytes, sentinel.as_bytes()), 0, "{}", path.display());
            }
        }
    }
}
