//! IO shell of the runner: spawn, pipe threads, kill, worker pool and the blocking semaphore.
//! Decisions live in `plan` and `cap`.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::cap::Capped;
use super::plan::{self, Gate, Poll};
use super::{Dialogue, ExecError, ExecOutput, ExecRequest, MAX_CONCURRENT, MAX_FIRST, WORKERS};

/// How long pipe readers get to hit EOF after the child is gone before stragglers (grandchildren holding
/// the pipe) are killed with the group.
pub(super) const PIPE_GRACE: Duration = Duration::from_millis(200);
/// How long readers get after the group kill; a process that escaped the group keeps its pipe and is abandoned.
pub(super) const PIPE_FINAL: Duration = Duration::from_millis(500);

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Process-global counting semaphore over [`Gate`].
struct Semaphore {
    gate: Mutex<Gate>,
    freed: Condvar,
}

struct Permit<'a>(&'a Semaphore);

impl Semaphore {
    const fn new(limit: usize) -> Self {
        Self {
            gate: Mutex::new(Gate::new(limit)),
            freed: Condvar::new(),
        }
    }

    fn acquire(&self) -> Permit<'_> {
        let mut gate = lock(&self.gate);
        while !gate.try_acquire() {
            gate = self.freed.wait(gate).unwrap_or_else(PoisonError::into_inner);
        }
        Permit(self)
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        lock(&self.0.gate).release();
        self.0.freed.notify_one();
    }
}

static SEMAPHORE: Semaphore = Semaphore::new(MAX_CONCURRENT);
static FIRST: Semaphore = Semaphore::new(MAX_FIRST);

type Job = Box<dyn FnOnce() + Send>;

/// Worker threads fed from one queue. Every job also takes a permit of the global semaphore.
pub struct Pool {
    tx: Sender<Job>,
}

impl Pool {
    /// Start `threads` workers. They exit when the pool is dropped.
    ///
    /// # Errors
    /// A worker thread could not be spawned.
    pub fn new(threads: usize) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for n in 0..threads {
            let rx = Arc::clone(&rx);
            thread::Builder::new()
                .name(format!("exec-{n}"))
                .spawn(move || worker(&rx))?;
        }
        Ok(Self { tx })
    }

    /// Queue a command; the result arrives through the returned handle.
    #[must_use]
    pub fn submit(&self, req: ExecRequest) -> Pending {
        let (rtx, rrx) = mpsc::channel();
        let job: Job = Box::new(move || {
            let _permit = SEMAPHORE.acquire();
            let _ = rtx.send(execute(&req));
        });
        if self.tx.send(job).is_err() {
            return Pending(Err(ExecError::Pool("workers stopped".into())));
        }
        Pending(Ok(rrx))
    }
}

fn worker(rx: &Mutex<Receiver<Job>>) {
    loop {
        // The receiver lock is held only while waiting for a job, not while running it.
        let job = lock(rx).recv();
        match job {
            Ok(job) => job(),
            Err(_) => return,
        }
    }
}

/// A queued or running command.
pub struct Pending(Result<Receiver<Result<ExecOutput, ExecError>>, ExecError>);

impl Pending {
    /// Block until the command finishes.
    ///
    /// # Errors
    /// The command's own error, or [`ExecError::Pool`] when the worker vanished.
    pub fn wait(self) -> Result<ExecOutput, ExecError> {
        match self.0 {
            Ok(rx) => rx
                .recv()
                .unwrap_or_else(|_| Err(ExecError::Pool("worker vanished".into()))),
            Err(e) => Err(e),
        }
    }
}

fn global() -> Result<&'static Pool, ExecError> {
    static POOL: OnceLock<Result<Pool, String>> = OnceLock::new();
    POOL.get_or_init(|| Pool::new(WORKERS).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| ExecError::Pool(e.clone()))
}

/// Queue a command on the global 2-thread pool.
#[must_use]
pub fn submit(req: ExecRequest) -> Pending {
    match global() {
        Ok(pool) => pool.submit(req),
        Err(e) => Pending(Err(e)),
    }
}

/// Run a command on the global pool and wait for it.
///
/// # Errors
/// See [`ExecError`].
pub fn run(req: ExecRequest) -> Result<ExecOutput, ExecError> {
    submit(req).wait()
}

/// Runs a command somebody waits for, on this thread and not behind those of the pool: two slow repositories in the
/// background hold up nothing that is on the screen.
///
/// # Errors
/// See [`ExecError`].
pub fn run_first(req: ExecRequest) -> Result<ExecOutput, ExecError> {
    let _permit = FIRST.acquire();
    execute(&req)
}

fn command(req: &ExecRequest) -> Command {
    let mut cmd = Command::new(&req.argv[0]);
    cmd.args(&req.argv[1..]);
    if let Some(cwd) = &req.cwd {
        cmd.current_dir(cwd);
    }
    for key in &req.env_remove {
        cmd.env_remove(key);
    }
    cmd.envs(req.env.iter().map(|(k, v)| (k, v)));
    cmd.stdin(if req.stdin.is_some() || req.dialogue.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    detached(&mut cmd);
    cmd
}

/// Keeps `cmd` off the daemon's terminal and, on Windows, from opening a console window.
fn detached(cmd: &mut Command) {
    // Own session, so its own process group (a timeout kills grandchildren too) and no controlling terminal (a
    // shell started interactive, as the login-shell probe does, cannot stop on taking the daemon's terminal).
    #[cfg(unix)]
    crate::pty::sys_new_session(cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

/// Kill the child and, on Unix, everything left in its process group.
fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    if let Some(pid) = rustix::process::Pid::from_child(child).into() {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let _ = child.kill();
}

/// Kill what is left of the group after the leader exited (no-op off Unix).
#[cfg(unix)]
fn kill_group(pid: u32) {
    if let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
}

#[cfg(not(unix))]
fn kill_group(_pid: u32) {}

/// Drain `src` into a shared capped buffer, then signal completion.
fn spawn_reader<R: Read + Send + 'static>(mut src: R, cap: usize) -> (Arc<Mutex<Capped>>, Receiver<()>) {
    let buf = Arc::new(Mutex::new(Capped::new(cap)));
    let (done_tx, done_rx) = mpsc::channel();
    let sink = Arc::clone(&buf);
    let spawned = thread::Builder::new().name("exec-read".into()).spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match src.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => lock(&sink).push(&chunk[..n]),
            }
        }
        let _ = done_tx.send(());
    });
    if spawned.is_err() {
        // `done_tx` was dropped with the closure: the receiver reports disconnected, the buffer stays empty.
    }
    (buf, done_rx)
}

enum Wait {
    Exited(ExitStatus),
    TimedOut,
}

/// How long a program may take to end once it has answered everything ([`Dialogue`]).
const LINGER: Duration = Duration::from_secs(1);

/// A [`Dialogue`] under way.
struct Talk<'a> {
    dialogue: &'a Dialogue,
    /// Dropped, and so closed, after the last answer.
    stdin: Option<ChildStdin>,
    said: Option<Arc<Mutex<Capped>>>,
    /// How many requests were written.
    sent: usize,
    over: Option<Instant>,
}

impl Talk<'_> {
    /// Writes the next request once the last one has its answer; whether the program should have ended by now.
    fn go_on(&mut self) -> bool {
        if let Some(over) = self.over {
            return over.elapsed() >= LINGER;
        }
        let requests = &self.dialogue.requests;
        if let Some((number, _)) = self.sent.checked_sub(1).and_then(|last| requests.get(last)) {
            let said = self.said.as_ref().map(|said| lock(said).text()).unwrap_or_default();
            if !(self.dialogue.answered)(&said, *number) {
                return false;
            }
        }
        let next = requests.get(self.sent);
        self.sent += 1;
        let wrote = next.zip(self.stdin.as_mut()).is_some_and(|((_, request), stdin)| {
            let wrote = stdin.write_all(request).and_then(|()| stdin.flush());
            wrote.is_ok()
        });
        if !wrote {
            self.stdin = None;
            self.over = Some(Instant::now());
        }
        false
    }
}

fn wait_child(child: &mut Child, timeout: Duration, talk: &mut Option<Talk<'_>>) -> Result<Wait, std::io::Error> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Wait::Exited(status));
        }
        if talk.as_mut().is_some_and(Talk::go_on) {
            kill_tree(child);
            return child.wait().map(Wait::Exited);
        }
        match plan::poll(start.elapsed(), timeout) {
            Poll::Sleep(d) => thread::sleep(d),
            Poll::TimedOut => return Ok(Wait::TimedOut),
        }
    }
}

fn execute(req: &ExecRequest) -> Result<ExecOutput, ExecError> {
    if !plan::has_program(&req.argv) {
        return Err(ExecError::NoProgram);
    }
    let started = Instant::now();
    let mut child = command(req).spawn().map_err(|e| ExecError::Spawn(e.to_string()))?;
    let pid = child.id();

    let asks = child.stdin.take_if(|_| req.dialogue.is_some());
    if let (Some(mut stdin), Some(bytes)) = (child.stdin.take(), req.stdin.clone()) {
        // A child that exits without reading its stdin breaks the pipe; that is not an error here.
        let _ = thread::Builder::new().name("exec-stdin".into()).spawn(move || {
            let _ = stdin.write_all(&bytes);
        });
    }
    let out = child.stdout.take().map(|s| spawn_reader(s, req.max_output));
    let err = child.stderr.take().map(|s| spawn_reader(s, req.max_output));

    let mut talk = req.dialogue.as_ref().map(|dialogue| Talk {
        dialogue,
        stdin: asks,
        said: out.as_ref().map(|(said, _)| Arc::clone(said)),
        sent: 0,
        over: None,
    });
    let outcome = wait_child(&mut child, req.timeout, &mut talk);
    let elapsed = started.elapsed();
    let status = match outcome {
        Ok(Wait::Exited(status)) => status,
        Ok(Wait::TimedOut) => {
            kill_tree(&mut child);
            let _ = child.wait();
            return Err(ExecError::Timeout);
        }
        Err(e) => {
            kill_tree(&mut child);
            let _ = child.wait();
            return Err(ExecError::Io(e.to_string()));
        }
    };

    let mut pending: Vec<&Receiver<()>> = Vec::new();
    pending.extend(out.iter().map(|(_, d)| d));
    pending.extend(err.iter().map(|(_, d)| d));
    if !drain(&mut pending, PIPE_GRACE) {
        // A grandchild still holds a pipe open: end the group so the readers see EOF.
        kill_group(pid);
        let _ = drain(&mut pending, PIPE_FINAL);
    }

    let snapshot = |r: &Option<(Arc<Mutex<Capped>>, Receiver<()>)>| {
        r.as_ref().map_or_else(
            || (String::new(), false),
            |(b, _)| {
                let b = lock(b);
                (b.text(), b.truncated())
            },
        )
    };
    let (stdout, stdout_truncated) = snapshot(&out);
    let (stderr, stderr_truncated) = snapshot(&err);
    let bytes = match &out {
        Some((kept, _)) if req.keep_bytes => lock(kept).kept().to_vec(),
        _ => Vec::new(),
    };
    Ok(ExecOutput {
        code: status.code(),
        stdout,
        stderr,
        bytes,
        stdout_truncated,
        stderr_truncated,
        elapsed,
    })
}

/// Wait up to `total` for readers to finish (or disconnect, meaning they never started), removing each
/// one that did. `true` when none remain.
pub(super) fn drain(readers: &mut Vec<&Receiver<()>>, total: Duration) -> bool {
    let deadline = Instant::now() + total;
    while let Some(r) = readers.last() {
        let left = deadline.saturating_duration_since(Instant::now());
        if matches!(r.recv_timeout(left), Err(mpsc::RecvTimeoutError::Timeout)) {
            return false;
        }
        readers.pop();
    }
    true
}
