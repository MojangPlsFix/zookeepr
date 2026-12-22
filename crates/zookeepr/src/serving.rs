//! The `zookeepr` that terminals run (Agent decisions 2026-12-21 and 2026-12-22): `<state>/terminal-bin`, a name no
//! install layout uses, is their `ZOOKEEPR_BIN_DIR` and first on their `PATH`. A terminal outlives upgrades (the PTY
//! holder), so it never names a versioned core dir.
//!
//! `terminal-bin/zookeepr`, with the files it needs to start and `serving`, is published once, by renaming a complete
//! dir into place, and never replaced: Windows cannot overwrite a running exe, and renaming it aside would leave a
//! moment with none. `terminal-bin/serving` holds the path of the serving core's executable, replaced atomically by
//! every core before it serves; started beside it, `zookeepr` hands over to that executable ([`forward`]) and never
//! serves the call itself when it cannot. The copy stays the build that first made it, so what it reads is frozen:
//! `serving` is one absolute UTF-8 path and nothing else.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ipc::launch::copy;
use crate::ipc::platform;
use crate::store::rename_over;

/// The name of [`dir`] in the state dir.
const DIR: &str = "terminal-bin";

/// The file beside the terminals' executable that names the serving one.
const POINTER: &str = "serving";

/// [`POINTER`] while it is being written.
const POINTER_TMP: &str = "serving.tmp";

/// What the name of a dir [`install`] is filling starts with; `<pid>-<nanos>-<n>` follows.
const STAGING: &str = "terminal-bin.new-";

/// `<state>/terminal-bin`, private to the user.
pub fn dir(state: &Path) -> PathBuf {
    state.join(DIR)
}

/// The `zookeepr` of [`dir`].
pub fn exe(state: &Path) -> PathBuf {
    dir(state).join(copy::exe_name())
}

/// What is at [`dir`], when zookeepr may use it.
enum Found {
    Nothing,
    Empty,
    /// It holds `serving`: a publish of zookeepr's made it.
    Ours,
}

/// An error, naming `bin`, for anything that is not zookeepr's to replace or adopt.
fn found(bin: &Path) -> io::Result<Found> {
    match fs::symlink_metadata(bin) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Found::Nothing),
        Err(err) => return Err(err),
        Ok(meta) if meta.is_dir() => {
            if fs::symlink_metadata(bin.join(POINTER)).is_ok_and(|meta| meta.is_file()) {
                return Ok(Found::Ours);
            }
            if fs::read_dir(bin)?.next().is_none() {
                return Ok(Found::Empty);
            }
        }
        Ok(_) => {}
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!(
            "{} is not a directory of zookeepr's (it has no `{POINTER}` file): move it away, then start zookeepr again",
            bin.display()
        ),
    ))
}

/// Whether `name` is one [`install`] gives a staging dir.
fn is_staging_name(name: &OsStr) -> bool {
    name.to_str()
        .and_then(|name| name.strip_prefix(STAGING))
        .is_some_and(|suffix| {
            suffix.split('-').count() == 3
                && suffix
                    .split('-')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Whether `dir` holds nothing but what a publish writes into its staging dir.
fn holds_only_a_publish(dir: &Path) -> bool {
    let exe = copy::exe_name();
    fs::read_dir(dir).is_ok_and(|mut entries| {
        entries.all(|entry| {
            entry.is_ok_and(|entry| {
                let name = entry.file_name();
                name == exe.as_str()
                    || name == POINTER
                    || name == POINTER_TMP
                    || copy::SIDECARS.iter().any(|sidecar| name == *sidecar)
            })
        })
    })
}

/// Removes the staging dirs of publishes that crashed; whatever does not look like one stays. Best effort: a
/// leftover is in no one's way.
fn sweep(state: &Path) {
    let Ok(entries) = fs::read_dir(state) else { return };
    for entry in entries.flatten() {
        if is_staging_name(&entry.file_name())
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
            && holds_only_a_publish(&entry.path())
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Replaces `bin/serving` by one naming `target`.
fn point(bin: &Path, target: &str) -> io::Result<()> {
    let tmp = bin.join(POINTER_TMP);
    let mut file = File::create(&tmp)?;
    file.write_all(target.as_bytes())?;
    file.sync_all()?;
    drop(file);
    rename_over(&tmp, &bin.join(POINTER))
}

/// Makes `dir` private to this user. An error where that has no effect (a Windows drive in a WSL distro): the copy
/// would refuse to run there ([`forward`]), so the core says it at its start.
fn make_private(dir: &Path) -> io::Result<()> {
    platform::sys_private_dir(dir)?;
    if private(dir) {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "{} cannot hold files private to you: keep zookeepr's state on a file system with permissions",
            dir.parent().unwrap_or(dir).display()
        ),
    ))
}

/// Makes [`exe`] run `serving`, the executable of the core about to serve; a crash on the way leaves what was there
/// working. An error, and nothing removed, when [`dir`] holds something that is not zookeepr's. Only the holder of
/// `core.lock` calls this.
pub fn install(state: &Path, serving: &Path) -> io::Result<()> {
    let target = serving.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not UTF-8", serving.display()),
        )
    })?;
    let bin = dir(state);
    let found = found(&bin)?;
    sweep(state);
    if matches!(found, Found::Ours) && exe(state).is_file() {
        make_private(&bin)?;
        return point(&bin, target);
    }
    let staging = state.join(format!("{STAGING}{}", copy::unique_suffix()));
    copy::fill(&staging, serving)
        .and_then(|_| make_private(&staging))
        .and_then(|()| point(&staging, target))
        .inspect_err(|_| {
            // Just made here under a name of its own.
            let _ = fs::remove_dir_all(&staging);
        })?;
    match found {
        Found::Nothing => {}
        Found::Empty => fs::remove_dir(&bin)?,
        // It lost its executable.
        Found::Ours => fs::remove_dir_all(&bin)?,
    }
    rename_over(&staging, &bin)
}

/// The executable `bin/serving` names.
fn pointed(bin: &Path) -> io::Result<PathBuf> {
    fs::read_to_string(bin.join(POINTER)).map(PathBuf::from)
}

fn is_terminal_bin(dir: &Path) -> bool {
    dir.file_name() == Some(OsStr::new(DIR))
}

/// Whether only this user may use `dir`, so only they wrote what is in it.
fn private(dir: &Path) -> bool {
    platform::sys_open_nofollow(dir)
        .and_then(|dir| platform::sys_owner_only(&dir))
        .unwrap_or(false)
}

/// The executable this process runs, to tell whether it is a terminals' copy. The OS may not say (`current`: a sandbox
/// without `/proc`); then it is the path it was started by (`argv0`), or for a bare name the `zookeepr` of the
/// terminal's `ZOOKEEPR_BIN_DIR`, first on its `PATH`. Never "unknown": the copy would serve the call as an old build.
pub fn own_exe(current: io::Result<PathBuf>, argv0: Option<&OsString>, bin_dir: Option<OsString>) -> Option<PathBuf> {
    current
        .ok()
        .or_else(|| argv0.map(PathBuf::from).filter(|path| path.is_absolute()))
        .or_else(|| bin_dir.map(|dir| Path::new(&dir).join(copy::exe_name())))
}

/// Started as `exe` with `args` (without the program name): the copy in a [`dir`] hands over to the build its
/// `serving` file names, through `hand_over`, and yields its exit code (Unix `exec`s and never returns). `None`:
/// this process serves the call itself, which any `zookeepr` outside a `terminal-bin` does, and the copy only when
/// `serving` names it or there is no `serving`. When the named build cannot be run, the error names it: the copy is an
/// old build, which must not become the core.
pub fn forward(
    exe: &Path,
    args: &[OsString],
    hand_over: impl FnOnce(&mut Command) -> io::Result<i32>,
) -> Option<Result<i32, String>> {
    let bin = exe.parent().filter(|dir| is_terminal_bin(dir))?;
    let target = match pointed(bin) {
        Ok(target) => target,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return None,
        Err(err) => return Some(Err(format!("cannot read {}: {err}", bin.join(POINTER).display()))),
    };
    let same = |a: &Path, b: &Path| matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b);
    if target.is_absolute() && same(&target, exe) {
        return None;
    }
    let why = if !private(bin) {
        format!("{} is not private to you", bin.display())
    } else if !target.is_absolute() || !target.is_file() {
        "there is no such program".to_owned()
    } else if target.parent().is_some_and(is_terminal_bin) {
        // It would hand over again, possibly back here.
        "it is another terminals' copy".to_owned()
    } else {
        match hand_over(Command::new(&target).args(args)) {
            Ok(code) => return Some(Ok(code)),
            Err(err) => err.to_string(),
        }
    };
    Some(Err(format!(
        "cannot run the serving zookeepr {}: {why}. Restart zookeepr.",
        target.display()
    )))
}

/// The name of the version dir under `core` that `<state>/terminal-bin/serving` points into. The collector keeps it,
/// so a `core restart` typed in a terminal can still start that build once newer copies exist.
pub fn version_dir(state: &Path, core: &Path) -> Option<String> {
    let target = fs::canonicalize(pointed(&dir(state)).ok()?).ok()?;
    let core = fs::canonicalize(core).ok()?;
    let first = target.strip_prefix(core).ok()?.components().next()?;
    Some(first.as_os_str().to_string_lossy().into_owned())
}

#[cfg(test)]
#[path = "serving_tests.rs"]
mod tests;
