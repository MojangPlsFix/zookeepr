//! A core whose first caller ignores signals (`nohup`, a script's `&`, the autostart of a window manager) runs programs that
//! do not (AC-PTY-40). Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::path::Path;

use serde_json::Value;
use zookeepr_testkit::{Instance, PATIENCE, bin, eventually};

/// Whether a `sleep` of `seconds`, a number of this test's own, runs.
fn sleeps(seconds: u32) -> bool {
    let want = format!("sleep\0{seconds}\0");
    let mut dir = std::fs::read_dir("/proc").unwrap().flatten();
    dir.any(|entry| std::fs::read(entry.path().join("cmdline")).is_ok_and(|line| line == want.as_bytes()))
}

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// Those of the signals AC-PTY-40 names that the process ignores: `HUP`, `INT`, `QUIT`, `TERM`, `CHLD`, `TSTP`, `TTIN` and
/// `TTOU`. `PIPE` is ignored by every Rust program, and others may be the caller's (the C library has some of its own).
fn ignored(pid: &Value) -> u64 {
    let status = std::fs::read_to_string(Path::new("/proc").join(pid.to_string()).join("status")).unwrap();
    let mask = status.lines().find_map(|line| line.strip_prefix("SigIgn:")).unwrap();
    let named: u64 = [1, 2, 3, 15, 17, 20, 21, 22]
        .map(|signal| 1 << (signal - 1))
        .iter()
        .sum();
    u64::from_str_radix(mask.trim(), 16).unwrap() & named
}

#[test]
fn programs_end_by_ctrl_c_and_with_their_tab() {
    let inst = Instance::builder().build();
    let dir = inst.path("src/w");
    std::fs::create_dir_all(&dir).unwrap();
    let cwd = dir.to_string_lossy().into_owned();
    let ignore = "trap '' HUP INT QUIT TERM TSTP TTIN TTOU CHLD; exec \"$0\" \"$@\"";
    let started = inst
        .command("sh")
        .args(["-c", ignore])
        .arg(bin("zookeepr"))
        .args(["project", "add", "--folder", &cwd])
        .output()
        .unwrap();
    assert!(started.status.success(), "{started:?}");
    let core = ok(&inst, &["core", "status"])["pid"].clone();
    assert_eq!(
        ignored(&core),
        0,
        "what the core starts itself, such as git, gets every signal too"
    );

    let new = ["terminal", "new", "--cwd", &cwd, "--", "bash", "--norc", "-i"];
    let id = ok(&inst, &new)["id"].as_str().expect("an id").to_owned();
    let [first, second] = [1, 2].map(|n| 100_000 + 10 * std::process::id() + n);
    let run = |seconds: u32| {
        ok(&inst, &["terminal", "send", &id, &format!("sleep {seconds}")]);
        eventually("the program runs", PATIENCE, || sleeps(seconds));
    };
    run(first);
    ok(&inst, &["terminal", "send-key", &id, "ctrl+c"]);
    eventually("Ctrl+C ends it", PATIENCE, || !sleeps(first));
    run(second);
    ok(&inst, &["terminal", "close", &id, "--force"]);
    eventually("it ends with its tab", PATIENCE, || !sleeps(second));
}
