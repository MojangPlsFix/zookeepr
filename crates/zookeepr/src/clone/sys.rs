//! The files of a clone: its working folder, the move to its target, and what is deleted. Only a folder with a name of ours
//! ([`journal::is_work_name`]) is ever deleted with what is in it.

use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use zookeepr_proto::atomic::rename_retrying;
use zookeepr_proto::repo_address::{Address, is_git_dir};

use super::git;
use super::journal::{self, Book, Entry, Process, SCHEMA};
use super::target::Place;
use crate::exec::tree::{self, End, Note, Output, Tree};
use crate::exec::{ExecError, ExecOutput, ExecRequest};
use crate::git::find;
use crate::ipc::platform;
use crate::pty;
use crate::store::{self, Writer, to_bytes};

/// Deleting is tried this often: a program that was just ended, or a virus scanner, may still hold a file. So is moving,
/// which Windows refuses for a folder in which any file is open.
const TRIES: u32 = 40;
const PAUSE: Duration = Duration::from_millis(50);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn there(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Whether `path` is a folder with nothing in it.
fn is_empty(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

/// What is at `path` for a clone of `address`; `remotes` lists the remotes of a checkout.
pub fn look(path: &Path, address: &Address, remotes: impl FnOnce() -> Option<String>) -> Place {
    if !there(path) || is_empty(path) {
        return Place::Free;
    }
    let same = find::has_git(path) && remotes().is_some_and(|listed| git::is_remote(&listed, address));
    if same { Place::Same } else { Place::Taken }
}

/// Whether `dir` is a Git directory, by what git itself looks for.
fn holds_git(dir: &Path) -> bool {
    dir.join("HEAD").is_file() && dir.join("objects").is_dir() && dir.join("refs").is_dir()
}

/// Whether a checkout at `target` would be, or be in, a Git directory: what it brings along would be the configuration of a
/// repository there, and that runs commands. Links and Windows' short names are followed as far as the folders are there.
#[must_use]
pub fn in_git_dir(target: &Path) -> bool {
    let named = |path: &Path| {
        let mut parts = path.components();
        parts.any(|part| matches!(part, Component::Normal(name) if is_git_dir(&name.to_string_lossy())))
    };
    let above = target.ancestors().find(|dir| !dir.as_os_str().is_empty() && there(dir));
    let real = above.and_then(|dir| dir.canonicalize().ok());
    named(target) || real.is_some_and(|real| named(&real) || real.ancestors().any(holds_git))
}

/// The note of a clone into `target` that works in the folder `bits` names. A folder that is there already is filled from
/// inside: it may be a disk of its own, and it stays the folder it is.
#[must_use]
pub fn planned(target: &Path, bits: u32) -> Entry {
    let mut made: Vec<&Path> = target
        .ancestors()
        .skip(1)
        .take_while(|dir| !dir.as_os_str().is_empty() && !there(dir))
        .collect();
    made.reverse();
    let beside = if there(target) {
        target
    } else {
        target.parent().unwrap_or(target)
    };
    let text = |path: &Path| path.to_string_lossy().into_owned();
    Entry {
        work: text(&beside.join(journal::work_name(bits))),
        target: text(target),
        made: made.into_iter().map(text).collect(),
        ..Entry::default()
    }
}

/// Makes the folders of `entry`: those above the target, and the working folder, which must be new.
///
/// # Errors
/// One could not be made; what was made stays noted in `entry`. `InvalidInput` in a Git directory, where none is made.
pub fn make(entry: &Entry) -> io::Result<()> {
    if in_git_dir(Path::new(&entry.target)) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "it is in a Git directory"));
    }
    for dir in &entry.made {
        match std::fs::create_dir(dir) {
            Err(err) if err.kind() != io::ErrorKind::AlreadyExists => return Err(err),
            _ => {}
        }
    }
    std::fs::create_dir(&entry.work)
}

/// Deletes `dir` with what is in it, unless it is no folder of ours or a link; whether nothing is there any more.
fn delete(dir: &Path) -> bool {
    let ours = dir
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(journal::is_work_name);
    let real = |dir: &Path| std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir());
    for _ in 0..TRIES {
        if !there(dir) {
            return true;
        }
        if !ours || !real(dir) {
            return false;
        }
        if std::fs::remove_dir_all(dir).is_ok() {
            return true;
        }
        thread::sleep(PAUSE);
    }
    !there(dir)
}

/// Deletes what the clone of `entry` made. Whether it is all gone; the note stays until then.
pub fn clean(entry: &Entry) -> bool {
    let gone = delete(Path::new(&entry.work));
    for dir in entry.made.iter().rev() {
        // One in which something is by now stays.
        let _ = std::fs::remove_dir(dir);
    }
    gone
}

/// The empty working folder for another try.
///
/// # Errors
/// What the last try left cannot be deleted.
pub fn again(entry: &Entry) -> io::Result<()> {
    if delete(Path::new(&entry.work)) {
        return std::fs::create_dir(&entry.work);
    }
    Err(io::Error::other("the last try is still there"))
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    rename_retrying(|| std::fs::rename(from, to), |_| thread::sleep(PAUSE))
}

/// Makes the finished checkout `from` the target of `entry`; the caller has noted that it is `filling` where the target is
/// there. A target that is not there any more or holds something by now is an error, and nothing of it is touched.
///
/// # Errors
/// It could not be moved; what was moved is back out of the target.
pub fn place(entry: &Entry, from: &Path) -> io::Result<()> {
    let target = Path::new(&entry.target);
    if !entry.filling {
        if there(target) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the folder is there by now",
            ));
        }
        return rename(from, target);
    }
    // The working folder may be in it. Somebody's files do not end up in a checkout, also where no name is the same.
    let work = Path::new(&entry.work);
    for there in std::fs::read_dir(target)? {
        if there?.path() != work {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the folder is not empty any more",
            ));
        }
    }
    let mut moved: Vec<PathBuf> = Vec::new();
    fill(target, from, &mut moved).inspect_err(|_| {
        for path in moved.iter().rev() {
            let back = path.file_name().map(|name| rename(path, &from.join(name)));
            if !matches!(back, Some(Ok(()))) {
                tracing::warn!(path = %path.display(), "a file of a clone that failed stays");
            }
        }
    })
}

/// Moves what is in `from` to `target`, the `.git` last: until then nothing takes the folder for a checkout.
fn fill(target: &Path, from: &Path, moved: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut names: Vec<OsString> = std::fs::read_dir(from)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<io::Result<_>>()?;
    names.sort_by_key(|name| name == ".git");
    for name in names {
        let to = target.join(&name);
        if there(&to) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the folder is not empty any more",
            ));
        }
        rename(&from.join(&name), &to)?;
        moved.push(to);
    }
    Ok(())
}

/// Ends what a core that died left of `entry`; whether nothing is left to note.
pub fn recover(entry: &Entry, boot: Option<&str>) -> bool {
    if let Some(process) = entry.process.as_ref().filter(|process| process.boot.as_deref() == boot) {
        let process = (process.pid, process.start);
        let ended = (0..TRIES).any(|n| {
            if n > 0 {
                thread::sleep(PAUSE);
            }
            platform::sys_end_session(process)
        });
        if !ended {
            return false;
        }
    }
    if entry.filling {
        // Whole, and on its way to its place.
        let from = Path::new(&entry.work).join(journal::CHECKOUT);
        if find::has_git(&from)
            && let Err(err) = fill(Path::new(&entry.target), &from, &mut Vec::new())
        {
            tracing::warn!(target = %entry.target, %err, "a clone could not be put in its place");
        }
    }
    clean(entry)
}

/// How git ran.
pub struct Ran {
    pub end: End,
    pub code: Option<i32>,
}

/// Runs the git of `req` in `env` until it ends or `stop` says so, with everything it starts (`ssh`, a sign-in window).
///
/// # Errors
/// It could not be started or watched.
pub fn run(
    req: &ExecRequest,
    env: &[(OsString, OsString)],
    cwd: &Path,
    stop: &dyn Fn() -> bool,
    note: Note<'_>,
    output: &Output,
) -> Result<Ran, ExecError> {
    let same = |a: &OsString, b: &str| {
        a.to_str()
            .is_some_and(|a| a == b || cfg!(windows) && a.eq_ignore_ascii_case(b))
    };
    let replaced = |key: &OsString| {
        req.env_remove.iter().any(|name| same(key, name)) || req.env.iter().any(|(name, _)| same(key, name))
    };
    let mut whole: Vec<(OsString, OsString)> = env.iter().filter(|(key, _)| !replaced(key)).cloned().collect();
    whole.extend(req.env.iter().map(|(key, value)| (key.into(), value.into())));
    let end = tree::run(
        &Tree {
            argv: &req.argv,
            env: &whole,
            cwd,
            timeout: req.timeout,
            stop,
            note: Some(note),
        },
        output,
    )?;
    let code = match end {
        End::Exited(code) => code,
        End::TimedOut | End::Stopped => None,
    };
    Ok(Ran { end, code })
}

impl Ran {
    /// As the runner of short commands answers, for what looks for the git to run ([`crate::git::search::Search::run`]).
    #[must_use]
    pub fn output(&self) -> ExecOutput {
        ExecOutput {
            code: self.code,
            stdout: String::new(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            bytes: Vec::new(),
            elapsed: Duration::ZERO,
        }
    }
}

/// `clones.json` behind a lock; every change is on disk before the clone goes on.
#[derive(Default)]
pub struct Journal {
    inner: Mutex<(Book, Option<Arc<Writer>>)>,
}

impl Journal {
    /// Takes what `path` holds and keeps it there from now on.
    pub fn open(&self, env: &store::Env, path: &Path) {
        let mut inner = lock(&self.inner);
        match store::load::<Book>(env, path, &SCHEMA) {
            Ok(loaded) => *inner = (loaded.value.unwrap_or_default(), Some(Writer::new(env.clone(), path))),
            Err(err) => tracing::warn!(%err, "starting without clones.json; the file stays as it is"),
        }
    }

    fn change(&self, change: impl FnOnce(&mut Book)) -> Result<(), String> {
        let mut inner = lock(&self.inner);
        let before = inner.0.clone();
        change(&mut inner.0);
        if inner.0 == before {
            return Ok(());
        }
        let Some(writer) = &inner.1 else { return Ok(()) };
        let bytes = to_bytes(&inner.0).map_err(|err| err.to_string())?;
        writer.commit(&bytes).map_err(|err| err.to_string())
    }

    /// The clones a core before this one left, to [`recover`].
    #[must_use]
    pub fn left(&self) -> Vec<Entry> {
        lock(&self.inner).0.clones.clone()
    }

    /// # Errors
    /// It is not on disk: a clone whose core dies would stay for good.
    pub fn note(&self, entry: &Entry) -> Result<(), String> {
        self.change(|book| book.note(entry))
    }

    pub fn forget(&self, entry: &Entry) {
        if let Err(err) = self.change(|book| book.forget(&entry.work)) {
            tracing::warn!(%err, "cannot forget a clone that ended");
        }
    }
}

/// The process `pid` as the next core finds it.
///
/// # Errors
/// It cannot be read.
pub fn process(pid: u32) -> Result<Process, String> {
    let (pid, start) = pty::sys_pid_start(pid).ok_or("its process cannot be read")?;
    Ok(Process {
        pid,
        start,
        boot: platform::sys_boot_facts().id,
    })
}

#[cfg(test)]
#[path = "sys_tests.rs"]
mod tests;
