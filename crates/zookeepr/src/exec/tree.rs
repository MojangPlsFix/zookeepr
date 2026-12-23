//! A program that may run for minutes (a harness's updater): off the worker pool, so git never waits for it, without a
//! terminal or input, its output handed over as it comes. It ends within its time, and whatever it started ends with
//! it: when it exits, when its time is up, and when the daemon stops.

use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use super::sys::{PIPE_FINAL, PIPE_GRACE, drain};
use super::{ExecError, plan};
use crate::ipc::platform;

/// How often a running program is looked at.
const TICK: Duration = Duration::from_millis(20);

/// Which pipe a chunk came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pipe {
    Out,
    Err,
}

/// The program to run.
#[derive(Clone, Copy, Debug)]
pub struct Tree<'a> {
    pub argv: &'a [String],
    /// Its whole environment.
    pub env: &'a [(OsString, OsString)],
    pub cwd: &'a Path,
    pub timeout: Duration,
    /// Set once the daemon stops.
    pub stop: &'a AtomicBool,
}

/// How it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Its exit code; `None` when a signal ended it.
    Exited(Option<i32>),
    TimedOut,
    Stopped,
}

/// Takes the output, chunk by chunk, from the pipes' reader threads.
pub type Output = Arc<dyn Fn(Pipe, &[u8]) + Send + Sync>;

/// Runs `tree` and waits for its end.
///
/// # Errors
/// It could not be started or watched; nothing of it runs then.
pub fn run(tree: &Tree<'_>, output: &Output) -> Result<End, ExecError> {
    if !plan::has_program(tree.argv) {
        return Err(ExecError::NoProgram);
    }
    let mut command = Command::new(&tree.argv[0]);
    command
        .args(&tree.argv[1..])
        .env_clear()
        .envs(tree.env.iter().map(|(key, value)| (key, value)))
        .current_dir(tree.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    super::sys::detached(&mut command);
    let started = Instant::now();
    let mut child = command.spawn().map_err(|err| ExecError::Spawn(err.to_string()))?;
    let processes = match platform::sys_process_tree(&child) {
        Ok(processes) => processes,
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ExecError::Io(err.to_string()));
        }
    };
    let readers = [
        child.stdout.take().map(|pipe| read(pipe, Pipe::Out, output)),
        child.stderr.take().map(|pipe| read(pipe, Pipe::Err, output)),
    ];
    let mut open: Vec<&Receiver<()>> = readers.iter().flatten().collect();
    let ended = loop {
        match processes.exited(&mut child) {
            Ok(true) => break Ok(None),
            Ok(false) => {}
            Err(err) => break Err(ExecError::Io(err.to_string())),
        }
        if tree.stop.load(Ordering::Acquire) {
            break Ok(Some(End::Stopped));
        }
        let left = tree.timeout.saturating_sub(started.elapsed());
        if left.is_zero() {
            break Ok(Some(End::TimedOut));
        }
        thread::sleep(left.min(TICK));
    };
    if matches!(ended, Ok(None)) {
        // What it printed last is still in the pipes.
        drain(&mut open, PIPE_GRACE);
    }
    processes.end();
    let _ = child.kill();
    let status = child.wait();
    // A process that left the tree may hold a pipe: its reader is abandoned.
    drain(&mut open, PIPE_FINAL);
    match ended? {
        Some(end) => Ok(end),
        None => status
            .map(|status| End::Exited(status.code()))
            .map_err(|err| ExecError::Io(err.to_string())),
    }
}

/// Hands what comes out of `pipe` to `output` on a thread of its own; the receiver ends with the pipe.
fn read(mut pipe: impl Read + Send + 'static, which: Pipe, output: &Output) -> Receiver<()> {
    let (done, ended) = mpsc::channel();
    let output = Arc::clone(output);
    let spawned = thread::Builder::new().name("exec-read".into()).spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n @ 1..) = pipe.read(&mut chunk) {
            output(which, &chunk[..n]);
        }
        drop(done);
    });
    if let Err(err) = spawned {
        tracing::warn!(%err, "cannot read a program's output");
    }
    ended
}

#[cfg(all(test, unix))]
#[path = "tree_tests.rs"]
mod tests;
