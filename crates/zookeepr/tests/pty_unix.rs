//! Real-PTY tests of the Unix PTY layer (M1.T5; AC-PTY-04 … 12, 14 … 17, 19 at the `zookeepr::pty` level).
//!
//! `zk-test-block` (M1.X7) does not exist yet. A `cat` opening a FIFO that nobody writes stands in for it: it
//! blocks on a pipe, never reads stdin, holds the terminal through stdout/stderr, and dies on SIGHUP unless
//! `trap '' HUP` runs first. No test waits on a wall-clock workload; "within N" waits on an event with a deadline.
#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{CWD, FileType, Mode};
use rustix::process::{Pid, Signal};
use zookeepr::pty::{Exit, KILL_GRACE, Kill, Processes, Pty, Size, Spawn};

const SIZE: Size = Size::new(80, 24);
/// Deadline for events whose timing is not under test.
const PATIENCE: Duration = Duration::from_secs(5);
const SECOND: Duration = Duration::from_secs(1);
const SIGHUP: i32 = 1;
const SIGKILL: i32 = 9;

/// A per-test directory: the terminal's cwd, `HOME` and `ZOOKEEPR_HOME`.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("zk-pty-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Temp(fs::canonicalize(path).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// A FIFO nobody writes: `cat` blocks opening it.
    fn fifo(&self) -> String {
        let path = self.0.join("block");
        rustix::fs::mknodat(CWD, &path, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn spec(&self, argv: &[&str]) -> Spawn {
        self.spec_in(self.path(), argv, &[])
    }

    fn spec_in(&self, cwd: &Path, argv: &[&str], extra: &[(&str, &str)]) -> Spawn {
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
            argv: argv.iter().map(OsString::from).collect(),
            cwd: cwd.to_owned(),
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

#[derive(Default)]
struct Output {
    bytes: Mutex<Vec<u8>>,
    grew: Condvar,
}

impl Output {
    fn push(&self, chunk: &[u8]) {
        self.bytes.lock().unwrap().extend_from_slice(chunk);
        self.grew.notify_all();
    }

    fn bytes(&self) -> Vec<u8> {
        self.bytes.lock().unwrap().clone()
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes()).into_owned()
    }

    fn wait_until(&self, within: Duration, done: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + within;
        let mut bytes = self.bytes.lock().unwrap();
        loop {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if done(&text) {
                return text;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "output never matched; got {text:?}");
            bytes = self.grew.wait_timeout(bytes, left).unwrap().0;
        }
    }
}

struct Term {
    pty: Option<Pty>,
    /// The kill started by [`Term::release`].
    kill: Option<Kill>,
    output: Arc<Output>,
    exit: mpsc::Receiver<Exit>,
    input: mpsc::Sender<Vec<u8>>,
}

impl Term {
    fn start(spec: &Spawn) -> Term {
        Term::try_start(spec, |_| {}).unwrap()
    }

    /// `tap` sees every chunk before it is recorded.
    fn try_start(spec: &Spawn, mut tap: impl FnMut(&[u8]) + Send + 'static) -> io::Result<Term> {
        let output = Arc::new(Output::default());
        let (exit_tx, exit) = mpsc::channel();
        let (input, queued) = mpsc::channel::<Vec<u8>>();
        let sink = Arc::clone(&output);
        let pty = Pty::spawn(
            spec,
            move |chunk: &[u8]| {
                tap(chunk);
                sink.push(chunk);
            },
            // The test may already be gone (failed) when the exit arrives.
            move |exit| {
                let _ = exit_tx.send(exit);
            },
            queued,
        )?;
        Ok(Term {
            pty: Some(pty),
            kill: None,
            output,
            exit,
            input,
        })
    }

    fn pty(&self) -> &Pty {
        self.pty.as_ref().expect("terminal not released")
    }

    /// Drops the `Pty` (cancel + hangup) after starting a kill, kept in `self.kill`.
    fn release(&mut self, now: Instant) {
        let pty = self.pty.take().expect("terminal not released");
        self.kill = Some(pty.kill(now));
    }

    fn wait_for(&self, needle: &str) -> String {
        self.output.wait_until(PATIENCE, |text| text.contains(needle))
    }

    fn wait_exit(&self, within: Duration) -> Exit {
        self.exit
            .recv_timeout(within)
            .expect("no exit event within the deadline")
    }

    fn send(&self, bytes: &[u8]) {
        self.input.send(bytes.to_vec()).unwrap();
    }

    /// Hangs the terminal up and waits for its exit event.
    fn close(self) -> Exit {
        let _hangup = self.pty().kill(Instant::now());
        self.exit.recv_timeout(PATIENCE).expect("no exit event after close")
    }
}

impl Drop for Term {
    /// Never leaves a program behind, also when a test fails. Safe against pid reuse: the PTY layer signals
    /// nothing once the program is reaped.
    fn drop(&mut self) {
        let kill = self
            .kill
            .take()
            .or_else(|| self.pty.as_ref().map(|pty| pty.kill(Instant::now())));
        if let Some(mut kill) = kill {
            kill.poll(kill.deadline());
        }
    }
}

/// `<name>=<pid>` printed by a test program.
fn printed_pid(text: &str, name: &str) -> u32 {
    let start = text.find(&format!("{name}=")).expect("pid printed") + name.len() + 1;
    text[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap()
}

/// Alive and not a zombie.
fn running(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit_once(") ")
            .is_some_and(|(_, rest)| !rest.starts_with(['Z', 'X']))
    })
}

fn gone_within(pid: u32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while running(pid) {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(2));
    }
    true
}

/// SIGKILLs a process that outlives its terminal by design, also when the test fails.
struct Reap(u32);

impl Drop for Reap {
    fn drop(&mut self) {
        let _ = rustix::process::kill_process(Pid::from_raw(self.0 as i32).unwrap(), Signal::KILL);
    }
}

/// Thread id of this process's thread called `name`.
fn thread_named(name: &str) -> Option<String> {
    fs::read_dir("/proc/self/task").unwrap().flatten().find_map(|task| {
        let comm = fs::read_to_string(task.path().join("comm")).ok()?;
        (comm.trim_end() == name).then(|| task.file_name().into_string().unwrap())
    })
}

/// (scheduler state, voluntary + involuntary context switches) of one of this process's threads.
fn sched(tid: &str) -> (char, u64) {
    let status = fs::read_to_string(format!("/proc/self/task/{tid}/status")).unwrap();
    let field = |name: &str| {
        let line = status.lines().find(|line| line.starts_with(name)).unwrap();
        line[name.len()..].trim().to_owned()
    };
    let state = field("State:").chars().next().unwrap();
    let switches = field("voluntary_ctxt_switches:").parse::<u64>().unwrap()
        + field("nonvoluntary_ctxt_switches:").parse::<u64>().unwrap();
    (state, switches)
}

/// A new thread sets its own name once it first runs, which under load can be well after `spawn` returned.
fn started_thread(name: &str) -> String {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(tid) = thread_named(name) {
            return tid;
        }
        assert!(Instant::now() < deadline, "thread {name} never started");
        thread::sleep(Duration::from_millis(1));
    }
}

fn pty_threads(pid: u32) -> Vec<String> {
    ["r", "w", "x"]
        .iter()
        .map(|kind| started_thread(&format!("pty-{kind}-{pid}")))
        .collect()
}

/// Waits until every thread sleeps and its switch count holds still between two samples.
fn settle(tids: &[String]) -> Vec<(char, u64)> {
    let deadline = Instant::now() + PATIENCE;
    let mut last: Vec<_> = tids.iter().map(|tid| sched(tid)).collect();
    loop {
        thread::sleep(Duration::from_millis(10));
        let now: Vec<_> = tids.iter().map(|tid| sched(tid)).collect();
        if now == last && now.iter().all(|(state, _)| *state == 'S') {
            return now;
        }
        assert!(Instant::now() < deadline, "threads never settled: {now:?}");
        last = now;
    }
}

/// This process's descriptors without close-on-exec (fd → link target), from `/proc/self/fdinfo`.
fn inheritable_fds() -> std::collections::BTreeMap<u32, String> {
    const O_CLOEXEC: u32 = 0o2_000_000;
    fs::read_dir("/proc/self/fdinfo")
        .unwrap()
        .flatten()
        .filter_map(|entry| {
            let fd: u32 = entry.file_name().to_str()?.parse().ok()?;
            let info = fs::read_to_string(entry.path()).ok()?;
            let flags = info.lines().find_map(|line| line.strip_prefix("flags:"))?.trim();
            let cloexec = u32::from_str_radix(flags, 8).ok()? & O_CLOEXEC != 0;
            let target = fs::read_link(format!("/proc/self/fd/{fd}")).ok()?;
            (fd > 2 && !cloexec).then(|| (fd, target.to_string_lossy().into_owned()))
        })
        .collect()
}

fn lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| !line.is_empty())
        .collect()
}

#[test]
fn printf_hi_exit_3() {
    let temp = Temp::new();
    let started = Instant::now();
    let term = Term::start(&temp.spec(&["sh", "-c", "printf hi; exit 3"]));
    assert_eq!(
        term.wait_exit(SECOND),
        Exit {
            code: Some(3),
            signal: None
        }
    );
    assert!(started.elapsed() < SECOND);
    // The exit event comes after the last output.
    assert_eq!(term.output.text(), "hi");
}

#[test]
fn child_is_session_leader_with_ctty_and_iutf8() {
    let temp = Temp::new();
    // `ps -o tty=` names the controlling terminal (`?` without one); `tty` only names stdin's.
    let term = Term::start(&temp.spec(&["sh", "-c", "ps -o sid=,tty= -p $$; tty; stty -a"]));
    assert_eq!(term.wait_exit(PATIENCE).code, Some(0));
    let text = term.output.text();
    let lines = lines(&text);
    let tty = term.pty().tty().to_str().unwrap();
    let session: Vec<&str> = lines[0].split_whitespace().collect();
    assert_eq!(
        session,
        [term.pty().pid().to_string().as_str(), tty.trim_start_matches("/dev/")],
        "{text}"
    );
    assert_eq!(lines[1], tty, "{text}");
    assert!(tty.starts_with("/dev/pts/"));
    let words: Vec<&str> = text.split_whitespace().collect();
    assert!(words.contains(&"iutf8") && !words.contains(&"-iutf8"), "{text}");

    // A program that opens no terminal itself (a shell may): its controlling terminal comes from TIOCSCTTY.
    let term = Term::start(&temp.spec(&["cat", "/proc/self/stat"]));
    let device = fs::metadata(term.pty().tty()).unwrap().rdev();
    assert_eq!(term.wait_exit(PATIENCE).code, Some(0));
    let stat = term.output.text();
    let fields: Vec<&str> = stat.rsplit_once(") ").unwrap().1.split_whitespace().collect();
    let pid = term.pty().pid().to_string();
    // Process group, session, controlling terminal.
    assert_eq!(
        fields[2..5],
        [pid.as_str(), pid.as_str(), device.to_string().as_str()],
        "{stat}"
    );
}

#[test]
fn child_inherits_only_stdio() {
    let temp = Temp::new();
    let others = [Term::start(&temp.spec(&["cat"])), Term::start(&temp.spec(&["cat"]))];
    // The test runner may hand this process inheritable descriptors (a jobserver pipe, say); they pass to any child
    // and are not ours. Everything zookeepr opens is close-on-exec.
    let inherited = inheritable_fds();
    let term = Term::start(&temp.spec(&["sh", "-c", "ls -l /proc/$$/fd; exit 0"]));
    assert_eq!(term.wait_exit(PATIENCE).code, Some(0));
    let text = term.output.text();
    let fds: Vec<(u32, &str)> = lines(&text)
        .into_iter()
        .filter_map(|line| line.split_once(" -> "))
        // `ls` quotes targets such as 'pipe:[123]'.
        .map(|(left, target)| {
            (
                left.rsplit(' ').next().unwrap().parse().unwrap(),
                target.trim_matches('\''),
            )
        })
        .collect();
    let stdio: Vec<_> = fds.iter().filter(|(fd, _)| *fd <= 2).collect();
    assert_eq!(stdio.iter().map(|(fd, _)| *fd).collect::<Vec<_>>(), [0, 1, 2], "{text}");
    for (_, target) in stdio {
        assert_eq!(Path::new(target), term.pty().tty(), "{text}");
    }
    let foreign: Vec<_> = others.iter().map(|other| other.pty().tty().to_str().unwrap()).collect();
    for (fd, target) in fds.iter().filter(|(fd, _)| *fd > 2) {
        assert_eq!(
            inherited.get(fd).map(String::as_str),
            Some(*target),
            "fd {fd} leaked: {text}"
        );
        assert!(
            *target != "/dev/ptmx" && !target.starts_with("/dev/pts/"),
            "fd {fd}: {text}"
        );
        assert!(!foreign.contains(target), "fd {fd}: {text}");
    }
    for other in others {
        other.close();
    }
}

#[test]
fn resize_sets_winsize_and_signals_once() {
    let temp = Temp::new();
    let wide = Size::new(120, 50);
    let trap = "trap 'echo WINCH' WINCH; echo ready; while :; do sleep 0.05; done";
    let term = Term::start(&temp.spec(&["sh", "-c", trap]));
    term.wait_for("ready");
    term.pty().resize(wide).unwrap();
    term.wait_for("WINCH");
    // Observation window for a second, wrong SIGWINCH (the loop runs the trap every 50 ms).
    thread::sleep(Duration::from_millis(100));
    assert_eq!(term.output.text().matches("WINCH").count(), 1);
    term.close();

    let size = Term::start(&temp.spec(&["sh", "-c", "read line; stty size"]));
    size.pty().resize(wide).unwrap();
    size.send(b"\n");
    assert_eq!(size.wait_exit(PATIENCE).code, Some(0));
    assert!(lines(&size.output.text()).contains(&"50 120"), "{}", size.output.text());
}

#[test]
fn idle_terminal_zero_wakeups_then_echoes() {
    let temp = Temp::new();
    let term = Term::start(&temp.spec(&["sh", "-c", "printf ready; exec cat"]));
    term.wait_for("ready");
    let threads = pty_threads(term.pty().pid());
    let before = settle(&threads);
    thread::sleep(Duration::from_millis(100));
    let after: Vec<_> = threads.iter().map(|tid| sched(tid)).collect();
    assert_eq!(before, after, "reader, writer and waiter must not wake while idle");
    term.send(b"x\n");
    term.output.wait_until(PATIENCE, |text| text.matches('x').count() == 2);
    // EAGAIN on the nonblocking master never ended the terminal.
    assert!(term.exit.try_recv().is_err());
    assert!(running(term.pty().pid()));
    assert_eq!(term.close().signal, Some(SIGHUP));
}

#[test]
fn blocked_writer_cancelled_on_close() {
    let temp = Temp::new();
    let fifo = temp.fifo();
    let mut term = Term::start(&temp.spec(&["sh", "-c", "trap '' HUP; printf ready; exec cat \"$0\"", &fifo]));
    term.wait_for("ready");
    let pid = term.pty().pid();
    let writer = format!("pty-w-{pid}");
    // 1 MiB of lines into a program that never reads stdin: far more than the terminal buffers.
    let chunk: Vec<u8> = b"yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy\n".repeat(1024);
    for _ in 0..16 {
        term.send(&chunk);
    }
    settle(&[started_thread(&writer)]);

    let now = Instant::now();
    term.release(now);
    let deadline = Instant::now() + SECOND;
    while thread_named(&writer).is_some() {
        assert!(Instant::now() < deadline, "the blocked writer was not cancelled");
        thread::sleep(Duration::from_millis(2));
    }
    assert!(term.input.send(chunk).is_err(), "the writer let go of its input");
    // The program ignores SIGHUP: the cancel, not its exit, released the writer.
    assert!(running(pid));
    let kill = term.kill.as_mut().unwrap();
    assert!(kill.poll(kill.deadline()));
    assert_eq!(term.wait_exit(SECOND).signal, Some(SIGKILL));
    assert!(now.elapsed() < SECOND);
}

#[test]
fn background_descendant_does_not_delay_exit() {
    let temp = Temp::new();
    let fifo = temp.fifo();

    // A descendant that ignores SIGHUP keeps holding the terminal: the exit is reported anyway.
    let started = Instant::now();
    let script = "trap '' HUP; cat \"$0\" & echo \"bg=$!\"; exit 0";
    let term = Term::start(&temp.spec(&["sh", "-c", script, &fifo]));
    let holder = printed_pid(&term.wait_for("bg="), "bg");
    let _reap = Reap(holder);
    assert_eq!(
        term.wait_exit(SECOND),
        Exit {
            code: Some(0),
            signal: None
        }
    );
    assert!(started.elapsed() < SECOND);
    assert!(running(holder), "the descendant still holds the terminal");

    // An ordinary descendant gets SIGHUP and is gone within 1 s of the exit event.
    let started = Instant::now();
    let term = Term::start(&temp.spec(&["sh", "-c", "cat \"$0\" & echo \"bg=$!\"; exit 0", &fifo]));
    assert_eq!(term.wait_exit(SECOND).code, Some(0));
    assert!(started.elapsed() < SECOND);
    assert!(gone_within(printed_pid(&term.output.text(), "bg"), SECOND));
}

#[test]
fn final_output_drained_and_bounded() {
    let temp = Temp::new();
    let term = Term::start(&temp.spec(&["sh", "-c", "head -c 262144 /dev/zero | tr '\\0' x; exit 0"]));
    assert_eq!(term.wait_exit(PATIENCE).code, Some(0));
    assert_eq!(
        term.output.bytes().iter().filter(|byte| **byte == b'x').count(),
        262_144
    );

    // A descendant that never stops writing (and ignores SIGHUP) cannot hold the exit back past the drain bound.
    let started = Instant::now();
    let flood = "trap '' HUP; (while :; do echo y; done) & echo \"bg=$!\"; exit 0";
    let term = Term::start(&temp.spec(&["sh", "-c", flood]));
    let _reap = Reap(printed_pid(&term.wait_for("bg="), "bg"));
    assert_eq!(term.wait_exit(SECOND).code, Some(0));
    assert!(started.elapsed() < SECOND);
}

#[test]
fn kill_hup_then_kill_after_500ms() {
    let temp = Temp::new();
    let fifo = temp.fifo();

    let term = Term::start(&temp.spec(&["sh", "-c", "trap '' HUP; printf ready; exec cat \"$0\"", &fifo]));
    term.wait_for("ready");
    let pid = term.pty().pid();
    let start = Instant::now();
    let mut kill = term.pty().kill(start);
    assert!(!kill.poll(start + Duration::from_millis(499)));
    thread::sleep(Duration::from_millis(50));
    assert!(
        running(pid),
        "SIGHUP is ignored, nothing else was sent before the deadline"
    );
    assert!(kill.poll(start + Duration::from_millis(500)));
    assert!(gone_within(pid, Duration::from_millis(100)));
    assert_eq!(term.wait_exit(SECOND).signal, Some(SIGKILL));

    let term = Term::start(&temp.spec(&["sh", "-c", "printf ready; exec cat \"$0\"", &fifo]));
    term.wait_for("ready");
    let start = Instant::now();
    let mut kill = term.pty().kill(start);
    assert_eq!(term.wait_exit(SECOND).signal, Some(SIGHUP));
    // Exited on SIGHUP: the deadline sends nothing.
    assert!(kill.poll(start + Duration::from_millis(500)));
}

#[test]
fn foreground_and_cwd_on_demand_only() {
    let temp = Temp::new();
    let dir = temp.path().join("zk-ü 空 白");
    fs::create_dir(&dir).unwrap();
    let proc = Path::new("/proc");

    // Asked repeatedly until the shell has started `cat`.
    let cat_in_foreground = |term: &Term| {
        let deadline = Instant::now() + PATIENCE;
        loop {
            match term.pty().foreground(proc, &Processes::default()) {
                // Mid-exec the kernel shows the new comm before the new arguments.
                Ok(found) if found.comm == "cat" && !found.cmdline.is_empty() => return found,
                _ => assert!(Instant::now() < deadline, "cat never reached the foreground"),
            }
            thread::sleep(Duration::from_millis(2));
        }
    };

    let term = Term::start(&temp.spec(&["sh", "-c", "cd \"$0\" && exec cat -u", dir.to_str().unwrap()]));
    let found = cat_in_foreground(&term);
    assert_eq!((found.pid, found.cwd.as_path()), (term.pty().pid(), dir.as_path()));
    assert_eq!(found.cmdline, ["cat", "-u"]);
    term.close();

    // With job control the foreground job is its own process group, not the shell's. The shell survives SIGHUP
    // (so the kernel never hangs the job up); the kill's SIGHUP reaches the job directly.
    let script = "trap : HUP; set -m; cd \"$0\" && cat; exit 0";
    let term = Term::start(&temp.spec(&["sh", "-c", script, dir.to_str().unwrap()]));
    let found = cat_in_foreground(&term);
    assert_ne!(found.pid, term.pty().pid());
    assert_eq!(found.cwd, dir);
    let start = Instant::now();
    let mut kill = term.pty().kill(start);
    assert!(gone_within(found.pid, SECOND));
    assert_eq!(term.wait_exit(SECOND).code, Some(0));
    assert!(kill.poll(start + KILL_GRACE));
}

#[test]
fn sixteen_concurrent_spawns_distinct() {
    let temp = Arc::new(Temp::new());
    let spawners: Vec<_> = (0..4)
        .map(|batch| {
            let temp = Arc::clone(&temp);
            thread::spawn(move || {
                (0..4)
                    .map(|n| {
                        let id = format!("t_{}", batch * 4 + n);
                        let script = "echo \"id=$ZOOKEEPR_TERMINAL_ID\"; tty; exec cat";
                        let extra = [("ZOOKEEPR_TERMINAL_ID", id.as_str())];
                        let spec = temp.spec_in(temp.path(), &["sh", "-c", script], &extra);
                        (id, Term::start(&spec))
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let terms: Vec<(String, Term)> = spawners
        .into_iter()
        .flat_map(|spawner| spawner.join().unwrap())
        .collect();
    let mut ttys = Vec::new();
    for (id, term) in &terms {
        let tty = term.pty().tty().to_str().unwrap().to_owned();
        let text = term.wait_for(&tty);
        assert!(lines(&text).contains(&format!("id={id}").as_str()), "{text}");
        ttys.push(tty);
    }
    ttys.sort();
    ttys.dedup();
    assert_eq!(ttys.len(), 16);
    for (_, term) in terms {
        term.close();
    }
}

#[test]
fn non_ascii_cwd() {
    let temp = Temp::new();
    let dir = temp.path().join("zk-ü 空 白");
    fs::create_dir(&dir).unwrap();
    let term = Term::start(&temp.spec_in(&dir, &["sh", "-c", "pwd"], &[]));
    assert_eq!(term.wait_exit(PATIENCE).code, Some(0));
    let mut expected = dir.as_os_str().as_bytes().to_vec();
    expected.extend_from_slice(b"\r\n");
    assert_eq!(term.output.bytes(), expected);
}

#[test]
fn missing_program_or_cwd_is_spawn_failed() {
    let temp = Temp::new();
    let missing = Term::try_start(&temp.spec(&["/nonexistent/zk-nope"]), |_| {});
    assert_eq!(missing.err().map(|error| error.kind()), Some(io::ErrorKind::NotFound));
    let no_cwd = Term::try_start(
        &temp.spec_in(Path::new("/nonexistent"), &["sh", "-c", "true"], &[]),
        |_| {},
    );
    assert_eq!(no_cwd.err().map(|error| error.kind()), Some(io::ErrorKind::NotFound));
}

#[test]
fn reader_panic_isolated() {
    let temp = Temp::new();
    let healthy = Term::start(&temp.spec(&["cat"]));
    let broken = Term::try_start(&temp.spec(&["sh", "-c", "printf boom; exec cat"]), |_| {
        panic!("reader hook")
    })
    .unwrap();
    // The panicked reader ends its own terminal: hangup, then its exit event.
    assert_eq!(broken.wait_exit(SECOND).signal, Some(SIGHUP));
    healthy.send(b"ping\n");
    healthy
        .output
        .wait_until(SECOND, |text| text.matches("ping").count() == 2);
    assert!(running(healthy.pty().pid()));
    healthy.close();
}

/// `SigBlk` and `SigIgn` in the text of a `/proc/<pid>/status`, as far as AC-PTY-40 names the signals. Another may be ignored
/// by whoever started the test (the C library has some of its own).
fn blocked_and_ignored(status: &str) -> [u64; 2] {
    const NAMED: [Signal; 9] = [
        Signal::HUP,
        Signal::INT,
        Signal::QUIT,
        Signal::PIPE,
        Signal::TERM,
        Signal::CHILD,
        Signal::TSTP,
        Signal::TTIN,
        Signal::TTOU,
    ];
    let named: u64 = NAMED.map(|signal| 1 << (signal.as_raw() - 1)).iter().sum();
    ["SigBlk:", "SigIgn:"].map(|name| {
        let mask = status.lines().find_map(|line| line.trim().strip_prefix(name));
        u64::from_str_radix(mask.unwrap_or_else(|| panic!("no {name} in {status}")).trim(), 16).unwrap() & named
    })
}

/// AC-PTY-41: what a shell runs in the background ends with its closed tab. Its holder kills the program and lets go of the
/// terminal within a millisecond; bash, hung up a second time by that, ended before it had hung up its jobs.
#[test]
fn a_background_program_ends_with_the_closed_tab() {
    let temp = Temp::new();
    for (shell, option) in [("bash", "--norc"), ("zsh", "-f")] {
        for round in 0..40 {
            let mut term = Term::start(&temp.spec(&[shell, option, "-i"]));
            term.send(b"sleep 3203 & echo job=$! .\r");
            let text = term.output.wait_until(PATIENCE, |text| job(text).is_some());
            let sleep = job(&text).unwrap();
            let _reap = Reap(sleep);
            at_rest(term.pty().pid());
            term.kill = Some(term.pty().kill(Instant::now()));
            // Spun, as a sleep takes longer: bash fell for a second hangup 0.2 to 0.3 ms after the first.
            let gap = Instant::now();
            while gap.elapsed() < Duration::from_micros(150 + 10 * (round % 20)) {
                std::hint::spin_loop();
            }
            term.pty = None;
            term.wait_exit(PATIENCE);
            assert!(
                gone_within(sleep, SECOND),
                "{shell}, round {round}: the job outlived the tab\n{text}"
            );
        }
    }
}

/// Waits until process `pid` waits for its input: a shell that is hung up while it draws its prompt forgets its jobs.
fn at_rest(pid: u32) {
    let switches = || {
        let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        let lines = status.lines().filter(|line| line.contains("ctxt_switches"));
        lines.map(str::to_owned).collect::<Vec<_>>()
    };
    let deadline = Instant::now() + PATIENCE;
    let mut last = switches();
    loop {
        thread::sleep(Duration::from_millis(50));
        let now = switches();
        if now == last {
            return;
        }
        assert!(Instant::now() < deadline, "process {pid} never rests");
        last = now;
    }
}

/// The pid in the `job=<pid> .` a shell printed; its echo of the command has none.
fn job(text: &str) -> Option<u32> {
    let printed = text.split("job=").skip(1);
    printed.filter_map(|rest| rest.split_once(' ')?.0.parse().ok()).next()
}

/// AC-PTY-40: a program gets every signal, whatever the process that starts it ignores.
#[test]
fn a_program_ignores_no_signal_that_we_do() {
    const AGAIN: &str = "ZK_TEST_IGNORES_SIGNALS";
    if std::env::var_os(AGAIN).is_none() {
        // Again in a process that was started with them ignored, as by `nohup`, and with two blocked.
        let ignore = "trap '' HUP INT QUIT TERM TSTP TTIN TTOU; exec env --block-signal=INT,CHLD \"$0\" --exact a_program_ignores_no_signal_that_we_do";
        let out = std::process::Command::new("sh")
            .args(["-c", ignore])
            .arg(std::env::current_exe().unwrap())
            .env(AGAIN, "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        // not-a-skip: the re-executed child ran the rest
        return;
    }
    let ours = fs::read_to_string("/proc/self/status").unwrap();
    let interrupt = 1 << (Signal::INT.as_raw() - 1);
    let given = blocked_and_ignored(&ours);
    assert!(given.iter().all(|mask| mask & interrupt != 0), "{ours}");
    let temp = Temp::new();
    let term = Term::start(&temp.spec(&["cat", "/proc/self/status"]));
    assert_eq!(term.wait_exit(PATIENCE).code, Some(0));
    assert_eq!(blocked_and_ignored(&term.output.text()), [0, 0]);
}
