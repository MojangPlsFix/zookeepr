//! The kit's helper programs against real pipes and FIFOs (no daemon): `zk-emit` and `zk-test-block`
//! (`zk-fake-harness` has its own suite, `tests/fake_harness.rs`).
#![cfg(target_os = "linux")]

use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use zookeepr_testkit::block::{mkfifo, open_writer_nonblocking};
use zookeepr_testkit::emit::{BEFORE_HOLD, lines, split_hold_mid_csi, split_stream};
use zookeepr_testkit::{procs, wait_for};

/// Deadline of every wait here: a limit for a loaded machine (the whole workspace in parallel), never a pacing.
const PATIENCE: Duration = Duration::from_secs(120);

const EMIT: &str = env!("CARGO_BIN_EXE_zk-emit");
const BLOCK: &str = env!("CARGO_BIN_EXE_zk-test-block");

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
    let mut child = Command::new(BLOCK).arg(&fifo).spawn().unwrap();
    // This open returns once the child has opened its end, so it is there for the EOF.
    let writer = fs::OpenOptions::new().write(true).open(&fifo).unwrap();
    assert!(still_running(&mut child));
    drop(writer);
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

    let mut read = Command::new(BLOCK).stdout(Stdio::piped()).spawn().unwrap();
    wait_handlers(read.id(), &[SIGHUP, SIGTERM]);
    assert!(still_running(&mut read), "somebody can read its output");
    drop(read.stdout.take());
    assert_eq!(wait_status(&mut read).code(), Some(0), "it ends with whoever reads it");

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
