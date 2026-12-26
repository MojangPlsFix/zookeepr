//! The daemon-owned WSL keeper on plain Linux (M1.W4; AC-WSL-37 – 42, AC-WSL-58; INT-13): a `core serve` with
//! `WSL_DISTRO_NAME=Test` is a WSL daemon, and the fake interop launcher (`ZOOKEEPR_TEST_INTEROP_LAUNCHER`, a
//! `test-hooks` hook) runs in place of `wsl.exe`: it records its argv, `WSL_INTEROP`, pid and session, then runs
//! the keeper part of the argv locally (or holds it, never runs it, or is missing). The real-WSL legs are the S5
//! checklists (`docs/spikes/d-wsl.md`).
#![cfg(all(unix, feature = "test-hooks"))]

use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr::core::keeper::{INIT_INTEROP, wsl_exe};
use zookeepr::layout::RealFacts;
use zookeepr_proto::frame::{Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::layout::{Env, Inputs, Layout, Platform, resolve};
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};
use zookeepr_testkit::FakeHarness;

const DEADLINE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(10);
/// What the daemon inherited: a session's interop socket, which the keeper launch must never use (P1).
const INHERITED_INTEROP: &str = "/run/WSL/77_interop";

/// The fake interop launcher: `$1` is `<wsl.exe>`, then `-d Test --exec`, then the keeper command.
const FAKE: &str = r#"#!/bin/sh
d="$ZK_FAKE_DIR"
n=$(ls "$d" | grep -c '^launch-')
{
  echo "pid $$"
  echo "sid $(cut -d' ' -f6 /proc/$$/stat)"
  echo "interop $WSL_INTEROP"
  for a in "$@"; do echo "arg $a"; done
} > "$d/.tmp-$$"
mv "$d/.tmp-$$" "$d/launch-$n"
mode=$(cat "$d/mode" 2>/dev/null)
[ "$mode" = never ] && exit 0
while [ "$mode" = hold ] && [ ! -e "$d/release" ]; do sleep 0.02; done
shift 4
exec "$@"
"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Launcher {
    /// Runs the keeper (or holds it / never runs it, per the `mode` file).
    Fake,
    /// The hook names a file that does not exist: every launch fails with `ENOENT`.
    Missing,
}

struct Home {
    root: PathBuf,
    layout: Layout,
    fake: PathBuf,
    env: Vec<(&'static str, String)>,
    /// Daemons this test started directly; killed on drop if still running.
    children: Vec<Child>,
}

/// One launch the fake recorded.
#[derive(Debug)]
struct Launch {
    pid: u32,
    sid: u32,
    interop: String,
    args: Vec<String>,
}

impl Home {
    fn new(interop: bool, launcher: Launcher, virtual_clock: bool) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkwk-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let fake = root.join("fake");
        for dir in [root.join("fakehome"), root.join("test"), fake.clone()] {
            std::fs::create_dir_all(dir).expect("dirs");
        }
        let script = root.join("fakebin").join("wsl-launcher");
        std::fs::create_dir_all(script.parent().expect("parent")).expect("fakebin");
        std::fs::write(&script, FAKE).expect("fake launcher");
        Command::new("chmod").arg("755").arg(&script).status().expect("chmod");
        // A `claude` for `agent spawn` (AC-WSL-58), first on the daemon's `PATH`.
        FakeHarness::install_at(&root, &zookeepr_testkit::bin("zk-fake-harness"), &["claude"]);
        let path = format!("{}:/usr/bin:/bin", root.join("fakebin").to_str().expect("utf-8"));
        let hook = match launcher {
            Launcher::Fake => script,
            Launcher::Missing => root.join("fakebin").join("missing"),
        };
        let root_str = root.to_str().expect("utf-8 temp dir").to_owned();
        let mut env = vec![
            ("ZOOKEEPR_HOME", root_str.clone()),
            ("HOME", format!("{root_str}/fakehome")),
            ("PATH", path.clone()),
            ("WSL_DISTRO_NAME", "Test".to_owned()),
        ];
        if interop {
            env.push(("WSL_INTEROP", INHERITED_INTEROP.to_owned()));
        }
        // What an autostarted daemon gets beyond the launcher's allowlist (AC-CORE-47).
        let mut extra = vec![
            (
                "ZOOKEEPR_TEST_INTEROP_LAUNCHER",
                hook.to_str().expect("utf-8").to_owned(),
            ),
            ("ZK_FAKE_DIR", fake.to_str().expect("utf-8").to_owned()),
            ("PATH", path),
        ];
        if virtual_clock {
            extra.push(("ZOOKEEPR_TEST_CLOCK", "virtual".to_owned()));
            std::fs::write(root.join("test/clock.json"), r#"{"now_ms":1765612300000}"#).expect("clock");
        }
        let toml: String = extra.iter().map(|(k, v)| format!("{k} = '{v}'\n")).collect();
        std::fs::write(root.join("test/bootstrap.toml"), format!("[env]\n{toml}")).expect("bootstrap");
        env.extend(extra.into_iter().filter(|(k, _)| *k != "PATH"));
        let mut layout_env = Env::new();
        layout_env.insert("ZOOKEEPR_HOME", &root_str);
        let layout = resolve(&Inputs {
            platform: Platform::Wsl,
            env: &layout_env,
            cwd: "/",
            facts: &RealFacts::new(),
        })
        .expect("layout");
        Self {
            root,
            layout,
            fake,
            env,
            children: Vec::new(),
        }
    }

    fn set_mode(&self, mode: &str) {
        std::fs::write(self.fake.join("mode"), mode).expect("mode");
    }

    fn command(&self, args: &[&str]) -> Command {
        // The `test-hooks` copy from `just e2e-build` (testkit's bin dir), never `CARGO_BIN_EXE_zookeepr`: a
        // concurrent plain build overwrites `target/debug/zookeepr` with one that ignores the fake launcher and the
        // virtual clock (and would launch the real `wsl.exe`).
        let mut cmd = Command::new(zookeepr_testkit::bin("zookeepr"));
        cmd.args(args)
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (*k, v.as_str())))
            .current_dir(&self.root)
            .stdin(Stdio::null());
        cmd
    }

    /// Starts `core serve` directly and waits until it welcomes an (uncounted) `reporter`.
    fn serve(&mut self) -> u32 {
        let child = self
            .command(&["core", "serve"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn core serve");
        let pid = child.id();
        self.children.push(child);
        wait_until("core serve answers", || Client::try_connect(self, "reporter").is_some());
        pid
    }

    fn cli(&self, args: &[&str]) -> (Value, i32) {
        let Output { status, stdout, .. } = self.command(args).output().expect("run cli");
        let text = String::from_utf8(stdout).expect("utf-8");
        let value = serde_json::from_str(text.trim()).unwrap_or_else(|_| panic!("{args:?} printed {text:?}"));
        (value, status.code().expect("exit code"))
    }

    fn status_now(&self) -> Option<Value> {
        let (v, code) = self.cli(&["core", "status"]);
        (code == 0 && v["result"]["running"] == true).then(|| v["result"].clone())
    }

    fn status(&self) -> Value {
        self.status_now().expect("core status")
    }

    fn persistence(&self) -> Value {
        self.status()["persistence"].clone()
    }

    fn wait_persistence(&self, expected: &str) {
        wait_until(&format!("persistence {expected}"), || self.persistence() == expected);
    }

    /// `terminal new` (a shell); returns the result's `persistence`.
    fn terminal_new(&self) -> Value {
        // A terminal belongs to a project (2026-12-14).
        let dir = self.root.join("project");
        std::fs::create_dir_all(&dir).expect("project dir");
        let dir = dir.to_str().expect("utf-8");
        let (added, code) = self.cli(&["project", "add", "--folder", dir]);
        assert_eq!((code, &added["ok"]), (0, &json!(true)), "{added}");
        let (v, code) = self.cli(&["terminal", "new", "--cwd", dir]);
        assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
        v["result"]["persistence"].clone()
    }

    fn launches(&self) -> Vec<Launch> {
        let mut launches = Vec::new();
        while let Ok(text) = std::fs::read_to_string(self.fake.join(format!("launch-{}", launches.len()))) {
            let field = |key: &str| {
                text.lines()
                    .find_map(|l| l.strip_prefix(key).and_then(|v| v.strip_prefix(' ')))
                    .unwrap_or_default()
                    .to_owned()
            };
            launches.push(Launch {
                pid: field("pid").parse().expect("pid"),
                sid: field("sid").trim().parse().expect("sid"),
                interop: field("interop"),
                args: text
                    .lines()
                    .filter_map(|l| l.strip_prefix("arg "))
                    .map(str::to_owned)
                    .collect(),
            });
        }
        launches
    }

    fn wait_launches(&self, n: usize) -> Vec<Launch> {
        wait_until(&format!("{n} launches"), || self.launches().len() >= n);
        self.launches()
    }

    /// Lines of `core.log` containing `needle` (the daemon writes them before the call that caused them returns).
    fn log_count(&self, needle: &str) -> usize {
        std::fs::read_to_string(self.layout.core_log())
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains(needle))
            .count()
    }

    fn stop(&self) {
        let (v, code) = self.cli(&["core", "stop"]);
        assert_eq!(code, 0, "{v}");
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if self.status_now().is_some() {
            let _ = self.command(&["core", "stop"]).output();
        }
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[track_caller]
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < DEADLINE, "timed out waiting for {what}");
        thread::sleep(POLL);
    }
}

/// Whether `pid` runs (a zombie does not).
fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit(')')
            .next()
            .is_some_and(|rest| !rest.trim_start().starts_with('Z'))
    })
}

/// `pid`'s session id.
fn sid(pid: &str) -> u32 {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("stat");
    let rest = stat.rsplit(')').next().expect("stat fields");
    rest.split_whitespace().nth(3).expect("sid").parse().expect("number")
}

/// Asserts `pid` is gone within 1 s.
#[track_caller]
fn gone_within_1s(pid: u32) {
    let start = Instant::now();
    while alive(pid) {
        assert!(start.elapsed() < Duration::from_secs(1), "keeper {pid} still runs");
        thread::sleep(POLL);
    }
}

fn kill9(pid: u32) {
    let status = Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .status()
        .expect("kill");
    assert!(status.success());
}

/// A wire client of the daemon under test.
struct Client {
    sock: UnixStream,
    next: u64,
    welcome: Value,
}

impl Client {
    fn try_connect(home: &Home, role: &str) -> Option<Client> {
        let sock = UnixStream::connect(&home.layout.socket).ok()?;
        sock.set_read_timeout(Some(DEADLINE)).expect("timeout");
        let mut c = Client {
            sock,
            next: 1,
            welcome: Value::Null,
        };
        c.send(&json!({"hello":{"proto":PROTO,"client":role,"build":"t"}}));
        let Some(DaemonMsg::Welcome(welcome)) = c.recv() else {
            return None;
        };
        c.welcome = serde_json::to_value(welcome).expect("welcome");
        Some(c)
    }

    fn connect(home: &Home, role: &str) -> Client {
        Client::try_connect(home, role).expect("welcomed")
    }

    fn send(&mut self, msg: &Value) {
        let _ = write_frame(&mut self.sock, 0, Kind::Msg, &serde_json::to_vec(msg).expect("json"));
    }

    fn recv(&mut self) -> Option<DaemonMsg> {
        match read_frame(&mut self.sock, Origin::Daemon) {
            Ok(Some(frame)) => Some(decode_daemon_msg(frame.payload()).expect("message")),
            _ => None,
        }
    }

    fn call(&mut self, m: &str, p: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"id":id,"m":m,"p":p}));
        loop {
            match self.recv().unwrap_or_else(|| panic!("{m} answered")) {
                DaemonMsg::Response(r) if r.id == id => match r.reply {
                    Reply::Ok(v) => return v,
                    other => panic!("{m}: {other:?}"),
                },
                _ => {}
            }
        }
    }

    /// Advances the daemon's virtual clock; returns once every timer due by then has fired.
    fn advance(&mut self, ms: u64) {
        self.call("test.clock", json!({"advance_ms":ms}));
    }
}

/// The keeper argv the daemon of `home` must launch: `<wsl.exe> -d Test --exec env ZOOKEEPR_HOME=<h> <bin> core
/// keepalive`, with `<wsl.exe>` under the probed automount root and `<bin>` the daemon's own executable.
fn expected_argv(home: &Home, daemon_pid: u32) -> Vec<String> {
    let bin = std::fs::read_link(format!("/proc/{daemon_pid}/exe")).expect("daemon exe");
    let root = zookeepr::env::sys::automount_root();
    vec![
        wsl_exe(&root),
        "-d".to_owned(),
        "Test".to_owned(),
        "--exec".to_owned(),
        "env".to_owned(),
        format!("ZOOKEEPR_HOME={}", home.root.display()),
        bin.to_string_lossy().into_owned(),
        "core".to_owned(),
        "keepalive".to_owned(),
    ]
}

fn assert_detached_keeper(home: &Home, launch: &Launch) {
    let daemon_pid = home.status()["pid"].as_u64().expect("pid");
    let daemon_pid = u32::try_from(daemon_pid).expect("pid");
    assert_eq!(launch.args, expected_argv(home, daemon_pid));
    assert_eq!(launch.interop, INIT_INTEROP, "never the inherited {INHERITED_INTEROP}");
    assert_ne!(
        launch.sid,
        sid(&daemon_pid.to_string()),
        "keeper shares the daemon's session"
    );
    assert_ne!(launch.sid, sid("self"), "keeper shares the starting shell's session");
}

#[test]
fn daemon_launches_one_detached_keeper() {
    // AC-WSL-37, started by a CLI autostart.
    let home = Home::new(true, Launcher::Fake, false);
    let (v, code) = home.cli(&["terminal", "list"]);
    assert_eq!(code, 0, "{v}");
    home.wait_persistence("durable");
    let launches = home.launches();
    assert_eq!(launches.len(), 1, "{launches:?}");
    assert_detached_keeper(&home, &launches[0]);
    assert!(
        alive(launches[0].pid),
        "the keeper outlives the CLI that started the daemon"
    );
    // AC-WSL-42: `core stop` ends the keeper within 1 s.
    home.stop();
    gone_within_1s(launches[0].pid);
    assert_eq!(home.launches().len(), 1, "a stopping daemon launches nothing more");

    // Started by `core connect` (the app's bridge).
    let home = Home::new(true, Launcher::Fake, false);
    let mut bridge = home
        .command(&["core", "connect"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .expect("bridge");
    wait_until("the bridge's daemon", || home.status_now().is_some());
    home.wait_persistence("durable");
    drop(bridge.stdin.take());
    bridge.wait().expect("bridge exits");
    let launches = home.launches();
    assert_eq!(launches.len(), 1, "{launches:?}");
    assert_detached_keeper(&home, &launches[0]);
    assert!(alive(launches[0].pid), "the keeper outlives the bridge");
    home.stop();
    gone_within_1s(launches[0].pid);
}

#[test]
fn durable_only_after_keeper() {
    // AC-WSL-38: the fake launcher holds the keeper until released.
    let mut home = Home::new(true, Launcher::Fake, false);
    home.set_mode("hold");
    home.serve();
    home.wait_launches(1);
    assert_eq!(home.persistence(), "degraded");
    assert_eq!(home.terminal_new(), "degraded");
    let subscriber = Client::connect(&home, "reporter");
    assert_eq!(subscriber.welcome["persistence"], "degraded");
    std::fs::write(home.fake.join("release"), "").expect("release");
    home.wait_persistence("durable");
    assert_eq!(home.terminal_new(), "durable");
    assert_eq!(Client::connect(&home, "reporter").welcome["persistence"], "durable");
    let (list, _) = home.cli(&["terminal", "list"]);
    let terminals = list["result"].as_array().expect("`terminal list` returns the records");
    assert_eq!(terminals.len(), 2, "both terminals are listed: {list}");
    assert!(
        terminals.iter().all(|t| t["persistence"] == "durable"),
        "every record follows, the one created while degraded too: {list}"
    );
    home.stop();
}

/// Every terminal-creating result, `welcome` and `core.status` say `degraded`, and the calls succeed (AC-WSL-39).
fn assert_degraded_everywhere(home: &Home) {
    assert_eq!(home.persistence(), "degraded");
    assert_eq!(home.terminal_new(), "degraded");
    assert_eq!(Client::connect(home, "reporter").welcome["persistence"], "degraded");
}

#[test]
fn no_interop_degraded_everywhere() {
    // AC-WSL-39: `WSL_INTEROP` unset → nothing is launched, ever.
    let mut home = Home::new(false, Launcher::Fake, true);
    home.serve();
    assert_degraded_everywhere(&home);
    Client::connect(&home, "cli").advance(120_000);
    assert_eq!(home.launches().len(), 0);
    assert_eq!(home.log_count("keeper launched"), 0);
    let status = home.status();
    assert!(
        status["warnings"]
            .as_array()
            .expect("warnings")
            .contains(&json!("no_interop")),
        "{status}"
    );
    assert_eq!(
        status["persistence_note"],
        "Terminals in Test won't survive closing WSL windows (no keepalive: interop unavailable)."
    );
    home.stop();

    // The launcher fails with ENOENT.
    let mut home = Home::new(true, Launcher::Missing, false);
    home.serve();
    wait_until("the failed launch", || home.log_count("cannot launch the keeper") >= 1);
    assert_degraded_everywhere(&home);
    home.stop();

    // A launched keeper never connects: the launch fails at 30 s and is retried.
    let mut home = Home::new(true, Launcher::Fake, true);
    home.set_mode("never");
    home.serve();
    home.wait_launches(1);
    let mut clock = Client::connect(&home, "cli");
    clock.advance(29_999);
    assert_eq!(home.log_count("did not connect within 30 s"), 0);
    clock.advance(1);
    assert_eq!(home.log_count("did not connect within 30 s"), 1);
    assert_degraded_everywhere(&home);
    clock.advance(1_000);
    home.wait_launches(2);
    assert_eq!(home.persistence(), "degraded");
    home.stop();
}

/// `<root>/app`: a git repository with one commit, added as project `app`; returns its path.
fn add_repo(home: &Home) -> String {
    let repo = home.root.join("app");
    std::fs::create_dir_all(&repo).expect("repo dir");
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args([
                "-c",
                "user.name=zk",
                "-c",
                "user.email=zk@example.invalid",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .current_dir(&repo)
            .env("HOME", home.root.join("fakehome"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    let repo = repo.to_str().expect("utf-8").to_owned();
    let (v, code) = home.cli(&["project", "add", &repo]);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
    repo
}

/// `agent spawn` and `worktree create` succeed and their results say `degraded` (AC-WSL-58).
fn assert_agent_worktree_degraded(home: &Home) {
    let repo = add_repo(home);
    let (v, code) = home.cli(&["agent", "spawn", "claude", "--cwd", &repo]);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
    assert_eq!(v["result"]["persistence"], "degraded", "{v}");
    let (v, code) = home.cli(&["worktree", "create", "feat/x", "--project", "app"]);
    assert_eq!((code, &v["ok"]), (0, &json!(true)), "{v}");
    assert_eq!(v["result"]["persistence"], "degraded", "{v}");
}

#[test]
fn no_interop_degraded_agent_worktree() {
    // AC-WSL-58, with the interop launcher failing as in AC-WSL-39: `WSL_INTEROP` unset.
    let mut home = Home::new(false, Launcher::Fake, false);
    home.serve();
    assert_agent_worktree_degraded(&home);
    assert_eq!(home.launches().len(), 0);
    home.stop();

    // The launcher fails with ENOENT.
    let mut home = Home::new(true, Launcher::Missing, false);
    home.serve();
    wait_until("the failed launch", || home.log_count("cannot launch the keeper") >= 1);
    assert_agent_worktree_degraded(&home);
    home.stop();

    // A launched keeper that never connects.
    let mut home = Home::new(true, Launcher::Fake, true);
    home.set_mode("never");
    home.serve();
    home.wait_launches(1);
    assert_agent_worktree_degraded(&home);
    home.stop();
}

#[test]
fn second_keeper_refused() {
    // AC-WSL-40.
    let mut home = Home::new(true, Launcher::Fake, false);
    home.serve();
    home.wait_persistence("durable");
    let (v, code) = home.cli(&["core", "keepalive"]);
    assert_eq!(code, 3, "{v}");
    assert_eq!(v["refused"]["code"], "already", "{v}");
    assert_eq!(home.persistence(), "durable");
    let launches = home.launches();
    assert!(alive(launches[0].pid), "the first keeper stays connected");
    home.stop();
    gone_within_1s(launches[0].pid);
}

#[test]
fn keeper_relaunch_backoff() {
    // AC-WSL-41, on the virtual clock; a `cli` connection keeps the daemon from idling out.
    let mut home = Home::new(true, Launcher::Fake, true);
    home.serve();
    home.wait_persistence("durable");
    let mut clock = Client::connect(&home, "cli");
    let first = home.launches().remove(0);
    kill9(first.pid);
    home.wait_persistence("degraded");
    clock.advance(0);
    clock.advance(999);
    assert_eq!(home.log_count("keeper launched"), 1, "relaunched before 1 s");
    clock.advance(1);
    assert_eq!(home.log_count("keeper launched"), 2);
    home.wait_persistence("durable");

    // Every relaunch fails: the launcher is gone.
    let second = home.wait_launches(2).remove(1);
    let hook = home.root.join("fakebin/wsl-launcher");
    std::fs::rename(&hook, home.root.join("fakebin/gone")).expect("remove the launcher");
    kill9(second.pid);
    home.wait_persistence("degraded");
    clock.advance(0);
    let mut attempts = Vec::new();
    let mut now = 0;
    while attempts.len() < 6 {
        assert!(now < 200_000, "attempts so far at {attempts:?} ms");
        clock.advance(1_000);
        now += 1_000;
        if home.log_count("cannot launch the keeper") > attempts.len() {
            attempts.push(now);
        }
    }
    assert_eq!(attempts, [1_000, 3_000, 8_000, 18_000, 48_000, 78_000]);
    let gaps: Vec<u64> = attempts.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(gaps.iter().all(|&gap| gap >= 1_000), "{gaps:?}");
    assert!(gaps.windows(2).all(|w| w[1] >= w[0]), "gaps shrink: {gaps:?}");
    assert_eq!(home.persistence(), "degraded");
    assert_eq!(home.log_count("keeper launched"), 2);
    home.stop();
}

#[test]
fn no_keeper_boots_a_distro_that_stops() {
    // AC-WSL-41: `wsl.exe -d <distro>` would start again what `wsl --terminate` stops.
    let mut home = Home::new(true, Launcher::Fake, true);
    let boot = home.root.join("test/boot_id");
    let system = |ending: bool| std::fs::write(&boot, json!({"id": "A", "ending": ending}).to_string()).expect("boot");
    system(false);
    home.env
        .push(("ZOOKEEPR_TEST_BOOT_ID_FILE", boot.to_str().expect("utf-8").to_owned()));
    home.serve();
    home.wait_persistence("durable");
    let mut clock = Client::connect(&home, "cli");
    system(true);
    kill9(home.launches().remove(0).pid);
    home.wait_persistence("degraded");
    clock.advance(0);
    clock.advance(1_000);
    assert_eq!(home.log_count("the computer or the distro stops"), 1);
    assert_eq!(home.log_count("keeper launched"), 1);
    // It did not stop after all.
    system(false);
    clock.advance(2_000);
    home.wait_persistence("durable");
    home.stop();
}

#[test]
fn keeper_not_counted_and_exits_on_eof() {
    // AC-WSL-42: only the keeper (and an uncounted reporter) connected, 0 terminals.
    // Polled over the reporter's own connection: a CLI's counted connection, closed asynchronously, could move the
    // idle deadline.
    let mut home = Home::new(true, Launcher::Fake, true);
    let daemon = home.serve();
    let mut clock = Client::connect(&home, "reporter");
    wait_until("durable", || {
        clock.call("core.status", json!({}))["persistence"] == "durable"
    });
    let keeper = home.launches().remove(0);
    clock.advance(59_999);
    assert!(alive(daemon), "idle exit before 60 s");
    clock.advance(1);
    let child = &mut home.children[0];
    let start = Instant::now();
    while child.try_wait().expect("try_wait").is_none() {
        assert!(start.elapsed() < DEADLINE, "no idle exit at 60 s");
        thread::sleep(POLL);
    }
    gone_within_1s(keeper.pid);
}
