//! The kit's helper programs against real pipes and FIFOs (no daemon): `zk-emit`, `zk-test-block` and
//! `zk-fake-harness`.
#![cfg(target_os = "linux")]

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use zookeepr_testkit::block::{mkfifo, open_writer_nonblocking};
use zookeepr_testkit::emit::{BEFORE_HOLD, lines, split_hold_mid_csi, split_stream};
use zookeepr_testkit::script::{base64, osc};
use zookeepr_testkit::{procs, wait_for};

/// Deadline of every wait here: a limit for a loaded machine (the whole workspace in parallel), never a pacing.
const PATIENCE: Duration = Duration::from_secs(120);

const EMIT: &str = env!("CARGO_BIN_EXE_zk-emit");
const BLOCK: &str = env!("CARGO_BIN_EXE_zk-test-block");
const FAKE: &str = env!("CARGO_BIN_EXE_zk-fake-harness");

struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("zk-helpers-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait_status(child: &mut std::process::Child) -> std::process::ExitStatus {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(start.elapsed() < PATIENCE, "{} still runs", child.id());
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Waits until `pid` has installed handlers for every one of `signals` (`SigCgt` in `/proc/<pid>/status`), so a
/// signal sent afterwards is handled however loaded the machine is.
fn wait_handlers(pid: u32, signals: &[u32]) {
    let caught = || -> Option<u64> {
        let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let line = status.lines().find_map(|l| l.strip_prefix("SigCgt:"))?;
        u64::from_str_radix(line.trim(), 16).ok()
    };
    wait_for(&format!("{pid}'s signal handlers"), PATIENCE, || {
        caught()
            .filter(|mask| signals.iter().all(|s| mask & (1 << (s - 1)) != 0))
            .map(|_| ())
    });
}

const SIGHUP: u32 = 1;
const SIGTERM: u32 = 15;

/// Whether `child` is still running after a short grace (a negative check, bounded at 100 ms).
fn still_running(child: &mut std::process::Child) -> bool {
    std::thread::sleep(Duration::from_millis(100));
    child.try_wait().unwrap().is_none()
}

#[test]
fn emit_lines_and_split_corpus() {
    let out = Command::new(EMIT).args(["--lines", "300"]).output().unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout, lines(300));
    let out = Command::new(EMIT).arg("--split-corpus").output().unwrap();
    assert_eq!(out.stdout, split_stream().concat());
    let out = Command::new(EMIT).args(["--text", r"a\e[1mb\n"]).output().unwrap();
    assert_eq!(out.stdout, b"a\x1b[1mb\n");
    let a = Command::new(EMIT)
        .args(["--ansi-mix", "5000", "--seed", "3"])
        .output()
        .unwrap();
    let b = Command::new(EMIT)
        .args(["--ansi-mix", "5000", "--seed", "3"])
        .output()
        .unwrap();
    assert_eq!((a.stdout.len(), &a.stdout), (5000, &b.stdout));
    for bad in [
        &["--lines"][..],
        &["--lines", "x"],
        &[],
        &["--lines", "1", "--split-corpus"],
        &["--hold-at", "3", "--lines", "1"],
    ] {
        let out = Command::new(EMIT).args(bad).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{bad:?}");
    }
}

#[test]
fn emit_holds_mid_csi_until_released() {
    let dir = Dir::new("hold");
    let fifo = dir.0.join("release");
    mkfifo(&fifo).unwrap();
    let at = split_hold_mid_csi();
    let mut child = Command::new(EMIT)
        .args([
            "--split-corpus",
            "--hold-at",
            &at.to_string(),
            "--release",
            fifo.to_str().unwrap(),
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut held = vec![0u8; at];
    stdout.read_exact(&mut held).unwrap();
    assert!(held.ends_with(format!("{BEFORE_HOLD}\n\x1b[3").as_bytes()));
    let mut writer = wait_for("the hold point", PATIENCE, || open_writer_nonblocking(&fifo).ok());
    assert!(still_running(&mut child), "held until released");
    writer.write_all(b"go\n").unwrap();
    drop(writer);
    let mut rest = Vec::new();
    stdout.read_to_end(&mut rest).unwrap();
    assert_eq!(rest, b"1mHello\x1b[0m\n");
    assert!(wait_status(&mut child).success());
}

#[test]
fn test_block_releases_on_eof_and_signals() {
    let dir = Dir::new("block");
    let fifo = dir.0.join("p");
    mkfifo(&fifo).unwrap();
    // The test end holds read+write, so the reader's open never blocks and EOF comes when it closes.
    let holder = fs::OpenOptions::new().read(true).write(true).open(&fifo).unwrap();
    let mut child = Command::new(BLOCK).arg(&fifo).spawn().unwrap();
    assert!(still_running(&mut child));
    drop(holder);
    assert_eq!(wait_status(&mut child).code(), Some(0));

    let signal = |child: &std::process::Child, sig| {
        let start = procs::start_time(child.id()).unwrap();
        assert!(match sig {
            "TERM" => procs::sigterm(child.id(), start),
            _ => Command::new("kill")
                .args(["-HUP", &child.id().to_string()])
                .status()
                .unwrap()
                .success(),
        });
    };
    let mut plain = Command::new(BLOCK).spawn().unwrap();
    wait_handlers(plain.id(), &[SIGHUP, SIGTERM]);
    signal(&plain, "HUP");
    assert_eq!(wait_status(&mut plain).code(), Some(0), "SIGHUP releases");

    let mut ignoring = Command::new(BLOCK).arg("--ignore-hup").spawn().unwrap();
    wait_handlers(ignoring.id(), &[SIGHUP, SIGTERM]);
    signal(&ignoring, "HUP");
    assert!(still_running(&mut ignoring), "--ignore-hup ignores SIGHUP");
    signal(&ignoring, "TERM");
    assert_eq!(wait_status(&mut ignoring).code(), Some(0), "SIGTERM releases");

    let out = Command::new(BLOCK).args(["--bogus"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let out = Command::new(BLOCK).arg(dir.0.join("missing")).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

/// A fake `<h>` with `zk-fake-harness` installed as `name`.
fn fake_home(tag: &str, name: &str) -> (Dir, PathBuf) {
    let dir = Dir::new(tag);
    fs::create_dir_all(dir.0.join("fakebin")).unwrap();
    fs::create_dir_all(dir.0.join("fake")).unwrap();
    let program = dir.0.join("fakebin").join(name);
    fs::hard_link(FAKE, &program)
        .or_else(|_| fs::copy(FAKE, &program).map(|_| ()))
        .unwrap();
    (dir, program)
}

fn launches(home: &Path) -> Vec<Value> {
    fs::read_to_string(home.join("fake.log"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn fake_harness_runs_its_planned_script() {
    let (dir, claude) = fake_home("fake", "claude");
    let h = &dir.0;
    fs::write(
        h.join("fake/plan.toml"),
        "[[launch]]\nharness = \"claude\"\nargv = [\"--session-id\", \"*\", \"**\"]\nscript = \"turn.zkfake\"\ntimes = 1\n\
         [default]\nscript = \"idle.zkfake\"\n",
    )
    .unwrap();
    fs::write(
        h.join("fake/turn.zkfake"),
        "# a turn\nsession create\nemit 7501 state=working app=claude\nprint hi there\nlines 2\nemit 133 D;0\n\
         emit 7501 state=blocked msg=\"Allow edit?\"\nexit 0\n",
    )
    .unwrap();
    fs::write(h.join("fake/idle.zkfake"), "session require\nprint resumed\nexit 4\n").unwrap();

    let out = Command::new(&claude)
        .args(["--session-id", "U1", "fix the login bug"])
        .env("ZOOKEEPR_TERMINAL_ID", "t_1")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let mut expected = osc("7501", "state=working:app=claude");
    expected.extend_from_slice(b"hi there\n1\n2\n");
    expected.extend(osc("133", "D;0"));
    expected.extend(osc("7501", &format!("state=blocked:msg={}", base64(b"Allow edit?"))));
    assert_eq!(out.stdout, expected);
    assert!(h.join("fake/sessions/U1").is_dir());

    // The `[[launch]]` entry is used up: a second launch takes the default, which requires the session.
    let resumed = Command::new(&claude)
        .args(["--resume", "U1"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        (resumed.status.code(), resumed.stdout.as_slice()),
        (Some(4), &b"resumed\n"[..])
    );
    let missing = Command::new(&claude)
        .args(["--resume", "U2"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no such session: U2"));

    let log = launches(h);
    assert_eq!(log.len(), 3);
    assert_eq!(log[0]["name"], "claude");
    assert_eq!(
        log[0]["argv"],
        serde_json::json!(["--session-id", "U1", "fix the login bug"])
    );
    assert_eq!(log[0]["script"], "turn.zkfake");
    assert_eq!(log[0]["env"]["ZOOKEEPR_TERMINAL_ID"], "t_1");
    assert_eq!(log[0]["stdin_bytes_first_50ms"], 0);
    assert!(log[0]["start_time"].as_u64().is_some());
    assert_eq!(log[1]["script"], "idle.zkfake");
}

#[test]
fn fake_harness_waits_on_its_control_channel() {
    let (dir, pi) = fake_home("ctl", "pi");
    let h = &dir.0;
    fs::write(h.join("fake/plan.toml"), "[default]\nscript = \"ctl.zkfake\"\n").unwrap();
    fs::write(
        h.join("fake/ctl.zkfake"),
        "print one\nwait ctl turn\nprint two\nexit 3\n",
    )
    .unwrap();
    let mut child = Command::new(&pi)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let ctl = h.join(format!("fake/{pid}.ctl"));
    let mut writer = wait_for("the fake's ctl reader", PATIENCE, || open_writer_nonblocking(&ctl).ok());
    writer.write_all(b"emit 2 ad hoc\nnext\n").unwrap();
    drop(writer);
    let mut out = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut out).unwrap();
    assert_eq!(wait_status(&mut child).code(), Some(3));
    let mut expected = b"one\n".to_vec();
    expected.extend(osc("2", "ad hoc"));
    expected.extend_from_slice(b"two\n");
    assert_eq!(out, expected);
}

#[test]
fn fake_harness_help_and_errors() {
    let (dir, codex) = fake_home("help", "codex");
    let h = &dir.0;
    let help = |h: &Path| Command::new(h.join("fakebin/codex")).arg("--help").output().unwrap();
    assert!(!String::from_utf8_lossy(&help(h).stdout).contains("--no-daemon"));
    fs::write(h.join("fake/plan.toml"), "[codex]\nhelp_lists_no_daemon = true\n").unwrap();
    let out = help(h);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("--no-daemon"));
    // No script for a launch, and a missing 7577 fixture, are errors with a message.
    let out = Command::new(&codex).arg("x").stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no script"));
    fs::write(h.join("fake/plan.toml"), "[default]\nscript = \"s.zkfake\"\n").unwrap();
    fs::write(
        h.join("fake/s.zkfake"),
        "emit 7577 0b4c5c1e-1111-4222-8333-444455556666\n",
    )
    .unwrap();
    let out = Command::new(&codex).stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no recorded 7577 fixture"));
    fs::write(h.join("fake/7577.fixture"), "saved-chat;id={uuid}\n").unwrap();
    let out = Command::new(&codex).stdin(Stdio::null()).output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        out.stdout,
        osc("7577", "saved-chat;id=0b4c5c1e-1111-4222-8333-444455556666")
    );
    // Outside `<h>/fakebin/` the fake refuses to run.
    let stray = Command::new(FAKE).stdin(Stdio::null()).output().unwrap();
    assert_eq!(stray.status.code(), Some(2));
}
