//! Real-PTY tests of what a terminal's VT reports (M1.T8) and of the spawn plan in a real terminal (M1.T11), at
//! the `zookeepr::term` level: AC-VT-15, 16, 17, the cwd `/proc` fallback of AC-SHELL-14/16, and AC-SHELL-18,
//! 19, 24 (the daemon-level halves need the protocol server).
//!
//! The program is `stty raw -echo; exec cat`: the test writes exact bytes as input and they come back as output.
//! A step ends when a marker the test sent after the sequence is on screen (or the VT's title changed); by then the
//! hooks for the sequence have run. Time is a manual clock; the test plays the daemon's timer by calling
//! `Session::flush` at the times the session asked for.
#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use zookeepr::pty::{Exit, Size, Spawn};
use zookeepr::term::spawn::{self, EnvFacts, Lookup, Os, Program, ShellFacts};
use zookeepr::term::{Clock, Mark, Session, Sink, VtEvent};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::{InputRejected, Scrollback};
use zookeepr_proto::notify::Notify;
use zookeepr_vt::Hooks;

const SIZE: Size = Size::new(80, 24);
/// Deadline for things whose timing is not under test.
const PATIENCE: Duration = Duration::from_secs(10);

/// A per-test directory: the terminal's cwd and `HOME`.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("zk-events-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Temp(fs::canonicalize(path).unwrap())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Time the test sets.
struct Manual {
    base: Instant,
    ms: AtomicU64,
}

impl Manual {
    fn at(&self, ms: u64) -> Instant {
        self.base + Duration::from_millis(ms)
    }

    fn set(&self, at: Instant) {
        let ms = at.duration_since(self.base).as_millis();
        self.ms.store(u64::try_from(ms).unwrap(), Ordering::SeqCst);
    }
}

impl Clock for Manual {
    fn now(&self) -> Instant {
        self.at(self.ms.load(Ordering::SeqCst))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Rec {
    Event(VtEvent),
    FlushAt(Instant),
    Exited(Exit),
}

/// Records what the session reports.
#[derive(Default)]
struct Events {
    log: Mutex<Vec<Rec>>,
    changed: Condvar,
}

impl Sink for Events {
    fn input_rejected(&self, rejected: InputRejected) {
        panic!("unexpected input_rejected: {rejected:?}");
    }

    fn exited(&self, _: &TerminalId, exit: Exit) {
        self.push(Rec::Exited(exit));
    }

    fn event(&self, _: &TerminalId, event: VtEvent) {
        self.push(Rec::Event(event));
    }

    fn flush_at(&self, _: &TerminalId, at: Instant) {
        self.push(Rec::FlushAt(at));
    }
}

impl Events {
    fn push(&self, rec: Rec) {
        self.log.lock().unwrap().push(rec);
        self.changed.notify_all();
    }

    /// Everything recorded so far, except `activity` pulses.
    fn take(&self) -> Vec<Rec> {
        let log = std::mem::take(&mut *self.log.lock().unwrap());
        log.into_iter()
            .filter(|rec| *rec != Rec::Event(VtEvent::Activity))
            .collect()
    }

    /// [`Events::take`] without the times asked for, which the pulse has too.
    fn told(&self) -> Vec<Rec> {
        let log = self.take().into_iter();
        log.filter(|rec| !matches!(rec, Rec::FlushAt(_))).collect()
    }

    fn wait(&self, what: &str, done: impl Fn(&[Rec]) -> bool) {
        let log = self.log.lock().unwrap();
        let (log, timeout) = self
            .changed
            .wait_timeout_while(log, PATIENCE, |log| !done(log))
            .unwrap();
        assert!(!timeout.timed_out(), "no {what} within {PATIENCE:?}: {log:?}");
    }
}

struct Term {
    session: Session,
    events: Arc<Events>,
    clock: Arc<Manual>,
    marks: u32,
}

impl Term {
    /// `cat` in raw mode, echoing the test's input back as output.
    fn cat(temp: &Temp) -> Term {
        let env = vec![
            ("PATH".into(), std::env::var_os("PATH").unwrap()),
            ("HOME".into(), temp.0.clone().into()),
            ("LC_ALL".into(), "C".into()),
        ];
        let spec = spec(temp, ["sh", "-c", "stty raw -echo; printf ready; exec cat"], env);
        let events = Arc::new(Events::default());
        let clock = Arc::new(Manual {
            base: Instant::now(),
            ms: AtomicU64::new(0),
        });
        let session = Session::spawn_with_clock(
            next_id(),
            &spec,
            Scrollback::default(),
            Hooks::new(),
            events.clone(),
            clock.clone(),
        )
        .unwrap();
        let term = Term {
            session,
            events,
            clock,
            marks: 0,
        };
        term.wait_screen("ready", |screen| screen.contains("ready"));
        term.events.take();
        term
    }

    /// Sends `bytes`, then a marker on a cleared line, and waits until the marker is on screen.
    fn step(&mut self, bytes: &[u8]) {
        self.marks += 1;
        let marker = format!("mark-{}", self.marks);
        let mut input = bytes.to_vec();
        input.extend_from_slice(format!("\r\x1b[2K{marker}").as_bytes());
        self.session.send(input).unwrap();
        self.wait_screen(&marker, |screen| screen.contains(&marker));
    }

    /// Plays the timer: waits for the session's flush requests (one per opened window), checks that an early
    /// flush emits nothing, then moves the clock to the last requested time, flushes and returns what came.
    fn flush_requested(&self) -> Vec<Rec> {
        self.events
            .wait("flush_at", |log| log.iter().any(|rec| matches!(rec, Rec::FlushAt(_))));
        let log = self.events.take();
        let times: Vec<Instant> = log
            .iter()
            .map(|rec| match rec {
                Rec::FlushAt(at) => *at,
                other => panic!("only flush requests expected: {log:?} ({other:?})"),
            })
            .collect();
        let (first, last) = (times[0], times[times.len() - 1]);
        assert!(first > self.clock.now());
        self.session.flush(first - Duration::from_millis(1));
        assert_eq!(self.events.take(), [], "a flush before the window ends emits nothing");
        self.clock.set(last);
        self.session.flush(last);
        self.events.told()
    }

    fn cwd(&self) -> Option<String> {
        self.session.cwd(Path::new("/proc"))
    }

    fn wait_screen(&self, what: &str, done: impl Fn(&str) -> bool) {
        wait_screen(&self.session, what, done);
    }

    fn wait_title(&self, title: &str) {
        let deadline = Instant::now() + PATIENCE;
        while self.session.vt().title().unwrap() != title {
            assert!(Instant::now() < deadline, "title {title:?} not set within {PATIENCE:?}");
            thread::sleep(Duration::from_millis(1));
        }
    }
}

fn next_id() -> TerminalId {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    TerminalId::from_u32(NEXT.fetch_add(1, Ordering::Relaxed))
}

fn spec<const N: usize>(temp: &Temp, argv: [&str; N], env: Vec<(OsString, OsString)>) -> Spawn {
    Spawn {
        argv: argv.iter().map(OsString::from).collect(),
        cwd: temp.0.clone(),
        env,
        size: SIZE,
    }
}

/// The active screen, one line per row, blank cells as spaces.
fn screen(session: &Session) -> String {
    let vt = session.vt();
    let (cols, rows) = vt.size().unwrap();
    let mut text = String::new();
    for y in 0..rows {
        for x in 0..cols {
            let cell = vt.cell(x, u32::from(y)).unwrap();
            text.push_str(if cell.text.is_empty() { " " } else { &cell.text });
        }
        text.push('\n');
    }
    text
}

fn wait_screen(session: &Session, what: &str, done: impl Fn(&str) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let screen = screen(session);
        if done(&screen) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what} not on screen within {PATIENCE:?}:\n{screen}"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn hostname() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname")
        .unwrap()
        .trim()
        .to_owned()
}

fn cwd_event(path: &str) -> Vec<Rec> {
    vec![Rec::Event(VtEvent::Cwd(path.into()))]
}

/// AC-VT-15 (daemon half): OSC 7 (percent-decoded, this host only), OSC 9;9 and OSC 1337 `CurrentDir` become
/// coalesced cwd events and the terminal's cwd; malformed and remote reports change nothing.
#[test]
fn cwd_event_from_osc7() {
    let temp = Temp::new();
    let mut term = Term::cat(&temp);
    let host = hostname();

    term.step(format!("\x1b]7;file://{host}/tmp/a%20b\x1b\\").as_bytes());
    assert_eq!(term.flush_requested(), cwd_event("/tmp/a b"));
    assert_eq!(term.cwd().as_deref(), Some("/tmp/a b"));

    term.step(format!("\x1b]7;file://{host}/tmp/zk-%C3%BC\x1b\\").as_bytes());
    assert_eq!(term.flush_requested(), cwd_event("/tmp/zk-ü"));

    term.step(b"\x1b]9;9;C:\\x\x1b\\");
    assert_eq!(term.flush_requested(), cwd_event("C:\\x"));

    term.step(b"\x1b]1337;CurrentDir=/srv\x1b\\");
    assert_eq!(term.flush_requested(), cwd_event("/srv"));

    term.step(b"\x1b]7;not a url\x1b\\");
    term.step(b"\x1b]7;file://elsewhere.invalid/tmp/remote\x1b\\");
    term.step(b"\x1b]7;file://localhost/srv\x1b\\");
    assert_eq!(
        term.events.told(),
        [],
        "malformed, remote and unchanged reports emit nothing"
    );
    assert_eq!(term.cwd().as_deref(), Some("/srv"));

    term.step(b"\x1b]7;file:///a\x1b\\\x1b]7;file:///b\x1b\\\x1b]7;file:///c\x1b\\");
    assert_eq!(term.flush_requested(), cwd_event("/c"), "one window, the last report");
}

/// AC-VT-17: title, no BEL event, OSC 9 / 777 notifications, ≤ 4 title events for 100 changes within 1 s (the
/// last carrying the final title), ≤ 1 `activity` for 1,000 output chunks within 1 s.
#[test]
fn title_notify_and_coalescing() {
    let temp = Temp::new();
    let mut term = Term::cat(&temp);
    let terminal = term.session.terminal().clone();

    term.step(b"\x1b]2;t1\x1b\\");
    assert_eq!(term.flush_requested(), [Rec::Event(VtEvent::Title("t1".into()))]);

    term.step(b"\x07");
    term.step(b"\x1b]9;hello\x1b\\");
    term.step(b"\x1b]777;notify;T;B\x1b\\");
    assert_eq!(
        term.events.told(),
        [
            Rec::Event(VtEvent::Notify(Notify {
                terminal: Some(terminal.clone()),
                title: None,
                body: "hello".into(),
            })),
            Rec::Event(VtEvent::Notify(Notify {
                terminal: Some(terminal),
                title: Some("T".into()),
                body: "B".into(),
            })),
        ],
        "BEL produces nothing"
    );

    // 100 title changes 10 ms apart, the timer flushing whenever a requested time has come.
    let start = 10_000;
    let mut due: Option<Instant> = None;
    let mut titles = Vec::new();
    for i in 0..100u64 {
        term.clock.set(term.clock.at(start + i * 10));
        if let Some(at) = due.filter(|&at| at <= term.clock.now()) {
            term.session.flush(at);
            due = None;
        }
        term.session.send(format!("\x1b]2;c{i}\x1b\\").into_bytes()).unwrap();
        term.wait_title(&format!("c{i}"));
        for rec in term.events.take() {
            match rec {
                // Another one is the pulse's, a second later.
                Rec::FlushAt(at) => due = Some(due.map_or(at, |due| due.min(at))),
                Rec::Event(VtEvent::Title(title)) => titles.push(title),
                other => panic!("unexpected {other:?}"),
            }
        }
    }
    let last = due.expect("the final change is pending");
    assert!(last <= term.clock.at(start + 1000));
    term.clock.set(last);
    term.session.flush(last);
    titles.extend(term.events.told().into_iter().map(|rec| match rec {
        Rec::Event(VtEvent::Title(title)) => title,
        other => panic!("unexpected {other:?}"),
    }));
    assert!(titles.len() <= 4, "{titles:?}");
    assert_eq!(titles.last().map(String::as_str), Some("c99"));

    // 1,000 output chunks within 1 s of the clock.
    term.step(b"\x1b[2J\x1b[H");
    term.clock.set(term.clock.at(20_000));
    term.events.log.lock().unwrap().clear();
    for i in 0..1000u64 {
        term.clock.set(term.clock.at(20_000 + i));
        term.session.send(b".".to_vec()).unwrap();
    }
    term.wait_screen("1,000 dots", |screen| screen.matches('.').count() == 1000);
    let log = std::mem::take(&mut *term.events.log.lock().unwrap());
    assert_eq!(log[0], Rec::Event(VtEvent::Activity));
    // The last of them is told too, once: unless all came as one piece.
    let more = match log[1..] {
        [] => 0,
        [Rec::FlushAt(due)] => {
            term.session.flush(due);
            1
        }
        _ => panic!("one pulse, and the time of the next: {log:?}"),
    };
    term.session.flush(term.clock.at(25_000));
    let log = std::mem::take(&mut *term.events.log.lock().unwrap());
    assert_eq!(log, vec![Rec::Event(VtEvent::Activity); more]);
}

/// OSC 133 marks reach the sink in order with their exit codes (`D` without one is unknown).
#[test]
fn prompt_marks_in_order() {
    let temp = Temp::new();
    let mut term = Term::cat(&temp);
    term.step(b"\x1b]133;A\x1b\\\x1b]133;B\x1b\\\x1b]133;C\x1b\\\x1b]133;D;1\x1b\\\x1b]133;D\x1b\\");
    let marks = [
        Mark::PromptStart,
        Mark::InputStart,
        Mark::OutputStart,
        Mark::CommandEnd { exit_code: Some(1) },
        Mark::CommandEnd { exit_code: None },
    ];
    assert_eq!(term.events.told(), marks.map(|mark| Rec::Event(VtEvent::Mark(mark))));
}

/// AC-SHELL-14/16 (session half): without a report the cwd comes from `/proc` on demand; a report wins; a full
/// reset forgets the report (back to `/proc`) and clears the title.
#[test]
fn cwd_falls_back_to_proc_and_reset_clears_reports() {
    let temp = Temp::new();
    let mut term = Term::cat(&temp);
    let own = temp.0.to_str().unwrap().to_owned();
    assert_eq!(term.cwd(), Some(own.clone()));
    let fake_proc = temp.0.join("no-proc");
    assert_eq!(
        term.session.cwd(&fake_proc),
        None,
        "the fallback reads the given proc root"
    );

    term.step(b"\x1b]7;file:///srv\x1b\\\x1b]2;x\x1b\\");
    assert_eq!(
        term.flush_requested(),
        [
            Rec::Event(VtEvent::Title("x".into())),
            Rec::Event(VtEvent::Cwd("/srv".into()))
        ]
    );
    assert_eq!(
        term.session.cwd(&fake_proc).as_deref(),
        Some("/srv"),
        "a report needs no /proc read"
    );

    term.step(b"\x1bc");
    assert_eq!(term.flush_requested(), [Rec::Event(VtEvent::Title(String::new()))]);
    assert_eq!(term.cwd(), Some(own));
}

/// The real file system.
struct RealFs;

impl Lookup for RealFs {
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn find(&self, _: &str) -> Option<PathBuf> {
        None
    }
}

/// Runs `env` in a terminal whose environment the plan built from `base`; returns it with the plan's facts.
fn env_in_terminal(temp: &Temp, base: &[(&str, &str)]) -> (HashMap<String, String>, TerminalId) {
    let terminal = next_id();
    let socket = temp.0.join("zk.sock");
    let bin_dir = temp.0.join("bin");
    let facts = EnvFacts {
        os: Os::Unix,
        terminal: &terminal,
        env: &EnvId::Native,
        socket: &socket,
        bin_dir: &bin_dir,
    };
    let mut daemon: Vec<(OsString, OsString)> = vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap()),
        ("HOME".into(), temp.0.clone().into()),
    ];
    daemon.extend(base.iter().map(|(key, value)| (key.into(), value.into())));
    let out = temp.0.join("env.out");
    let script = format!("env > '{}'", out.display());
    let events = Arc::new(Events::default());
    let session = Session::spawn(
        terminal.clone(),
        &spec(temp, ["sh", "-c", script.as_str()], spawn::env(daemon, &facts)),
        Scrollback::default(),
        Hooks::new(),
        events.clone(),
    )
    .unwrap();
    events.wait("exit", |log| log.iter().any(|rec| matches!(rec, Rec::Exited(_))));
    assert_eq!(session.exit().and_then(|exit| exit.code), Some(0));
    let text = fs::read_to_string(out).unwrap();
    let env = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
    (env, terminal)
}

/// AC-SHELL-18 (session half): the variables inside a native Linux terminal.
#[test]
fn required_vars_set() {
    let temp = Temp::new();
    let (env, terminal) = env_in_terminal(&temp, &[]);
    let bin_dir = temp.0.join("bin");
    let bin_dir = bin_dir.to_str().unwrap();
    let socket = temp.0.join("zk.sock");
    for (key, value) in [
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
        ("TERM_PROGRAM", "zookeepr"),
        ("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION")),
        ("ZOOKEEPR_TERMINAL_ID", terminal.as_str()),
        ("ZOOKEEPR_ENV", "native"),
        ("ZOOKEEPR_SOCKET", socket.to_str().unwrap()),
        ("ZOOKEEPR_BIN_DIR", bin_dir),
    ] {
        assert_eq!(env.get(key).map(String::as_str), Some(value), "{key}");
    }
    assert_eq!(env["PATH"].split(':').next(), Some(bin_dir));
    for cut in ["ZOOKEEPR_ROOT_PATH", "ZOOKEEPR_WORKTREE_PATH", "ZOOKEEPR_WORKTREE_NAME"] {
        assert!(!env.contains_key(cut), "{cut}");
    }
}

/// AC-SHELL-19 (session half): a daemon started from inside other terminals gives terminals without their
/// variables.
#[test]
fn stale_vars_stripped() {
    let temp = Temp::new();
    let (env, _) = env_in_terminal(
        &temp,
        &[
            ("TERM_PROGRAM", "vscode"),
            ("TERM_PROGRAM_VERSION", "1.0"),
            ("TMUX", "/tmp/t,1,0"),
            ("TMUX_PANE", "%1"),
            ("WT_SESSION", "x"),
            ("WT_PROFILE_ID", "y"),
            ("VTE_VERSION", "7000"),
            ("KITTY_WINDOW_ID", "1"),
            ("KITTY_PID", "2"),
            ("GHOSTTY_RESOURCES_DIR", "/g"),
            ("GHOSTTY_BIN_DIR", "/h"),
        ],
    );
    let stale: Vec<&String> = env
        .keys()
        .filter(|name| {
            name.starts_with("TMUX")
                || name.starts_with("KITTY_")
                || name.starts_with("GHOSTTY_")
                || ["WT_SESSION", "WT_PROFILE_ID", "VTE_VERSION"].contains(&name.as_str())
        })
        .collect();
    assert_eq!(stale, Vec::<&String>::new());
    assert_eq!(env["TERM_PROGRAM"], "zookeepr");
    assert_eq!(env["TERM_PROGRAM_VERSION"], env!("CARGO_PKG_VERSION"));
}

/// AC-SHELL-24 (session half): with no argv the terminal runs the passwd shell (field 7, not `$SHELL`) as a login
/// shell.
#[test]
fn default_unix_login_shell() {
    let temp = Temp::new();
    // An rc file keeps zsh from starting its new-user menu in the empty HOME.
    fs::write(temp.0.join(".zshrc"), "").unwrap();
    let passwd = fs::read_to_string("/etc/passwd").unwrap();
    let uid = rustix::process::getuid().as_raw();
    let passwd_shell = passwd.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        (fields.len() == 7 && fields[2] == uid.to_string()).then(|| PathBuf::from(fields[6]))
    });
    let facts = ShellFacts {
        os: Os::Unix,
        configured: None,
        passwd_shell: passwd_shell.as_deref(),
    };
    let launch = spawn::launch(Program::Shell, &facts, &RealFs).unwrap();
    let shell = Path::new(&launch.argv[0]);
    if let Some(expected) = &passwd_shell {
        assert_eq!(shell, expected.as_path());
    }
    assert!(launch.login);
    let probe = match shell.file_name().and_then(|name| name.to_str()) {
        Some("bash") => "shopt -q login_shell && echo LOGIN_OK_$((40+2))\r",
        Some("zsh") => "[[ -o login ]] && echo LOGIN_OK_$((40+2))\r",
        Some("fish") => "status is-login; and echo LOGIN_OK_(math 40+2)\r",
        // Other shells have no portable login test; `-l` is what makes them one.
        _ => "echo LOGIN_OK_$((40+2))\r",
    };
    let env = vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap()),
        ("HOME".into(), temp.0.clone().into()),
        ("SHELL".into(), "/bin/false".into()),
        ("TERM".into(), "xterm-256color".into()),
    ];
    let events = Arc::new(Events::default());
    let spec = Spawn {
        argv: launch.argv,
        cwd: temp.0.clone(),
        env,
        size: SIZE,
    };
    let session = Session::spawn(next_id(), &spec, Scrollback::default(), Hooks::new(), events).unwrap();
    session.send(probe.as_bytes().to_vec()).unwrap();
    wait_screen(&session, "LOGIN_OK_42", |screen| screen.contains("LOGIN_OK_42"));
}
