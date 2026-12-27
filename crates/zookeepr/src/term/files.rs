//! Per-terminal files (`terminal.put_file`): the app's image paste puts the clipboard image on the terminal's own
//! machine, in `<state>/files/<terminal>/<name>`, and pastes the path. The directory goes with the terminal (close,
//! discard) and every start removes those of terminals it no longer has.
//!
//! A put is written to a staging dir first ([`stage`]) and moved into the terminal's dir under the registry's
//! lifecycle lock ([`publish`]), so a terminal removed meanwhile never keeps a file.
//!
//! Derived from herdr-core crates/herdr-core/src/put.rs (`dir`, `clean`, `land`), Apache-2.0; modified: a name
//! that starts with `.` loses it, a Windows device name is never used, names are capped, the name is claimed with
//! `create_new` so two puts never share it, and a terminal's files are capped in total.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::terminal::PUT_FILES_MAX;

use crate::ipc::platform;

/// The longest file name kept, in bytes (ASCII after [`clean`]).
const MAX_NAME: usize = 96;
/// The name of a put whose suggested name cleans to nothing.
const FALLBACK: &str = "file";
/// Names tried before a put gives up (`a.png`, `a-2.png` … `a-1000.png`).
const MAX_TRIES: usize = 1000;
/// The most bytes one terminal's files hold.
pub const MAX_TOTAL: u64 = PUT_FILES_MAX;
/// The dir under the files root where puts are written before they are published (never a terminal id).
const STAGING: &str = ".staging";
/// File names Windows takes as devices whatever their extension (`NUL.png` is `NUL`), compared case-insensitively.
const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
/// Device names numbered 0–9 (`COM1`, `LPT0`).
const NUMBERED_DEVICES: [&str; 2] = ["COM", "LPT"];

/// Whether `stem` (a name up to its first dot) is a Windows device name.
fn is_device(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    DEVICES.contains(&upper.as_str())
        || bytes.len() == 4 && NUMBERED_DEVICES.iter().any(|d| d.as_bytes() == &bytes[..3]) && bytes[3].is_ascii_digit()
}

/// `name` as a safe file name on every platform: every character outside `[A-Za-z0-9._-]` becomes `_`, leading
/// dots become `_` (no hidden file, never `.` or `..`), and so do trailing dots (Windows drops them); it is cut to
/// [`MAX_NAME`] bytes keeping the extension; a Windows device name (`NUL.png`, `com1`) gets a leading `_`; empty
/// becomes `file`.
pub fn clean(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dots = out.bytes().take_while(|&b| b == b'.').count();
    out.replace_range(..dots, &"_".repeat(dots));
    let trailing = out.bytes().rev().take_while(|&b| b == b'.').count();
    out.replace_range(out.len() - trailing.., &"_".repeat(trailing));
    // The extension (at most half the cap) is kept whole; the stem is cut to what is left.
    let ext_start = out.len() - (out.len() - out.rfind('.').unwrap_or(out.len())).min(MAX_NAME / 2);
    let stem = ext_start.min(MAX_NAME - (out.len() - ext_start));
    let out = format!("{}{}", &out[..stem], &out[ext_start..]);
    if out.is_empty() {
        FALLBACK.to_owned()
    } else if is_device(out.split('.').next().unwrap_or_default()) {
        format!("_{out}")
    } else {
        out
    }
}

/// The `n`th name tried for clean name `name`: itself, then `stem-2.ext`, `stem-3.ext`, …
pub fn candidate(name: &str, n: usize) -> String {
    if n <= 1 {
        return name.to_owned();
    }
    // A clean name never starts with a dot, so a dot is always after the stem.
    match name.rfind('.') {
        Some(at) => format!("{}-{n}{}", &name[..at], &name[at..]),
        None => format!("{name}-{n}"),
    }
}

/// The files dir of terminal `id` under `root`.
pub fn dir(root: &Path, id: &TerminalId) -> PathBuf {
    root.join(id.as_str())
}

/// Creates the first of `path(1)`, `path(2)` … `path(MAX_TRIES)` that `create` finds free (it fails with
/// `AlreadyExists` on a taken one); any other error is returned at once, not retried under the next name.
fn create_first<T>(
    path: impl Fn(usize) -> PathBuf,
    mut create: impl FnMut(&Path) -> io::Result<T>,
) -> io::Result<(PathBuf, T)> {
    for n in 1..=MAX_TRIES {
        let path = path(n);
        match create(&path) {
            Ok(made) => return Ok((path, made)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    let first = path(1);
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("no free name like {}", first.display()),
    ))
}

/// Creates `path`, failing with `AlreadyExists` when it is there.
fn create_new(path: &Path) -> io::Result<fs::File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// Writes `bytes`, synced, as a new file in `root`'s staging dir, where no terminal's removal reaches it: the slow
/// part of a put, done before the registry takes its lifecycle lock. Returns its path, for [`publish`].
pub fn stage(root: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let dir = root.join(STAGING);
    fs::create_dir_all(&dir)?;
    let (path, mut file) = create_staged(&dir, create_new)?;
    if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        unstage(&path);
        return Err(err);
    }
    Ok(path)
}

/// A new file in the staging dir `dir`, made by `create`.
fn create_staged(dir: &Path, create: impl FnMut(&Path) -> io::Result<fs::File>) -> io::Result<(PathBuf, fs::File)> {
    create_first(|n| dir.join(format!("put-{}-{n}", std::process::id())), create)
}

/// An empty file in `root`'s staging dir, where files that come in parts are written. Only this user can read it, there
/// and once published.
pub fn stage_private(root: &Path) -> io::Result<(PathBuf, fs::File)> {
    let dir = root.join(STAGING);
    platform::sys_private_dir(&dir)?;
    create_staged(&dir, platform::sys_create_private)
}

/// Removes a staged file a put will not publish (logged when it cannot; the next start's [`sweep`] removes it).
pub fn unstage(staged: &Path) {
    if let Err(err) = fs::remove_file(staged) {
        tracing::warn!(path = %staged.display(), %err, "cannot remove a staged put");
    }
}

/// Why a put was not published.
#[derive(Debug)]
pub enum PutError {
    /// The terminal's files would pass [`MAX_TOTAL`].
    Full,
    Io(io::Error),
}

impl From<io::Error> for PutError {
    fn from(err: io::Error) -> PutError {
        PutError::Io(err)
    }
}

/// Whether `len` more bytes fit into terminal `id`'s files.
pub fn fits(root: &Path, id: &TerminalId, len: u64) -> io::Result<bool> {
    let used = match used(&dir(root, id)) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => 0,
        used => used?,
    };
    Ok(used.saturating_add(len) <= MAX_TOTAL)
}

/// The bytes of the files in `dir`.
fn used(dir: &Path) -> io::Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir(dir)? {
        let meta = entry?.metadata()?;
        if meta.is_file() {
            total += meta.len();
        }
    }
    Ok(total)
}

/// Moves `staged` ([`stage`]) into `id`'s files dir under the first free [`candidate`] of [`clean`]`(name)`: quick
/// file system steps, run under the registry's lifecycle lock right after it checked the terminal, so a removal
/// either comes first (and the put is refused) or removes the published file. Refused when the dir would hold
/// more than [`MAX_TOTAL`] bytes. Returns its path; on any refusal the staged file is removed.
pub fn publish(root: &Path, id: &TerminalId, name: &str, staged: &Path) -> Result<PathBuf, PutError> {
    let published = place(root, id, name, staged);
    if published.is_err() {
        unstage(staged);
    }
    published
}

/// [`publish`] that leaves a refused file staged.
pub(super) fn place(root: &Path, id: &TerminalId, name: &str, staged: &Path) -> Result<PathBuf, PutError> {
    let len = fs::metadata(staged)?.len();
    let dir = dir(root, id);
    fs::create_dir_all(&dir)?;
    if used(&dir)? + len > MAX_TOTAL {
        return Err(PutError::Full);
    }
    let name = clean(name);
    // The name is claimed first, so the rename (which replaces) never takes another put's file.
    let (path, claim) = create_first(|n| dir.join(candidate(&name, n)), create_new)?;
    drop(claim);
    if let Err(err) = fs::rename(staged, &path) {
        let _ = fs::remove_file(&path);
        return Err(err.into());
    }
    Ok(path)
}

/// Removes terminal `id`'s files dir; one that does not exist is no error.
pub fn forget(root: &Path, id: &TerminalId) -> io::Result<()> {
    remove_dir(&dir(root, id))
}

/// Removes `dir` and everything in it; one that does not exist is no error.
fn remove_dir(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// [`forget`], logging a failure (the dir stays until the next start's [`sweep`]).
pub fn forget_logged(root: &Path, id: &TerminalId) {
    if let Err(err) = forget(root, id) {
        tracing::warn!(terminal = %id, %err, "cannot remove the terminal's files");
    }
}

/// Removes every files dir under `root` whose name is not one of `keep` (a terminal that ended while no daemon
/// ran), and the puts a stopped daemon left staged. Anything else is left alone.
pub fn sweep(root: &Path, keep: &[TerminalId]) {
    if let Err(err) = remove_dir(&root.join(STAGING)) {
        tracing::warn!(%err, "cannot remove the staged puts");
    }
    let Ok(entries) = fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| TerminalId::try_from(name.to_owned()).ok())
        else {
            continue;
        };
        if !keep.contains(&id) && entry.file_type().is_ok_and(|t| t.is_dir()) {
            forget_logged(root, &id);
        }
    }
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
