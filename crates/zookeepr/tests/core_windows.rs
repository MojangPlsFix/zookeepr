//! The Windows core over its real `AF_UNIX` socket (D45, M1.T6): `zookeepr core serve` binds with user-only
//! DACLs on the run dir and the socket, `zookeepr core status` reaches it, `terminal.new` + `terminal.attach` run
//! a program on the bundled ConPTY and stream its output, a killed daemon's stale socket is replaced by the next
//! `core serve`, and `core stop` ends it. Each test has its own temp `ZOOKEEPR_HOME`.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use uds_windows::UnixStream;
use zookeepr::core::info::{DaemonInfo, env_info};
use zookeepr::ipc::server::{Config, CoreLock, Server};
use zookeepr::layout::{RealFacts, current_platform, prepare_run_dir};
use zookeepr_proto::frame::{Frame, Kind, Origin, read_frame, write_frame};
use zookeepr_proto::handshake::{PROTO, Persistence};
use zookeepr_proto::layout::{Env, Inputs, Layout, resolve};
use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::msg::{DaemonMsg, Reply, decode_daemon_msg};

const DEADLINE: Duration = Duration::from_secs(30);

struct Home {
    root: PathBuf,
    layout: Layout,
}

impl Home {
    fn new() -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "zkw-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("work")).unwrap();
        let mut env = Env::new();
        env.insert("ZOOKEEPR_HOME", root.to_str().unwrap());
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &env,
            cwd: "C:\\",
            facts: &RealFacts::new(),
        })
        .unwrap();
        Home { root, layout }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_zookeepr"));
        // Test daemons may run elevated (CI runners are; E2E.md §2.12 rule 10).
        zookeepr_testkit::outside_terminal(&mut cmd)
            .args(args)
            .env("ZOOKEEPR_HOME", &self.root)
            .env("ZOOKEEPR_ALLOW_ELEVATED", "1")
            .stdin(Stdio::null());
        cmd
    }

    fn serve(&self) -> Child {
        self.serve_with(&[])
    }

    /// `core serve` with `env` added, once it welcomes a client.
    fn serve_with(&self, env: &[(&str, &str)]) -> Child {
        let mut child = self
            .command(&["core", "serve"])
            .envs(env.iter().copied())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while Client::try_connect(self).is_none() {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("core serve exited early: {status}");
            }
            assert!(start.elapsed() < DEADLINE, "core serve never accepted");
            thread::sleep(Duration::from_millis(10));
        }
        child
    }

    fn cli(&self, args: &[&str]) -> (Value, i32) {
        let out = self.command(args).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let value = serde_json::from_str(text.trim())
            .unwrap_or_else(|_| panic!("cli printed {text:?}; stderr {}", String::from_utf8_lossy(&out.stderr)));
        (value, out.status.code().unwrap())
    }

    /// `<root>/work`, added as a folder project of the running daemon: a terminal belongs to a project.
    fn work(&self) -> PathBuf {
        let work = self.root.join("work");
        let (added, code) = self.cli(&["project", "add", "--folder", work.to_str().unwrap()]);
        assert_eq!(code, 0, "{added}");
        work
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn wait_exit(child: &mut Child) {
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < DEADLINE, "the daemon did not exit");
        thread::sleep(Duration::from_millis(10));
    }
}

struct Client {
    sock: UnixStream,
    next: u64,
    /// Data bytes per stream, paint and live.
    data: Vec<(u32, Vec<u8>)>,
}

impl Client {
    fn try_connect(home: &Home) -> Option<Client> {
        let sock = UnixStream::connect(&home.layout.socket).ok()?;
        sock.set_read_timeout(Some(DEADLINE)).unwrap();
        let mut client = Client {
            sock,
            next: 1,
            data: Vec::new(),
        };
        client.send(&json!({"hello":{"proto":PROTO,"client":"app","build":"t"}}));
        matches!(client.recv(), Some(DaemonMsg::Welcome(_))).then_some(client)
    }

    fn send(&mut self, msg: &Value) {
        write_frame(&mut self.sock, 0, Kind::Msg, &serde_json::to_vec(msg).unwrap()).unwrap();
    }

    /// The next stream-0 message; stream frames meanwhile are kept (and live data credited).
    fn recv(&mut self) -> Option<DaemonMsg> {
        loop {
            let frame = read_frame(&mut self.sock, Origin::Daemon).ok()??;
            if frame.kind() == Kind::Msg {
                return Some(decode_daemon_msg(frame.payload()).unwrap());
            }
            self.stream_frame(&frame);
        }
    }

    fn stream_frame(&mut self, frame: &Frame) {
        if frame.kind() == Kind::Data {
            self.data.push((frame.stream(), frame.payload().to_vec()));
            let credit = Frame::credit(frame.stream(), u32::try_from(frame.payload().len()).unwrap());
            std::io::Write::write_all(&mut self.sock, &credit.to_bytes()).unwrap();
        }
    }

    fn call(&mut self, m: &str, p: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"id":id,"m":m,"p":p}));
        loop {
            match self.recv().unwrap_or_else(|| panic!("{m}: connection closed")) {
                DaemonMsg::Response(r) if r.id == id => match r.reply {
                    Reply::Ok(v) => return v,
                    other => panic!("{m}: {other:?}"),
                },
                _ => {}
            }
        }
    }

    fn text(&self, stream: u32) -> String {
        let bytes: Vec<u8> = self
            .data
            .iter()
            .filter(|(s, _)| *s == stream)
            .flat_map(|(_, b)| b.clone())
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Reads stream frames until `stream` carried `what`.
    fn until_data(&mut self, stream: u32, what: &str) {
        let start = Instant::now();
        while !self.text(stream).contains(what) {
            assert!(
                start.elapsed() < DEADLINE,
                "{what:?} not on stream {stream}: {:?}",
                self.text(stream)
            );
            let frame = read_frame(&mut self.sock, Origin::Daemon).unwrap().expect("frame");
            self.stream_frame(&frame);
        }
    }
}

/// `icacls` of `path`: its ACE lines.
fn aces(path: &Path) -> Vec<String> {
    let out = Command::new("icacls").arg(path).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.lines()
        .map(|line| line.replace(&path.display().to_string(), ""))
        .map(|line| line.trim().to_owned())
        .filter(|line| line.contains(":("))
        .collect()
}

/// `path`'s security descriptor in SDDL, as `icacls /save` writes it (UTF-16) into `out`.
fn sddl(path: &Path, out: &Path) -> String {
    let saved = Command::new("icacls").arg(path).arg("/save").arg(out).output().unwrap();
    assert!(saved.status.success(), "{}", String::from_utf8_lossy(&saved.stdout));
    let bytes = std::fs::read(out).unwrap();
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| u16::from_le_bytes(b))
        .collect();
    String::from_utf16_lossy(&units)
}

#[test]
fn core_serve_status_and_a_terminal_over_the_socket() {
    let home = Home::new();
    let mut daemon = home.serve();

    // User-only DACLs: one ACE each, this user's (S6).
    let user = std::env::var("USERNAME").unwrap();
    let run = home.layout.socket.parent().unwrap();
    let dir = aces(run);
    assert_eq!(dir.len(), 1, "{dir:?}");
    assert!(dir[0].contains(&user) && dir[0].contains("(OI)(CI)(F)"), "{dir:?}");
    // AC-WSL-17: the run dir's ACE is its own and nothing from above can add one; the socket's may come from the dir.
    assert!(!dir[0].contains("(I)"), "{dir:?}");
    let descriptor = sddl(run, &home.root.join("run-acl.txt"));
    assert!(descriptor.contains("D:P"), "the DACL is protected: {descriptor}");
    let sock = aces(&home.layout.socket);
    assert_eq!(sock.len(), 1, "{sock:?}");
    assert!(sock[0].contains(&user) && sock[0].ends_with("(F)"), "{sock:?}");

    let (status, code) = home.cli(&["core", "status"]);
    assert_eq!((code, &status["ok"]), (0, &json!(true)), "{status}");
    assert_eq!(status["result"]["pid"], json!(daemon.id()), "{status}");

    let mut app = Client::try_connect(&home).expect("welcomed");
    let work = home.work();
    let made = app.call(
        "terminal.new",
        json!({"argv":["cmd","/c","echo zk-sock& ping -n 30 127.0.0.1 >NUL"],"cwd":work}),
    );
    let id = made["id"].clone();
    let attached = app.call("terminal.attach", json!({"id":id,"cols":80,"rows":24,"owner":true}));
    let stream = u32::try_from(attached["stream"].as_u64().unwrap()).unwrap();
    app.until_data(stream, "zk-sock");
    let read = app.call("terminal.read", json!({"id":id}));
    assert!(read["text"].as_str().unwrap().contains("zk-sock"), "{read}");
    app.call("terminal.close", json!({"id":id}));

    let (stopped, code) = home.cli(&["core", "stop"]);
    assert_eq!(code, 0, "{stopped}");
    wait_exit(&mut daemon);
}

#[test]
fn a_killed_daemons_stale_socket_is_replaced() {
    let home = Home::new();
    let mut first = home.serve();
    first.kill().unwrap();
    first.wait().unwrap();
    assert!(home.layout.socket.exists(), "the stale socket file stays behind");
    // Refused, not "not found" (S6): nobody listens on the stale file.
    let refused = UnixStream::connect(&home.layout.socket).unwrap_err();
    assert_eq!(refused.raw_os_error(), Some(10061), "{refused}");
    let mut second = home.serve();
    let (status, code) = home.cli(&["core", "status"]);
    assert_eq!((code, &status["result"]["pid"]), (0, &json!(second.id())), "{status}");
    second.kill().unwrap();
    second.wait().unwrap();
}

/// AC-CORE-12/16/17: a drain with idle clients connected ends their connections at once, as on Linux. Each
/// client's reader is blocked in `recv` when the drain starts; the drain shuts the sockets down and must not wait
/// for the clients to hang up first.
#[test]
fn a_drain_with_idle_clients_takes_under_200_ms() {
    let home = Home::new();
    std::fs::create_dir_all(&home.layout.state).unwrap();
    prepare_run_dir(&home.layout).unwrap();
    let lock = CoreLock::try_acquire(&home.layout.core_lock()).unwrap().unwrap();
    let work = home.root.join("work");
    let info = DaemonInfo {
        proto: PROTO,
        build: "0.0.0-test".to_owned(),
        pid: std::process::id(),
        started_ms: 1,
        env: env_info(home.layout.platform, None, work.to_str().unwrap(), None, 0),
        start_class: StartClass::Clean,
        rebooted: false,
        safe_mode: false,
        logout_ends: false,
        persistence: Persistence::Durable,
        features: Vec::new(),
        warnings: Vec::new(),
        paths: serde_json::Map::new(),
    };
    let server = Server::start(
        lock,
        Config {
            socket: home.layout.socket.clone(),
            queue_cap: 8 << 20,
            info,
        },
    )
    .unwrap();
    let mut clients: Vec<UnixStream> = ["keepalive", "reporter", "app"]
        .iter()
        .map(|role| {
            let mut sock = UnixStream::connect(&home.layout.socket).unwrap();
            sock.set_read_timeout(Some(DEADLINE)).unwrap();
            let hello = json!({"hello":{"proto":PROTO,"client":role,"build":"t"}});
            write_frame(&mut sock, 0, Kind::Msg, &serde_json::to_vec(&hello).unwrap()).unwrap();
            let welcome = read_frame(&mut sock, Origin::Daemon).unwrap().unwrap();
            assert!(matches!(
                decode_daemon_msg(welcome.payload()),
                Ok(DaemonMsg::Welcome(_))
            ));
            sock
        })
        .collect();
    // Let every server-side reader block in `recv`.
    thread::sleep(Duration::from_millis(50));
    let start = Instant::now();
    server.shutdown();
    let took = start.elapsed();
    assert!(took < Duration::from_millis(200), "the drain took {took:?}");
    for sock in &mut clients {
        assert!(
            matches!(read_frame(sock, Origin::Daemon), Ok(None) | Err(_)),
            "the connection stays open"
        );
    }
}

/// The welcome's warnings, from a fresh connection.
#[cfg(feature = "test-hooks")]
fn welcome_warnings(home: &Home) -> Vec<String> {
    let mut sock = UnixStream::connect(&home.layout.socket).unwrap();
    sock.set_read_timeout(Some(DEADLINE)).unwrap();
    let hello = json!({"hello":{"proto":PROTO,"client":"cli","build":"t"}});
    write_frame(&mut sock, 0, Kind::Msg, &serde_json::to_vec(&hello).unwrap()).unwrap();
    let frame = read_frame(&mut sock, Origin::Daemon).unwrap().unwrap();
    match decode_daemon_msg(frame.payload()) {
        Ok(DaemonMsg::Welcome(welcome)) => welcome.warnings,
        other => panic!("no welcome: {other:?}"),
    }
}

/// E2E-13 b's hook: `ZOOKEEPR_TEST_CONPTY=inbox` puts the daemon on the inbox ConPTY, which the welcome reports as
/// `conpty_inbox`; without it the bundled ConPTY loads and nothing is degraded. Terminals still run on inbox.
#[cfg(feature = "test-hooks")]
#[test]
fn the_conpty_hook_forces_the_inbox_conpty() {
    let bundled = Home::new();
    let mut daemon = bundled.serve();
    assert_eq!(welcome_warnings(&bundled), Vec::<String>::new());
    daemon.kill().unwrap();
    daemon.wait().unwrap();

    let inbox = Home::new();
    let mut daemon = inbox.serve_with(&[("ZOOKEEPR_TEST_CONPTY", "inbox")]);
    assert_eq!(welcome_warnings(&inbox), ["conpty_inbox"]);
    let mut app = Client::try_connect(&inbox).expect("welcomed");
    let made = app.call(
        "terminal.new",
        json!({"argv":["cmd","/c","echo zk-inbox& ping -n 30 127.0.0.1 >NUL"],"cwd":inbox.work()}),
    );
    let id = made["id"].clone();
    let start = Instant::now();
    loop {
        let read = app.call("terminal.read", json!({"id":id}));
        if read["text"].as_str().unwrap_or_default().contains("zk-inbox") {
            break;
        }
        assert!(start.elapsed() < DEADLINE, "no output on the inbox ConPTY: {read}");
        thread::sleep(Duration::from_millis(20));
    }
    app.call("terminal.close", json!({"id":id}));
    // A stop, not a kill: a core killed before the holder heard the release leaves it holding the ended terminal
    // for a next core, which never comes to a deleted home.
    let (stopped, code) = inbox.cli(&["core", "stop"]);
    assert_eq!(code, 0, "{stopped}");
    wait_exit(&mut daemon);
}

/// E2E.md §2.13's hook: `ZOOKEEPR_TEST_JOB=<name>` makes `core serve` join that named job, so closing the job ends
/// the daemon (and every terminal job nested under it).
#[cfg(feature = "test-hooks")]
#[test]
fn the_job_hook_puts_the_daemon_in_the_named_job() {
    use zookeepr_testkit::sys_windows::{in_job, kill_on_close_job};

    let home = Home::new();
    let name = format!("zk-test-job-{}", std::process::id());
    let job = kill_on_close_job(&name).unwrap();
    let mut daemon = home.serve_with(&[("ZOOKEEPR_TEST_JOB", &name)]);
    assert!(in_job(&daemon, &job).unwrap(), "the daemon is not in {name}");
    drop(job);
    wait_exit(&mut daemon);

    // A job that does not exist fails the start loudly.
    let missing = Home::new();
    let out = missing
        .command(&["core", "serve"])
        .env("ZOOKEEPR_TEST_JOB", "zk-test-job-missing")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stderr).contains("zk-test-job-missing"));
}

/// `icacls <path> <args>`, which must succeed.
fn icacls(path: &Path, args: &[&str]) {
    let out = Command::new("icacls").arg(path).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "icacls {args:?}: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn a_run_dir_other_users_may_read_is_refused() {
    // AC-SEC-04: a pre-created run dir with an extra `Users:(RX)` ACE.
    let home = Home::new();
    let run = home.layout.socket.parent().unwrap();
    std::fs::create_dir_all(run).unwrap();
    let user = format!(
        "{}\\{}",
        std::env::var("USERDOMAIN").unwrap(),
        std::env::var("USERNAME").unwrap()
    );
    // This user's alone first (an elevated shell would own it as Administrators): the control a core serves on.
    icacls(run, &["/setowner", &user]);
    icacls(run, &["/inheritance:r", "/grant:r", &format!("{user}:(OI)(CI)F")]);
    let mut daemon = home.serve();
    let (stopped, code) = home.cli(&["core", "stop"]);
    assert_eq!(code, 0, "{stopped}");
    wait_exit(&mut daemon);

    // The one difference: `BUILTIN\Users` may list it.
    icacls(run, &["/grant", "*S-1-5-32-545:(RX)"]);
    let found = aces(run);
    assert_eq!(found.len(), 2, "{found:?}");
    // Started as the launcher starts it: `ZOOKEEPR_SOCKET` named, stderr appended to the core's log.
    let log_file = std::fs::OpenOptions::new()
        .append(true)
        .open(home.layout.core_log())
        .unwrap();
    let mut serve = home
        .command(&["core", "serve"])
        .env("ZOOKEEPR_SOCKET", &home.layout.socket)
        .stdout(Stdio::null())
        .stderr(log_file)
        .spawn()
        .unwrap();
    wait_exit(&mut serve);
    assert_eq!(serve.wait().unwrap().code(), Some(1));
    let log = std::fs::read_to_string(home.layout.core_log()).unwrap();
    let reason = format!("run dir {} is not private to this user", run.display());
    assert!(log.contains(&reason), "{log}");
    assert!(Client::try_connect(&home).is_none(), "nothing is bound");

    let (status, code) = home.cli(&["core", "status"]);
    assert_eq!((code, &status["error"]["code"]), (3, &json!("unavailable")), "{status}");
    let message = status["error"]["message"].as_str().unwrap();
    assert!(message.contains(&reason), "{message}");
    assert_eq!(aces(run), found, "the DACL is left as found");
}
