//! Where a session's program runs: on a PTY of this process (`Local`: tests, servers that are not `core serve`) or
//! in a PTY holder (`Held`: `core serve`, so the program outlives the core). Both have the shape of a [`Pty`].

use std::io;
use std::path::Path;
use std::sync::Weak;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Instant;

use crate::ipc::holder::link::Remote;
use crate::pty::{self, Foreground, Processes, Pty, Size};

pub(crate) enum Program {
    Local(Pty),
    Held(Remote),
}

impl Program {
    pub(crate) fn pid(&self) -> u32 {
        match self {
            Program::Local(pty) => pty.pid(),
            Program::Held(remote) => remote.pid(),
        }
    }

    pub(crate) fn resize(&self, size: Size) -> io::Result<()> {
        match self {
            Program::Local(pty) => pty.resize(size),
            Program::Held(remote) => remote.resize(size),
        }
    }

    /// The program in front, read now (a held one from its process: the core has no descriptor of its terminal).
    pub(crate) fn foreground(&self, proc: &Path, seen: &Processes) -> io::Result<Foreground> {
        match self {
            Program::Local(pty) => pty.foreground(proc, seen),
            Program::Held(remote) => pty::foreground_of(remote.pid(), proc, seen),
        }
    }

    pub(crate) fn front(&self) -> Front {
        match self {
            Program::Local(pty) => Front::Local(pty.front()),
            Program::Held(remote) => Front::Held {
                pid: remote.pid(),
                ended: remote.alive(),
            },
        }
    }

    /// Hangs the program up now and kills it once the grace has passed (a held one: the holder does).
    pub(crate) fn kill(&self, now: Instant) {
        match self {
            Program::Local(pty) => {
                let mut kill = pty.kill(now);
                let spawned = thread::Builder::new()
                    .name(format!("zk-kill-{}", pty.pid()))
                    .stack_size(64 << 10)
                    .spawn(move || {
                        if let Some(wait) = kill.deadline().checked_duration_since(Instant::now()) {
                            thread::sleep(wait);
                        }
                        kill.poll(Instant::now());
                    });
                if let Err(err) = spawned {
                    tracing::warn!(%err, "cannot start the kill timer; the program got only the hangup");
                }
            }
            Program::Held(remote) => remote.kill(),
        }
    }
}

/// The program in front of a terminal's own program, read on demand; it never keeps the terminal alive.
pub enum Front {
    Local(pty::Front),
    Held { pid: u32, ended: Weak<AtomicBool> },
}

impl Front {
    /// The foreground program while it is not the terminal's own; `None` while that is in front, and once the
    /// terminal is gone.
    pub fn pid(&self) -> Option<u32> {
        match self {
            Front::Local(front) => front.pid(),
            Front::Held { pid, ended } => {
                let ended = ended.upgrade()?;
                if ended.load(Ordering::Acquire) {
                    return None;
                }
                pty::front_of(*pid)
            }
        }
    }
}
