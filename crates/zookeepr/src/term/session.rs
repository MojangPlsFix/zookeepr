//! One terminal in the daemon: a [`Pty`] running the program and the authoritative VT it feeds (M1.T7, D15, D46,
//! PLAN §Threading model).
//!
//! - The PTY's reader thread parses every output chunk into this terminal's VT, holding the VT mutex for that one
//!   chunk only. The VT's query replies go to the input queue's reply lane from inside that call.
//! - The PTY's writer thread drains the input queue ([`super::queue`]): replies first, then admitted inputs, each
//!   written whole, a send's Enter its delay after the send's text was written. Every input (sends, `agent send`,
//!   attach `DATA`, focus reports) is admitted to that one queue, so they reach the program in admission order.
//!   Closing the session ends the queue, which stops the writer.
//! - On exit (reported after the last output was parsed) the VT and the exit stay readable until the session is
//!   dropped; input from then on is refused with `not_running`.
//! - Attach streams (M1.T9, [`super::attach`]) are fed from the same VT critical section: a paint, its
//!   continuation and the first live byte after it come from one byte boundary, and a resize (M1.T10) is applied
//!   to the PTY and the VT, and marked on every stream, between two parsed chunks. The program's end closes the
//!   streams with `exited`, `killed` (after [`Session::kill`]) or `lost` (after a reader panic).
//! - Pictures ([`super::pictures`]) are taken out of the output on its way into the VT: the VT and the streams get
//!   stamps in their place, the program its answers.
//! - What the VT reports becomes [`VtEvent`]s for the sink (M1.T8): title and cwd coalesced to ≤ 4 Hz per field
//!   ([`super::coalesce`]), OSC 133 marks and OSC 9/777 notifications as they come, `activity` ≤ 1 Hz. A pending
//!   coalesced change asks the sink for a [`Session::flush`] at the end of its window ([`Sink::flush_at`]); the
//!   session runs no timer of its own.
//!
//! Nothing here touches the disk (D23).

mod clear;
mod input;
mod reporter;

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::frame::{CloseReason, SizeMsg};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{InputRejected, RejectReason, Scrollback};
use zookeepr_proto::notify::Notify;
use zookeepr_proto::picture::{PictureKey, PicturePart};
use zookeepr_proto::terminal::CommandState;
use zookeepr_vt::{Hooks, Mode, ProgramStatus, Terminal};

use super::attach::{Key, OnWritten, Outlet, Streams};
use super::coalesce::Change;
use super::pictures::{self, Pictures};
use super::program::Program;
use super::ran::Ran;
use super::signals::{Reads, Signals};
use super::{flow, owner};
use crate::core::holder::Replay;
use crate::core::holder_proto::Screen;
use crate::ipc::holder::link::{Held, Holders, Remote};
use crate::pty::{self, Exit, Foreground, Processes, Pty, Size, Spawn};
use input::{Input, Writer};
use reporter::Reporter;

/// Where a session reports what happens to it. Called from the session's PTY threads, from [`Session::input`]
/// and from [`Session::flush`]. Calls from the reader thread ([`Sink::event`] other than from a flush, and
/// [`Sink::flush_at`]) happen while it holds the VT: they must not call back into the session.
pub trait Sink: Send + Sync {
    /// A raw input was refused whole; the PTY received none of its bytes.
    fn input_rejected(&self, rejected: InputRejected);
    /// The program exited. Called once, after its last output was parsed into the VT and before the attach
    /// streams get their `CLOSE`.
    fn exited(&self, terminal: &TerminalId, exit: Exit);
    /// Something the VT reported, already rate-limited.
    fn event(&self, terminal: &TerminalId, event: VtEvent);
    /// A coalesced change is pending: call [`Session::flush`] at or after `at`. Called once per opened window.
    fn flush_at(&self, terminal: &TerminalId, at: Instant);
    /// Whether `mark` is a shell's, not one that an agent writes for itself.
    fn is_shells(&self, _mark: Mark) -> bool {
        true
    }
    /// A piece of output was parsed: whether a prompt of the shell's stands at its end whose marks did not count.
    fn prompt_stands(&self) -> bool {
        false
    }
    /// The daemon's wall clock, which the user's line and a shell's prompt are timed by; the system's where there is
    /// no daemon.
    fn now_ms(&self) -> u64 {
        crate::ipc::clock::real_wall_ms()
    }
    /// Something a wait looks for changed ([`Signals`]). Called only while someone waits; from the reader thread it
    /// holds the VT.
    fn changed(&self) {}
}

/// What a terminal's VT reports, in the order it was parsed (coalesced fields when their window ends).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VtEvent {
    /// The window title (OSC 0/2); empty after a full reset. ≤ 4 Hz.
    Title(String),
    /// The shell's command began or ended. ≤ 4 Hz.
    Command(CommandState),
    /// The working directory the shell reported (OSC 7 from this host, OSC 9;9, OSC 1337 `CurrentDir`). ≤ 4 Hz.
    Cwd(String),
    /// A command of the shell's that ran for long is over.
    Ran(Ran),
    /// An OSC 133 mark.
    Mark(Mark),
    /// A desktop notification (OSC 9, OSC 777 `notify`), with `terminal` set.
    Notify(Notify),
    /// Output arrived (unseen output for clients that do not show the terminal). ≤ 1 Hz.
    Activity,
    /// An OSC 7501 program-status report (only with a `program_status` hook, which also answers the probe).
    Status(ProgramStatus<'static>),
    /// Text a program put on the clipboard (OSC 52). At once after a quiet spell, else ≤ 4 Hz.
    Clipboard(String),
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

/// What a session's sink may do to its own session, also from the reader thread (it takes no session lock): type
/// into it. It never keeps the session alive.
pub struct Handle {
    input: Weak<Input>,
}

impl Handle {
    /// [`Session::send_then`]; `false` when the input was refused or the session is gone.
    pub fn send_then(&self, bytes: Vec<u8>, tail: &[u8], delay: Duration) -> bool {
        self.input
            .upgrade()
            .is_some_and(|input| input.admit_then(bytes, tail.to_vec(), delay).is_ok())
    }
}

/// A running (or exited) terminal. Dropping it ends the input queue and hangs up a program that still runs (a held
/// one only while the core is not handing it over).
pub struct Session {
    shared: Arc<Shared>,
    reporter: Arc<Reporter>,
    program: Program,
}

/// A session before its program runs.
struct Parts {
    shared: Arc<Shared>,
    reporter: Arc<Reporter>,
}

struct Shared {
    vt: Mutex<Terminal>,
    /// Taken only while `vt` is held, or to read a picture.
    pictures: Mutex<Pictures>,
    /// Taken only while `vt` is held, or for what does not depend on the byte stream (credit, detach).
    streams: Mutex<Streams>,
    /// Gives the program an answer of its terminal.
    reply: Reply,
    input: Arc<Input>,
    exit: OnceLock<Exit>,
    /// The reader panicked: the streams close with `lost`.
    lost: AtomicBool,
    /// [`Session::kill`] was called: the streams close with `killed`.
    killed: AtomicBool,
}

type Reply = Arc<dyn Fn(&[u8]) + Send + Sync>;

/// Marks the terminal lost when the reader unwinds through it.
struct LostOnPanic<'a>(&'a AtomicBool);

impl Drop for LostOnPanic<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.store(true, Ordering::Release);
        }
    }
}

impl Session {
    /// Starts `spec` on a new terminal with a `spec.size` VT that keeps `scrollback` (the `core.settings` limits)
    /// using `hooks`, on the system clock. The session sets the VT's `write_pty` hook itself (replies go to the
    /// PTY even when no client is attached) and its `title`,
    /// `cwd`, `semantic_prompt`, `notification` and `reset` hooks (they become [`VtEvent`]s), replacing those set
    /// in `hooks`; set `program_status` there for the terminal to answer the `OSC 7501;?` probe.
    ///
    /// Fails, with no process left running, when the VT cannot be created or the program cannot be spawned.
    pub fn spawn(
        terminal: TerminalId,
        spec: &Spawn,
        scrollback: Scrollback,
        hooks: Hooks,
        sink: Arc<dyn Sink>,
    ) -> io::Result<Session> {
        Session::spawn_with_clock(terminal, spec, scrollback, hooks, sink, Arc::new(SystemClock))
    }

    /// [`Session::spawn`] with the time source for coalescing.
    pub fn spawn_with_clock(
        terminal: TerminalId,
        spec: &Spawn,
        scrollback: Scrollback,
        hooks: Hooks,
        sink: Arc<dyn Sink>,
        clock: Arc<dyn Clock>,
    ) -> io::Result<Session> {
        let parts = Parts::new(terminal, spec.size, scrollback, hooks, sink, clock, Arc::default())?;
        parts.spawn(spec, None, None)
    }

    /// Starts a registered terminal, using a PTY holder when available. Put any restore notice on the VT before
    /// the program can write its first bytes.
    pub(super) fn spawn_managed(
        terminal: TerminalId,
        spec: &Spawn,
        scrollback: Scrollback,
        hooks: Hooks,
        sink: Arc<dyn Sink>,
        holders: Option<&Holders>,
        note: Option<&str>,
    ) -> io::Result<Session> {
        let parts = Parts::new(
            terminal,
            spec.size,
            scrollback,
            hooks,
            sink,
            Arc::new(SystemClock),
            Arc::default(),
        )?;
        parts.spawn(spec, holders, note)
    }

    /// Takes over the program a PTY holder kept across a core restart (`held`): its screen rebuilt as
    /// [`Held::replay`] says (the handed-over screen and the output after it; else the tail quietly, with `quiet`
    /// set meanwhile, which the caller's status hook also honours; nothing in `safe_mode`), then its output, end and
    /// input as for a spawned one. A screen not handed over gets a nudge so a full-screen program repaints it.
    pub fn adopt(
        terminal: TerminalId,
        held: Held,
        scrollback: Scrollback,
        hooks: Hooks,
        sink: Arc<dyn Sink>,
        quiet: Arc<AtomicBool>,
        safe_mode: bool,
    ) -> io::Result<Session> {
        let replay = held.replay(safe_mode);
        let screen = (held.screen.as_ref()).filter(|_| matches!(replay, Replay::Exact { .. } | Replay::Gap));
        // A screen is painted at the size it had. The core that handed it over may have resized the program since
        // (alpha 6 does): painted at another size it would overwrite history, so the resize comes after.
        let painted = screen
            .filter(|screen| screen.cols > 0 && screen.rows > 0)
            .map_or(held.size, |screen| Size {
                cols: screen.cols,
                rows: screen.rows,
                ..held.size
            });
        let parts = Parts::new(
            terminal,
            painted,
            scrollback,
            hooks,
            sink,
            Arc::new(SystemClock),
            Arc::clone(&quiet),
        )?;
        let (mut output, exited, writer) = parts.callbacks();
        quiet.store(true, Ordering::Release);
        if let Some(screen) = screen {
            let mut vt = parts.shared.vt();
            parts.shared.pictures().take_over(&mut vt, &screen.paint);
            let Size { cols, rows, cell } = held.size;
            if painted != held.size {
                vt.resize(cols, rows, cell.0.into(), cell.1.into())
                    .map_err(io::Error::other)?;
            }
        }
        match replay {
            Replay::Exact { from } => {
                // Output after the handed-over screen was never parsed: its replies and reports are due now.
                quiet.store(false, Ordering::Release);
                output(held.tail.get(from..).unwrap_or_default());
            }
            Replay::Gap | Replay::Inexact => {
                if replay == Replay::Gap {
                    // Whatever the screen ended in, its end is lost.
                    output(b"\x18\r\n");
                }
                if held.raw_offset > 0 && pictures::starts_inside(&held.tail) {
                    // The rest of a picture is no text: a string nobody reads takes it.
                    output(b"\x1b_-");
                }
                output(&held.tail);
            }
            Replay::Blank => {}
        }
        quiet.store(false, Ordering::Release);
        let nudge = (!matches!(replay, Replay::Exact { .. }) && held.end().get().is_none()).then_some(held.size);
        let remote = Remote::adopt(held, output, exited, writer)?;
        if let Some(size) = nudge {
            remote.nudge(size);
        }
        Ok(parts.session(Program::Held(remote)))
    }

    pub fn terminal(&self) -> &TerminalId {
        &self.reporter.terminal
    }

    /// Pid of the program, which is also its process-group and session id.
    pub fn pid(&self) -> u32 {
        self.program.pid()
    }

    /// The exact screen for a planned restart's handover ([`pictures::screen`]); `None` once the program ended.
    pub fn handover_screen(&self) -> Option<Screen> {
        if self.exit().is_some() {
            return None;
        }
        let vt = self.vt();
        pictures::screen(&vt, &self.shared.pictures())
    }

    /// The bytes of picture `key` from `from` on.
    pub fn picture(&self, key: PictureKey, from: u32) -> Result<PicturePart, ErrorBody> {
        self.shared.pictures().part(key, from)
    }

    /// Waits until every queued input and reply was handed to the program (or `deadline` passes); returns whether
    /// it was.
    pub fn input_drained(&self, deadline: Instant) -> bool {
        loop {
            let queue = self.shared.input.lock();
            if queue.input_bytes() + queue.reply_bytes() == 0 {
                return true;
            }
            drop(queue);
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Parts {
    /// The VT, reporter and input queue of a new session of `size`.
    fn new(
        terminal: TerminalId,
        size: Size,
        scrollback: Scrollback,
        hooks: Hooks,
        sink: Arc<dyn Sink>,
        clock: Arc<dyn Clock>,
        quiet: Arc<AtomicBool>,
    ) -> io::Result<Parts> {
        let input = Arc::new(Input::default());
        let reporter = Arc::new(Reporter {
            terminal,
            sink,
            clock,
            state: Mutex::default(),
            quiet: Arc::clone(&quiet),
            signals: Arc::default(),
        });
        let reply: Reply = Arc::new({
            let input = Arc::clone(&input);
            move |reply| {
                if !quiet.load(Ordering::Acquire) {
                    input.reply(reply);
                }
            }
        });
        let hooks = reporter.hooks(hooks).on_write_pty({
            let reply = Arc::clone(&reply);
            move |bytes| reply(bytes)
        });
        let mut vt = Terminal::with_scrollback(
            size.cols,
            size.rows,
            hooks,
            usize::try_from(scrollback.lines).unwrap_or(usize::MAX),
            usize::try_from(scrollback.max_bytes).unwrap_or(usize::MAX),
        )
        .map_err(io::Error::other)?;
        vt.set_resize_pulls_scrollback(!pty::CONSOLE_HOST)
            .and_then(|()| vt.enable_pictures())
            .and_then(|()| vt.resize(size.cols, size.rows, size.cell.0.into(), size.cell.1.into()))
            .map_err(io::Error::other)?;
        let mut pictures = Pictures::new();
        pictures.set_cell(size.cell);
        let shared = Arc::new_cyclic(|weak: &Weak<Shared>| {
            let weak = weak.clone();
            let on_written: OnWritten = Arc::new(move |key, seq| {
                if let Some(shared) = weak.upgrade() {
                    shared.paint_written(key, seq);
                }
            });
            Shared {
                vt: Mutex::new(vt),
                pictures: Mutex::new(pictures),
                reply,
                streams: Mutex::new(Streams::new(on_written)),
                input,
                exit: OnceLock::new(),
                lost: AtomicBool::new(false),
                killed: AtomicBool::new(false),
            }
        });
        Ok(Parts { shared, reporter })
    }

    fn spawn(self, spec: &Spawn, holders: Option<&Holders>, note: Option<&str>) -> io::Result<Session> {
        if let Some(note) = note {
            self.shared.vt().write(note.as_bytes());
        }
        let (output, exited, writer) = self.callbacks();
        let program = match holders {
            Some(holders) => Program::Held(Remote::spawn(
                holders,
                &self.reporter.terminal.to_string(),
                spec,
                note.is_some(),
                output,
                exited,
                writer,
            )?),
            None => Program::Local(Pty::spawn_at(spec, note.is_some(), output, exited, writer)?),
        };
        Ok(self.session(program))
    }

    /// The program's output and exit callbacks and its input, as `Pty::spawn` takes them.
    fn callbacks(
        &self,
    ) -> (
        impl FnMut(&[u8]) + Send + 'static,
        impl FnOnce(Exit) + Send + 'static,
        Writer,
    ) {
        let shared = &self.shared;
        let reporter = &self.reporter;
        let output = {
            let shared = Arc::clone(shared);
            let reporter = Arc::clone(reporter);
            move |bytes: &[u8]| {
                let _lost = LostOnPanic(&shared.lost);
                let mut vt = shared.vt();
                let bytes = &*shared.pictures().feed(&mut vt, bytes, &mut |answer| {
                    (shared.reply)(&pictures::typed(answer, pty::CONSOLE_HOST))
                });
                // Still under the VT lock: whoever sees the chunk on screen also sees its `activity` decision.
                reporter.output();
                shared.streams().output(&vt, bytes);
                if reporter.signals.output(&vt, bytes, reporter.sink.now_ms()) {
                    reporter.sink.changed();
                }
            }
        };
        let exited = {
            let shared = Arc::clone(shared);
            let reporter = Arc::clone(reporter);
            move |exit: Exit| {
                // Recorded before the queue closes, so whoever sees `not_running` also sees the exit.
                let _ = shared.exit.set(exit);
                shared.input.close();
                let reason = flow::ended(
                    exit,
                    shared.lost.load(Ordering::Acquire),
                    shared.killed.load(Ordering::Acquire),
                );
                reporter.signals.lock().exit = Some(exit);
                reporter.poke();
                // The sink first: a client that sees the streams' CLOSE also sees the ended record.
                reporter.sink.exited(&reporter.terminal, exit);
                let vt = shared.vt();
                shared.streams().ended(&vt, reason);
            }
        };
        (output, exited, Writer(Arc::clone(&self.shared.input)))
    }

    fn session(self, program: Program) -> Session {
        Session {
            shared: self.shared,
            reporter: self.reporter,
            program,
        }
    }
}

impl Session {
    /// The VT, locked. Keep the guard short: the reader waits on it to parse the next output chunk.
    pub fn vt(&self) -> MutexGuard<'_, Terminal> {
        self.shared.vt()
    }

    /// The VT, unless someone holds it (a test standing in for the reader, which waits for it instead; the race
    /// tests run on Linux).
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn try_vt(&self) -> Option<MutexGuard<'_, Terminal>> {
        self.shared.vt.try_lock().ok()
    }

    /// How the program ended; `None` while it runs.
    pub fn exit(&self) -> Option<Exit> {
        self.shared.exit.get().copied()
    }

    /// A [`Handle`] on this session for its sink.
    pub fn handle(&self) -> Handle {
        Handle {
            input: Arc::downgrade(&self.shared.input),
        }
    }

    /// Logical input (`terminal.send`, `agent.send`): admitted whole, or refused with nothing written. The caller
    /// answers a refusal with [`super::queue::send_error`].
    pub fn send(&self, bytes: Vec<u8>) -> Result<(), RejectReason> {
        self.shared.input.admit(bytes)
    }

    /// One logical input made of `bytes`, then `tail` once `delay` has passed since the writer finished writing
    /// `bytes` to the PTY, with no other input between them: admitted whole (or refused whole) at once, written by
    /// the writer in order. Never blocks on the program.
    pub fn send_then(&self, bytes: Vec<u8>, tail: &[u8], delay: Duration) -> Result<(), RejectReason> {
        self.shared.input.admit_then(bytes, tail.to_vec(), delay)
    }

    /// Each of `parts` once `delay` has passed since the one before it was written, as one input
    /// ([`Session::send_then`]).
    pub fn send_parts(&self, parts: Vec<Vec<u8>>, delay: Duration) -> Result<(), RejectReason> {
        self.shared.input.admit_parts(parts, delay)
    }

    /// The user's line, the commands and the end of this terminal.
    pub fn signals(&self) -> &Arc<Signals> {
        &self.reporter.signals
    }

    /// Wakes the waits after a change to [`Session::signals`].
    pub fn poke(&self) {
        self.reporter.poke();
    }

    /// Raw input from attach stream `stream` (one `DATA` frame): admitted whole, or refused whole with an
    /// `input_rejected` event to the sink. It is the user typing: any key of his begins a line, unless he only answers
    /// a question of the agent (`answering`). `reads`: who gets it.
    pub fn input(&self, stream: u32, bytes: Vec<u8>, reads: Reads, answering: bool) -> Result<(), RejectReason> {
        let signals = &self.reporter.signals;
        let now = self.reporter.sink.now_ms();
        let (typed, begun) = {
            let state = signals.lock();
            (state.line.read(&bytes), state.line.begun())
        };
        let counts = begun || !answering;
        // Where a line begins, the screen shows its prompt. The VT is locked before the state.
        let vt = (typed.any() && counts && !begun).then(|| self.vt());
        // Held over the admission: a message goes in before these keys or waits for what they leave.
        let mut state = signals.lock();
        state.reads(reads);
        state.commands.settle(now);
        let len = bytes.len();
        let admitted = self.send(bytes);
        if admitted.is_ok() && counts {
            if let Some(text) = typed.sent {
                state.commands.submitted(now, text);
            }
            state.typed(typed, vt.as_deref(), now);
        }
        drop(state);
        drop(vt);
        self.told(stream, len, admitted)
    }

    /// Bytes for the program that are no typing of the user's.
    pub fn wheel(&self, stream: u32, bytes: Vec<u8>) -> Result<(), RejectReason> {
        self.told(stream, bytes.len(), self.send(bytes))
    }

    /// Reports a refused raw input of `len` bytes.
    fn told(&self, stream: u32, len: usize, admitted: Result<(), RejectReason>) -> Result<(), RejectReason> {
        admitted.inspect_err(|&reason| {
            self.reporter.sink.input_rejected(InputRejected {
                terminal: self.terminal().clone(),
                stream,
                bytes: len as u64,
                reason,
            });
        })
    }

    /// Emits the coalesced changes due at `now` (title before cwd). Called at the times [`Sink::flush_at`] asked
    /// for; an early call emits nothing.
    pub fn flush(&self, now: Instant) {
        let (changes, next) = {
            let mut state = self.reporter.lock();
            // A flush before anything is due asks for nothing again: the time asked for still stands.
            let due = state.coalescer.deadline().is_some_and(|due| due <= now);
            let changes = state.coalescer.flush(now);
            (changes, state.coalescer.deadline().filter(|_| due))
        };
        for change in changes {
            let event = match change {
                Change::Title(title) => VtEvent::Title(title),
                Change::Cwd(cwd) => VtEvent::Cwd(cwd),
                Change::Clipboard(text) => VtEvent::Clipboard(text),
                Change::Command(state) => VtEvent::Command(state),
                Change::Activity => VtEvent::Activity,
            };
            self.reporter.emit(event);
        }
        // What waits for a later time than this one is asked for again: the sink keeps one time a terminal.
        self.reporter.schedule(next);
    }

    /// The working directory: the last one the shell reported, else the foreground process's, read from
    /// `<proc>/<pgid>/cwd` (`proc` is `/proc` outside tests). `/proc` is read only here, on demand, and only when
    /// the shell reported none (AC-PTY-14). `None` when neither is available (no report and the program exited).
    pub fn cwd(&self, proc: &Path) -> Option<String> {
        if let Some(cwd) = self.reporter.lock().cwd.clone() {
            return Some(cwd);
        }
        let foreground = self.program.foreground(proc, &Processes::default()).ok()?;
        Some(foreground.cwd.to_string_lossy().into_owned())
    }

    /// The name of the program in front ([`Pty::foreground`], read now): `None` while the terminal's own program
    /// is in front, after it exited, or when the process cannot be read.
    pub fn foreground(&self, proc: &Path, seen: &Processes) -> Option<String> {
        if self.exit().is_some() {
            return None;
        }
        let front = self.program.foreground(proc, seen).ok()?;
        (front.pid != self.pid()).then_some(front.comm)
    }

    /// The program in front with its command line, read now: what a program typed into this shell runs as. `None` while
    /// the terminal's own program is in front, after it exited, or when the process cannot be read.
    pub fn front(&self, proc: &Path) -> Option<Foreground> {
        if self.exit().is_some() {
            return None;
        }
        let front = self.program.foreground(proc, &Processes::default()).ok()?;
        (front.pid != self.pid()).then_some(front)
    }

    /// Starts killing the program: hangup now, `SIGKILL` after the grace unless it exits. Its attach streams close
    /// with `killed`.
    pub fn kill(&self, now: Instant) {
        self.shared.killed.store(true, Ordering::Release);
        self.program.kill(now);
    }

    /// Attaches stream `key`, whose frames go to `outlet`. A size owner ([`owner::is_owner`]) first sets the
    /// terminal to `size` when it is valid and differs; the other streams get `SIZE_APPLIED {seq:0}` for it. The
    /// paint (full history) goes out now if the VT is at a boundary, else after the chunk that reaches one.
    /// Returns the connections it was taken from.
    pub fn attach(&self, key: Key, outlet: Arc<dyn Outlet>, owner: bool, size: Size) -> Vec<u64> {
        let mut vt = self.shared.vt();
        if owner && owner::valid(size.cols, size.rows) {
            self.fit(&mut vt, size);
        }
        self.shared.streams().attach(&vt, key, outlet, owner)
    }

    /// Stream `key`'s cells are `cell` pixels now, which counts when it owns the size.
    pub fn recell(&self, key: Key, cell: (u32, u32), grid: (u16, u16)) {
        let mut vt = self.shared.vt();
        if self.shared.streams().owner(key) == Some(true) && vt.size().is_ok_and(|size| size == grid) {
            self.fit(&mut vt, Size::new(grid.0, grid.1).with_cell(cell));
        }
    }

    /// Sets the terminal to `size` where it differs.
    fn fit(&self, vt: &mut Terminal, size: Size) {
        let cells = vt.size().is_ok_and(|current| current == (size.cols, size.rows));
        if cells && (size.cell == (0, 0) || self.shared.pictures().cell() == size.cell) {
            return;
        }
        let applied = SizeMsg {
            seq: 0,
            cols: size.cols,
            rows: size.rows,
        };
        self.apply_size(vt, applied, size.cell);
    }

    /// A `RESIZE` on stream `key`: applied only when `key` owns the size and the size is valid. The PTY and the VT
    /// are resized between two parsed chunks, and every stream gets `SIZE_APPLIED` behind the bytes parsed before.
    /// Returns whether it applied.
    pub fn resize(&self, key: Key, size: SizeMsg, cell: (u32, u32)) -> bool {
        let mut vt = self.shared.vt();
        let owns = self.shared.streams().owner(key) == Some(true);
        let cell = Size::new(0, 0).with_cell(cell).cell;
        owner::applies(owns, size.cols, size.rows) && self.apply_size(&mut vt, size, cell)
    }

    fn apply_size(&self, vt: &mut Terminal, size: SizeMsg, cell: (u16, u16)) -> bool {
        self.shared.pictures().set_cell(cell);
        let new = Size {
            cols: size.cols,
            rows: size.rows,
            cell,
        };
        let applied = self.program.resize(new).map_err(|err| err.to_string()).and_then(|()| {
            vt.resize(size.cols, size.rows, cell.0.into(), cell.1.into())
                .map_err(|err| err.to_string())
        });
        match applied {
            Ok(()) => {
                self.shared.streams().resized(size);
                true
            }
            Err(err) => {
                tracing::warn!(terminal = %self.terminal(), %err, "resize failed; keeping the last geometry");
                false
            }
        }
    }

    /// `CREDIT` on stream `key`.
    pub fn credit(&self, key: Key, n: u32) {
        let due = self.shared.streams().credit(key, n);
        if due {
            let vt = self.vt();
            self.shared.streams().paint_due(&vt, key);
        }
    }

    /// `FOCUS` on an attached stream: `CSI I` / `CSI O` to the program when it asked for focus reports (mode 1004).
    pub fn focus(&self, focused: bool) {
        let wanted = self.vt().mode(Mode::dec(1004)).unwrap_or(false);
        if wanted {
            let report = if focused { b"\x1b[I" } else { b"\x1b[O" };
            // Refused only when the program is gone or its input is full; a focus report is not worth more.
            let _ = self.send(report.to_vec());
        }
    }

    /// Whether stream `key` is attached, and if so whether it owns the size.
    pub fn attached(&self, key: Key) -> Option<bool> {
        self.shared.streams().owner(key)
    }

    /// The client detached stream `key`; returns whether it was attached.
    pub fn detach(&self, key: Key) -> bool {
        self.shared.streams().detach(key)
    }

    /// Connection `conn` is gone: its streams end.
    pub fn detach_conn(&self, conn: u64) {
        self.shared.streams().detach_conn(conn);
    }

    /// Ends every attach stream now with `reason`.
    pub fn close_streams(&self, reason: &CloseReason) {
        self.shared.streams().abort_all(reason);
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

    fn pictures(&self) -> MutexGuard<'_, Pictures> {
        self.pictures.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn streams(&self) -> MutexGuard<'_, Streams> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A client's writer has written paint `seq` of `key`.
    fn paint_written(&self, key: Key, seq: u64) {
        let vt = self.vt();
        self.streams().written(&vt, key, seq);
    }
}
