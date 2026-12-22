//! `zk-fake-harness` against real pipes (no daemon), through the [`FakeHarness`] install, on Linux and native
//! Windows: launch records, plan selection, session checks for new/resume/continue, `--version`/`--help`, the
//! blocked → working input step, the probe, the control channel and the npm-style `node` personality.
#![cfg(any(target_os = "linux", windows))]

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_testkit::FakeHarness;
use zookeepr_testkit::script::{base64, osc};

/// Deadline of every wait here: a limit for a loaded machine, never a pacing.
const PATIENCE: Duration = Duration::from_secs(120);

const FAKE: &str = env!("CARGO_BIN_EXE_zk-fake-harness");

/// A fresh `<h>` with the fake installed as all four harnesses; removed on drop.
struct Home {
    root: PathBuf,
    fake: FakeHarness,
}

impl Home {
    fn new(tag: &str) -> Home {
        let root = std::env::temp_dir().join(format!("zk-fake-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let fake = FakeHarness::install_at(&root, Path::new(FAKE), &["claude", "codex", "pi", "omp"]);
        Home { root, fake }
    }

    /// What runs `harness`: `<name>.exe`, or the `.cmd` shim on Windows for `pi`/`omp`.
    fn program(&self, harness: &str) -> PathBuf {
        let bin = self.root.join("fakebin");
        let shim = bin.join(format!("{harness}.cmd"));
        if shim.is_file() {
            shim
        } else {
            bin.join(format!("{harness}{}", std::env::consts::EXE_SUFFIX))
        }
    }

    fn command(&self, harness: &str, args: &[&str]) -> Command {
        let mut cmd = Command::new(self.program(harness));
        cmd.args(args).current_dir(&self.root).stdin(Stdio::null());
        cmd
    }

    fn run(&self, harness: &str, args: &[&str]) -> Output {
        self.command(harness, args).output().unwrap()
    }

    fn workdir(&self, name: &str) -> PathBuf {
        let dir = self.root.join(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Stdout of `child` as it arrives.
fn stream(stdout: ChildStdout) -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut stdout = stdout;
        let mut buf = [0u8; 4096];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                return;
            }
        }
    });
    rx
}

/// Reads `rx` into `seen` until it contains `needle`.
fn read_until(rx: &Receiver<Vec<u8>>, seen: &mut Vec<u8>, needle: &[u8]) {
    let start = Instant::now();
    while !seen.windows(needle.len()).any(|w| w == needle) {
        let left = PATIENCE.saturating_sub(start.elapsed());
        let chunk = rx
            .recv_timeout(left)
            .unwrap_or_else(|_| panic!("no {:?} in {:?}", text(needle), text(seen)));
        seen.extend(chunk);
    }
}

/// The rest of `rx` once the writer closed.
fn read_rest(rx: &Receiver<Vec<u8>>, seen: &mut Vec<u8>) {
    while let Ok(chunk) = rx.recv_timeout(PATIENCE) {
        seen.extend(chunk);
    }
}

fn wait_code(child: &mut Child) -> Option<i32> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code();
        }
        assert!(start.elapsed() < PATIENCE, "{} still runs", child.id());
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn planned_script_and_session_records() {
    let h = Home::new("plan");
    h.fake.plan(
        "[[launch]]\nharness = \"claude\"\nargv = [\"--session-id\", \"*\", \"**\"]\nscript = \"turn.zkfake\"\n\
         times = 1\n[default]\nscript = \"idle.zkfake\"\n",
    );
    h.fake.script(
        "turn.zkfake",
        "# a turn\nsession create\nemit 7501 state=working app=claude\nprint hi there\nlines 2\nemit 133 D;0\n\
         emit 7501 state=blocked msg=\"Allow edit?\"\nexit 0\n",
    );
    h.fake.script("idle.zkfake", "session require\nprint resumed\nexit 4\n");

    let out = h
        .command("claude", &["--session-id", "U1", "fix the login bug"])
        .env("ZOOKEEPR_TERMINAL_ID", "t_1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    let mut expected = osc("7501", "state=working:app=claude");
    expected.extend_from_slice(b"hi there\n1\n2\n");
    expected.extend(osc("133", "D;0"));
    expected.extend(osc("7501", &format!("state=blocked:msg={}", base64(b"Allow edit?"))));
    assert_eq!(text(&out.stdout), text(&expected));
    assert!(h.fake.has_session("U1"));

    // The `[[launch]]` entry is used up: the resume takes the default, whose `session require` holds.
    let resumed = h.run("claude", &["--resume", "U1"]);
    assert_eq!(
        (resumed.status.code(), text(&resumed.stdout)),
        (Some(4), "resumed\n".to_owned())
    );
    // A resume of a missing session fails like the real harness, before its script.
    let missing = h.run("claude", &["--resume", "U2"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(text(&missing.stderr).contains("no such session: U2"));
    assert!(!h.fake.has_session("U2"));

    let log = h.fake.launches();
    assert_eq!(log.len(), 3);
    assert_eq!(log[0]["name"], "claude");
    assert_eq!(log[0]["argv"], json!(["--session-id", "U1", "fix the login bug"]));
    assert_eq!(
        (&log[0]["mode"], &log[0]["session"], &log[0]["prompt"]),
        (&json!("new"), &json!("U1"), &json!("fix the login bug"))
    );
    assert_eq!(log[0]["script"], "turn.zkfake");
    assert_eq!(log[0]["env"]["ZOOKEEPR_TERMINAL_ID"], "t_1");
    assert_eq!(log[0]["stdin_bytes_first_50ms"], 0);
    assert!(log[0]["start_time"].as_u64().is_some());
    assert!(log[0]["pid"].as_u64().is_some_and(|p| p > 0));
    assert!(log[0]["ppid"].as_u64().is_some_and(|p| p > 0));
    assert_eq!(
        (&log[1]["mode"], &log[1]["script"]),
        (&json!("resume"), &json!("idle.zkfake"))
    );
    assert_eq!((&log[2]["session"], &log[2]["prompt"]), (&json!("U2"), &Value::Null));
}

/// The positive control of every "nothing was typed" assertion on `stdin_bytes_first_50ms`: input already waiting in
/// a terminal is counted, without a newline too. (A Windows console is raw from the start; this needs a PTY.)
#[cfg(target_os = "linux")]
#[test]
fn input_waiting_in_a_terminal_is_counted() {
    use rustix::fs::{Mode, OFlags};
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};

    let h = Home::new("typed");
    h.fake.plan("[default]\nscript = \"done.zkfake\"\n");
    h.fake.script("done.zkfake", "exit 0\n");
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC).unwrap();
    grantpt(&master).unwrap();
    unlockpt(&master).unwrap();
    let name = ptsname(&master, Vec::new()).unwrap();
    let slave = rustix::fs::open(&name, OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC, Mode::empty()).unwrap();
    rustix::io::write(&master, b"x").unwrap();
    let status = h.command("claude", &[]).stdin(Stdio::from(slave)).status().unwrap();
    assert!(status.success());
    assert_eq!(h.fake.launches()[0]["stdin_bytes_first_50ms"], 1);
}

#[test]
fn continue_and_open_or_create() {
    let h = Home::new("cont");
    h.fake.plan("[default]\nscript = \"done.zkfake\"\n");
    h.fake.script("done.zkfake", "exit 0\n");
    let (a, b) = (h.workdir("a"), h.workdir("b"));
    let run_in = |dir: &Path, harness: &str, args: &[&str]| h.command(harness, args).current_dir(dir).output().unwrap();

    for id in ["S1", "S2"] {
        assert!(run_in(&a, "claude", &["--session-id", id]).status.success());
    }
    assert!(run_in(&b, "pi", &["--session-id", "P1", "hello pi"]).status.success());
    // `--continue` takes the newest session of this harness in this directory.
    assert!(run_in(&a, "claude", &["--continue"]).status.success());
    let none = run_in(&b, "claude", &["--continue"]);
    assert_eq!(none.status.code(), Some(1));
    assert!(text(&none.stderr).contains("no conversation found"));
    assert!(run_in(&b, "pi", &["--continue"]).status.success());
    assert_eq!(run_in(&a, "omp", &["--continue"]).status.code(), Some(1));
    // `pi`/`omp --session-id` opens an existing session as well as creating one.
    assert!(run_in(&b, "pi", &["--session-id", "P1"]).status.success());

    // Codex: the saved chat comes from the 7577 registration; `resume --last` and `resume <id>` reach it.
    fs::write(h.root.join("fake/7577.fixture"), "saved-chat;id={uuid}\n").unwrap();
    h.fake
        .script("reg.zkfake", "emit 7577 0b4c5c1e-1111-4222-8333-444455556666\nexit 0\n");
    h.fake.plan(
        "[[launch]]\nharness = \"codex\"\nargv = [\"--no-daemon\", \"*\"]\nscript = \"reg.zkfake\"\n\
         [default]\nscript = \"done.zkfake\"\n",
    );
    assert_eq!(
        run_in(&a, "codex", &["--no-daemon", "resume", "--last"]).status.code(),
        Some(1)
    );
    let reg = run_in(&a, "codex", &["--no-daemon", "fix it"]);
    assert_eq!(
        text(&reg.stdout),
        text(&osc("7577", "saved-chat;id=0b4c5c1e-1111-4222-8333-444455556666"))
    );
    assert!(
        run_in(&a, "codex", &["--no-daemon", "resume", "--last"])
            .status
            .success()
    );
    assert!(
        run_in(&b, "codex", &["resume", "0b4c5c1e-1111-4222-8333-444455556666"])
            .status
            .success()
    );
    assert_eq!(run_in(&b, "codex", &["resume", "--last"]).status.code(), Some(1));
    assert_eq!(run_in(&b, "codex", &["resume", "T9"]).status.code(), Some(1));

    let log = h.fake.launches();
    let row = |i: usize| {
        (
            log[i]["name"].clone(),
            log[i]["mode"].clone(),
            log[i]["session"].clone(),
        )
    };
    let s = |name: &str, mode: &str, session: Option<&str>| (json!(name), json!(mode), json!(session));
    assert_eq!(row(2), s("pi", "open", Some("P1")));
    assert_eq!(log[2]["prompt"], "hello pi");
    assert_eq!(row(3), s("claude", "continue", Some("S2")));
    assert_eq!(row(4), s("claude", "continue", None));
    assert_eq!(row(5), s("pi", "continue", Some("P1")));
    assert_eq!(row(6), s("omp", "continue", None));
    assert_eq!(row(9), s("codex", "new", None));
    assert_eq!(log[9]["prompt"], "fix it");
    assert_eq!(
        row(10),
        s("codex", "continue", Some("0b4c5c1e-1111-4222-8333-444455556666"))
    );
    assert_eq!(
        row(11),
        s("codex", "resume", Some("0b4c5c1e-1111-4222-8333-444455556666"))
    );
    assert_eq!(log.len(), 14);
}

#[test]
fn version_and_help() {
    let h = Home::new("ver");
    let version = |harness: &str| {
        let out = h.run(harness, &["--version"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        text(&out.stdout)
    };
    assert_eq!(version("claude"), "2.1.295 (Claude Code)\n");
    assert_eq!(version("codex"), "codex-cli 0.163.0\n");
    assert_eq!(version("pi").trim_end(), "1.1.0");
    assert_eq!(version("omp").trim_end(), "18.10.3");
    h.fake
        .plan("[claude]\nversion = \"2.0.1\"\n[codex]\nhelp_lists_no_daemon = true\n");
    assert_eq!(version("claude"), "2.0.1 (Claude Code)\n");
    assert!(text(&h.run("codex", &["--help"]).stdout).contains("--no-daemon"));
    assert!(!text(&h.run("claude", &["--help"]).stdout).contains("--no-daemon"));
    let log = h.fake.launches();
    assert_eq!(log[0]["mode"], "version");
    assert_eq!(log[0]["script"], Value::Null);
}

#[test]
fn blocked_turns_working_on_input() {
    let h = Home::new("input");
    h.fake.plan("[default]\nscript = \"ask.zkfake\"\n");
    h.fake.script(
        "ask.zkfake",
        "emit 7501 state=blocked app=claude\nwait input y\\r\nemit 7501 state=working app=claude\nexit 0\n",
    );
    let mut child = h
        .command("claude", &[])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let rx = stream(child.stdout.take().unwrap());
    let blocked = osc("7501", "state=blocked:app=claude");
    let mut seen = Vec::new();
    read_until(&rx, &mut seen, &blocked);
    let mut stdin = child.stdin.take().unwrap();
    // Partial input does not unblock it.
    stdin.write_all(b"x").unwrap();
    stdin.flush().unwrap();
    assert!(
        rx.recv_timeout(Duration::from_millis(100)).is_err(),
        "`x` alone unblocked it"
    );
    stdin.write_all(b"y\r").unwrap();
    drop(stdin);
    read_rest(&rx, &mut seen);
    assert_eq!(wait_code(&mut child), Some(0));
    let mut expected = blocked;
    expected.extend(osc("7501", "state=working:app=claude"));
    assert_eq!(text(&seen), text(&expected));
}

#[test]
fn probe_logs_its_reply() {
    let h = Home::new("probe");
    h.fake.plan("[default]\nscript = \"probe.zkfake\"\n");
    h.fake.script("probe.zkfake", "probe\nexit 0\n");
    let mut child = h
        .command("omp", &[])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let rx = stream(child.stdout.take().unwrap());
    let mut seen = Vec::new();
    read_until(&rx, &mut seen, b"\x1b]7501;?\x1b\\");
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"\x1b]7501;ok\x1b\\").unwrap();
    drop(stdin);
    assert_eq!(wait_code(&mut child), Some(0));
    let pid = h.fake.wait_launches(1)[0]["pid"].as_u64().unwrap();
    assert_eq!(
        h.fake.probes(pid),
        [json!({"replied": true, "reply": "\x1b]7501;ok\x1b\\"})]
    );
}

#[test]
fn waits_on_its_control_channel() {
    let h = Home::new("ctl");
    h.fake.plan("[default]\nscript = \"ctl.zkfake\"\n");
    h.fake
        .script("ctl.zkfake", "print one\nwait ctl turn\nprint two\nwait ctl\nexit 3\n");
    let mut child = h.command("pi", &[]).stdout(Stdio::piped()).spawn().unwrap();
    let rx = stream(child.stdout.take().unwrap());
    let pid = h.fake.wait_launches(1)[0]["pid"].as_u64().unwrap();
    let ctl = h.fake.ctl(pid);
    // Two writers in turn: the channel serves each.
    ctl.send("emit 2 ad hoc");
    ctl.next();
    let mut seen = Vec::new();
    read_until(&rx, &mut seen, b"two\n");
    ctl.next();
    read_rest(&rx, &mut seen);
    assert_eq!(wait_code(&mut child), Some(3));
    let mut expected = b"one\n".to_vec();
    expected.extend(osc("2", "ad hoc"));
    expected.extend_from_slice(b"two\n");
    assert_eq!(text(&seen), text(&expected));
}

#[test]
fn back_to_back_writers_lose_no_line() {
    // Each `send` is a writer of its own that closes at once: one opening while the fake reads the previous one's
    // end must still be read (a test sends `working` then `idle` this way).
    let h = Home::new("ctl-burst");
    h.fake.plan("[default]\nscript = \"ctl.zkfake\"\n");
    h.fake.script("ctl.zkfake", "wait ctl\nexit 0\n");
    let mut child = h.command("pi", &[]).stdout(Stdio::piped()).spawn().unwrap();
    let rx = stream(child.stdout.take().unwrap());
    let pid = h.fake.wait_launches(1)[0]["pid"].as_u64().unwrap();
    let ctl = h.fake.ctl(pid);
    for n in 0..300 {
        ctl.send(&format!("print {n}"));
    }
    ctl.next();
    let mut seen = Vec::new();
    read_rest(&rx, &mut seen);
    assert_eq!(wait_code(&mut child), Some(0));
    let expected: String = (0..300).map(|n| format!("{n}\n")).collect();
    assert_eq!(text(&seen), expected);
}

#[test]
fn node_entry_and_long_prompt() {
    let h = Home::new("node");
    h.fake.plan("[default]\nscript = \"done.zkfake\"\n");
    h.fake.script("done.zkfake", "exit 0\n");
    // `node <entry> …` plays the harness whose npm entry point it runs (AC-AGENT-37's launch shape).
    let entry = h.fake.npm_entry_path("claude");
    let node = h.fake.exe("node");
    let out = Command::new(&node)
        .arg(&entry)
        .args(["--session-id", "N1", "hi node"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    // A 20,000-char prompt arrives as one argv element, byte-identical (AC-AGENT-39).
    let prompt: String = (0..20_000)
        .map(|i| ['a', ' ', '"', '\\', 'é', '%', '^', '&'][i % 8])
        .collect();
    assert!(h.run("codex", &[&prompt]).status.success());
    let unknown = Command::new(&node).arg(h.root.join("x.js")).output().unwrap();
    assert_eq!(unknown.status.code(), Some(2));

    let log = h.fake.launches();
    assert_eq!(
        (&log[0]["name"], &log[0]["node_entry"]),
        (&json!("claude"), &json!(entry))
    );
    assert_eq!(log[0]["argv"], json!(["--session-id", "N1", "hi node"]));
    assert_eq!((&log[1]["argv"], &log[1]["prompt"]), (&json!([prompt]), &json!(prompt)));
    assert_eq!(log[1]["node_entry"], Value::Null);

    // Through the npm `.cmd` shim, `cmd.exe` runs `node.exe` on the entry point.
    #[cfg(windows)]
    {
        assert_eq!(h.program("pi").extension().unwrap(), "cmd");
        let out = h.run("pi", &["--session-id", "P1", "hi shim"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let log = h.fake.launches();
        assert_eq!(log.len(), 3);
        assert_eq!(log[2]["name"], "pi");
        assert_eq!(log[2]["argv"], json!(["--session-id", "P1", "hi shim"]));
        let shim_entry = PathBuf::from(log[2]["node_entry"].as_str().unwrap());
        assert_eq!(
            fs::canonicalize(shim_entry).unwrap(),
            fs::canonicalize(h.fake.npm_entry_path("pi")).unwrap()
        );
    }
}

#[test]
fn errors_exit_2_with_a_message() {
    let h = Home::new("err");
    let out = h.run("codex", &["x"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).contains("no script"));
    h.fake.plan("[default]\nscript = \"s.zkfake\"\n");
    h.fake
        .script("s.zkfake", "emit 7577 0b4c5c1e-1111-4222-8333-444455556666\n");
    let out = h.run("codex", &[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).contains("no recorded 7577 fixture"));
    // Outside `<h>/fakebin/` the fake refuses to run.
    let stray = Command::new(FAKE).stdin(Stdio::null()).output().unwrap();
    assert_eq!(stray.status.code(), Some(2));
}

#[cfg(target_os = "linux")]
#[test]
fn waits_for_a_signal_then_kills_itself() {
    let h = Home::new("sig");
    h.fake.plan("[default]\nscript = \"sig.zkfake\"\n");
    h.fake.script(
        "sig.zkfake",
        "print ready\nwait signal USR1\nprint got it\nkill-self TERM\n",
    );
    let mut child = h.command("claude", &[]).stdout(Stdio::piped()).spawn().unwrap();
    let rx = stream(child.stdout.take().unwrap());
    let mut seen = Vec::new();
    read_until(&rx, &mut seen, b"ready\n");
    // The handler is in place once `/proc` shows SIGUSR1 (10) caught.
    let caught = || -> Option<u64> {
        let status = fs::read_to_string(format!("/proc/{}/status", child.id())).ok()?;
        u64::from_str_radix(status.lines().find_map(|l| l.strip_prefix("SigCgt:"))?.trim(), 16).ok()
    };
    zookeepr_testkit::wait_for("the USR1 handler", PATIENCE, || {
        caught().is_some_and(|m| m & (1 << 9) != 0).then_some(())
    });
    let pid = rustix::process::Pid::from_raw(child.id() as i32).unwrap();
    rustix::process::kill_process(pid, rustix::process::Signal::USR1).unwrap();
    read_rest(&rx, &mut seen);
    assert_eq!(text(&seen), "ready\ngot it\n");
    assert_eq!(wait_code(&mut child), None);
}
