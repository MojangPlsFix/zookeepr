//! One terminal in the daemon: a [`Pty`] running the program and the authoritative VT it feeds (M1.T7, D15, D46,
//! PLAN §Threading model).
//!
//! - The PTY's reader thread parses every output chunk into this terminal's VT, holding the VT mutex for that one
//!   chunk only. The VT's query replies go to the input queue's reply lane from inside that call.
//! - The PTY's writer thread drains the input queue ([`super::queue`]): replies first, then admitted inputs, each
//!   written whole. Closing the session ends the queue, which stops the writer.
//! - On exit (reported after the last output was parsed) the VT and the exit stay readable until the session is
//!   dropped; input from then on is refused with `not_running`.
//!
//! Nothing here touches the disk: screens and scrollback live in memory only (D23).

use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::{InputRejected, RejectReason};
use zookeepr_vt::{Hooks, Terminal};

use super::queue::{Next, Queue};
use crate::pty::{Exit, Kill, Pty, Spawn};

/// Where a session reports what happens to it. Called from the session's PTY threads and from [`Session::input`].
pub trait Sink: Send + Sync {
    /// A raw input was refused whole; the PTY received none of its bytes.
    fn input_rejected(&self, rejected: InputRejected);
    /// The program exited. Called once, after its last output was parsed into the VT.
    fn exited(&self, terminal: &TerminalId, exit: Exit);
}

/// A running (or exited) terminal. Dropping it ends the input queue and hangs up a program that still runs.
pub struct Session {
    terminal: TerminalId,
    shared: Arc<Shared>,
    sink: Arc<dyn Sink>,
    pty: Pty,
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
    /// Starts `spec` on a new terminal with a `spec.size` VT using `hooks`. The session sets the VT's `write_pty`
    /// hook itself (replies go to the PTY even when no client is attached), replacing one set in `hooks`; set
    /// `program_status` there for the terminal to answer the `OSC 7501;?` probe.
    ///
    /// Fails, with no process left running, when the VT cannot be created or the program cannot be spawned.
    pub fn spawn(terminal: TerminalId, spec: &Spawn, hooks: Hooks, sink: Arc<dyn Sink>) -> io::Result<Session> {
        let input = Arc::new(Input::default());
        let hooks = hooks.on_write_pty({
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
            move |bytes: &[u8]| shared.vt().write(bytes)
        };
        let exited = {
            let shared = Arc::clone(&shared);
            let sink = Arc::clone(&sink);
            let terminal = terminal.clone();
            move |exit: Exit| {
                // Recorded before the queue closes, so whoever sees `not_running` also sees the exit.
                let _ = shared.exit.set(exit);
                shared.input.close();
                sink.exited(&terminal, exit);
            }
        };
        let pty = Pty::spawn(spec, output, exited, Writer(Arc::clone(&shared.input)))?;
        Ok(Session {
            terminal,
            shared,
            sink,
            pty,
        })
    }

    pub fn terminal(&self) -> &TerminalId {
        &self.terminal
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
            self.sink.input_rejected(InputRejected {
                terminal: self.terminal.clone(),
                stream,
                bytes: len,
                reason,
            });
        })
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
