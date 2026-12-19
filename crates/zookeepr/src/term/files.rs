//! Per-terminal files (`terminal.put_file`): the app's image paste puts the clipboard image on the terminal's own
//! machine, in `<state>/files/<terminal>/<name>`, and pastes the path. The directory goes with the terminal (close,
//! discard) and every start removes those of terminals it no longer has.
//!
//! Derived from herdr-core crates/herdr-core/src/put.rs (`dir`, `clean`, `land`), Apache-2.0; modified: a name
//! that starts with `.` loses it, names are capped, and the file is created with `create_new` so two puts never
//! share a name.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use zookeepr_proto::ids::TerminalId;

/// The longest file name kept, in bytes (ASCII after [`clean`]).
const MAX_NAME: usize = 96;
/// The name of a put whose suggested name cleans to nothing.
const FALLBACK: &str = "file";
/// Names tried before a put gives up (`a.png`, `a-2.png` … `a-1000.png`).
const MAX_TRIES: usize = 1000;

/// `name` as a safe file name: every character outside `[A-Za-z0-9._-]` becomes `_`, leading dots become `_` (no
/// hidden file, never `.` or `..`), and it is cut to [`MAX_NAME`] bytes keeping the extension; empty becomes
/// `file`.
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
    // The extension (at most half the cap) is kept whole; the stem is cut to what is left.
    let ext_start = out.len() - (out.len() - out.rfind('.').unwrap_or(out.len())).min(MAX_NAME / 2);
    let stem = ext_start.min(MAX_NAME - (out.len() - ext_start));
    let out = format!("{}{}", &out[..stem], &out[ext_start..]);
    if out.is_empty() { FALLBACK.to_owned() } else { out }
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

/// Writes `bytes` as a new file in `id`'s files dir, under the first free [`candidate`] of [`clean`]`(name)`.
/// Returns its path.
pub fn put(root: &Path, id: &TerminalId, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let dir = dir(root, id);
    fs::create_dir_all(&dir)?;
    let name = clean(name);
    for n in 1..=MAX_TRIES {
        let path = dir.join(candidate(&name, n));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(err);
                }
                return Ok(path);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("no free name for {name}"),
    ))
}

/// Removes terminal `id`'s files dir; one that does not exist is no error.
pub fn forget(root: &Path, id: &TerminalId) -> io::Result<()> {
    match fs::remove_dir_all(dir(root, id)) {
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
/// ran, or whose removal raced its last put). Anything that is not a terminal's dir is left alone.
pub fn sweep(root: &Path, keep: &[TerminalId]) {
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
