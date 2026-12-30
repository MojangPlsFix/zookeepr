//! M1.D10 runner behaviour against real subprocesses (Unix `sh`).
#![cfg(unix)]

use std::time::Duration;
use zookeepr::exec::{ExecError, ExecRequest, Pool, run};

fn sh(script: &str) -> ExecRequest {
    ExecRequest::new(["sh", "-c", script])
}

#[test]
fn captures_stdout_stderr_and_exit_code() {
    let out = run(sh("echo out; echo err >&2; exit 3")).unwrap();
    assert_eq!(out.code, Some(3));
    assert_eq!(out.stdout, "out\n");
    assert_eq!(out.stderr, "err\n");
    assert!(!out.stdout_truncated && !out.stderr_truncated);
}

#[test]
fn caps_output_and_appends_marker() {
    let out = run(sh("printf 0123456789; printf abcdefghij >&2").max_output(4)).unwrap();
    assert_eq!(out.stdout, "0123\n[truncated: 6 bytes dropped]");
    assert_eq!(out.stderr, "abcd\n[truncated: 6 bytes dropped]");
    assert!(out.stdout_truncated && out.stderr_truncated);
}

#[test]
fn huge_output_is_drained_so_the_child_finishes() {
    let out = run(sh("head -c 2000000 /dev/zero").max_output(10)).unwrap();
    assert_eq!(out.code, Some(0));
    assert!(out.stdout_truncated);
    assert!(out.stdout.contains("1999990 bytes dropped"));
}

#[test]
fn stdin_is_piped_and_closed() {
    let out = run(ExecRequest::new(["cat"]).stdin("hello\nworld")).unwrap();
    assert_eq!(out.stdout, "hello\nworld");
}

#[test]
fn large_stdin_does_not_deadlock_with_output() {
    let data = vec![b'x'; 1 << 20];
    let out = run(ExecRequest::new(["cat"]).stdin(data).max_output(16)).unwrap();
    assert!(out.stdout_truncated);
}

#[test]
fn absent_stdin_is_empty_not_inherited() {
    let out = run(ExecRequest::new(["cat"]).timeout(Duration::from_secs(5))).unwrap();
    assert_eq!(out.stdout, "");
}

#[test]
fn env_is_set_on_top_of_the_inherited_environment() {
    let out = run(sh(r#"printf '%s|%s|%s' "$ZK_A" "$ZK_B" "${PATH:+inherited}""#)
        .env("ZK_A", "1")
        .env("ZK_B", "x y"))
    .unwrap();
    assert_eq!(out.stdout, "1|x y|inherited");
}

#[test]
fn env_remove_drops_an_inherited_variable_before_env_is_applied() {
    let out = run(sh(r#"printf '%s|%s' "${HOME-unset}" "$ZK_A""#)
        .env_remove("HOME")
        .env("ZK_A", "1"))
    .unwrap();
    assert_eq!(out.stdout, "unset|1");
}

#[test]
fn elapsed_counts_the_run_not_the_queue_wait() {
    let pool = Pool::new(1).unwrap();
    let slow = pool.submit(sh("sleep 0.1"));
    let quick = pool.submit(sh("exit 0"));
    let slow = slow.wait().unwrap();
    let quick = quick.wait().unwrap();
    assert!(slow.elapsed >= Duration::from_millis(100), "{:?}", slow.elapsed);
    assert!(
        quick.elapsed < slow.elapsed,
        "queued {:?} vs {:?}",
        quick.elapsed,
        slow.elapsed
    );
}

#[test]
fn cwd_is_applied() {
    let dir = std::env::temp_dir().canonicalize().unwrap();
    let out = run(ExecRequest::new(["pwd"]).cwd(&dir)).unwrap();
    assert_eq!(out.stdout.trim_end(), dir.to_str().unwrap());
}

#[test]
fn nonexistent_binary_is_an_error() {
    let e = run(ExecRequest::new(["/definitely/not/a/binary-zk"])).unwrap_err();
    assert!(matches!(e, ExecError::Spawn(_)), "{e:?}");
    let e = run(ExecRequest::new(["zk-no-such-program-xyz"])).unwrap_err();
    assert!(matches!(e, ExecError::Spawn(_)), "{e:?}");
}

#[test]
fn empty_argv_is_an_error() {
    assert_eq!(
        run(ExecRequest::new(Vec::<String>::new())).unwrap_err(),
        ExecError::NoProgram
    );
}

#[test]
fn signalled_child_has_no_code() {
    let out = run(sh("kill -9 $$")).unwrap();
    assert_eq!(out.code, None);
}

fn pid_alive(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(s) => !s.rsplit(')').next().unwrap_or("").trim_start().starts_with('Z'),
        Err(_) => false,
    }
}

#[test]
fn timeout_kills_child_and_grandchildren() {
    let dir = tempfile_dir("timeout");
    let pidfile = dir.join("gc.pid");
    let script = format!("sleep 30 & echo $! > '{}'; wait", pidfile.display());
    let started = std::time::Instant::now();
    let e = run(sh(&script).timeout(Duration::from_millis(400))).unwrap_err();
    assert_eq!(e, ExecError::Timeout);
    assert!(started.elapsed() < Duration::from_secs(10));
    let pid: u32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
    let mut alive = true;
    for _ in 0..50 {
        alive = pid_alive(pid);
        if !alive {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!alive, "grandchild {pid} survived the timeout");
}

#[test]
fn background_grandchild_holding_pipes_does_not_hang_a_finished_command() {
    let started = std::time::Instant::now();
    let out = run(sh("echo done; sleep 30 &").timeout(Duration::from_secs(20))).unwrap();
    assert_eq!(out.stdout, "done\n");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn concurrency_is_bounded_at_two() {
    let dir = tempfile_dir("conc");
    let log = dir.join("log");
    let script = format!("printf s >> '{0}'; sleep 0.1; printf e >> '{0}'", log.display());
    let pool = Pool::new(4).unwrap();
    let pending: Vec<_> = (0..6).map(|_| pool.submit(sh(&script))).collect();
    for p in pending {
        assert_eq!(p.wait().unwrap().code, Some(0));
    }
    let (mut now, mut max) = (0i32, 0i32);
    for b in std::fs::read(&log).unwrap() {
        now += if b == b's' { 1 } else { -1 };
        max = max.max(now);
    }
    assert_eq!(max, 2, "expected exactly 2 children in flight at peak");
}

/// A folder that goes with the test.
struct Temp(std::path::PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl std::ops::Deref for Temp {
    type Target = std::path::Path;

    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

fn tempfile_dir(tag: &str) -> Temp {
    let dir = std::env::temp_dir().join(format!("zk-exec-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Temp(dir)
}

/// Copilot up to 1.0.117 stops at the end of its input, whatever it was asked: the pipe stays open until it has answered.
#[cfg(target_os = "linux")]
#[test]
fn a_dialogue_goes_on_with_each_answer_and_ends_with_the_last() {
    let ask = |script: &str| {
        let dialogue = zookeepr::exec::Dialogue {
            requests: vec![(1, b"one\n".to_vec()), (2, b"two\n".to_vec())],
            answered: |said, number| said.contains(&format!("answer {number}.")),
        };
        run(sh(script).dialogue(dialogue).timeout(Duration::from_secs(20))).unwrap()
    };
    // While it thinks, nothing comes and nothing ends (124).
    let think = "read q; timeout 0.1 head -c 1; echo \"$q $?\"; echo answer";
    let out = ask(&format!("{think} 1.; {think} 2.; read q || echo closed"));
    assert_eq!(out.stdout, "one 124\nanswer 1.\ntwo 124\nanswer 2.\nclosed\n");
    assert_eq!(out.code, Some(0));
    // One that stays after its last answer does not keep us, and one that ends early is no error.
    let stays = ask("echo answer 1. answer 2.; exec sleep 20");
    assert_eq!((stays.stdout.as_str(), stays.code), ("answer 1. answer 2.\n", None));
    assert!(stays.elapsed < Duration::from_secs(10), "{:?}", stays.elapsed);
    assert_eq!(ask("echo no").stdout, "no\n");
}
