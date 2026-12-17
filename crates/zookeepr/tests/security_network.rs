//! INT-14 · network security (D45, D52; AC-SEC-08, AC-SEC-14, AC-USE-43): the daemon, its bridges and the
//! statusline reporter never own an inet socket, and an isolated daemon without `ZOOKEEPR_ALLOW_NETWORK` makes no
//! outbound connection and starts no `gh`. Linux: socket inodes of `/proc/<pid>/fd` against `/proc/net/*`, and
//! `strace` for the short-lived reporter and the isolated daemon. The isolated daemon is the `test-hooks` build
//! without a `<h>/test/http.json` script, which takes the production transport choice. Helpers come from
//! `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_proto::msg::Reply;
use zookeepr_testkit::fs_audit::strace;
use zookeepr_testkit::usage::{CLAUDE_URL, claude_200, claude_credentials, http_calls, http_script};
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, PATIENCE, POLL, TestApp, eventually, wait_for};

const LIMITS: &str = r#"{"rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":4102444800}}}"#;

/// The socket inodes in this network namespace's inet tables (TCP and UDP, v4 and v6).
fn inet_inodes() -> BTreeSet<u64> {
    ["tcp", "tcp6", "udp", "udp6"]
        .iter()
        .filter_map(|t| std::fs::read_to_string(format!("/proc/net/{t}")).ok())
        .flat_map(|text| {
            text.lines()
                .skip(1)
                .filter_map(|l| l.split_whitespace().nth(9)?.parse().ok())
                .collect::<Vec<u64>>()
        })
        .collect()
}

/// The socket inodes `pid` holds.
fn socket_inodes(pid: u32) -> Vec<u64> {
    std::fs::read_dir(format!("/proc/{pid}/fd"))
        .unwrap_or_else(|err| panic!("/proc/{pid}/fd: {err}"))
        .flatten()
        .filter_map(|fd| std::fs::read_link(fd.path()).ok())
        .filter_map(|target| {
            let target = target.to_string_lossy().into_owned();
            target.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok()
        })
        .collect()
}

#[track_caller]
fn assert_no_inet(who: &str, pid: u32) {
    let inet = inet_inodes();
    let mine = socket_inodes(pid);
    assert!(!mine.is_empty(), "{who} ({pid}) holds sockets (its Unix ones)");
    let bad: Vec<&u64> = mine.iter().filter(|i| inet.contains(i)).collect();
    assert!(bad.is_empty(), "{who} ({pid}) owns inet sockets {bad:?}");
}

/// The daemon and the app's bridge after `traffic`.
fn check(inst: &Instance, app: &TestApp) {
    assert_no_inet("the daemon", inst.daemon().pid);
    assert_no_inet("the bridge", app.pid());
}

fn session(inst: &Instance) -> TestApp {
    let mut app = TestApp::connect(inst);
    app.subscribe();
    let t = app.shell("");
    let stream = app.attach(&t, 80, 24, true);
    app.until_painted(stream);
    inst.cli().args(["core", "status"]).run().assert_ok();
    inst.cli().args(["project", "list"]).run().assert_ok();
    app
}

/// Runs `cmd` under `strace -f` for `trace` into `<log>.<pid>` files; returns their text once it ended.
fn traced(cmd: &mut Command, log: &Path, trace: &str) -> (std::process::Output, String) {
    let program = cmd.get_program().to_owned();
    let args: Vec<_> = cmd.get_args().map(ToOwned::to_owned).collect();
    let envs: Vec<_> = cmd
        .get_envs()
        .map(|(k, v)| (k.to_owned(), v.map(ToOwned::to_owned)))
        .collect();
    let mut wrapped = Command::new(strace());
    wrapped
        .args(["-f", "-qq", "-e", &format!("trace={trace}"), "-o"])
        .arg(log)
        .arg(program)
        .args(args);
    wrapped.env_clear();
    for (k, v) in envs {
        if let Some(v) = v {
            wrapped.env(k, v);
        }
    }
    if let Some(dir) = cmd.get_current_dir() {
        wrapped.current_dir(dir);
    }
    wrapped
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = wrapped.spawn().expect("strace");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(LIMITS.as_bytes())
        .expect("stdin");
    let out = child.wait_with_output().expect("traced run");
    (out, std::fs::read_to_string(log).unwrap_or_default())
}

fn inet_lines(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|l| l.contains("AF_INET") || l.contains("PF_INET"))
        .collect()
}

#[test]
fn no_inet_listeners() {
    let inst = Instance::builder().build();
    let app = session(&inst);
    check(&inst, &app);
}

#[test]
fn no_inet_listeners_after_usage_traffic() {
    let inst = Instance::builder().build();
    claude_credentials(&inst);
    http_script(&inst, &json!({"claude": [claude_200(42.0, 18.0)]}));
    let mut app = session(&inst);
    let (_, reply) = app.call_op("usage.refresh", json!({}));
    assert!(matches!(reply, Reply::Ok(_)), "{reply:?}");
    assert!(
        http_calls(&inst, CLAUDE_URL) >= 1,
        "the refresh went through the fixture transport"
    );
    for n in 1..=2 {
        let mut reporter = inst.command(inst.zookeepr());
        reporter
            .args(["usage", "report-claude"])
            .env("ZOOKEEPR_TERMINAL_ID", format!("t_0000000{n}"));
        let log = inst.path(&format!("test/reporter-{n}.strace"));
        let (out, trace) = traced(&mut reporter, &log, "socket,bind,listen,connect");
        assert!(out.status.success(), "{out:?}");
        assert!(
            trace.contains("AF_UNIX"),
            "the reporter posted over the core socket: {trace}"
        );
        assert_eq!(
            inet_lines(&trace),
            Vec::<&str>::new(),
            "the reporter used an inet socket"
        );
    }
    check(&inst, &app);
}

/// Starts `core serve` for `inst` directly under `strace -f -ff` (`trace`), logs at `<log>.<pid>`; returns once
/// it serves.
fn serve_traced(inst: &Instance, log: &Path, trace: &str) -> std::process::Child {
    let mut cmd = inst.command(strace());
    cmd.args(["-f", "-ff", "-qq", "-e", &format!("trace={trace}"), "-o"])
        .arg(log)
        .arg(inst.zookeepr())
        .args(["core", "serve"])
        .envs(inst.bootstrap().iter().map(|(k, v)| (k, v)))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = cmd.spawn().expect("strace core serve");
    let start = Instant::now();
    while !RawConn::welcomes(inst.socket()) {
        assert!(
            start.elapsed() < PATIENCE,
            "core serve did not come up: {}",
            inst.core_log()
        );
        std::thread::sleep(POLL);
    }
    child
}

fn logs(prefix: &Path) -> Vec<PathBuf> {
    let dir = prefix.parent().expect("log dir");
    let name = prefix.file_name().expect("log name").to_string_lossy().into_owned();
    std::fs::read_dir(dir)
        .expect("log dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(&format!("{name}.")))
        })
        .collect()
}

#[test]
fn isolated_mode_no_outbound() {
    let inst = Instance::builder().build();
    claude_credentials(&inst);
    let prefix = inst.path("test/serve.strace");
    let mut tracer = serve_traced(&inst, &prefix, "connect,execve");
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    app.ok("app.view", json!({"visible": true, "focused": true}));
    let (_, reply) = app.call_op("usage.refresh", json!({}));
    let Reply::Ok(result) = reply else {
        panic!("usage.refresh: {reply:?}")
    };
    let readings = result["readings"].as_array().expect("readings");
    for provider in ["claude", "codex"] {
        let r: &Value = readings
            .iter()
            .find(|r| r["provider"] == provider)
            .unwrap_or_else(|| panic!("{provider}: {result}"));
        assert_eq!(r["failure"], "unavailable", "{result}");
    }
    inst.cli().args(["core", "stop"]).run().assert_ok();
    drop(app);
    let status = wait_for("the traced daemon ends", PATIENCE, || {
        tracer.try_wait().expect("try_wait")
    });
    assert!(status.success(), "{status}");
    let logs = logs(&prefix);
    assert!(!logs.is_empty(), "strace wrote no log");
    for log in logs {
        let text = std::fs::read_to_string(&log).expect("strace log");
        let bad: Vec<&str> = text
            .lines()
            .filter(|l| {
                (l.starts_with("connect(") && (l.contains("AF_INET") || l.contains("AF_INET6")))
                    || (l.starts_with("execve(") && l.split('"').nth(1).is_some_and(|p| p.ends_with("/gh")))
            })
            .collect();
        assert!(bad.is_empty(), "{}: {bad:?}", log.display());
    }
    eventually("no core serve remains", Duration::from_secs(5), || {
        inst.serve_processes().is_empty()
    });
}
