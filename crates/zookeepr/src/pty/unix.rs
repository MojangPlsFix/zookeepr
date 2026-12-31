//! The PTY of every Unix, on `rustix` (D20, PLAN §PTY layer). What it reads about processes is the OS's own (`linux.rs`).
//!
//! One descriptor model: a single nonblocking master shared by the reader, the writer and the control calls,
//! plus a per-terminal cancel pipe. The reader blocks in `poll([master POLLIN, cancel])` and then reads until
//! `EAGAIN`; the writer blocks in `poll([master POLLOUT, cancel])` only while the kernel buffer is full. `EAGAIN`
//! is never a failure and nothing busy-retries. Closing the cancel pipe's only write end wakes both for good.
//!
//! The child is a session leader with the slave as its controlling terminal (`setsid` + `TIOCSCTTY`), so its pid
//! is also its session and process-group id. The waiter observes its exit with `waitid(WNOWAIT)`, which leaves the
//! zombie in place: the pid stays reserved, and every `killpg` here happens before the reap, so a signal can never
//! reach a recycled pid.
//!
//! Cleanup guarantee without systemd (PLAN §Processes): a kill sends `SIGHUP` (and `SIGCONT`) to the program's
//! process group and to the terminal's foreground group, then `SIGKILL` to both after [`KILL_GRACE`] if the
//! program is still running. Once the program has exited, whatever still holds the terminal gets `SIGHUP`. A
//! descendant that ignores `SIGHUP` after its program exited, or that moved to another session or process group,
//! can outlive the terminal. Under `systemd-run --user` the daemon's control group is cleaned up as a whole.
#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::io::{self, PipeReader, PipeWriter};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, WaitOptions};
use rustix::termios::{InputModes, OptionalActions, Winsize};

use super::{
    EXIT_DRAIN, Escalation, Exit, Foreground, KILL_GRACE, Processes, READ_BUFFER, Size, Spawn, escalation, os,
};

/// Stack size of the reader, writer and waiter threads.
const THREAD_STACK: usize = 128 * 1024;

/// A program running on its own terminal. Dropping it hangs the program up, unless that was done, and
/// cancels the terminal's IO once it has exited or [`KILL_GRACE`] is over; the waiter still reports the exit.
pub struct Pty {
    shared: Arc<Shared>,
    pid: u32,
    tty: PathBuf,
}

struct Shared {
    master: OwnedFd,
    /// The direct child: also its session id and its process-group id.
    leader: Pid,
    cancel: PipeReader,
    cancel_tx: Mutex<Option<PipeWriter>>,
    cancelled: AtomicBool,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// The direct child exited; it stays a zombie until `reaped`.
    exited: bool,
    /// Its pid may be reused from here on: no more signals.
    reaped: bool,
    reader_done: bool,
    /// Every slave descriptor was closed.
    eof: bool,
    /// The program was hung up. Once is enough: at a second signal bash ends at once, before it hung up its jobs.
    hung: bool,
    /// The foreground group seen at the last hangup.
    foreground: Option<Pid>,
}

impl Pty {
    /// Starts `spec` on a new terminal.
    ///
    /// `output` gets every chunk the program writes, on the reader thread. `exited` is called once, on the waiter
    /// thread, after the last `output` call: when the direct child has exited and the reader reached EOF, or at
    /// most [`super::EXIT_DRAIN`] after the exit when a descendant still holds the terminal. The writer thread
    /// writes each `input` item whole, in order; it stops at the first item after the terminal is cancelled (exit
    /// or drop), or at once when it is blocked on a full kernel buffer. A writer waiting for the next item stops
    /// when `input` ends, so the caller ends `input` when it closes the terminal. The threads are named
    /// `pty-r-<pid>`, `pty-w-<pid>` and `pty-x-<pid>` (reader, writer, waiter).
    ///
    /// Fails, with no process left running, when the program or `cwd` is missing or the terminal cannot be set up.
    pub fn spawn<O, E, I>(spec: &Spawn, output: O, exited: E, input: I) -> io::Result<Pty>
    where
        O: FnMut(&[u8]) + Send + 'static,
        E: FnOnce(Exit) + Send + 'static,
        I: IntoIterator + Send + 'static,
        I::Item: AsRef<[u8]>,
    {
        let Some((program, args)) = spec.argv.split_first() else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty argv"));
        };
        let (master, slave, tty) = open_pty(spec.size)?;
        let (cancel, cancel_tx) = io::pipe()?;
        let mut command = Command::new(program);
        command
            .args(args)
            .env_clear()
            .envs(spec.env.iter().map(|(key, value)| (key, value)))
            .current_dir(&spec.cwd)
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        sys_session_leader(&mut command);
        let child = command.spawn()?;
        // Close the parent's slave descriptors: from here on only the program's tree holds the terminal open.
        drop(command);
        let pid = child.id();
        let shared = Arc::new(Shared {
            master,
            leader: Pid::from_child(&child),
            cancel,
            cancel_tx: Mutex::new(Some(cancel_tx)),
            cancelled: AtomicBool::new(false),
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        });
        // 128 KiB stacks (PLAN §Threading model, M1.T7); the reader's 64 KiB buffer is on the heap.
        let reader = thread::Builder::new()
            .name(format!("pty-r-{pid}"))
            .stack_size(THREAD_STACK)
            .spawn({
                let shared = Arc::clone(&shared);
                move || read(shared, output)
            })
            .map_err(|error| shared.abort(error))?;
        thread::Builder::new()
            .name(format!("pty-w-{pid}"))
            .stack_size(THREAD_STACK)
            .spawn({
                let shared = Arc::clone(&shared);
                move || write(&shared, input)
            })
            .map_err(|error| shared.abort(error))?;
        thread::Builder::new()
            .name(format!("pty-x-{pid}"))
            .stack_size(THREAD_STACK)
            .spawn({
                let shared = Arc::clone(&shared);
                move || wait(&shared, child, reader, exited)
            })
            .map_err(|error| shared.abort(error))?;
        Ok(Pty { shared, pid, tty })
    }

    /// Pid of the direct child, which is also its session and process-group id.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Path of the terminal's slave side (`/dev/pts/<n>`).
    pub fn tty(&self) -> &Path {
        &self.tty
    }

    /// Sets the terminal size; the kernel sends `SIGWINCH` to the foreground group when it changed.
    pub fn resize(&self, size: Size) -> io::Result<()> {
        Ok(rustix::termios::tcsetwinsize(&self.shared.master, winsize(size))?)
    }

    /// A Unix terminal has no screen of its own.
    pub fn clear(&self) -> bool {
        true
    }

    /// The foreground process group's leader, read below `proc` (Linux: `/proc` outside tests). Only ever called on
    /// demand.
    pub fn foreground(&self, proc: &Path, _seen: &Processes) -> io::Result<Foreground> {
        let group = rustix::termios::tcgetpgrp(&self.shared.master)?;
        os::read_process(proc, group.as_raw_nonzero().get().unsigned_abs())
    }

    /// Starts killing the program: `SIGHUP` (and `SIGCONT`) to its process group and the foreground group now.
    /// The caller drives [`Kill::poll`] with its clock for the `SIGKILL` after [`KILL_GRACE`].
    pub fn kill(&self, now: Instant) -> Kill {
        Kill::start(Arc::clone(&self.shared), now)
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.shared.hang_up(&mut self.shared.lock());
        // The terminal stays open while the program ends, so that a shell can still say goodbye and end its jobs.
        let shared = Arc::clone(&self.shared);
        let closer = thread::Builder::new()
            .name(format!("pty-c-{}", self.pid))
            .stack_size(THREAD_STACK)
            .spawn(move || {
                drop(shared.wait_until(shared.lock(), Instant::now() + KILL_GRACE, |state| state.exited));
                // Of one that has exited the waiter still reads the rest, and cancels then.
                if !shared.lock().exited {
                    shared.cancel();
                }
            });
        if closer.is_err() {
            self.shared.cancel();
        }
    }
}

/// A kill in progress: `SIGHUP` was sent, `SIGKILL` follows at [`Kill::deadline`] unless the program has exited.
pub struct Kill {
    shared: Arc<Shared>,
    deadline: Instant,
    done: bool,
}

impl Kill {
    fn start(shared: Arc<Shared>, now: Instant) -> Kill {
        shared.hang_up(&mut shared.lock());
        Kill {
            shared,
            deadline: now + KILL_GRACE,
            done: false,
        }
    }

    /// When [`Kill::poll`] escalates.
    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    /// Advances the kill to `now`: from the deadline on, a program that is still running gets `SIGKILL`, and so does
    /// the foreground group that got the hangup. A program that already exited never does. Returns `true` once
    /// nothing is left to do.
    pub fn poll(&mut self, now: Instant) -> bool {
        if self.done {
            return true;
        }
        let state = self.shared.lock();
        match escalation(state.exited, now, self.deadline) {
            Escalation::Wait => return false,
            // Not exited, so not reaped: the pid is still the program's (state lock held).
            Escalation::Kill => self.shared.signal(state.foreground, Signal::KILL),
            Escalation::Done => {}
        }
        self.done = true;
        true
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until `done` holds or `deadline` passes.
    fn wait_until<'a>(
        &self,
        mut state: MutexGuard<'a, State>,
        deadline: Instant,
        done: impl Fn(&State) -> bool,
    ) -> MutexGuard<'a, State> {
        while !done(&state) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        state
    }

    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        // Closing the only write end makes the read end report POLLHUP to every poller, for good.
        drop(self.cancel_tx.lock().unwrap_or_else(PoisonError::into_inner).take());
    }

    /// Blocks until `events` are ready on the master (`true`) or the terminal is cancelled (`false`).
    fn ready(&self, events: PollFlags) -> io::Result<bool> {
        let mut fds = [
            PollFd::new(&self.master, events),
            PollFd::new(&self.cancel, PollFlags::IN),
        ];
        loop {
            match poll(&mut fds, None) {
                Ok(_) => return Ok(fds[1].revents().is_empty()),
                Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// `SIGHUP` + `SIGCONT` to the program's group and the foreground group, unless the program was reaped. While it runs
    /// only the first call does; after its exit they go to what it left on the terminal.
    fn hang_up(&self, state: &mut State) {
        if state.reaped || state.hung && !state.exited {
            return;
        }
        state.hung = true;
        // Read the foreground group before signalling: a shell handling SIGHUP may take the terminal back first.
        // After the program exited the terminal has no foreground group, and the last one seen is kept.
        if let Ok(group) = rustix::termios::tcgetpgrp(&self.master) {
            state.foreground = Some(group);
        }
        self.signal(state.foreground, Signal::HUP);
        // A stopped job acts on SIGHUP only once continued.
        self.signal(state.foreground, Signal::CONT);
    }

    /// Signals the program's process group, and `foreground` when that is another group of the program's session.
    /// Callers hold the state lock and have checked that the program is not reaped.
    fn signal(&self, foreground: Option<Pid>, signal: Signal) {
        let other = foreground
            .filter(|group| *group != self.leader && rustix::process::getsid(Some(*group)) == Ok(self.leader));
        if let Some(group) = other {
            // ESRCH (the group is gone) is the only expected failure.
            let _ = rustix::process::kill_process_group(group, signal);
        }
        let _ = rustix::process::kill_process_group(self.leader, signal);
    }

    /// Undoes a spawn whose threads could not all start: ends the program and reaps it.
    fn abort(&self, error: io::Error) -> io::Error {
        self.cancel();
        let _ = rustix::process::kill_process_group(self.leader, Signal::KILL);
        while let Err(Errno::INTR) = rustix::process::waitpid(Some(self.leader), WaitOptions::empty()) {}
        error
    }
}

/// Opens a master/slave pair: the master nonblocking, both close-on-exec and neither a controlling terminal of
/// this process; `IUTF8` and the size set.
fn open_pty(size: Size) -> io::Result<(OwnedFd, OwnedFd, PathBuf)> {
    let master = os::open_master()?;
    rustix::pty::grantpt(&master)?;
    rustix::pty::unlockpt(&master)?;
    let name = rustix::pty::ptsname(&master, Vec::new())?;
    let slave = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let mut termios = rustix::termios::tcgetattr(&slave)?;
    termios.input_modes |= InputModes::IUTF8;
    rustix::termios::tcsetattr(&slave, OptionalActions::Now, &termios)?;
    rustix::termios::tcsetwinsize(&master, winsize(size))?;
    rustix::io::ioctl_fionbio(&master, true)?;
    Ok((master, slave, PathBuf::from(OsStr::from_bytes(name.to_bytes()))))
}

fn winsize(size: Size) -> Winsize {
    Winsize {
        ws_row: size.rows,
        ws_col: size.cols,
        ws_xpixel: size.cols.saturating_mul(size.cell.0),
        ws_ypixel: size.rows.saturating_mul(size.cell.1),
    }
}

/// What a program expects to act on it unless it says otherwise. `SIGPIPE` is not here: std resets it in the child.
const DEFAULTS: [libc::c_int; 8] = [
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGTERM,
    libc::SIGTSTP,
    libc::SIGTTIN,
    libc::SIGTTOU,
    libc::SIGCHLD,
];

/// Gives a forked child the signals of a fresh login. An ignored signal stays ignored through `exec`, so a core started by
/// `nohup`, or by a script with `&`, would hand it to every program: `Ctrl+C` would end nothing, and a program would
/// outlive its closed terminal. A blocked one stays blocked the same way. Async-signal-safe: it only calls `signal`,
/// `sigemptyset` and `sigprocmask`.
pub fn sys_default_signals() -> io::Result<()> {
    for signal in DEFAULTS {
        // SAFETY: `signal` with `SIG_DFL` installs no handler of ours, takes numbers alone and is async-signal-safe.
        if unsafe { libc::signal(signal, libc::SIG_DFL) } == libc::SIG_ERR {
            return Err(io::Error::last_os_error());
        }
    }
    let mut none = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: `sigemptyset` fills the set that `sigprocmask` then reads, and a null old set is not written to. The forked
    // child has one thread. Both are async-signal-safe.
    let set = unsafe {
        libc::sigemptyset(none.as_mut_ptr());
        libc::sigprocmask(libc::SIG_SETMASK, none.as_ptr(), std::ptr::null_mut())
    };
    if set == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Makes the child a session leader whose controlling terminal is its stdin (the slave).
fn sys_session_leader(command: &mut Command) {
    // SAFETY: the closure runs in the forked child between `fork` and `exec`, where only async-signal-safe work is
    // allowed. It resets the signals (`sys_default_signals`) and makes two raw syscalls (`setsid`, then `ioctl(0,
    // TIOCSCTTY)` on the slave std has already put on stdin), allocates nothing, takes no lock and touches no memory shared with the parent; an `Errno` converts to
    // an `io::Error` without allocating.
    unsafe {
        command.pre_exec(|| {
            sys_default_signals()?;
            rustix::process::setsid()?;
            rustix::process::ioctl_tiocsctty(rustix::stdio::stdin())?;
            Ok(())
        });
    }
}

/// Makes the child a session leader with no controlling terminal, so its process group is its pid and nothing it
/// starts can open the daemon's terminal (`/dev/tty`): an interactive shell would otherwise stop on `SIGTTIN` taking
/// it over (the daemon's runner, [`crate::exec`]).
pub fn sys_new_session(command: &mut Command) {
    // SAFETY: the closure runs in the forked child between `fork` and `exec`, where only async-signal-safe work is
    // allowed. It resets the signals (`sys_default_signals`) and makes one raw syscall (`setsid`), allocates nothing, takes no lock and touches no memory shared
    // with the parent; an `Errno` converts to an `io::Error` without allocating.
    unsafe {
        command.pre_exec(|| {
            sys_default_signals()?;
            rustix::process::setsid()?;
            Ok(())
        });
    }
}

/// The reader thread.
fn read(shared: Arc<Shared>, mut output: impl FnMut(&[u8])) {
    let mut done = ReaderDone { shared, eof: false };
    done.eof = pump(&done.shared, &mut output);
}

/// Feeds the program's output to `output` until EOF (`true`) or cancel (`false`).
fn pump(shared: &Shared, output: &mut impl FnMut(&[u8])) -> bool {
    let mut buf = vec![0u8; READ_BUFFER];
    loop {
        if !matches!(shared.ready(PollFlags::IN), Ok(true)) {
            return false;
        }
        loop {
            if shared.cancelled() {
                return false;
            }
            match rustix::io::read(&shared.master, &mut buf[..]) {
                Ok(0) => return true,
                Ok(n) => output(&buf[..n]),
                Err(Errno::AGAIN) => break,
                Err(Errno::INTR) => {}
                // EIO: every slave descriptor is closed.
                Err(_) => return true,
            }
        }
    }
}

/// Marks the reader finished, also when `output` panics. A panicked reader leaves nobody to consume the output, so
/// it ends its terminal (only that one): cancel, hangup, and `SIGKILL` after the grace if the program still runs.
struct ReaderDone {
    shared: Arc<Shared>,
    eof: bool,
}

impl Drop for ReaderDone {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.reader_done = true;
        state.eof = self.eof;
        self.shared.changed.notify_all();
        drop(state);
        if !thread::panicking() {
            return;
        }
        self.shared.cancel();
        let mut kill = Kill::start(Arc::clone(&self.shared), Instant::now());
        drop(
            self.shared
                .wait_until(self.shared.lock(), kill.deadline(), |state| state.exited),
        );
        kill.poll(Instant::now());
    }
}

/// The writer thread.
fn write<I>(shared: &Shared, input: I)
where
    I: IntoIterator,
    I::Item: AsRef<[u8]>,
{
    for item in input {
        let mut rest = item.as_ref();
        while !rest.is_empty() {
            if shared.cancelled() {
                return;
            }
            match rustix::io::write(&shared.master, rest) {
                Ok(n) => rest = &rest[n..],
                Err(Errno::AGAIN) => {
                    if !matches!(shared.ready(PollFlags::OUT), Ok(true)) {
                        return;
                    }
                }
                Err(Errno::INTR) => {}
                // EIO: the program's side is gone.
                Err(_) => return,
            }
        }
    }
}

/// The waiter thread: reaps the direct child independently of PTY EOF and reports its exit after the last output.
fn wait(shared: &Shared, mut child: Child, reader: JoinHandle<()>, exited: impl FnOnce(Exit)) {
    // Observe the exit without reaping: the pid, which is also the process-group and session id, stays reserved
    // until the hangup below is done.
    while let Err(Errno::INTR) = rustix::process::waitid(
        WaitId::Pid(shared.leader),
        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
    ) {}
    let deadline = Instant::now() + EXIT_DRAIN;
    let mut state = shared.lock();
    state.exited = true;
    shared.changed.notify_all();
    // Bounded final drain: the reader runs until EOF or the deadline, whichever comes first.
    drop(shared.wait_until(state, deadline, |state| state.reader_done));
    shared.cancel();
    // A panic in `output` was already reported by the panic hook; the reader ended either way.
    let _ = reader.join();
    let mut state = shared.lock();
    if !state.eof {
        // A descendant still holds the terminal.
        shared.hang_up(&mut state);
    }
    state.reaped = true;
    drop(state);
    let exit = child.wait().map_or(
        Exit {
            code: None,
            signal: None,
        },
        |status| Exit {
            code: status.code(),
            signal: status.signal(),
        },
    );
    exited(exit);
}

/// This machine's name as shells put it in OSC 7.
pub fn hostname() -> String {
    rustix::system::uname().nodename().to_string_lossy().into_owned()
}
