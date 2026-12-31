//! A program that may run for minutes (a harness's updater, a clone): off the worker pool, so git never waits for it, without a
//! terminal or input, its output handed over as it comes. It ends within its time, and whatever it started ends with
//! it: when it exits, when its time is up, and when it is stopped.

use std::ffi::OsString;
use std::io::{Read, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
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

/// Notes the program's process id where the next daemon finds it.
pub type Note<'a> = &'a dyn Fn(u32) -> Result<(), String>;

/// The program to run.
#[derive(Clone, Copy)]
pub struct Tree<'a> {
    pub argv: &'a [String],
    /// Its whole environment.
    pub env: &'a [(OsString, OsString)],
    pub cwd: &'a Path,
    pub timeout: Duration,
    /// Whether it is to end now: the daemon stops, or nobody wants it any more. Asked all the time.
    pub stop: &'a dyn Fn() -> bool,
    /// Where the program could outlive a killed daemon, it starts only once this is done; it does not when this fails.
    pub note: Option<Note<'a>>,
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
    let gated = tree.note.and_then(|note| Some((note, platform::sys_gated(tree.argv)?)));
    let argv = gated.as_ref().map_or(tree.argv, |(_, argv)| argv.as_slice());
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .env_clear()
        .envs(tree.env.iter().map(|(key, value)| (key, value)))
        .current_dir(tree.cwd)
        .stdin(if gated.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let (mut child, processes) =
        platform::sys_spawn_tree(&mut command).map_err(|err| ExecError::Spawn(err.to_string()))?;
    if let Some((note, _)) = &gated {
        let noted = note(child.id()).map_err(ExecError::Io);
        let began = noted.and_then(|()| match child.stdin.take() {
            Some(mut gate) => gate.write_all(b"\n").map_err(|err| ExecError::Spawn(err.to_string())),
            None => Err(ExecError::Spawn("no way to start it".to_owned())),
        });
        if let Err(err) = began {
            processes.end();
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }
    }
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
        if (tree.stop)() {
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
