//! Files for a terminal on a server (AC-SSH-58), which cannot read this computer's: what may be sent, the parts they go
//! in, how large the next one is, and what the user reads. `ui/root/send.rs` sends them and pastes their paths there.

use std::collections::VecDeque;
use std::io::{self, Read};
use std::time::Duration;

use zookeepr_proto::base64;
use zookeepr_proto::terminal::{PUT_FILE_MAX, PUT_FILES_MAX};

/// The most files of one paste or drop.
pub const MAX_FILES: usize = 32;

/// Why files are not sent.
#[derive(Debug)]
pub enum Refusal {
    TooMany,
    Folder(String),
    /// Neither a file nor a folder (a device, a pipe), or a path without a name.
    NotAFile(String),
    TooLarge(String),
    TogetherTooLarge,
    /// The file, or all of them, cannot be read.
    Unreadable(String, io::Error),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::TooMany => write!(f, "at most {MAX_FILES} files go at once"),
            Refusal::Folder(name) => write!(f, "{name} is a folder, and only files can be sent"),
            Refusal::NotAFile(name) => write!(f, "{name} is not a file"),
            Refusal::TooLarge(name) => write!(f, "{name} is larger than {} MiB", PUT_FILE_MAX >> 20),
            Refusal::TogetherTooLarge => write!(f, "together they are larger than {} MiB", PUT_FILES_MAX >> 20),
            Refusal::Unreadable(name, err) => write!(f, "{name} cannot be read: {err}"),
        }
    }
}

/// What a path on this computer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File(u64),
    Folder,
    Other,
}

/// Whether files of these names and kinds may be sent together: the first reason why not.
pub fn check(files: &[(String, Kind)]) -> Result<(), Refusal> {
    if files.len() > MAX_FILES {
        return Err(Refusal::TooMany);
    }
    let mut total = 0;
    for (name, kind) in files {
        match *kind {
            Kind::Folder => return Err(Refusal::Folder(name.clone())),
            Kind::Other => return Err(Refusal::NotAFile(name.clone())),
            Kind::File(len) if len > PUT_FILE_MAX as u64 => return Err(Refusal::TooLarge(name.clone())),
            Kind::File(len) => total += len,
        }
    }
    if total > PUT_FILES_MAX {
        return Err(Refusal::TogetherTooLarge);
    }
    Ok(())
}

/// One file on its way: what is left of it.
struct Source {
    name: String,
    left: u64,
    from: Box<dyn Read + Send>,
}

/// The files of one paste, read part by part.
pub struct Outgoing {
    files: VecDeque<Source>,
    total: u64,
    /// Bytes handed out.
    sent: u64,
    /// The first part was handed out.
    started: bool,
    /// The front file's first part was handed out.
    named: bool,
}

/// What `terminal.put_part` sends next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub total: Option<u64>,
    pub name: Option<String>,
    /// As base64.
    pub data: String,
    pub last: bool,
}

impl Outgoing {
    /// `files` (at least one): each one's name, length and content.
    pub fn new(files: Vec<(String, u64, Box<dyn Read + Send>)>) -> Outgoing {
        let files: VecDeque<Source> = files
            .into_iter()
            .map(|(name, left, from)| Source { name, left, from })
            .collect();
        Outgoing {
            total: files.iter().map(|file| file.left).sum(),
            files,
            sent: 0,
            started: false,
            named: false,
        }
    }

    /// The next part, with at most `max` bytes of one file. A file that grows is sent as long as it was; one that
    /// shrinks cannot be.
    pub fn next(&mut self, max: usize) -> Result<Part, Refusal> {
        let started = std::mem::replace(&mut self.started, true);
        let mut part = Part {
            total: (!started).then_some(self.total),
            name: None,
            data: String::new(),
            last: self.files.len() <= 1,
        };
        let Some(file) = self.files.front_mut() else {
            return Ok(part);
        };
        let mut data = vec![0; file.left.min(max as u64) as usize];
        if let Err(err) = file.from.read_exact(&mut data) {
            return Err(Refusal::Unreadable(shown(&file.name), err));
        }
        part.data = base64::encode(&data);
        self.sent += data.len() as u64;
        file.left -= data.len() as u64;
        let ends = file.left == 0;
        part.last &= ends;
        part.name = (!std::mem::replace(&mut self.named, !ends)).then(|| file.name.clone());
        if ends {
            self.files.pop_front();
        }
        Ok(part)
    }

    /// How much was handed out, in percent.
    pub fn percent(&self) -> u64 {
        self.sent * 100 / self.total.max(1)
    }
}

/// How large the next part is. A part occupies the connection, and a key typed meanwhile waits behind it, so it grows
/// until it takes [`SLOT`] and shrinks above that: large on a fast connection, small on a slow one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pace {
    size: usize,
    /// The fastest answer: about the way there and back, which holds nothing up.
    way: Option<Duration>,
}

/// The longest a part should keep the connection.
const SLOT: Duration = Duration::from_millis(200);
/// The first part, whose answer mostly measures the way.
const FIRST: usize = 4 << 10;
/// The largest part, well below [`zookeepr_proto::terminal::PUT_PART_MAX`]: the window writes the request.
const LARGEST: usize = 512 << 10;

impl Default for Pace {
    fn default() -> Pace {
        Pace { size: FIRST, way: None }
    }
}

impl Pace {
    /// The most bytes of the next part.
    pub fn size(&self) -> usize {
        self.size
    }

    /// The last part was answered after `took`.
    pub fn answered(&mut self, took: Duration) {
        let way = self.way.map_or(took, |way| way.min(took));
        self.way = Some(way);
        let kept = took - way;
        self.size = if kept > SLOT {
            (self.size / 2).max(FIRST)
        } else if kept < SLOT / 4 {
            (self.size * 4).min(LARGEST)
        } else if kept < SLOT / 2 {
            (self.size * 2).min(LARGEST)
        } else {
            self.size
        };
    }
}

/// What is sent, as the user reads it: the file's name, or how many there are.
pub fn what(names: &[String]) -> String {
    match names {
        [name] => shown(name),
        names => format!("{} files", names.len()),
    }
}

/// `name` without the characters that would hide or reorder what is read.
pub fn shown(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && !zookeepr_proto::text::hidden(*c))
        .collect()
}

/// `copy.notice_sending`.
pub fn sending(what: &str, server: &str, percent: u64) -> String {
    format!("Sending {what} to {server}… {percent}%")
}

/// `copy.notice_not_sent`; a reason about the one file that is sent does not name it again.
pub fn not_sent(what: &str, server: &str, why: &str) -> String {
    match why.strip_prefix(what) {
        Some(rest) if rest.starts_with(' ') => format!("Could not send {what} to {server}: it{rest}"),
        _ => format!("Could not send {what} to {server}: {why}"),
    }
}

/// `copy.notice_sent_unseen`: the tab was left, so there is no prompt to paste into.
pub fn sent_unseen(what: &str, server: &str, paths: &str) -> String {
    format!("Sent {what} to {server}, but its tab is not shown: {paths}")
}

#[cfg(test)]
#[path = "send_tests.rs"]
mod tests;
