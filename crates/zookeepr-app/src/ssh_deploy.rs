//! The connection to a server up to the protocol's first byte, and its end (DECISIONS "Linux servers over SSH"): one
//! `ssh` process that runs `assets/ssh-connect.sh`, sends the program where it is missing, and is the bridge then. On a
//! server that says it is Windows, another `ssh` runs `assets/ssh-connect.ps1` in its place (`vm/ssh_windows.rs`).
//! What is sent, what an answer means and why a connection ended is decided in `vm/ssh_{args,deploy,end}.rs`.
//!
//! [`Session::connect`] runs on its link's own thread. Everything on this side of `ssh` is a blocking pipe, so one more
//! thread ends an `ssh` where nothing moves ([`patience`]), and [`Session::close`] ends one that nobody waits for any more.

use std::ffi::OsString;
use std::fs::File;
use std::hash::{BuildHasher as _, Hasher as _};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::ssh_errand::{Errand, errand, met, remember};
use crate::vm::deploy;
use crate::vm::server::{Destination, End, Server};
use crate::vm::ssh_args::{self, OLDEST, SshVersion};
use crate::vm::ssh_deploy::{AGREED, Answer, Listener, Step, next, patience, percent};
use crate::vm::ssh_end::{self, Local, Said, Stage};
use crate::vm::ssh_windows::{self, System};
use crate::vm::status::sanitize_msg;
use crate::wsl_deploy::{self, FileMemo};

const THREAD_STACK: usize = 128 << 10;
/// Bytes of the program per write; each one that went through is progress.
const CHUNK: usize = 64 << 10;
/// How long `ssh` may take to end after its output ended, before it is killed.
const LEAVE: Duration = Duration::from_secs(2);
/// How long `ssh` may take for what it does without the network (`-V`, `-G`).
const LOCAL: Duration = Duration::from_secs(10);
/// What one link logs and keeps of `ssh`'s stderr, where a server can write.
const LINES_MAX: usize = 100;
const LINE_MAX: usize = 1024;
/// Another `ssh_config` instead of the user's (`ssh -F`): tests and trials that must not touch his.
pub(crate) const CONFIG_VAR: &str = "ZOOKEEPR_SSH_CONFIG";

/// `ssh`: on Windows the system's by its absolute path, so a `PATH` entry cannot substitute another; else the first on
/// `PATH`, or just the name when there is none.
pub fn ssh_program() -> PathBuf {
    ssh_program_of(cfg!(windows), std::env::var_os("SystemRoot"), std::env::var_os("PATH"))
}

fn ssh_program_of(windows: bool, system_root: Option<OsString>, path: Option<OsString>) -> PathBuf {
    if windows {
        let root = system_root.unwrap_or_else(|| r"C:\Windows".into());
        return PathBuf::from(root).join("System32").join("OpenSSH").join("ssh.exe");
    }
    path.and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join("ssh"))
            .find(|p| p.is_file())
    })
    .unwrap_or_else(|| PathBuf::from("ssh"))
}

/// How to reach one server and what to put there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ssh {
    /// Arguments in front of ours (`-F <file>`).
    pub options: Vec<OsString>,
    pub destination: Destination,
    /// `ssh` may ask the user, through the `SSH_ASKPASS` of its environment.
    pub asking: bool,
    /// The bundled `linux/zookeepr`.
    pub bundle: PathBuf,
    /// The `zookeepr.exe` for a server that runs Windows, with what it needs beside it. Only the app for Windows has it.
    pub windows: Option<PathBuf>,
    /// The folder there, relative to the home ([`deploy::root`]).
    pub root: String,
    /// This app runs with a `ZOOKEEPR_HOME`: so does the core there, in `root`.
    pub isolated: bool,
    /// The app was connected there before, and nobody has just asked for this connection: zookeepr that is gone from there
    /// stays gone ([`End::Gone`]).
    pub known: bool,
    /// The user agreed that zookeepr is put there.
    pub agreed: bool,
}

impl Ssh {
    /// `server`, with the program `bundle`, for an app that runs with `ZOOKEEPR_HOME` = `home` (absolute).
    pub fn new(server: &Server, asking: bool, bundle: PathBuf, home: Option<&str>) -> Ssh {
        let config = std::env::var_os(CONFIG_VAR).filter(|file| !file.is_empty());
        Ssh {
            options: config.map_or_else(Vec::new, |file| vec!["-F".into(), file]),
            destination: server.destination.clone(),
            asking,
            bundle,
            windows: None,
            root: deploy::root(home),
            isolated: home.is_some(),
            known: false,
            agreed: false,
        }
    }
}

/// A started bridge: the next byte each way is the protocol's.
pub struct Bridge {
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    /// The build this app brings (`<ver>+<hash8>`).
    pub build: String,
}

/// What a connection tells while it comes about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    /// zookeepr is not there. Nothing happens before [`Session::answer_set_up`].
    New,
    /// So much of the program was sent, in percent.
    Installing(u8),
}

/// One `ssh`, from its start to its end.
#[derive(Debug)]
pub struct Session {
    /// The environment's name in `app.log` (`bridge[<label>]`).
    label: String,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug)]
struct State {
    child: Option<Child>,
    stage: Stage,
    /// When something last moved.
    moved: Instant,
    /// [`Session::close`]: nobody waits for it any more.
    closed: bool,
    /// The answer to [`Told::New`].
    agreed: Option<bool>,
    /// Nothing moved for this long, so `ssh` was killed.
    quiet: Option<Duration>,
    /// The session's end is being told: no thread has to look after it any more.
    over: bool,
    said: Said,
    /// How [`Session::end`] asks `ssh` what it makes of the user's config, and whether the user started the connection.
    config: Option<(Config, bool)>,
    /// Whether stderr is still read.
    reading: bool,
    /// Whether a thread ends `ssh` when nothing moves.
    watched: bool,
    /// What the server was taken for when `ssh` started.
    taken_for: System,
    /// What it is, once it said so.
    is: Option<System>,
    /// See [`Answer::Administrator`].
    administrator: bool,
}

/// Why an attempt is over.
enum Over {
    /// The server is of this kind, and `ssh` was started for the other. Nobody signed in yet.
    Other(System),
    End(End),
}

/// What `ssh` makes of the user's config for one server (`ssh -G`): a run without the network.
#[derive(Debug)]
pub(crate) struct Config {
    program: PathBuf,
    args: Vec<OsString>,
}

impl Config {
    pub(crate) fn of(ssh: &Ssh, program: &Path, version: SshVersion) -> Config {
        let ours = ssh_args::config_args(version, &ssh.destination);
        Config {
            program: program.to_owned(),
            args: ssh
                .options
                .iter()
                .cloned()
                .chain(ours.into_iter().map(OsString::from))
                .collect(),
        }
    }

    pub(crate) fn read(&self) -> Local {
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match wsl_deploy::run(command, None::<io::Empty>, LOCAL) {
            Ok(done) => Local::new(done.success, done.stdout, &done.stderr),
            Err(err) => {
                tracing::warn!(%err, "ssh -G");
                Local::Unknown
            }
        }
    }
}

impl Session {
    pub fn new(label: &str) -> Arc<Session> {
        Arc::new(Session {
            label: label.to_owned(),
            state: Mutex::new(State {
                child: None,
                stage: Stage::Connecting,
                moved: Instant::now(),
                closed: false,
                agreed: None,
                quiet: None,
                over: false,
                said: Said::default(),
                config: None,
                reading: false,
                watched: false,
                taken_for: System::default(),
                is: None,
                administrator: false,
            }),
            changed: Condvar::new(),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn reached(&self, stage: Stage) {
        let mut state = self.state();
        state.stage = stage;
        state.moved = Instant::now();
        self.changed.notify_all();
    }

    /// The core answered.
    pub fn connected(&self) {
        self.reached(Stage::Connected);
    }

    /// The user signed in as an administrator of a Windows server, as that one says.
    pub fn administrator(&self) -> bool {
        self.state().administrator
    }

    /// The pid of `ssh` while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.state().child.as_ref().map(Child::id)
    }

    /// Nobody waits for the connection any more. One that has not come about ends at once, also while it asks for a
    /// password; a bridge ends by itself when its stdin closes.
    pub fn close(&self) {
        let mut state = self.state();
        state.closed = true;
        if state.stage != Stage::Connected
            && let Some(child) = state.child.as_mut()
        {
            let _ = child.kill();
        }
        self.changed.notify_all();
    }

    /// The user's answer to [`Told::New`].
    pub fn answer_set_up(&self, yes: bool) {
        self.state().agreed = Some(yes);
        self.changed.notify_all();
    }

    /// Whether zookeepr may be put where it is not: a yes of before, the user's now, or nobody is there to ask.
    fn may_set_up(&self, ssh: &Ssh, told: &mut impl FnMut(Told)) -> Result<(), End> {
        if ssh.agreed {
            return Ok(());
        }
        if !ssh.asking {
            return Err(if ssh.known { End::Gone } else { End::NotSetUp });
        }
        self.reached(Stage::Asking);
        told(Told::New);
        let waits = |state: &mut State| state.agreed.is_none() && !state.closed;
        let state = self.changed.wait_while(self.state(), waits);
        let agreed = state.unwrap_or_else(PoisonError::into_inner).agreed;
        if agreed == Some(true) {
            Ok(())
        } else {
            Err(End::NotSetUp)
        }
    }

    /// Runs `ssh` (`program`, whose [`Command`] with its arguments `launch` makes) up to the protocol's first byte.
    /// `told` hears what the user has to answer, and how much of the program is sent.
    pub fn connect(
        self: &Arc<Self>,
        ssh: &Ssh,
        program: &Path,
        launch: impl Fn(Vec<OsString>) -> Command,
        mut told: impl FnMut(Told),
    ) -> Result<Bridge, End> {
        let version = version(program).map_err(End::Ssh)?;
        self.state().config = Some((Config::of(ssh, program, version), ssh.asking));
        let id = random_id();
        let mut system = met(&ssh.destination);
        // One that is something else each time is no server to go on with.
        for _ in 0..2 {
            let errand = errand(ssh, system, &id)?;
            let ours = ssh_args::connect_args(version, &ssh.destination, ssh.asking, &errand.command);
            let args = ssh.options.iter().cloned().chain(ours.into_iter().map(OsString::from));
            let pipes = self
                .start(launch(args.collect()), system, ssh.asking)
                .map_err(|e| End::Ssh(format!("cannot start {}: {e}", program.display())))?;
            match self.run(ssh, &errand, &id, pipes, &mut told) {
                Ok((stdin, stdout)) => {
                    return Ok(Bridge {
                        stdin,
                        stdout,
                        build: errand.build,
                    });
                }
                Err(Over::End(end)) => return Err(end),
                Err(Over::Other(is)) => {
                    remember(&ssh.destination, is);
                    system = is;
                }
            }
        }
        Err(End::Lost)
    }

    /// Does `errand` over an `ssh` that was just started: its pipes, where the next byte each way is the protocol's.
    fn run(
        &self,
        ssh: &Ssh,
        errand: &Errand,
        id: &str,
        (mut stdin, mut stdout): (ChildStdin, ChildStdout),
        told: &mut impl FnMut(Told),
    ) -> Result<(ChildStdin, ChildStdout), Over> {
        let len = errand.files.iter().map(|(_, len)| len).sum();
        // A write fails when the other side is gone; why it is gone, its output and its end tell.
        let _ = stdin.write_all(errand.script.as_bytes());
        let mut listener = Listener::new(id);
        let mut sent = false;
        loop {
            let step = match self.answer(&mut listener, &mut stdout) {
                Some(Answer::Administrator) => {
                    self.state().administrator = true;
                    continue;
                }
                Some(answer) => next(sent, answer, len),
                None => {
                    drop(stdin);
                    if let Some(is) = self.mistaken() {
                        return Err(Over::Other(is));
                    }
                    self.state().said.printed = listener.printed();
                    let end = self.end();
                    return Err(Over::End(if listener.flooded() { no_script(&listener) } else { end }));
                }
            };
            match step {
                Step::Ask => {
                    if let Err(end) = self.may_set_up(ssh, told) {
                        drop(stdin);
                        self.end();
                        return Err(Over::End(end));
                    }
                    self.reached(Stage::Installing);
                    let _ = stdin.write_all(AGREED);
                }
                Step::Send => {
                    self.reached(Stage::Installing);
                    let _ = self.send(&errand.files, len, &mut stdin, |percent| {
                        told(Told::Installing(percent))
                    });
                    self.reached(Stage::Checking);
                    sent = true;
                }
                Step::Bridge { key, root } => {
                    self.reached(Stage::Starting);
                    let what = if sent { "installed" } else { "runs" };
                    tracing::info!(target: "deploy", "deploy[{}] {what} {} in {}", self.label, sanitize_msg(&key), sanitize_msg(&root));
                    return Ok((stdin, stdout));
                }
                Step::End(end) => {
                    drop(stdin);
                    self.end();
                    return Err(Over::End(end));
                }
            }
        }
    }

    /// What the server is, when `ssh` was ended because it was taken for something else; then everything is ready for
    /// another `ssh`.
    fn mistaken(&self) -> Option<System> {
        let mut state = self.state();
        let is = state.is.filter(|&is| is != state.taken_for)?;
        if let Some(mut child) = state.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        state.said = Said::default();
        state.moved = Instant::now();
        Some(is)
    }

    /// Starts `ssh` with the threads that read its stderr and end it when nothing moves.
    fn start(
        self: &Arc<Self>,
        mut command: Command,
        system: System,
        asking: bool,
    ) -> io::Result<(ChildStdin, ChildStdout)> {
        let mut state = self.state();
        if state.closed {
            return Err(io::Error::other("not wanted any more"));
        }
        let mut child = wsl_deploy::spawn(
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        )?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        state.child = Some(child);
        state.moved = Instant::now();
        (state.taken_for, state.is) = (system, None);
        let started = (|| {
            let (Some(stdin), Some(stdout), Some(stderr)) = pipes else {
                return Err(io::Error::other("no stdio pipes"));
            };
            let thread = |name: &str| thread::Builder::new().name(name.to_owned()).stack_size(THREAD_STACK);
            let session = Arc::clone(self);
            thread("zk-ssh-err").spawn(move || session.read_errors(stderr))?;
            state.reading = true;
            if !state.watched {
                let session = Arc::clone(self);
                thread("zk-ssh-quiet").spawn(move || session.watch(asking))?;
                state.watched = true;
            }
            Ok((stdin, stdout))
        })();
        drop(state);
        if started.is_err() {
            self.end();
        }
        started
    }

    /// Ends `ssh` once nothing moved for as long as its stage allows.
    fn watch(&self, asking: bool) {
        let mut state = self.state();
        while !state.over && state.stage != Stage::Connected {
            let Some(limit) = patience(state.stage, asking) else {
                state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let Some(left) = limit.checked_sub(state.moved.elapsed()).filter(|left| !left.is_zero()) else {
                state.quiet = Some(limit);
                if let Some(child) = state.child.as_mut() {
                    let _ = child.kill();
                }
                return;
            };
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The script's next answer; `None` when the output ended or is no script's.
    fn answer(&self, listener: &mut Listener, stdout: &mut ChildStdout) -> Option<Answer> {
        let mut byte = [0];
        while !listener.flooded() {
            match stdout.read(&mut byte) {
                Ok(1) => {
                    if let Some(answer) = listener.byte(byte[0]) {
                        return Some(answer);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Ok(_) | Err(_) => return None,
            }
        }
        None
    }

    /// Sends `files`, which are `len` bytes together.
    fn send(
        &self,
        files: &[(PathBuf, u64)],
        len: u64,
        stdin: &mut ChildStdin,
        mut installing: impl FnMut(u8),
    ) -> io::Result<()> {
        let mut buf = vec![0; CHUNK];
        let (mut sent, mut told) = (0, 0);
        installing(0);
        for (path, len_of) in files {
            let mut file = File::open(path)?.take(*len_of);
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                stdin.write_all(&buf[..n])?;
                self.state().moved = Instant::now();
                sent += n as u64;
                let now = percent(sent, len);
                if now != told {
                    told = now;
                    installing(now);
                }
            }
        }
        stdin.flush()
    }

    /// Logs `ssh`'s stderr and keeps its first lines, which say why it failed.
    fn read_errors(&self, stderr: ChildStderr) {
        let mut reader = BufReader::new(stderr);
        let mut lines = 0;
        while let Some(line) = bounded_line(&mut reader, LINE_MAX) {
            let line = String::from_utf8_lossy(&line).into_owned();
            if ssh_windows::is_debug(&line) {
                if let Some(is) = ssh_windows::system(&line)
                    && self.is(is)
                {
                    return;
                }
                continue;
            }
            lines += 1;
            if lines == LINES_MAX {
                tracing::warn!(target: "bridge", "bridge[{}] more is left out", self.label);
            }
            if lines >= LINES_MAX {
                continue;
            }
            if let Some(text) = crate::applog::bridge_line(&self.label, &sanitize_msg(&line)) {
                tracing::warn!(target: "bridge", "{text}");
            }
            self.state().said.errors.push(line);
        }
        self.state().reading = false;
        self.changed.notify_all();
    }

    /// The server says that it `is` this; true when `ssh` was ended for it, before it signed in. Only the first word on it
    /// counts: what comes later the server's programs can write too.
    fn is(&self, is: System) -> bool {
        let mut state = self.state();
        if state.is.is_some() {
            return false;
        }
        state.is = Some(is);
        if is == state.taken_for {
            return false;
        }
        if let Some(child) = state.child.as_mut() {
            let _ = child.kill();
        }
        state.reading = false;
        true
    }

    /// Reaps `ssh`, whose output ended or which is not wanted any more, and says why it ended.
    pub fn end(&self) -> End {
        let mut state = self.state();
        state.over = true;
        self.changed.notify_all();
        let deadline = Instant::now() + LEAVE;
        let mut code = None;
        if let Some(mut child) = state.child.take() {
            drop(state);
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        code = status.code();
                        break;
                    }
                    Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
                    // The code of a killed program is not its own.
                    Ok(None) | Err(_) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
            state = self.state();
        }
        // Its last words may still be on their way; a jump host's `ssh` can hold the pipe open.
        while state.reading && Instant::now() < deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        if let Some(limit) = state.quiet {
            return End::Unreachable(format!("No answer for {} s.", limit.as_secs()));
        }
        // Nobody waits for the reason of a closed one.
        let config = state.config.take().filter(|_| !state.closed);
        let (stage, said) = (state.stage, std::mem::take(&mut state.said));
        drop(state);
        let asking = config.as_ref().is_some_and(|(_, asking)| *asking);
        ssh_end::end(stage, code, &said, asking, || {
            config.map_or(Local::Unknown, |(config, _)| config.read())
        })
    }
}

/// The end of a connection to something that talks without running the script.
fn no_script(listener: &Listener) -> End {
    let printed = listener.printed();
    let first = printed.lines().map(sanitize_msg).find(|line| !line.is_empty());
    End::NotInstalled(format!("No answer, but: {}", first.unwrap_or_default()))
}

/// The next line of `reader` without its end, cut to `max` bytes; `None` at the end.
fn bounded_line(reader: &mut impl BufRead, max: usize) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    let mut any = false;
    loop {
        let (used, ended) = match reader.fill_buf() {
            Ok([]) => return any.then_some(line),
            Ok(buf) => {
                any = true;
                let end = buf.iter().position(|&b| b == b'\n');
                let part = &buf[..end.unwrap_or(buf.len())];
                line.extend_from_slice(&part[..part.len().min(max - line.len())]);
                (end.map_or(buf.len(), |end| end + 1), end.is_some())
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return any.then_some(line),
        };
        reader.consume(used);
        if ended {
            return Some(line);
        }
    }
}

/// The version of `program`, asked once per file; an error says what to do about it.
pub(crate) fn version(program: &Path) -> Result<SshVersion, String> {
    static VERSION: FileMemo<Option<SshVersion>> = FileMemo::new();
    let asked = VERSION.get(program, |program| {
        let mut command = Command::new(program);
        command
            .arg("-V")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let done = wsl_deploy::run(command, None::<io::Empty>, LOCAL).map_err(io::Error::other)?;
        Ok(SshVersion::parse(&done.stderr).or_else(|| SshVersion::parse(&done.stdout)))
    });
    match asked {
        Ok(Some(version)) if version >= OLDEST => Ok(version),
        Ok(_) => Err("The ssh of this computer is older than 8.5. Update the OpenSSH client.".to_owned()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Err("This computer has no ssh. Install the OpenSSH client.".to_owned())
        }
        Err(e) => Err(format!("{}: {e}", program.display())),
    }
}

/// Letters and digits that no other connection to the server has: they name its upload, and nothing a login shell prints
/// has them.
pub(crate) fn random_id() -> String {
    // Its keys are the operating system's randomness.
    let random = std::hash::RandomState::new().build_hasher().finish();
    format!("zk{random:016x}{:x}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_without_an_end_is_cut_and_the_next_one_is_whole() {
        let text = [vec![b'x'; 5000], b"\nabc\r\n\nlast".to_vec()].concat();
        let mut reader = BufReader::with_capacity(64, text.as_slice());
        let mut lines = std::iter::from_fn(|| bounded_line(&mut reader, 1024));
        assert_eq!(lines.next(), Some(vec![b'x'; 1024]));
        let rest: Vec<Vec<u8>> = lines.collect();
        assert_eq!(rest, [b"abc\r".to_vec(), Vec::new(), b"last".to_vec()]);
    }

    /// AC-SSH-20.
    #[test]
    fn ssh_is_the_systems_own() {
        let dir = std::env::temp_dir().join(format!("zk-ssh-path-{}", std::process::id()));
        let (first, second) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let path = std::env::join_paths([&first, &second]).unwrap();
        let on_path = || ssh_program_of(false, None, Some(path.clone()));
        assert_eq!(on_path(), PathBuf::from("ssh"), "none: the start says so");
        std::fs::write(second.join("ssh"), b"").unwrap();
        assert_eq!(on_path(), second.join("ssh"));
        std::fs::write(first.join("ssh"), b"").unwrap();
        assert_eq!(on_path(), first.join("ssh"));
        let windows = ssh_program_of(true, Some("D:/Win".into()), Some(path.clone()));
        assert_eq!(
            windows,
            Path::new("D:/Win").join("System32").join("OpenSSH").join("ssh.exe")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AC-SSH-20: only the version is asked of a program that is not used then.
    #[cfg(unix)]
    #[test]
    fn a_missing_or_old_ssh_is_said_and_not_used() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("zk-ssh-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, said, ok) in [
            ("old", "OpenSSH_8.4p1, OpenSSL 1.1.1", false),
            ("other", "Dropbear v2022.83", false),
            ("new", "OpenSSH_8.5p1, OpenSSL 1.1.1", true),
        ] {
            let ssh = dir.join(name);
            std::fs::write(&ssh, format!("#!/bin/sh\ntest \"$*\" = -V && echo '{said}' >&2\n")).unwrap();
            std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(version(&ssh).is_ok(), ok, "{said}: {:?}", version(&ssh));
        }
        assert!(version(&dir.join("none")).is_err_and(|why| why.contains("Install")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AC-SSH-22, AC-SSH-29: what the system's own `ssh -G` prints is read, on Windows too.
    #[test]
    fn the_systems_ssh_tells_what_it_makes_of_a_config() {
        let program = ssh_program();
        let version = match version(&program) {
            Ok(version) => version,
            Err(why) => return zookeepr_testkit::skip_without("sshd", &why),
        };
        let dir = std::env::temp_dir().join(format!("zk-ssh-gü-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config");
        let ssh = Ssh {
            options: vec!["-F".into(), file.clone().into()],
            destination: Destination::new("dev@box").unwrap(),
            asking: false,
            bundle: PathBuf::new(),
            windows: None,
            root: String::new(),
            isolated: false,
            known: false,
            agreed: false,
        };
        let read = |text: &str| {
            std::fs::write(&file, text).unwrap();
            Config::of(&ssh, &program, version).read()
        };
        let Local::Reads(config) =
            read("Host box\n  HostName Build.Example\n  Port 2222\n  StrictHostKeyChecking yes\n")
        else {
            panic!("a config in order")
        };
        assert!(crate::vm::ssh_local::only_known_hosts(&config));
        let forget = crate::vm::ssh_local::forget_known_key(&config);
        assert_eq!(forget.as_deref(), Some("ssh-keygen -R \"[build.example]:2222\""));
        let fault = read("NoSuchOption x\n");
        assert!(
            matches!(&fault, Local::Fault(why) if why.contains("Bad configuration option")),
            "{fault:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ids_are_words_that_differ() {
        let (a, b) = (random_id(), random_id());
        assert_ne!(a, b);
        assert!(a.bytes().all(|b| b.is_ascii_alphanumeric()));
    }
}
