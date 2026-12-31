//! [`Remote`], the stand-in for a `Pty` whose program a holder runs: its spawn or adoption, its two I/O threads,
//! and who ends the program.

use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::{CHANNEL, Held, Holders, Link, Msg, Slot, WINDOW, lock, spawn_thread};
use crate::core::holder_proto as proto;
use crate::pty::{self, Exit, Size, Spawn};

/// How long a spawn waits for the holder's answer.
const SPAWN_WAIT: Duration = Duration::from_secs(15);

/// Owns a new held program (or an ended one being adopted) until both its I/O threads run; its [`Remote`] does from
/// then on. Dropped before that, it ends and forgets the program, unless the core is leaving: then, as when a
/// [`Remote`] is dropped, the holder keeps it (a handover: the next core adopts it) or ends it with all the others
/// (a stop).
struct Starting {
    link: Arc<Link>,
    id: u32,
    /// Cleared once the threads run, and for a running program being adopted: its holder keeps it.
    discard: bool,
}

impl Drop for Starting {
    fn drop(&mut self) {
        if !self.discard {
            return;
        }
        lock(&self.link.acks).remove(&self.id);
        if !self.link.leaving() {
            self.link.discard(self.id);
        }
    }
}

/// The stand-in for a `Pty` in a session whose program a holder runs.
pub struct Remote {
    link: Arc<Link>,
    id: u32,
    pid: u32,
    ended: Arc<AtomicBool>,
    /// The size asked for last. Held while one is sent, so that they arrive in order.
    size: Arc<Mutex<Size>>,
}

impl Remote {
    /// Starts `spec` as terminal `name` in the current holder (a new one when there is none); like `Pty::spawn`.
    pub fn spawn<O, E, I>(
        holders: &Holders,
        name: &str,
        spec: &Spawn,
        below: bool,
        output: O,
        exited: E,
        input: I,
    ) -> io::Result<Remote>
    where
        O: FnMut(&[u8]) + Send + 'static,
        E: FnOnce(Exit) + Send + 'static,
        I: IntoIterator<Item = Vec<u8>> + Send + 'static,
    {
        let link = holders.current()?;
        let id = link.next.fetch_add(1, Ordering::AcqRel);
        let (tx, rx) = mpsc::sync_channel(CHANNEL);
        let (answer, answered) = mpsc::channel();
        lock(&link.slots).insert(
            id,
            Slot {
                name: name.to_owned(),
                tx,
                unclaimed: false,
                end: Arc::default(),
            },
        );
        lock(&link.waiting).insert(id, answer);
        let msg = proto::Spawn {
            name: name.to_owned(),
            argv: spec.argv.iter().map(|arg| pty::os_bytes(arg)).collect(),
            cwd: pty::os_bytes(spec.cwd.as_os_str()),
            env: spec
                .env
                .iter()
                .map(|(k, v)| (pty::os_bytes(k), pty::os_bytes(v)))
                .collect(),
            cols: spec.size.cols,
            rows: spec.size.rows,
            cell: spec.size.cell,
            below,
        };
        let sent = link.send(&proto::json(proto::SPAWN, id, &msg));
        let pid = match sent.map(|()| answered.recv_timeout(SPAWN_WAIT)) {
            Ok(Ok(Ok(pid))) => pid,
            failed => {
                lock(&link.waiting).remove(&id);
                let err = match failed {
                    Ok(Ok(Err(err))) => io::Error::other(err),
                    Ok(Err(RecvTimeoutError::Timeout)) => {
                        link.discard(id);
                        io::Error::new(io::ErrorKind::TimedOut, "the PTY holder did not answer")
                    }
                    Ok(Err(RecvTimeoutError::Disconnected)) => io::Error::other("the PTY holder is gone"),
                    Err(err) => err,
                    Ok(Ok(Ok(_))) => io::Error::other("unreachable"),
                };
                lock(&link.slots).remove(&id);
                return Err(err);
            }
        };
        let starting = Starting {
            link,
            id,
            discard: true,
        };
        Remote::start(starting, (pid, spec.size), rx, output, exited, input)
    }

    /// Takes over `held` (its replay is the caller's): its output and end from now on, input from `input`. Fails
    /// with [`io::ErrorKind::NotConnected`] when its holder died before: the terminal was lost. On any other failure
    /// a program that still runs stays in its holder, for the next start to adopt.
    pub fn adopt<O, E, I>(held: Held, output: O, exited: E, input: I) -> io::Result<Remote>
    where
        O: FnMut(&[u8]) + Send + 'static,
        E: FnOnce(Exit) + Send + 'static,
        I: IntoIterator<Item = Vec<u8>> + Send + 'static,
    {
        let ended = {
            let mut slots = lock(&held.link.slots);
            match slots.get_mut(&held.id) {
                // Its end is queued: nothing more comes for it.
                Some(slot) if slot.end.get().is_some() => {
                    slots.remove(&held.id);
                    true
                }
                Some(slot) => {
                    slot.unclaimed = false;
                    false
                }
                None => return Err(io::Error::new(io::ErrorKind::NotConnected, "the PTY holder is gone")),
            }
        };
        let starting = Starting {
            link: held.link,
            id: held.id,
            discard: ended,
        };
        Remote::start(starting, (held.pid, held.size), held.rx, output, exited, input)
    }

    /// Starts the two I/O threads of the program `id`, for a spawn and an adoption alike. When one cannot start,
    /// `starting` decides what becomes of the program, and neither `output` nor `exited` is called.
    fn start<O, E, I>(
        mut starting: Starting,
        (pid, size): (u32, Size),
        rx: Receiver<Msg>,
        mut output: O,
        exited: E,
        input: I,
    ) -> io::Result<Remote>
    where
        O: FnMut(&[u8]) + Send + 'static,
        E: FnOnce(Exit) + Send + 'static,
        I: IntoIterator<Item = Vec<u8>> + Send + 'static,
    {
        let (link, id) = (Arc::clone(&starting.link), starting.id);
        let ended = Arc::new(AtomicBool::new(false));
        let (ack, acked) = mpsc::channel();
        lock(&link.acks).insert(id, ack);
        let (delivering, done) = (Arc::clone(&link), Arc::clone(&ended));
        // The delivery thread gets the program's messages only once both threads run: after a failed start the
        // session hears nothing more of it.
        let (deliver, delivery) = mpsc::channel::<Receiver<Msg>>();
        spawn_thread(format!("pty-r-{pid}"), move || {
            // A panic of `output` (a hook) leaves nobody to parse this program: it is ended, as a local PTY whose
            // reader panicked, and only its end is delivered from then on.
            let mut parsing = true;
            let mut done_with = 0;
            for msg in delivery.into_iter().flatten() {
                match msg {
                    Msg::Output(bytes) => {
                        // Unwind safe: `output` is not called again, and the VT it parses into stays valid.
                        if parsing && panic::catch_unwind(AssertUnwindSafe(|| output(&bytes))).is_err() {
                            parsing = false;
                            let _ = delivering.send(&proto::frame(proto::KILL, id, &[]));
                        }
                        done_with += proto::cost(bytes.len()) as u32;
                        if done_with >= WINDOW / 4 {
                            let _ = delivering.send(&proto::frame(proto::CREDIT, id, &done_with.to_le_bytes()));
                            done_with = 0;
                        }
                    }
                    Msg::Barrier(ack) => {
                        let _ = ack.send(());
                    }
                    Msg::Exited(exit, lost) => {
                        done.store(true, Ordering::Release);
                        lock(&delivering.acks).remove(&id);
                        exited(exit);
                        if lost.is_none() && !delivering.leaving() {
                            let _ = delivering.send(&proto::frame(proto::RELEASE, id, &[]));
                        }
                        return;
                    }
                }
            }
        })?;
        let writing = Arc::clone(&link);
        spawn_thread(format!("pty-w-{pid}"), move || {
            // One item in flight: the next is taken from the queue once the holder wrote this one whole, so the
            // queue's budget and a send's Enter delay count as with a local PTY.
            for item in input {
                if writing.send(&proto::frame(proto::INPUT, id, &item)).is_err() || acked.recv().is_err() {
                    break;
                }
            }
        })?;
        starting.discard = false;
        let _ = deliver.send(rx);
        Ok(Remote {
            link,
            id,
            pid,
            ended,
            size: Arc::new(Mutex::new(size)),
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn resize(&self, size: Size) -> io::Result<()> {
        let mut last = lock(&self.size);
        *last = size;
        send_size(&self.link, self.id, size)
    }

    /// Has the program's console forget its screen but for the row of the cursor; false where the holder cannot.
    pub fn clear(&self) -> bool {
        self.link.clears() && self.link.send(&proto::frame(proto::CLEAR, self.id, &[])).is_ok()
    }

    /// Hangs the program up now; the holder kills it after the grace.
    pub fn kill(&self) {
        let _ = self.link.send(&proto::frame(proto::KILL, self.id, &[]));
    }

    /// Resizes down a row and back, a moment apart, so a full-screen program repaints a screen rebuilt from its
    /// tail. Back is to the size asked for last: a window may have set its own meanwhile.
    pub fn nudge(&self) {
        let (link, id, last) = (Arc::clone(&self.link), self.id, Arc::clone(&self.size));
        let _ = spawn_thread(format!("zk-nudge-{}", self.pid), move || {
            let send = |less: u16| {
                let last = lock(&last);
                let rows = last.rows.saturating_sub(less).max(1);
                let _ = send_size(&link, id, Size { rows, ..*last });
            };
            send(1);
            thread::sleep(Duration::from_millis(50));
            send(0);
        });
    }
}

fn send_size(link: &Link, id: u32, size: Size) -> io::Result<()> {
    let msg = proto::Size {
        cols: size.cols,
        rows: size.rows,
        cell: size.cell,
    };
    link.send(&proto::json(proto::RESIZE, id, &msg))
}

impl Drop for Remote {
    /// A dropped session hangs its program up, unless the core is leaving: then the holder keeps it.
    fn drop(&mut self) {
        if !self.link.leaving() && !self.ended.load(Ordering::Acquire) {
            self.kill();
        }
    }
}
