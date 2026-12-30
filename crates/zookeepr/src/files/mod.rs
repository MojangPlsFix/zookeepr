//! `files.list|read|find`: the files of a worktree, read where the core runs. git ([`View`]) says which of them it
//! ignores and which there are; without git every folder still opens, and [`find`] walks.

pub mod locate;
pub mod path;
pub mod rank;

use std::collections::{HashSet, VecDeque};
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use zookeepr_proto::base64;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{
    EntryKind, FOUND_MAX, FileContent, FileEntries, FileEntry, FilePart, FilesIcon, FilesPart, FoundFiles, ICON_PART,
};
use zookeepr_proto::model::{Choice, Icon, parse_icon};
use zookeepr_proto::picture::PICTURE_PART_MAX;

pub use zookeepr_proto::files::MAX_PICTURE;

use crate::git::view::{View, succeeded};
use crate::ipc::platform;

/// The most entries of one folder answered.
pub const MAX_ENTRIES: usize = 5000;
/// The most entries of one folder looked at.
const MAX_SCANNED: usize = 50_000;
/// The text of one file answered.
pub const MAX_TEXT: usize = 2 * 1024 * 1024;
/// The bytes of one part ([`part`]), as of a terminal's picture: what is typed waits behind it on a slow connection.
pub const MAX_PART: usize = PICTURE_PART_MAX;
/// The most entries a walk without git looks at.
const MAX_WALKED: usize = 20_000;
/// git's list of names, for [`find`].
const MAX_NAMES: usize = 32 * 1024 * 1024;
/// How far into a file a NUL makes it binary, as git looks.
const SNIFF: usize = 8000;

/// `rel` below `root`, after [`path::below`] and, on Windows, only if no link on the way leads to a share.
///
/// # Errors
/// `bad_request`.
pub fn inside(root: &str, rel: &str) -> Result<PathBuf, ErrorBody> {
    path::below(cfg!(windows), rel)?;
    if goes_away(root, rel) {
        return Err(ErrorBody::bad_request(format!(
            "{rel:?} goes through a link to a network share or a device"
        )));
    }
    Ok(Path::new(root).join(rel))
}

/// Whether Windows would ask another computer or a device for `rel` below `root`. Nothing else is to look at a path before.
fn goes_away(root: &str, rel: &str) -> bool {
    cfg!(windows) && path::leads_away(Path::new(root), rel, |at| fs::read_link(at).ok())
}

fn io_error(what: &str, err: &io::Error) -> ErrorBody {
    let code = match err.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => ErrorCode::PathNotFound,
        // The rights of a folder are the user's affair, no fault of ours.
        io::ErrorKind::PermissionDenied => ErrorCode::NotAvailable,
        _ => ErrorCode::Internal,
    };
    ErrorBody::new(code, format!("cannot read {what}: {err}"))
}

/// The kind of what a link, or anything else, leads to; `away` says whether that is another computer's.
fn kind(entry: &fs::DirEntry, away: impl FnOnce() -> bool) -> EntryKind {
    let Ok(own) = entry.file_type() else {
        return EntryKind::Other;
    };
    let found = if own.is_symlink() {
        if away() {
            return EntryKind::Other;
        }
        match fs::metadata(entry.path()) {
            Ok(meta) => meta.file_type(),
            Err(_) => return EntryKind::Other,
        }
    } else {
        own
    };
    if found.is_dir() {
        EntryKind::Dir
    } else if found.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

/// The names of `entries` that git ignores in the folder `dir`; none where git cannot say (a folder of git's own).
fn ignored(view: &View<'_>, dir: &str, entries: &[FileEntry]) -> Result<HashSet<String>, ErrorBody> {
    let mut names = Vec::new();
    for entry in entries {
        // `./`: a name starting with `:` is no pathspec magic.
        names.extend_from_slice(b"./");
        names.extend_from_slice(entry.name.as_bytes());
        names.push(0);
    }
    let request = view.request(dir, &[], &["check-ignore", "-z", "--stdin"])?.stdin(names);
    let out = view.call("check-ignore", request)?;
    // 1: none of them is ignored.
    if out.code != Some(0) {
        if out.code != Some(1) {
            tracing::debug!(dir, stderr = %out.stderr, "git cannot say what it ignores here");
        }
        return Ok(HashSet::new());
    }
    Ok(out
        .stdout
        .split_terminator('\0')
        .filter_map(|name| name.strip_prefix("./"))
        .map(str::to_owned)
        .collect())
}

/// One folder of the worktree at `root`, `dir` empty for the root: folders first, each kind by name; `.git` left out.
///
/// # Errors
/// `bad_request` for a path out of the worktree, `path_not_found` for what is no folder.
pub fn list(root: &str, dir: &str, view: Option<&View<'_>>) -> Result<FileEntries, ErrorBody> {
    // `src/` is `src`; `/` alone stays, and is refused.
    let dir = dir.strip_suffix('/').filter(|dir| !dir.is_empty()).unwrap_or(dir);
    let full = if dir.is_empty() {
        PathBuf::from(root)
    } else {
        inside(root, dir)?
    };
    let what = if dir.is_empty() { "the worktree" } else { dir };
    let mut read = fs::read_dir(&full).map_err(|err| io_error(what, &err))?;
    let mut entries = Vec::new();
    for entry in read.by_ref().take(MAX_SCANNED).filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".git" || (cfg!(windows) && name.eq_ignore_ascii_case(".git")) {
            continue;
        }
        entries.push(FileEntry {
            kind: kind(&entry, || goes_away(root, &format!("{dir}/{name}"))),
            name,
            ignored: false,
        });
    }
    let mut more = read.next().is_some();
    entries.sort_by_cached_key(|entry| {
        let rank = match entry.kind {
            EntryKind::Dir => 0u8,
            EntryKind::File => 1,
            EntryKind::Other => 2,
        };
        (rank, entry.name.to_lowercase(), entry.name.clone())
    });
    more |= entries.len() > MAX_ENTRIES;
    entries.truncate(MAX_ENTRIES);
    if let Some(view) = view
        && !entries.is_empty()
    {
        let dir = full.to_string_lossy();
        let ignored = ignored(view, &dir, &entries)?;
        for entry in &mut entries {
            entry.ignored = ignored.contains(&entry.name);
        }
    }
    Ok(FileEntries { entries, more })
}

/// The regular file at `full` (what a link leads to), opened without waiting on anything; `None` for what is none.
///
/// # Errors
/// It is not there or may not be read.
pub(crate) fn open(full: &Path) -> io::Result<Option<(File, Metadata)>> {
    // Looked at first: opening a FIFO waits for a writer, a device may do anything.
    if !fs::metadata(full)?.is_file() {
        return Ok(None);
    }
    let file = platform::sys_open_listed(full)?;
    let meta = file.metadata()?;
    Ok(meta.is_file().then_some((file, meta)))
}

/// Whether `bytes`, the beginning of a file, are of a binary one.
pub(crate) fn binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(SNIFF)].contains(&0)
}

/// Whether the app shows `head`, the beginning of a file, as a picture.
fn picture(head: &[u8]) -> bool {
    head.starts_with(b"\x89PNG\r\n\x1a\n")
        || head.starts_with(b"\xff\xd8\xff")
        || head.starts_with(b"GIF87a")
        || head.starts_with(b"GIF89a")
        || (head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP"))
}

/// The text of the beginning of a file, `cut` when there is more: a character cut in two is left out.
fn text_of(mut bytes: Vec<u8>, cut: bool) -> String {
    if cut
        && let Err(err) = std::str::from_utf8(&bytes)
        && err.error_len().is_none()
    {
        bytes.truncate(err.valid_up_to());
    }
    String::from_utf8(bytes).unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
}

/// The file `rel` of the worktree at `root`, as far as it is shown.
///
/// # Errors
/// `bad_request` for a path out of the worktree or what is no file, `path_not_found`.
pub fn read(root: &str, rel: &str) -> Result<FileContent, ErrorBody> {
    read_at(inside(root, rel)?, rel)
}

/// [`read`], but not through a link that leads out of the worktree. No such link is followed even to look where it ends:
/// on the way there may be a share that is told who asks, or a folder that is mounted by asking.
///
/// # Errors
/// As [`read`], and `bad_request` for such a link.
pub fn read_own(root: &str, rel: &str) -> Result<FileContent, ErrorBody> {
    let mut way = path::Way::new(cfg!(windows), rel)?;
    let mut full = PathBuf::from(root);
    while way.step()? {
        full = [Path::new(root), way.here()].iter().collect();
        if let Ok(target) = fs::read_link(&full) {
            way.follow(&target)?;
        }
    }
    read_at(full, rel)
}

/// The file at `full`, called `rel`.
fn read_at(full: PathBuf, rel: &str) -> Result<FileContent, ErrorBody> {
    let Some((mut file, meta)) = open(&full).map_err(|err| io_error(rel, &err))? else {
        return Err(ErrorBody::bad_request(format!("{rel} is no file")));
    };
    let size = meta.len();
    let read = |file: &mut File, buf: &mut Vec<u8>, limit: usize| {
        let more = limit.saturating_sub(buf.len()) as u64;
        file.take(more).read_to_end(buf).map_err(|err| io_error(rel, &err))
    };
    let mut bytes = Vec::new();
    read(&mut file, &mut bytes, SNIFF)?;
    let limit = if picture(&bytes) {
        MAX_PICTURE + 1
    } else if binary(&bytes) {
        0
    } else {
        MAX_TEXT + 1
    };
    read(&mut file, &mut bytes, limit)?;
    Ok(content(bytes, size))
}

/// What is shown of a file of `size` bytes whose beginning `bytes` is: all of it, or more than what is shown of its
/// kind.
pub(crate) fn content(mut bytes: Vec<u8>, size: u64) -> FileContent {
    if picture(&bytes) {
        return if bytes.len() > MAX_PICTURE {
            FileContent::Binary { size }
        } else {
            FileContent::Picture {
                data: base64::encode(&bytes),
                size,
            }
        };
    }
    if binary(&bytes) {
        return FileContent::Binary { size };
    }
    let more = bytes.len() > MAX_TEXT;
    bytes.truncate(MAX_TEXT);
    FileContent::Text {
        text: text_of(bytes, more),
        size,
        more,
    }
}

/// What tells one state of a file from another: when it was written and how long it is.
fn stamp(meta: &Metadata) -> String {
    let written = meta.modified().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok());
    format!("{:x}-{:x}", written.unwrap_or_default().as_nanos(), meta.len())
}

/// The part of a file of the worktree at `root` that `ask` names.
///
/// # Errors
/// As [`read`].
pub fn part(root: &str, ask: &FilesPart) -> Result<FilePart, ErrorBody> {
    let rel = ask.path.as_str();
    part_of(&inside(root, rel)?, ask, MAX_PART)
}

/// The part of a picture chosen as an icon that `ask` names.
///
/// # Errors
/// `bad_request` for what cannot be an icon ([`Workspace::look`](crate::model::Workspace)) or is larger than
/// [`MAX_PICTURE`], `path_not_found`.
pub fn icon(ask: FilesIcon) -> Result<FilePart, ErrorBody> {
    let icon = matches!(parse_icon(&ask.path), Ok(Choice::Set(Icon::Image(_))));
    if !icon || !Path::new(&ask.path).is_absolute() {
        return Err(ErrorBody::bad_request(format!(
            "{} is no picture for an icon",
            ask.path
        )));
    }
    let ask = FilesPart {
        worktree: String::new(),
        path: ask.path,
        from: ask.from,
        stamp: ask.stamp,
    };
    let part = part_of(Path::new(&ask.path), &ask, ICON_PART)?;
    if part.size > MAX_PICTURE as u64 {
        return Err(ErrorBody::bad_request(format!("{} is too large for an icon", ask.path)));
    }
    Ok(part)
}

/// At most `max` bytes of the file at `full`, which `ask` names.
fn part_of(full: &Path, ask: &FilesPart, max: usize) -> Result<FilePart, ErrorBody> {
    let rel = ask.path.as_str();
    let failed = |err: io::Error| io_error(rel, &err);
    let Some((mut file, meta)) = open(full).map_err(failed)? else {
        return Err(ErrorBody::bad_request(format!("{rel} is no file")));
    };
    let stamp = stamp(&meta);
    let from = if stamp == ask.stamp {
        ask.from.min(meta.len())
    } else {
        0
    };
    file.seek(SeekFrom::Start(from)).map_err(failed)?;
    let mut data = Vec::with_capacity((meta.len() - from).min(max as u64) as usize);
    file.take(max as u64).read_to_end(&mut data).map_err(failed)?;
    Ok(FilePart {
        stamp,
        size: meta.len(),
        from,
        data: base64::encode(&data),
    })
}

/// The files below `root` without git, breadth first, and whether some were not looked at.
fn walk(root: &Path) -> (Vec<String>, bool) {
    let mut files = Vec::new();
    let mut dirs = VecDeque::from([(root.to_path_buf(), String::new())]);
    let mut seen = 0;
    while let Some((dir, below)) = dirs.pop_front() {
        let Ok(read) = fs::read_dir(&dir) else { continue };
        for entry in read.filter_map(Result::ok) {
            seen += 1;
            if seen > MAX_WALKED {
                return (files, true);
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            // A link to a folder is not walked into: it may lead anywhere, or in a circle.
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if name != ".git" {
                    dirs.push_back((entry.path(), format!("{below}{name}/")));
                }
            } else {
                files.push(format!("{below}{name}"));
            }
        }
    }
    (files, false)
}

/// The files of the worktree at `root` whose path fits `text`, the best first: with git, the tracked ones and the new
/// ones it does not ignore.
///
/// # Errors
/// git's.
pub fn find(root: &str, text: &str, view: Option<&View<'_>>) -> Result<FoundFiles, ErrorBody> {
    let typed = if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.to_owned()
    };
    let (names, listed);
    let (paths, partial): (Vec<&str>, bool) = match view {
        Some(view) => {
            let args = [
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
                "--deduplicate",
            ];
            let request = view.request(view.root, &[], &args)?.max_output(MAX_NAMES);
            let (out, cut) = succeeded("ls-files", view.call("ls-files", request)?)?;
            names = out;
            let mut paths: Vec<&str> = names.split('\0').filter(|path| !path.is_empty()).collect();
            // The last name of a cut list is a part of one.
            if cut {
                paths.pop();
            }
            (paths, cut)
        }
        None => {
            let cut;
            (listed, cut) = walk(Path::new(root));
            (listed.iter().map(String::as_str).collect(), cut)
        }
    };
    // git still lists a file that was deleted and a submodule; a new repository inside this one is `name/`.
    let paths = rank::rank(paths.into_iter(), &typed)
        .into_iter()
        .filter(|path| {
            // A folder that git knows may be a link by now.
            let there = |full: PathBuf| fs::symlink_metadata(full).is_ok_and(|meta| !meta.is_dir());
            !path.ends_with('/') && inside(root, path).is_ok_and(there)
        })
        .take(FOUND_MAX)
        .map(str::to_owned)
        .collect();
    Ok(FoundFiles { paths, partial })
}
