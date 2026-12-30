//! `zk-fake-harness`: the scripted stand-in for `claude`, `codex`, `pi` and `omp` (testing/E2E.md §2.4), installed
//! into `<h>/fakebin/` under those names (on Windows as `<name>.exe`, or as `node.exe` behind an npm-style
//! `<name>.cmd` shim); `argv[0]` (or the npm entry point `node` runs) picks the personality and `<h>` is found from
//! the executable's own path (the terminal environment carries no `ZOOKEEPR_HOME`).
//!
//! On start it appends one JSON line to `<h>/fake.log` (argv, the session it was given or continues, the prompt),
//! answers `--help` and `--version`, checks its session the way the real harness does (a `--resume`d session must
//! exist, `--continue` needs one in this directory), picks its script from `<h>/fake/plan.toml` (the first
//! unconsumed matching `[[launch]]`, else `[default]`), opens its control channel (the FIFO `<h>/fake/<pid>.ctl`;
//! on Windows a named pipe whose name `<h>/fake/<pid>.ctl` holds) and runs the `.zkfake` commands of
//! `<h>/fake/<script>`. Errors exit 2 with a message on stderr.

#[cfg(any(target_os = "linux", windows))]
fn main() {
    std::process::exit(imp::main());
}

#[cfg(not(any(target_os = "linux", windows)))]
fn main() {
    eprintln!("zk-fake-harness: Linux and Windows only");
    std::process::exit(2);
}

#[cfg(any(target_os = "linux", windows))]
mod imp {
    use std::collections::BTreeMap;
    use std::fs::{self, File, OpenOptions};
    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use serde_json::{Value, json};
    use zookeepr_testkit::composer::Recording;
    use zookeepr_testkit::emit::AnsiMix;
    use zookeepr_testkit::fake_harness::{
        Mode, claude_finds, claude_transcript, invocation, last_session, personality, session_line, version_line,
    };
    use zookeepr_testkit::fake_hooks as hooks;
    use zookeepr_testkit::procs;
    use zookeepr_testkit::script::{Cmd, osc, parse_plan, parse_script, registration};

    use super::sys;

    /// Variables recorded in `fake.log`.
    const LOGGED_ENV: [&str; 21] = [
        "OSC7577_TOKEN",
        "PATH",
        "FOO",
        "ZOOKEEPR_TERMINAL_ID",
        "ZOOKEEPR_SOCKET",
        "ZOOKEEPR_ENV",
        "ZOOKEEPR_BIN_DIR",
        "HOME",
        "USERPROFILE",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "CODEX_SQLITE_HOME",
        "PI_CODING_AGENT_DIR",
        "PI_CODING_AGENT_SESSION_DIR",
        "PI_CONFIG_DIR",
        "OPENCODE_CONFIG_DIR",
        "OPENCODE_DB",
        "COPILOT_HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
    ];

    /// How long a `probe` waits for its one reply.
    const PROBE_DEADLINE: Duration = Duration::from_secs(2);

    struct Fake {
        name: String,
        /// The arguments of this launch after the program name.
        argv: Vec<String>,
        home: PathBuf,
        /// The session of this launch: given, continued, or none.
        session: Option<String>,
        pid: u32,
        stdin: Receiver<Vec<u8>>,
        /// Stdin bytes read but not consumed yet.
        pending: Vec<u8>,
        ctl: sys::Ctl,
    }

    pub fn err(msg: impl std::fmt::Display) -> String {
        msg.to_string()
    }

    fn lock(path: &Path) -> Result<File, String> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        file.lock().map_err(|e| format!("lock {}: {e}", path.display()))?;
        Ok(file)
    }

    fn append_line(path: &Path, line: &str) -> Result<(), String> {
        let _guard = lock(&path.with_extension("lock"))?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        file.write_all(format!("{line}\n").as_bytes()).map_err(err)
    }

    fn append(path: &Path, line: &Value) -> Result<(), String> {
        append_line(path, &line.to_string())
    }

    /// The script for this launch, counting the use of a `[[launch]]` entry in `<h>/fake/plan.state`.
    fn choose_script(home: &Path, name: &str, argv: &[String]) -> Result<Option<String>, String> {
        let fake = home.join("fake");
        let Ok(text) = fs::read_to_string(fake.join("plan.toml")) else {
            return Ok(None);
        };
        let plan = parse_plan(&text)?;
        let _guard = lock(&fake.join("plan.lock"))?;
        let state = fake.join("plan.state");
        let mut used: Vec<u32> = fs::read_to_string(&state)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let Some((entry, script)) = plan.select(name, argv, &used) else {
            return Ok(None);
        };
        if let Some(i) = entry {
            used.resize(used.len().max(i + 1), 0);
            used[i] += 1;
            fs::write(&state, json!(used).to_string()).map_err(err)?;
        }
        Ok(Some(script))
    }

    /// Where the script command `version` keeps what `<name> --version` reports.
    fn updated(home: &Path, name: &str) -> PathBuf {
        home.join("fake").join(format!("version.{name}"))
    }

    fn cwd() -> PathBuf {
        std::env::current_dir().unwrap_or_default()
    }

    /// The transcript the fake Claude Code keeps for session `id` started in the current dir.
    fn transcript(home: &Path, id: &str) -> PathBuf {
        claude_transcript(&hooks::config_dir(home, "claude", "CLAUDE_CONFIG_DIR"), &cwd(), id)
    }

    /// Creates the session `id` (once), recording its harness and directory for `--continue`; Claude Code's also
    /// gets its transcript (which a test removes to model a session quit before its first message).
    fn create_session(home: &Path, name: &str, id: &str) -> Result<(), String> {
        let path = home.join("fake").join("sessions").join(id);
        if path.is_file() {
            return Ok(());
        }
        fs::create_dir_all(home.join("fake").join("sessions")).map_err(err)?;
        fs::write(&path, "{}\n").map_err(err)?;
        if name == "claude" {
            let file = transcript(home, id);
            if let Some(dir) = file.parent() {
                fs::create_dir_all(dir).map_err(err)?;
            }
            fs::write(&file, "{}\n").map_err(err)?;
        }
        append_line(
            &home.join("fake").join("sessions.jsonl"),
            &session_line(id, name, &cwd()),
        )
    }

    fn session_exists(home: &Path, id: &str) -> bool {
        home.join("fake").join("sessions").join(id).is_file()
    }

    impl Fake {
        fn out(&self, bytes: &[u8]) -> Result<(), String> {
            let mut out = std::io::stdout().lock();
            out.write_all(bytes).and_then(|()| out.flush()).map_err(err)
        }

        /// Reads stdin until `done(pending)` holds or `deadline` passes; returns whether it held.
        fn read_until(&mut self, deadline: Option<Duration>, done: impl Fn(&[u8]) -> bool) -> bool {
            let start = Instant::now();
            while !done(&self.pending) {
                let chunk = match deadline {
                    Some(d) => match self.stdin.recv_timeout(d.saturating_sub(start.elapsed())) {
                        Ok(chunk) => chunk,
                        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return false,
                    },
                    None => match self.stdin.recv() {
                        Ok(chunk) => chunk,
                        Err(_) => return false,
                    },
                };
                self.pending.extend(chunk);
            }
            true
        }

        /// Plays a recording: each case's screens as its keys come, then takes one message, which stands in the
        /// input until Enter sends it.
        fn compose(&mut self, file: &str, app: &str) -> Result<(), String> {
            let text = fs::read_to_string(self.home.join("fake").join(file)).map_err(err)?;
            let recording = Recording::parse(&text)?;
            let _raw = sys::Raw::on();
            sys::every_key();
            let report = |state: &str| osc("7501", &format!("state={state}:app={app}"));
            for (n, case) in recording.cases.iter().enumerate() {
                let paint = |step: usize| recording.paint(n, step);
                self.out(&report(if case.working { "working" } else { "idle" }))?;
                self.out(&paint(0))?;
                for (step, (keys, _)) in case.steps.iter().enumerate() {
                    if !self.read_until(None, |b| b.len() >= keys.len()) {
                        return Err(format!("stdin ended in {:?}", case.name));
                    }
                    let got: Vec<u8> = self.pending.drain(..keys.len()).collect();
                    if got != keys.as_bytes() {
                        return Err(format!("{:?}: {got:?} instead of {keys:?}", case.name));
                    }
                    self.out(&paint(step + 1))?;
                }
                let mut message = Vec::new();
                while !message.ends_with(b"\r") {
                    if !self.read_until(None, |b| !b.is_empty()) {
                        return Err("stdin ended before a message".to_owned());
                    }
                    let typed = std::mem::take(&mut self.pending);
                    self.out(typed.strip_suffix(b"\r").unwrap_or(&typed))?;
                    message.extend(typed);
                }
                let log = self.home.join("fake").join(format!("{}.composer.jsonl", self.pid));
                append(
                    &log,
                    &json!({"case": case.name, "message": String::from_utf8_lossy(&message)}),
                )?;
                self.out(&recording.empty())?;
                if !case.working {
                    self.out(&report("working"))?;
                }
            }
            Ok(())
        }

        fn run(&mut self, cmd: Cmd) -> Result<Option<i32>, String> {
            match cmd {
                Cmd::Emit(bytes) => self.out(&bytes)?,
                Cmd::Emit7577(uuid) => {
                    let path = self.home.join("fake").join("7577.fixture");
                    let fixture = fs::read_to_string(&path)
                        .map_err(|e| format!("no recorded 7577 fixture at {}: {e}", path.display()))?;
                    // The registered thread is a saved chat `codex resume <uuid>` reopens.
                    create_session(&self.home, &self.name, &uuid)?;
                    let time = SystemTime::now().duration_since(UNIX_EPOCH).map_err(err)?.as_secs();
                    let token = std::env::var("OSC7577_TOKEN").ok();
                    if let Some(body) = registration(&fixture, &uuid, self.pid, time, token.as_deref()) {
                        self.out(&osc("7577", &body))?;
                    }
                }
                Cmd::Print(text) => self.out(format!("{text}\n").as_bytes())?,
                Cmd::Lines(n) => self.out(&zookeepr_testkit::emit::lines(n))?,
                Cmd::Flood { bytes, seed } => {
                    for chunk in AnsiMix::new(bytes, seed) {
                        self.out(&chunk)?;
                    }
                }
                Cmd::Probe => {
                    let _raw = sys::Raw::on();
                    self.pending.clear();
                    self.out(b"\x1b]7501;?\x1b\\")?;
                    let ok = self.read_until(Some(PROBE_DEADLINE), |b| {
                        b.starts_with(b"\x1b]") && (b.ends_with(b"\x1b\\") || b.ends_with(b"\x07"))
                    });
                    let reply = String::from_utf8_lossy(&std::mem::take(&mut self.pending)).into_owned();
                    let log = self.home.join("fake").join(format!("{}.probe.jsonl", self.pid));
                    append(&log, &json!({"replied": ok, "reply": reply}))?;
                }
                Cmd::SessionCreate | Cmd::SessionRequire => {
                    let id = self.session.clone().ok_or("this launch has no session")?;
                    if matches!(cmd, Cmd::SessionRequire) && !session_exists(&self.home, &id) {
                        eprintln!("no such session: {id}");
                        return Ok(Some(1));
                    }
                    create_session(&self.home, &self.name, &id)?;
                }
                Cmd::SessionHook { id, source } => {
                    let id = id
                        .or_else(|| self.session.clone())
                        .ok_or("this launch has no session")?;
                    // A running session is one `--resume` reopens.
                    create_session(&self.home, &self.name, &id)?;
                    let source = source.unwrap_or_else(|| "startup".to_owned());
                    hooks::run(&self.home, &self.name, &id, &source)?;
                }
                Cmd::WaitCtl(label) => loop {
                    let line = self.ctl.line()?;
                    if line == "next" {
                        break;
                    }
                    if line.is_empty() {
                        continue;
                    }
                    let ad_hoc = parse_script(&line).map_err(|e| format!("ctl {label:?}: {e}"))?;
                    for cmd in ad_hoc {
                        if let Some(code) = self.run(cmd)? {
                            return Ok(Some(code));
                        }
                    }
                },
                Cmd::WaitInput(bytes) => {
                    let _raw = sys::Raw::on();
                    let found = self.read_until(None, |b| b.windows(bytes.len().max(1)).any(|w| w == bytes));
                    if !found {
                        return Err(format!("stdin ended before {bytes:?}"));
                    }
                    let at = self
                        .pending
                        .windows(bytes.len().max(1))
                        .position(|w| w == bytes)
                        .unwrap_or(0);
                    self.pending.drain(..at + bytes.len());
                }
                Cmd::Composer { file, app } => self.compose(&file, &app)?,
                Cmd::WaitSignal(name) => sys::wait_signal(&name)?,
                Cmd::Cli(args) => {
                    let start = Instant::now();
                    let out = Command::new("zookeepr").args(&args).stdin(Stdio::null()).output();
                    let (exit, stdout, stderr) = match out {
                        Ok(o) => (
                            o.status.code().unwrap_or(-1),
                            String::from_utf8_lossy(&o.stdout).into_owned(),
                            String::from_utf8_lossy(&o.stderr).into_owned(),
                        ),
                        Err(e) => (-1, String::new(), e.to_string()),
                    };
                    let log = self.home.join("fake").join(format!("{}.cli.jsonl", self.pid));
                    let ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                    append(
                        &log,
                        &json!({"argv": args, "exit": exit, "stdout": stdout, "stderr": stderr, "ms": ms}),
                    )?;
                }
                Cmd::Statusline(input) => {
                    let command = self
                        .argv
                        .iter()
                        .position(|a| a == "--settings")
                        .and_then(|at| serde_json::from_str::<Value>(self.argv.get(at + 1)?).ok())
                        .and_then(|value| value["statusLine"]["command"].as_str().map(str::to_owned))
                        .ok_or("this launch has no --settings statusline")?;
                    hooks::run_command(&command, None, &input)?;
                }
                Cmd::SpawnChild {
                    setsid,
                    ignore_hup,
                    args,
                } => {
                    let (program, rest) = args.split_first().ok_or("spawn-child needs a program")?;
                    let mut cmd = sys::child(program, setsid);
                    if ignore_hup {
                        cmd.arg("--ignore-hup");
                    }
                    cmd.args(rest)
                        .stdin(Stdio::null())
                        .spawn()
                        .map_err(|e| format!("{program}: {e}"))?;
                }
                Cmd::Exit(code) => return Ok(Some(code)),
                Cmd::Version(version) => fs::write(updated(&self.home, &self.name), version).map_err(err)?,
                Cmd::KillSelf(name) => match sys::kill_self(&name)? {},
            }
            Ok(None)
        }
    }

    /// The home above `exe`, which is in its `fakebin/` or, behind an npm shim, in a package there.
    fn home_of(exe: &Path) -> Option<PathBuf> {
        let mut dirs = exe.ancestors().skip(1);
        dirs.find(|dir| dir.file_name().is_some_and(|name| name == "fakebin"))?;
        dirs.next().map(Path::to_path_buf)
    }

    fn start(args: &[String]) -> Result<i32, String> {
        let (name, at) = personality(args).ok_or("node runs no known harness entry point")?;
        let argv = args.get(at..).unwrap_or_default().to_vec();
        let exe = std::env::current_exe().map_err(err)?;
        let home = home_of(&exe).ok_or_else(|| format!("{} is not in <h>/fakebin/", exe.display()))?;
        let pid = std::process::id();
        let fake = home.join("fake");
        fs::create_dir_all(&fake).map_err(err)?;

        sys::console();
        let (tx, stdin) = mpsc::channel();
        let mut first = Vec::new();
        {
            // Raw over the window below: a terminal in canonical mode holds back input until a newline, and text
            // typed without one must be counted too.
            let _raw = sys::Raw::on();
            std::thread::spawn(move || {
                let mut input = std::io::stdin();
                let mut buf = [0u8; 4096];
                while let Ok(n) = input.read(&mut buf) {
                    if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                        return;
                    }
                }
            });
            let early = Instant::now();
            while let Ok(chunk) = stdin.recv_timeout(Duration::from_millis(50).saturating_sub(early.elapsed())) {
                first.extend(chunk);
            }
        }

        // The question for its usage (`usage/copilot.rs`): it is signed out. No launch of an agent.
        if name == "copilot" && argv.first().is_some_and(|first| first == "--headless") {
            for body in [
                r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32603}}"#,
                r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
            ] {
                print!("Content-Length: {}\r\n\r\n{body}", body.len());
            }
            return Ok(0);
        }
        let inv = invocation(&name, &argv);
        let info = matches!(inv.mode, Mode::Help | Mode::Version);
        let session = match inv.mode {
            Mode::Continue => last_session(
                &fs::read_to_string(fake.join("sessions.jsonl")).unwrap_or_default(),
                &name,
                &cwd(),
            ),
            _ => inv.session.clone(),
        };
        let script = if info {
            None
        } else {
            choose_script(&home, &name, &argv)?
        };
        let env: BTreeMap<&str, String> = LOGGED_ENV
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| (*k, v)))
            .collect();
        let entry = (at == 2).then(|| args.get(1).cloned()).flatten();
        let record = json!({
            "name": name, "argv": argv, "cwd": cwd(), "pid": pid, "ppid": sys::ppid(),
            "start_time": procs::start_time(pid), "env": env, "stdin_bytes_first_50ms": first.len(),
            "script": script, "mode": inv.mode.as_str(), "session": session, "prompt": inv.prompt,
            "node_entry": entry,
        });
        // Before the launch is logged: a test may kill the core as soon as it sees the launch, and then resumes it.
        if let (Mode::New | Mode::Open, Some(id)) = (&inv.mode, &session) {
            create_session(&home, &name, id)?;
        }
        append(&home.join("fake.log"), &record)?;

        let plan = || {
            fs::read_to_string(fake.join("plan.toml"))
                .ok()
                .and_then(|t| parse_plan(&t).ok())
                .unwrap_or_default()
        };
        match inv.mode {
            Mode::Help => {
                println!("usage: {name} [options] [prompt]");
                if plan().no_daemon_help.contains(&name) {
                    println!("  --no-daemon   run without the background daemon");
                }
                return Ok(0);
            }
            Mode::Version => {
                let updated = fs::read_to_string(updated(&home, &name)).ok();
                println!("{}", version_line(&name, updated.as_deref().or(plan().version(&name))));
                return Ok(0);
            }
            Mode::Resume => {
                let id = session.as_deref().ok_or("--resume needs a session id")?;
                if !session_exists(&home, id) {
                    eprintln!("no such session: {id}");
                    return Ok(1);
                }
                let config = hooks::config_dir(&home, "claude", "CLAUDE_CONFIG_DIR");
                if name == "claude" && !claude_finds(&config, &cwd(), id) {
                    eprintln!("No conversation found with session ID: {id}");
                    return Ok(1);
                }
            }
            Mode::Continue => {
                if session.is_none() {
                    eprintln!("no conversation found to continue");
                    return Ok(1);
                }
            }
            Mode::New | Mode::Open => {}
        }

        let Some(script) = script else {
            return Err("no script: write <h>/fake/plan.toml with a matching [[launch]] or a [default]".to_owned());
        };
        let text = fs::read_to_string(fake.join(&script)).map_err(|e| format!("script {script}: {e}"))?;
        let cmds = parse_script(&text).map_err(|e| format!("{script}: {e}"))?;
        let ctl = sys::Ctl::create(&home, pid)?;
        let mut me = Fake {
            name,
            argv,
            home,
            session,
            pid,
            stdin,
            pending: first,
            ctl,
        };
        for cmd in cmds {
            if let Some(code) = me.run(cmd).map_err(|e| format!("{} ({script}): {e}", me.name))? {
                return Ok(code);
            }
        }
        Ok(0)
    }

    pub fn main() -> i32 {
        let args: Vec<String> = std::env::args().collect();
        match start(&args) {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("zk-fake-harness: {msg}");
                2
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod sys {
    use std::convert::Infallible;
    use std::fs::File;
    use std::io::{BufRead, BufReader};
    use std::os::fd::AsFd;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::imp::err;

    /// Nothing to set up: a PTY passes bytes as they are.
    pub fn console() {}

    /// Raw mode has them all.
    pub fn every_key() {}

    pub fn ppid() -> u32 {
        rustix::process::getppid().map_or(0, |p| p.as_raw_nonzero().get() as u32)
    }

    fn signal_number(name: &str) -> Result<i32, String> {
        use signal_hook::consts::*;
        Ok(match name.trim_start_matches("SIG") {
            "TERM" => SIGTERM,
            "HUP" => SIGHUP,
            "INT" => SIGINT,
            "USR1" => SIGUSR1,
            "USR2" => SIGUSR2,
            "KILL" => SIGKILL,
            other => return Err(format!("unknown signal {other:?}")),
        })
    }

    pub fn wait_signal(name: &str) -> Result<(), String> {
        let mut signals = signal_hook::iterator::Signals::new([signal_number(name)?]).map_err(err)?;
        let _ = signals.forever().next();
        Ok(())
    }

    pub fn kill_self(name: &str) -> Result<Infallible, String> {
        let sig =
            rustix::process::Signal::from_named_raw(signal_number(name)?).ok_or_else(|| format!("signal {name}"))?;
        rustix::process::kill_process(rustix::process::getpid(), sig).map_err(err)?;
        loop {
            std::thread::park();
        }
    }

    /// `program`, in a new session with `setsid`.
    pub fn child(program: &str, setsid: bool) -> Command {
        if setsid {
            let mut c = Command::new("setsid");
            c.arg(program);
            c
        } else {
            Command::new(program)
        }
    }

    /// Raw mode on stdin while a terminal, restored on drop.
    pub struct Raw(Option<rustix::termios::Termios>);

    impl Raw {
        pub fn on() -> Raw {
            let stdin = std::io::stdin();
            let Ok(saved) = rustix::termios::tcgetattr(stdin.as_fd()) else {
                return Raw(None);
            };
            let mut raw = saved.clone();
            raw.make_raw();
            let _ = rustix::termios::tcsetattr(stdin.as_fd(), rustix::termios::OptionalActions::Now, &raw);
            Raw(Some(saved))
        }
    }

    impl Drop for Raw {
        fn drop(&mut self) {
            if let Some(saved) = &self.0 {
                let stdin = std::io::stdin();
                let _ = rustix::termios::tcsetattr(stdin.as_fd(), rustix::termios::OptionalActions::Now, saved);
            }
        }
    }

    /// The control FIFO `<h>/fake/<pid>.ctl`; every writer's lines in turn.
    pub struct Ctl {
        path: PathBuf,
        /// The read end, opened (blocking until the first writer) by the first [`Ctl::line`], and a write end of
        /// our own beside it: with it the FIFO never reads EOF and never loses its last reader, so a line a writer
        /// puts in while the previous writer closes is never dropped with the pipe.
        reader: Option<(BufReader<File>, File)>,
    }

    impl Ctl {
        pub fn create(home: &Path, pid: u32) -> Result<Ctl, String> {
            let path = home.join("fake").join(format!("{pid}.ctl"));
            rustix::fs::mkfifoat(rustix::fs::CWD, &path, rustix::fs::Mode::from_raw_mode(0o600))
                .map_err(|e| format!("mkfifo {}: {e}", path.display()))?;
            Ok(Ctl { path, reader: None })
        }

        pub fn line(&mut self) -> Result<String, String> {
            let (reader, _keep) = match &mut self.reader {
                Some(open) => open,
                None => {
                    let read = File::open(&self.path).map_err(err)?;
                    let keep = std::fs::OpenOptions::new().write(true).open(&self.path).map_err(err)?;
                    self.reader.insert((BufReader::new(read), keep))
                }
            };
            let mut line = String::new();
            reader.read_line(&mut line).map_err(err)?;
            Ok(line.trim().to_owned())
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::convert::Infallible;
    use std::fs::File;
    use std::io::{BufRead, BufReader};
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::Command;

    use windows_sys::Win32::Foundation::ERROR_NO_DATA;
    use windows_sys::Win32::System::Console::CTRL_C_EVENT;
    use zookeepr_testkit::fake_harness::ctl_pipe_name;
    use zookeepr_testkit::sys_windows::{parent_pid, pipe_accept, pipe_inbound};

    use super::imp::err;

    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    /// `STATUS_CONTROL_C_EXIT`: how a process ended by Ctrl+C exits.
    const CONTROL_C_EXIT: u32 = 0xC000_013A;

    pub use zookeepr_testkit::sys_windows::{console, ctrl_event, every_key, wait_signal};

    pub fn ppid() -> u32 {
        parent_pid().unwrap_or(0)
    }

    /// Ends the run as the event would by default: Ctrl+C exits with `STATUS_CONTROL_C_EXIT`, anything else 1.
    pub fn kill_self(name: &str) -> Result<Infallible, String> {
        let code = match name.trim_start_matches("SIG") {
            "KILL" => 1,
            other => match ctrl_event(other)? {
                CTRL_C_EVENT => CONTROL_C_EXIT,
                _ => 1,
            },
        };
        std::process::exit(code as i32)
    }

    /// `program`, in a new process group with `setsid` (the nearest Windows has to a new session).
    pub fn child(program: &str, setsid: bool) -> Command {
        let mut c = Command::new(program);
        if setsid {
            c.creation_flags(CREATE_NEW_PROCESS_GROUP);
        }
        c
    }

    /// The console is raw for the whole run (see [`console`]).
    pub struct Raw;

    impl Raw {
        pub fn on() -> Raw {
            Raw
        }
    }

    /// The control pipe `\\.\pipe\zk-fake-<instance8>-<pid>`, its name in `<h>/fake/<pid>.ctl`; one client at a
    /// time, each one's lines in turn.
    pub struct Ctl {
        name: String,
        listening: Option<File>,
        reader: Option<BufReader<File>>,
    }

    impl Ctl {
        pub fn create(home: &Path, pid: u32) -> Result<Ctl, String> {
            let name = ctl_pipe_name(home, pid);
            // Listening before the name is published, so a client that reads the name finds the pipe.
            let listening = pipe_inbound(&name).map_err(|e| format!("create {name}: {e}"))?;
            let file = home.join("fake").join(format!("{pid}.ctl"));
            let tmp = file.with_extension("ctl.tmp");
            std::fs::write(&tmp, &name).map_err(err)?;
            std::fs::rename(&tmp, &file).map_err(err)?;
            Ok(Ctl {
                name,
                listening: Some(listening),
                reader: None,
            })
        }

        pub fn line(&mut self) -> Result<String, String> {
            loop {
                let reader = match &mut self.reader {
                    Some(reader) => reader,
                    None => {
                        let pipe = match self.listening.take() {
                            Some(pipe) => pipe,
                            None => pipe_inbound(&self.name).map_err(|e| format!("create {}: {e}", self.name))?,
                        };
                        // A client that already wrote and closed (`ERROR_NO_DATA`) still has its lines to read.
                        if let Err(e) = pipe_accept(&pipe)
                            && e.raw_os_error() != Some(ERROR_NO_DATA as i32)
                        {
                            return Err(format!("accept {}: {e}", self.name));
                        }
                        self.reader.insert(BufReader::new(pipe))
                    }
                };
                let mut line = String::new();
                if reader.read_line(&mut line).map_err(err)? == 0 {
                    // The client closed: listen for the next one.
                    self.reader = None;
                    continue;
                }
                return Ok(line.trim().to_owned());
            }
        }
    }
}
