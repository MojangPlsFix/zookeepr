//! Wire-level clients (testing/E2E.md §2.6): `TestApp`, the app as the daemon sees it — `zookeepr core connect`
//! spoken to over its stdio with `hello.client = "app"`, recording every frame and keeping a [`Mirror`] per attach
//! stream — and `RawConn`, a direct socket connection for harness calls (`test.clock`) that count as no client.
//!
//! The eval shell of [`TestApp::shell`] is `sh` on Linux and PowerShell 7 on Windows (the journeys' "pwsh tabs").

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_proto::frame::{Frame, Kind, Origin, SizeMsg, read_frame};
use zookeepr_proto::handshake::PROTO;
use zookeepr_proto::msg::{DaemonMsg, Event, Reply, decode_daemon_msg};

use crate::cli::TerminalEnv;
use crate::instance::TestHome;
use crate::mirror::Mirror;
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

#[cfg(windows)]
use crate::ps_quote;
#[cfg(unix)]
use crate::sh_quote;
use crate::{Must, PATIENCE, fnv64, journey, procs, wait_for};

/// Connects to the `AF_UNIX` socket at `path` (`uds_windows` on Windows, as the product does). A missing or
/// stale socket is `ConnectionRefused` on Windows, `NotFound` or `ConnectionRefused` on Linux.
pub fn connect(path: &Path) -> std::io::Result<UnixStream> {
    UnixStream::connect(path)
}

/// Leaves a stale socket file at `path`: bound, then closed with nobody listening.
pub fn stale_socket(path: &Path) -> std::io::Result<()> {
    UnixListener::bind(path).map(drop)
}

/// Whether `path` is a socket file (`None` when nothing is there): what a dead daemon leaves behind.
pub fn socket_kind(path: &Path) -> Option<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        std::fs::symlink_metadata(path).ok().map(|m| m.file_type().is_socket())
    }
    #[cfg(windows)]
    crate::sys_windows::is_socket(path)
}

/// The `build` the kit's clients announce.
pub const BUILD: &str = "zookeepr-testkit";

fn hello(role: &str) -> Value {
    json!({"hello": {"proto": PROTO, "client": role, "build": BUILD}})
}

fn msg_frame(msg: &Value) -> Frame {
    Frame::new(0, Kind::Msg, serde_json::to_vec(msg).must("encode a message")).must("frame a message")
}

/// A direct connection to an instance socket, handshaken as `reporter` (an uncounted client).
pub struct RawConn {
    sock: UnixStream,
    next_id: u64,
}

impl RawConn {
    pub fn connect(socket: &Path) -> std::io::Result<RawConn> {
        RawConn::connect_as(socket, "reporter")
    }

    /// A direct connection handshaken as `role` (`cli` counts as a client, `reporter` does not).
    pub fn connect_as(socket: &Path, role: &str) -> std::io::Result<RawConn> {
        let mut sock = connect(socket)?;
        sock.set_read_timeout(Some(PATIENCE))?;
        sock.write_all(&msg_frame(&hello(role)).to_bytes())?;
        match read_frame(&mut sock, Origin::Daemon) {
            Ok(Some(frame)) if matches!(decode_daemon_msg(frame.payload()), Ok(DaemonMsg::Welcome(_))) => {
                Ok(RawConn { sock, next_id: 0 })
            }
            other => Err(std::io::Error::other(format!("no welcome: {other:?}"))),
        }
    }

    /// Whether a handshake on `socket` is welcomed right now.
    pub fn welcomes(socket: &Path) -> bool {
        RawConn::connect(socket).is_ok()
    }

    /// Sends request `m` without reading its reply (a client that may leave before it comes); returns its id.
    pub fn send(&mut self, m: &str, p: Value) -> std::io::Result<u64> {
        self.next_id += 1;
        let id = self.next_id;
        self.sock
            .write_all(&msg_frame(&json!({"id": id, "m": m, "p": p})).to_bytes())?;
        Ok(id)
    }

    /// Request `m` → its reply.
    pub fn call(&mut self, m: &str, p: Value) -> std::io::Result<Reply> {
        let id = self.send(m, p)?;
        self.reply(id)
    }

    /// The reply to the request `id` of [`RawConn::send`]; what comes before it is dropped.
    pub fn reply(&mut self, id: u64) -> std::io::Result<Reply> {
        loop {
            let frame = read_frame(&mut self.sock, Origin::Daemon)
                .map_err(|err| std::io::Error::other(format!("{err:?}")))?
                .ok_or_else(|| std::io::Error::other(format!("EOF waiting for the reply to request {id}")))?;
            if let Ok(DaemonMsg::Response(r)) = decode_daemon_msg(frame.payload())
                && r.id == id
            {
                return Ok(r.reply);
            }
        }
    }
}

enum Inbound {
    Msg(DaemonMsg),
    Stream(Frame),
    Broken(String),
}

/// The eval shell (`TestApp::shell`): dumps its environment to `<h>/test/env/<id>.env`, turns echo off, marks
/// itself ready with `<id>.ready`, then runs each line it reads. No prompt, no echo.
#[cfg(unix)]
pub fn eval_shell_script(home: &TestHome) -> String {
    let dir = sh_quote(home.path("test/env").to_str().must("UTF-8"));
    format!(
        "mkdir -p {dir} && env -0 > {dir}/\"$ZOOKEEPR_TERMINAL_ID.env.tmp\" && mv {dir}/\"$ZOOKEEPR_TERMINAL_ID.env.tmp\" \
         {dir}/\"$ZOOKEEPR_TERMINAL_ID.env\"; stty -echo; : > {dir}/\"$ZOOKEEPR_TERMINAL_ID.ready\"; \
         while IFS= read -r zk_cmd; do eval \"$zk_cmd\"; done"
    )
}

/// The eval shell on Windows, PowerShell source: dumps its environment (`NAME=value` records ending in NUL) to
/// `<h>\test\env\<id>.env`, marks itself ready with `<id>.ready`, then runs each line it reads. No prompt; the
/// console's line echo only reaches the screen.
#[cfg(windows)]
pub fn eval_shell_script(home: &TestHome) -> String {
    let dir = ps_quote(home.path("test/env").to_str().must("UTF-8"));
    format!(
        "$zk_d = {dir}; $null = New-Item -ItemType Directory -Force $zk_d; \
         $zk_f = Join-Path $zk_d $env:ZOOKEEPR_TERMINAL_ID; \
         $zk_t = (Get-ChildItem env: | ForEach-Object {{ $_.Name + '=' + $_.Value + [char]0 }}) -join ''; \
         [IO.File]::WriteAllText($zk_f + '.env.tmp', $zk_t); Move-Item -Force ($zk_f + '.env.tmp') ($zk_f + '.env'); \
         [IO.File]::WriteAllText($zk_f + '.ready', ''); \
         while ($null -ne ($zk_cmd = [Console]::In.ReadLine())) {{ Invoke-Expression $zk_cmd }}"
    )
}

/// The argv of a terminal running the eval shell after `prefix` (shell code in the eval shell's language).
pub fn eval_shell_argv(home: &TestHome, prefix: &str) -> Vec<String> {
    let script = format!("{prefix}{}", eval_shell_script(home));
    #[cfg(unix)]
    return vec!["sh".to_owned(), "-c".to_owned(), script];
    #[cfg(windows)]
    return vec![
        crate::instance::pwsh().to_str().must("UTF-8").to_owned(),
        "-NoLogo".to_owned(),
        "-NoProfile".to_owned(),
        "-Command".to_owned(),
        script,
    ];
}

/// The line typed into an eval shell to run `cmd` with stdout, stderr and the exit code going to the files
/// `<base>.out`, `<base>.err` and `<base>.code` (the last written whole, by a rename).
pub fn shell_run_line(base: &Path, cmd: &str) -> String {
    let file = |ext: &str| format!("{}.{ext}", base.display());
    #[cfg(unix)]
    {
        let q = |ext: &str| sh_quote(&file(ext));
        format!(
            "{{ {cmd}; }} > {} 2> {}; echo $? > {}; mv {} {}\n",
            q("out"),
            q("err"),
            q("tmp"),
            q("tmp"),
            q("code")
        )
    }
    #[cfg(windows)]
    {
        let q = |ext: &str| ps_quote(&file(ext));
        format!(
            "& {{ {cmd} }} > {} 2> {}; [IO.File]::WriteAllText({}, [string]$LASTEXITCODE); Move-Item -Force {} {}\r",
            q("out"),
            q("err"),
            q("tmp"),
            q("tmp"),
            q("code")
        )
    }
}

/// What a command run inside a terminal's shell produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellRun {
    pub exit: i32,
    pub stdout: String,
    pub stderr: String,
}

impl ShellRun {
    /// stdout as JSON (a CLI envelope).
    #[track_caller]
    pub fn json(&self) -> Value {
        serde_json::from_str(self.stdout.trim()).must(format!("stdout is not JSON: {self:?}"))
    }
}

/// The app at wire level.
pub struct TestApp {
    home: TestHome,
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Inbound>,
    next_id: u64,
    n: u32,
    transcript: BufWriter<File>,
    pub welcome: Value,
    /// One mirror per attached stream.
    pub mirrors: BTreeMap<u32, Mirror>,
    /// Terminal id of each attached stream.
    pub terminals: BTreeMap<u32, String>,
    /// Frames on streams with no mirror (detached or never attached).
    pub stray: Vec<(u32, Kind)>,
    /// Events received after `events.subscribe`.
    pub events: Vec<Event>,
}

impl TestApp {
    /// Runs `zookeepr core connect` (autostarting the daemon like the app does) and says `hello` as `app`.
    pub fn connect(home: &TestHome) -> TestApp {
        TestApp::connect_as(home, "app")
    }

    /// [`TestApp::connect`] with another client role.
    pub fn connect_as(home: &TestHome, role: &str) -> TestApp {
        let mut cmd = home.command(home.zookeepr());
        cmd.args(["core", "connect"]);
        TestApp::connect_with(home, cmd, role)
    }

    /// [`TestApp::connect`] as an app that says it answers what the core asks it (`app.asked`).
    pub fn connect_answering(home: &TestHome) -> TestApp {
        let mut cmd = home.command(home.zookeepr());
        cmd.args(["core", "connect"]);
        let mut said = hello("app");
        said["hello"]["features"] = json!(["app.asked"]);
        TestApp::start(home, cmd, &said)
    }

    /// [`TestApp::connect_as`] over the bridge `cmd` starts: another environment's `core connect` (the perf rows'
    /// `wsl.exe -d <distro> --exec … core connect`). Its stdio is piped here.
    pub fn connect_with(home: &TestHome, cmd: Command, role: &str) -> TestApp {
        TestApp::start(home, cmd, &hello(role))
    }

    fn start(home: &TestHome, mut cmd: Command, said: &Value) -> TestApp {
        let argv: Vec<String> = std::iter::once(cmd.get_program())
            .chain(cmd.get_args())
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .must(format!("spawn {argv:?}"));
        procs::own(child.id());
        journey::record("spawn", json!({"pid": child.id(), "argv": argv}));
        let stdout = child.stdout.take().must("bridge stdout");
        let stderr = child.stderr.take().must("bridge stderr");
        let n = home.next_id();
        let log = home.path(&format!("artifacts/bridge-{n}.stderr"));
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = BufReader::new(stderr).read_to_end(&mut bytes);
            let _ = std::fs::write(log, bytes);
        });
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::with_capacity(256 << 10, stdout);
            loop {
                let item = match read_frame(&mut reader, Origin::Daemon) {
                    Ok(Some(frame)) if frame.kind() == Kind::Msg => match decode_daemon_msg(frame.payload()) {
                        Ok(msg) => Inbound::Msg(msg),
                        Err(err) => Inbound::Broken(format!("undecodable message: {err:?}")),
                    },
                    Ok(Some(frame)) => Inbound::Stream(frame),
                    Ok(None) => return,
                    Err(err) => Inbound::Broken(format!("{err:?}")),
                };
                let broken = matches!(item, Inbound::Broken(_));
                if tx.send(item).is_err() || broken {
                    return;
                }
            }
        });
        let transcript = File::create(home.path(&format!("artifacts/wire-{n}.jsonl"))).must("create transcript");
        let mut app = TestApp {
            home: home.clone(),
            stdin: child.stdin.take(),
            child,
            rx,
            next_id: 0,
            n,
            transcript: BufWriter::new(transcript),
            welcome: Value::Null,
            mirrors: BTreeMap::new(),
            terminals: BTreeMap::new(),
            stray: Vec::new(),
            events: Vec::new(),
        };
        app.send(&msg_frame(said));
        let welcome = match app.next(PATIENCE).must("the welcome") {
            Inbound::Msg(DaemonMsg::Welcome(w)) => serde_json::to_value(w).must("welcome json"),
            Inbound::Msg(other) => panic!("expected welcome, got {other:?}"),
            Inbound::Stream(frame) => panic!("expected welcome, got {:?}", frame.kind()),
            Inbound::Broken(err) => panic!("bridge broke before the welcome: {err}"),
        };
        app.welcome = welcome;
        app
    }

    /// The bridge's pid.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn note(&mut self, dir: &str, frame: &Frame) {
        let mut line = json!({
            "t_ms": journey::now_ms(), "dir": dir, "stream": frame.stream(), "kind": format!("{:?}", frame.kind()),
            "len": frame.payload().len(),
        });
        if frame.kind() == Kind::Msg {
            line["msg"] = serde_json::from_slice(frame.payload()).unwrap_or(Value::Null);
        } else {
            line["fnv64"] = json!(format!("{:016x}", fnv64(frame.payload())));
        }
        let _ = writeln!(self.transcript, "{line}");
    }

    pub fn send(&mut self, frame: &Frame) {
        self.note("out", frame);
        let bytes = frame.to_bytes();
        self.stdin
            .as_mut()
            .must("the bridge's stdin is closed")
            .write_all(&bytes)
            .must("write to the bridge");
    }

    fn next(&mut self, within: Duration) -> Option<Inbound> {
        match self.rx.recv_timeout(within) {
            Ok(item) => {
                match &item {
                    Inbound::Stream(frame) => self.note("in", frame),
                    Inbound::Msg(msg) => {
                        let line =
                            json!({"t_ms": journey::now_ms(), "dir": "in", "stream": 0, "msg": format!("{msg:?}")});
                        let _ = writeln!(self.transcript, "{line}");
                    }
                    Inbound::Broken(_) => {}
                }
                Some(item)
            }
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Inbound::Broken("EOF".to_owned())),
        }
    }

    /// Applies one inbound item; returns a stream-0 message that is not an event.
    fn handle(&mut self, item: Inbound) -> Result<Option<DaemonMsg>, String> {
        match item {
            Inbound::Msg(DaemonMsg::Event(event)) => {
                self.events.push(event);
                Ok(None)
            }
            Inbound::Msg(msg) => Ok(Some(msg)),
            Inbound::Stream(frame) => {
                let stream = frame.stream();
                let Some(mirror) = self.mirrors.get_mut(&stream) else {
                    self.stray.push((stream, frame.kind()));
                    return Ok(None);
                };
                if let Some(n) = mirror.apply(&frame).map_err(|err| format!("protocol: {err}"))? {
                    self.send(&Frame::credit(stream, n));
                }
                Ok(None)
            }
            Inbound::Broken(err) => Err(format!("connection ended: {err}")),
        }
    }

    /// Applies frames until `done` holds; panics after [`PATIENCE`] or when the connection ends.
    #[track_caller]
    pub fn until(&mut self, what: &str, done: impl FnMut(&TestApp) -> bool) {
        self.until_within(what, PATIENCE, done);
    }

    /// [`TestApp::until`] with its own limit, for waits whose length is the measurement (the perf rows).
    #[track_caller]
    pub fn until_within(&mut self, what: &str, within: Duration, mut done: impl FnMut(&TestApp) -> bool) {
        let deadline = Instant::now() + within;
        while !done(self) {
            let left = deadline.saturating_duration_since(Instant::now());
            let item = self
                .next(left)
                .unwrap_or_else(|| panic!("timed out waiting for {what}"));
            if let Err(err) = self.handle(item) {
                panic!("waiting for {what}: {err}");
            }
        }
    }

    /// Applies whatever arrives until `quiet` passes with nothing; returns whether anything came.
    pub fn drain_for(&mut self, quiet: Duration) -> bool {
        let mut any = false;
        while let Some(item) = self.next(quiet) {
            any = true;
            if self.handle(item).is_err() {
                break;
            }
        }
        any
    }

    /// Request `m` → its reply, applying stream frames meanwhile.
    #[track_caller]
    pub fn call(&mut self, m: &str, p: Value) -> Reply {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&msg_frame(&json!({"id": id, "m": m, "p": p})));
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let item = self
                .next(left)
                .unwrap_or_else(|| panic!("{m}: no reply within {PATIENCE:?}"));
            match self.handle(item) {
                Ok(Some(DaemonMsg::Response(r))) if r.id == id => return r.reply,
                Ok(_) => {}
                Err(err) => panic!("{m}: {err}"),
            }
        }
    }

    /// The `ok` value of request `m`.
    #[track_caller]
    pub fn ok(&mut self, m: &str, p: Value) -> Value {
        match self.call(m, p) {
            Reply::Ok(v) => v,
            other => panic!("{m}: {other:?}"),
        }
    }

    /// Request `m` of a long operation → `(its op id, its final reply)`; a reply without the `op` progress frame
    /// first has no op id.
    #[track_caller]
    pub fn call_op(&mut self, m: &str, p: Value) -> (Option<String>, Reply) {
        match self.call(m, p) {
            Reply::Op(op) => {
                let id = self.next_id;
                let deadline = Instant::now() + PATIENCE;
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    let item = self
                        .next(left)
                        .unwrap_or_else(|| panic!("{m}: no final reply within {PATIENCE:?}"));
                    match self.handle(item) {
                        Ok(Some(DaemonMsg::Response(r))) if r.id == id => return (Some(op.to_string()), r.reply),
                        Ok(_) => {}
                        Err(err) => panic!("{m}: {err}"),
                    }
                }
            }
            reply => (None, reply),
        }
    }

    /// The user's `Set up all` (AC-SKILL-22): skill and session hook of every fake harness, complete when this returns.
    #[track_caller]
    pub fn set_up_agents(&mut self) {
        let done = self.ok("setup.install", json!({}));
        let rows = done["harnesses"].as_array().must("harnesses");
        assert!(
            !rows.is_empty() && rows.iter().all(|row| row["state"] == "installed"),
            "{done}"
        );
    }

    /// `events.subscribe` → the snapshot; events follow into [`TestApp::events`].
    pub fn subscribe(&mut self) -> Value {
        self.ok("events.subscribe", json!({}))
    }

    /// `terminal.new` running `argv` in `cwd` (the home's [`TestHome::project`] when `None`); returns the
    /// terminal id. `cwd` lies in a project: terminals belong to one (2026-12-14).
    pub fn terminal(&mut self, argv: &[&str], cwd: Option<&Path>) -> String {
        let cwd = cwd.map_or_else(|| self.home.project(), Path::to_path_buf);
        let mut p = json!({"argv": argv});
        p["cwd"] = json!(cwd);
        let made = self.ok("terminal.new", p);
        made["id"].as_str().must(format!("terminal.new id: {made}")).to_owned()
    }

    /// A terminal running the eval shell after `prefix` (shell code, may be empty); returns once it reads input.
    pub fn shell(&mut self, prefix: &str) -> String {
        let argv = eval_shell_argv(&self.home, prefix);
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        let id = self.terminal(&argv, None);
        let ready = self.home.path("test/env").join(format!("{id}.ready"));
        wait_for(&format!("the eval shell {id}"), PATIENCE, || {
            ready.exists().then_some(())
        });
        id
    }

    /// The environment of an eval shell's program.
    pub fn terminal_env(&self, id: &str) -> TerminalEnv {
        TerminalEnv::load(&self.home, id)
    }

    /// `terminal.read {id, lines}`.
    pub fn read(&mut self, id: &str, lines: u32) -> Value {
        self.ok("terminal.read", json!({"id": id, "lines": lines}))
    }

    /// `terminal.attach`; returns the stream, whose mirror credits by default.
    #[track_caller]
    pub fn attach(&mut self, id: &str, cols: u16, rows: u16, owner: bool) -> u32 {
        let v = self.ok(
            "terminal.attach",
            json!({"id": id, "cols": cols, "rows": rows, "owner": owner}),
        );
        let stream = u32::try_from(v["stream"].as_u64().must("attach stream")).must("stream");
        assert_ne!(stream, 0, "attach returned stream 0");
        let mut mirror = Mirror::new(stream);
        // Only a Windows core has no uid.
        mirror.console_host = self.welcome["env"]["uid"].is_null();
        self.mirrors.insert(stream, mirror);
        self.terminals.insert(stream, id.to_owned());
        stream
    }

    #[track_caller]
    pub fn mirror(&self, stream: u32) -> &Mirror {
        self.mirrors.get(&stream).must(format!("no mirror for stream {stream}"))
    }

    pub fn mirror_mut(&mut self, stream: u32) -> &mut Mirror {
        self.mirrors
            .get_mut(&stream)
            .must(format!("no mirror for stream {stream}"))
    }

    /// Applies frames until `stream` has a completed paint and none open.
    #[track_caller]
    pub fn until_painted(&mut self, stream: u32) {
        self.until(&format!("PAINT_END on stream {stream}"), |a| {
            a.mirror(stream).live_now()
        });
    }

    /// One logical input on `stream`.
    pub fn input(&mut self, stream: u32, bytes: &[u8]) {
        self.send(&Frame::new(stream, Kind::Data, bytes.to_vec()).must("input frame"));
    }

    /// `RESIZE` (honoured only from the size owner).
    pub fn resize(&mut self, stream: u32, seq: u32, cols: u16, rows: u16) {
        self.send(&Frame::resize(stream, SizeMsg { seq, cols, rows }));
    }

    /// Detaches `stream` (`CLOSE` from the app); its mirror is dropped.
    pub fn detach(&mut self, stream: u32) -> Option<Mirror> {
        self.send(&Frame::close(stream, None));
        self.terminals.remove(&stream);
        self.mirrors.remove(&stream)
    }

    /// Runs the one-line `cmd` in the eval shell attached on `stream` and waits for it; stdout and stderr go
    /// through files, so nothing depends on the screen.
    #[track_caller]
    pub fn run_in_shell(&mut self, stream: u32, cmd: &str) -> ShellRun {
        assert!(!cmd.contains(['\n', '\r']), "the eval shell runs one line: {cmd:?}");
        let n = self.home.next_id();
        let base = self.home.path(&format!("test/sh-{n}"));
        let line = shell_run_line(&base, cmd);
        self.input(stream, line.as_bytes());
        let code_file = base.with_extension("code");
        let start = Instant::now();
        let code = loop {
            if let Ok(text) = std::fs::read_to_string(&code_file) {
                break text;
            }
            // Keep crediting the stream while the command runs.
            self.drain_for(Duration::from_millis(5));
            assert!(
                !self.mirrors.get(&stream).is_some_and(|m| m.closed.is_some()),
                "the shell on stream {stream} ended while running {cmd:?}"
            );
            assert!(start.elapsed() < PATIENCE, "{cmd:?} still runs after {PATIENCE:?}");
        };
        let read = |ext: &str| std::fs::read_to_string(base.with_extension(ext)).unwrap_or_default();
        ShellRun {
            exit: code.trim().parse().must(format!("exit code {code:?}")),
            stdout: read("out"),
            stderr: read("err"),
        }
    }

    /// Closes the bridge's stdin, as an app that ends its connection does, and waits for the bridge to exit.
    pub fn close(mut self, within: Duration) -> Option<i32> {
        self.stdin = None;
        self.wait_bridge(within)
    }

    fn wait_bridge(&mut self, within: Duration) -> Option<i32> {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().must("try_wait the bridge") {
                procs::disown(self.child.id());
                return status.code();
            }
            assert!(
                start.elapsed() < within,
                "the bridge {} still runs after {within:?}",
                self.child.id()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Waits until the daemon side ended the connection (EOF on the bridge's stdout) and the bridge exited.
    pub fn wait_closed(&mut self, within: Duration) -> Option<i32> {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.next(left) {
                Some(Inbound::Broken(_)) => break,
                Some(item) => {
                    let _ = self.handle(item);
                }
                None => panic!("the connection did not end within {within:?}"),
            }
        }
        self.wait_bridge(
            deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1)),
        )
    }

    fn save_mirrors(&self) {
        for (stream, mirror) in &self.mirrors {
            let id = self
                .terminals
                .get(stream)
                .map_or_else(|| format!("s{stream}"), Clone::clone);
            let base = self.home.path(&format!("artifacts/app{}-{id}", self.n));
            let _ = std::fs::write(base.with_extension("vt"), mirror.raw());
            if mirror.live_now() {
                let _ = std::fs::write(base.with_extension("mirror.txt"), mirror.text());
            }
        }
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        let _ = self.transcript.flush();
        if std::thread::panicking() || journey::keep_artifacts() {
            self.save_mirrors();
        }
        self.stdin = None;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                procs::disown(self.child.id());
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        procs::disown(self.child.id());
    }
}
