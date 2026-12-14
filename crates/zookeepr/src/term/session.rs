//! One terminal in the daemon: a [`Pty`] running the program and the authoritative VT it feeds (M1.T7, D15, D46,
//! PLAN §Threading model).
//!
//! - The PTY's reader thread parses every output chunk into this terminal's VT, holding the VT mutex for that one
//!   chunk only. The VT's query replies go to the input queue's reply lane from inside that call.
//! - The PTY's writer thread drains the input queue ([`super::queue`]): replies first, then admitted inputs, each
//!   written whole. Closing the session ends the queue, which stops the writer.
//! - On exit (reported after the last output was parsed) the VT and the exit stay readable until the session is
//!   dropped; input from then on is refused with `not_running`.
//! - What the VT reports becomes [`VtEvent`]s for the sink (M1.T8): title and cwd coalesced to ≤ 4 Hz per field
//!   ([`super::coalesce`]), OSC 133 marks and OSC 9/777 notifications as they come, `activity` ≤ 1 Hz. A pending
//!   coalesced change asks the sink for a [`Session::flush`] at the end of its window ([`Sink::flush_at`]); the
//!   session runs no timer of its own.
//!
//! Nothing here touches the disk: screens and scrollback live in memory only (D23).

use std::io;
use std::path::Path;
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{InputRejected, Notify, RejectReason};
use zookeepr_vt::{Hooks, Notification, ReportedCwd, SemanticPrompt, Terminal};

use super::coalesce::{self, Change, Coalescer};
use super::queue::{Next, Queue};
use crate::pty::{Exit, Kill, Pty, Spawn};

/// Where a session reports what happens to it. Called from the session's PTY threads, from [`Session::input`]
/// and from [`Session::flush`]. Calls from the reader thread ([`Sink::event`] other than from a flush, and
/// [`Sink::flush_at`]) happen while it holds the VT: they must not call back into the session.
pub trait Sink: Send + Sync {
    /// A raw input was refused whole; the PTY received none of its bytes.
    fn input_rejected(&self, rejected: InputRejected);
    /// The program exited. Called once, after its last output was parsed into the VT.
    fn exited(&self, terminal: &TerminalId, exit: Exit);
    /// Something the VT reported, already rate-limited.
    fn event(&self, terminal: &TerminalId, event: VtEvent);
    /// A coalesced change is pending: call [`Session::flush`] at or after `at`. Called once per opened window.
    fn flush_at(&self, terminal: &TerminalId, at: Instant);
}

/// What a terminal's VT reports, in the order it was parsed (coalesced fields when their window ends).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VtEvent {
    /// The window title (OSC 0/2); empty after a full reset. ≤ 4 Hz.
    Title(String),
    /// The working directory the shell reported (OSC 7 from this host, OSC 9;9, OSC 1337 `CurrentDir`). ≤ 4 Hz.
    Cwd(String),
    /// An OSC 133 mark.
    Mark(Mark),
    /// A desktop notification (OSC 9, OSC 777 `notify`), with `terminal` set.
    Notify(Notify),
    /// Output arrived (unseen output for clients that do not show the terminal). ≤ 1 Hz.
    Activity,
}

/// One OSC 133 shell-integration mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// `A`: a prompt starts.
    PromptStart,
    /// `B`: the user can type.
    InputStart,
    /// `C`: a command runs.
    OutputStart,
    /// `D[;code]`: the command finished; `None` when the shell sent no exit code.
    CommandEnd { exit_code: Option<i32> },
}

/// The session's time source (injected in tests).
pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;
}

/// [`Instant::now`].
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// A running (or exited) terminal. Dropping it ends the input queue and hangs up a program that still runs.
pub struct Session {
    shared: Arc<Shared>,
    reporter: Arc<Reporter>,
    pty: Pty,
}

/// Turns VT reports into sink events. Owned by the VT's hooks and the session, never by [`Shared`] (whose VT owns
/// the hooks), so there is no reference cycle.
struct Reporter {
    terminal: TerminalId,
    sink: Arc<dyn Sink>,
    clock: Arc<dyn Clock>,
    state: Mutex<Reported>,
}

#[derive(Default)]
struct Reported {
    coalescer: Coalescer,
    /// The latest reported cwd (also while its coalesced event is pending); `None` until a report or after a reset.
    cwd: Option<String>,
}

struct Shared {
    vt: Mutex<Terminal>,
    input: Arc<Input>,
    exit: OnceLock<Exit>,
}

/// The input queue and the writer's wakeup.
#[derive(Default)]
struct Input {
    queue: Mutex<Queue>,
    ready: Condvar,
}

/// The PTY writer's item source: blocks until the next item, ends when the queue closes.
struct Writer(Arc<Input>);

impl Session {
    /// Starts `spec` on a new terminal with a `spec.size` VT using `hooks`, on the system clock. The session sets
    /// the VT's `write_pty` hook itself (replies go to the PTY even when no client is attached) and its `title`,
    /// `cwd`, `semantic_prompt`, `notification` and `reset` hooks (they become [`VtEvent`]s), replacing those set
    /// in `hooks`; set `program_status` there for the terminal to answer the `OSC 7501;?` probe.
    ///
    /// Fails, with no process left running, when the VT cannot be created or the program cannot be spawned.
    pub fn spawn(terminal: TerminalId, spec: &Spawn, hooks: Hooks, sink: Arc<dyn Sink>) -> io::Result<Session> {
        Session::spawn_with_clock(terminal, spec, hooks, sink, Arc::new(SystemClock))
    }

    /// [`Session::spawn`] with the time source for coalescing.
    pub fn spawn_with_clock(
        terminal: TerminalId,
        spec: &Spawn,
        hooks: Hooks,
        sink: Arc<dyn Sink>,
        clock: Arc<dyn Clock>,
    ) -> io::Result<Session> {
        let input = Arc::new(Input::default());
        let reporter = Arc::new(Reporter {
            terminal,
            sink,
            clock,
            state: Mutex::default(),
        });
        let hooks = reporter.hooks(hooks).on_write_pty({
            let input = Arc::clone(&input);
            move |reply| input.reply(reply)
        });
        let vt = Terminal::new(spec.size.cols, spec.size.rows, hooks).map_err(io::Error::other)?;
        let shared = Arc::new(Shared {
            vt: Mutex::new(vt),
            input,
            exit: OnceLock::new(),
        });
        let output = {
            let shared = Arc::clone(&shared);
            let reporter = Arc::clone(&reporter);
            move |bytes: &[u8]| {
                let mut vt = shared.vt();
                vt.write(bytes);
                // Still under the VT lock: whoever sees the chunk on screen also sees its `activity` decision.
                reporter.output();
            }
        };
        let exited = {
            let shared = Arc::clone(&shared);
            let reporter = Arc::clone(&reporter);
            move |exit: Exit| {
                // Recorded before the queue closes, so whoever sees `not_running` also sees the exit.
                let _ = shared.exit.set(exit);
                shared.input.close();
                reporter.sink.exited(&reporter.terminal, exit);
            }
        };
        let pty = Pty::spawn(spec, output, exited, Writer(Arc::clone(&shared.input)))?;
        Ok(Session { shared, reporter, pty })
    }

    pub fn terminal(&self) -> &TerminalId {
        &self.reporter.terminal
    }

    /// Pid of the program, which is also its process-group and session id.
    pub fn pid(&self) -> u32 {
        self.pty.pid()
    }

    /// The VT, locked. Keep the guard short: the reader waits on it to parse the next output chunk.
    pub fn vt(&self) -> MutexGuard<'_, Terminal> {
        self.shared.vt()
    }

    /// How the program ended; `None` while it runs.
    pub fn exit(&self) -> Option<Exit> {
        self.shared.exit.get().copied()
    }

    /// Logical input (`terminal.send`, `agent.send`): admitted whole, or refused with nothing written. The caller
    /// answers a refusal with [`super::queue::send_error`].
    pub fn send(&self, bytes: Vec<u8>) -> Result<(), RejectReason> {
        self.shared.input.admit(bytes)
    }

    /// Raw input from attach stream `stream` (one `DATA` frame): admitted whole, or refused whole with an
    /// `input_rejected` event to the sink.
    pub fn input(&self, stream: u32, bytes: Vec<u8>) -> Result<(), RejectReason> {
        let len = bytes.len() as u64;
        self.send(bytes).inspect_err(|&reason| {
            self.reporter.sink.input_rejected(InputRejected {
                terminal: self.terminal().clone(),
                stream,
                bytes: len,
                reason,
            });
        })
    }

    /// Emits the coalesced changes due at `now` (title before cwd). Called at the times [`Sink::flush_at`] asked
    /// for; an early call emits nothing.
    pub fn flush(&self, now: Instant) {
        let changes = self.reporter.lock().coalescer.flush(now);
        for change in changes {
            let event = match change {
                Change::Title(title) => VtEvent::Title(title),
                Change::Cwd(cwd) => VtEvent::Cwd(cwd),
            };
            self.reporter.emit(event);
        }
    }

    /// The working directory: the last one the shell reported, else the foreground process's, read from
    /// `<proc>/<pgid>/cwd` (`proc` is `/proc` outside tests). `/proc` is read only here, on demand, and only when
    /// the shell reported none (AC-PTY-14). `None` when neither is available (no report and the program exited).
    pub fn cwd(&self, proc: &Path) -> Option<String> {
        if let Some(cwd) = self.reporter.lock().cwd.clone() {
            return Some(cwd);
        }
        let foreground = self.pty.foreground(proc).ok()?;
        Some(foreground.cwd.to_string_lossy().into_owned())
    }

    /// Starts killing the program: hangup now, `SIGKILL` after the grace unless it exits.
    pub fn kill(&self, now: Instant) -> Kill {
        self.pty.kill(now)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The writer stops once its input ends (PTY contract); the `Pty` field then cancels and hangs up.
        self.shared.input.close();
    }
}

impl Shared {
    /// A panic while parsing (a hook) poisons the mutex but leaves the VT valid; it stays readable.
    fn vt(&self) -> MutexGuard<'_, Terminal> {
        self.vt.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Reporter {
    fn lock(&self) -> MutexGuard<'_, Reported> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `hooks` with the reporting hooks set to this reporter.
    fn hooks(self: &Arc<Reporter>, hooks: Hooks) -> Hooks {
        let this = Arc::clone(self);
        let title = move |title: &str| {
            let due = this.lock().coalescer.title(title, this.clock.now());
            this.schedule(due);
        };
        let this = Arc::clone(self);
        let cwd = move |cwd: ReportedCwd| this.cwd(cwd);
        let this = Arc::clone(self);
        let mark = move |mark: SemanticPrompt<'_>| this.emit(VtEvent::Mark(Mark::from(mark)));
        let this = Arc::clone(self);
        let notify = move |note: Notification<'_>| {
            this.emit(VtEvent::Notify(Notify {
                terminal: Some(this.terminal.clone()),
                title: (!note.title.is_empty()).then(|| note.title.into_owned()),
                body: note.body.into_owned(),
            }));
        };
        let this = Arc::clone(self);
        let reset = move || {
            let now = this.clock.now();
            let due = {
                let mut state = this.lock();
                state.cwd = None;
                state.coalescer.title("", now)
            };
            this.schedule(due);
        };
        hooks
            .on_title(title)
            .on_cwd(cwd)
            .on_semantic_prompt(mark)
            .on_notification(notify)
            .on_reset(reset)
    }

    fn cwd(&self, cwd: ReportedCwd) {
        if !coalesce::is_local_host(cwd.host.as_deref(), &HOSTNAME) {
            return;
        }
        let now = self.clock.now();
        let due = {
            let mut state = self.lock();
            let due = state.coalescer.cwd(&cwd.path, now);
            state.cwd = Some(cwd.path);
            due
        };
        self.schedule(due);
    }

    fn output(&self) {
        let now = self.clock.now();
        if self.lock().coalescer.output(now) {
            self.emit(VtEvent::Activity);
        }
    }

    fn schedule(&self, due: Option<Instant>) {
        if let Some(at) = due {
            self.sink.flush_at(&self.terminal, at);
        }
    }

    fn emit(&self, event: VtEvent) {
        self.sink.event(&self.terminal, event);
    }
}

impl From<SemanticPrompt<'_>> for Mark {
    fn from(mark: SemanticPrompt<'_>) -> Mark {
        match mark {
            SemanticPrompt::PromptStart(_) => Mark::PromptStart,
            SemanticPrompt::InputStart => Mark::InputStart,
            SemanticPrompt::OutputStart { .. } => Mark::OutputStart,
            SemanticPrompt::CommandEnd { exit_code } => Mark::CommandEnd { exit_code },
        }
    }
}

/// This machine's name, for telling local OSC 7 reports from remote ones; empty when unreadable (then only
/// host-less and `localhost` reports count).
static HOSTNAME: LazyLock<String> = LazyLock::new(|| {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_owned())
        .unwrap_or_default()
});

impl Input {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn admit(&self, bytes: Vec<u8>) -> Result<(), RejectReason> {
        self.lock().admit(bytes)?;
        self.ready.notify_one();
        Ok(())
    }

    fn reply(&self, bytes: &[u8]) {
        if self.lock().reply(bytes) {
            self.ready.notify_one();
        } else {
            tracing::warn!(
                bytes = bytes.len(),
                "terminal reply dropped: reply reserve full or terminal closed"
            );
        }
    }

    fn close(&self) {
        self.lock().close();
        self.ready.notify_all();
    }
}

impl Iterator for Writer {
    type Item = Vec<u8>;

    fn next(&mut self) -> Option<Vec<u8>> {
        let mut queue = self.0.lock();
        loop {
            match queue.take_next() {
                Next::Write(item) => return Some(item),
                Next::End => return None,
                Next::Wait => queue = self.0.ready.wait(queue).unwrap_or_else(PoisonError::into_inner),
            }
        }
    }
}
