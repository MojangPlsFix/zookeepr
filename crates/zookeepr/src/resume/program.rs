//! Derived from herdr-core crates/herdr-core/src/resume.rs, Apache-2.0; modified.
//!
//! One terminal's OSC 7577 records (DECISIONS 2026-12-20 "Programs resume through OSC 7577"): its token, the
//! identity of its first process (the root) and, per owning pid, the last word of that owner: a record (the
//! reported command, the owner's identity and ancestors up to the root, the reported cwd and the owner's own cwd)
//! or a removal. A report is accepted only when its owner runs as this user and descends from the root (each parent
//! started no later than its child, so a reused pid breaks the chain); an earlier `time` than the owner's last
//! accepted report is ignored; anything else the report carries that does not validate removes the owner's record.
//! An owner seen gone keeps its record for [`EXIT_GRACE_MS`] (a program that exits just before its terminal ends
//! still comes back), then it is dropped. A loss resumes the record of an ancestor before its descendant's, else
//! the newest; a resumed terminal lost again before its early window ended resumes nothing of 7577. Pure: the
//! terminal registry feeds it reports and process facts and stores it in a private file.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use zookeepr_proto::statefile::{Schema, StateFile};

use super::osc7577::{Action, Report, WINDOW_SECS};
use super::plan::is_uuid;

/// How long a record outlives its owner seen gone, in ms.
pub const EXIT_GRACE_MS: u64 = 2_000;
/// At most this many owners are tracked per terminal.
const MAX_OWNERS: usize = 256;
/// At most this many parents between an owner and the root.
const MAX_DEPTH: usize = 128;
/// At most this many reports wait for the root's pid.
const MAX_EARLY: usize = 16;
/// The largest serialized state: what is saved ([`Programs::fit`]) and what is read back.
pub const MAX_BYTES: usize = 256 * 1024;
/// The versioning contract of a records file (no history yet; one without a `version` is at version 1).
pub const SCHEMA: Schema = Schema::new(StateFile::Programs.version());
/// The serialized size of a [`Record`] beyond the `null` that stands in its place once it is dropped.
const NULL: usize = "null".len();

/// A process: its pid and when it started (Linux clock ticks after boot, Windows FILETIME ticks).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Identity {
    pub pid: u32,
    pub start: u64,
}

/// What the system says about a pid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proc {
    Alive {
        identity: Identity,
        parent: u32,
        /// The user it runs as (Unix uid, Windows SID).
        user: String,
    },
    Gone,
    /// Not known (no permission, an unreadable entry): no decision is made on it.
    Unknown,
}

/// The owner of a report, its ancestors up to the root (nearest first, the root last; empty for the root itself),
/// when it runs as `user` and descends from `root`; `lookup` reads a process.
pub fn owner(pid: u32, root: Identity, user: &str, lookup: impl Fn(u32) -> Proc) -> Option<(Identity, Vec<Identity>)> {
    let Proc::Alive {
        identity,
        mut parent,
        user: who,
    } = lookup(pid)
    else {
        return None;
    };
    if who != user {
        return None;
    }
    let mut at = identity;
    let mut ancestors = Vec::new();
    while at != root {
        // A process that took the root's pid, or has no parent (pid 0 is no process), never reaches the root.
        if ancestors.len() == MAX_DEPTH {
            return None;
        }
        let Proc::Alive {
            identity: next,
            parent: up,
            ..
        } = lookup(parent)
        else {
            return None;
        };
        if next.start > at.start || next.pid == at.pid {
            return None;
        }
        ancestors.push(next);
        at = next;
        parent = up;
    }
    Some((identity, ancestors))
}

/// An accepted command.
#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
pub struct Record {
    pub owner: Identity,
    pub ancestors: Vec<Identity>,
    pub argv: Vec<String>,
    /// The report's `cwd`.
    pub reported_cwd: Option<String>,
    /// The owner's directory when the report was accepted.
    pub owner_cwd: Option<String>,
    /// The options its harness gives it on a resume, by its own command line; `None`: it is no known one, or cannot be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
    /// When the owner was first seen gone (wall ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone_since: Option<u64>,
}

/// An owner's last word.
#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
struct Word {
    /// The `time` of its last accepted report.
    time: u64,
    /// The order it came in.
    seq: u64,
    record: Option<Record>,
}

/// One terminal's resume state.
#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
pub struct Programs {
    version: u32,
    pub token: String,
    /// The user the terminal's programs run as, when the token was made.
    pub user: String,
    pub root: Option<Identity>,
    #[serde(default)]
    words: BTreeMap<u32, Word>,
    #[serde(default)]
    seq: u64,
    /// The terminal was started by a resume of a 7577 record and has not outlived its early window.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rearmed: bool,
    /// Reports that came before the root was known (the PTY is read from the spawn on), the first [`MAX_EARLY`].
    #[serde(skip)]
    early: Vec<Report>,
}

impl fmt::Debug for Programs {
    /// Never the token or a command.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Programs([private])")
    }
}

impl fmt::Debug for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Record([private])")
    }
}

impl Programs {
    pub fn new(token: String, user: String, rearmed: bool) -> Programs {
        Programs {
            version: SCHEMA.current,
            token,
            user,
            root: None,
            words: BTreeMap::new(),
            seq: 0,
            rearmed,
            early: Vec::new(),
        }
    }

    /// The first process runs as `root` (`None` when it is not this user's: nothing is ever accepted then); returns
    /// the reports held until now, to be applied in order.
    pub fn start(&mut self, root: Option<Identity>) -> Vec<Report> {
        self.root = root;
        let early = std::mem::take(&mut self.early);
        if root.is_some() { early } else { Vec::new() }
    }

    /// Applies authenticated `report` at `now` (Unix seconds); `owner(pid)` validates its owner and reads the
    /// owner's cwd. Before the root is known the report is held for [`Programs::start`]. Returns whether anything
    /// changed (to be saved now).
    pub fn apply(
        &mut self,
        report: Report,
        now: u64,
        owner: impl FnOnce(u32) -> Option<(Identity, Vec<Identity>, Option<String>)>,
    ) -> bool {
        if self.root.is_none() {
            if self.early.len() < MAX_EARLY {
                self.early.push(report);
            }
            return false;
        }
        let before = self.words.len();
        self.words
            .retain(|_, word| word.record.is_some() || now.saturating_sub(word.time) <= WINDOW_SECS);
        let pruned = self.words.len() != before;
        let previous = self.words.get(&report.pid);
        if previous.map_or(self.words.len() >= MAX_OWNERS, |word| report.time < word.time) {
            return pruned;
        }
        let previous_time = previous.map_or(0, |word| word.time);
        let clear = report.action == Some(Action::Clear);
        let record = match report.action {
            Some(Action::Set { argv, cwd }) => owner(report.pid).map(|(owner, ancestors, owner_cwd)| Record {
                owner,
                ancestors,
                argv,
                reported_cwd: cwd,
                owner_cwd,
                options: None,
                gone_since: None,
            }),
            _ => None,
        };
        // A rejection removes the owner's record, but only an accepted report moves its time on.
        let time = if record.is_some() || clear {
            report.time
        } else {
            previous_time
        };
        self.seq += 1;
        self.words.insert(
            report.pid,
            Word {
                time,
                seq: self.seq,
                record,
            },
        );
        true
    }

    /// The program that reported as `pid` runs with `options`.
    pub fn runs_with(&mut self, pid: u32, options: impl FnOnce(&Record) -> Option<Vec<String>>) {
        let word = self.words.get_mut(&pid);
        if let Some(record) = word.and_then(|word| word.record.as_mut()) {
            record.options = options(record);
        }
    }

    /// The record a loss resumes: of records whose owners are related, the ancestor's; else the newest.
    pub fn choice(&self) -> Option<&Record> {
        let records = || {
            self.words
                .values()
                .filter_map(|word| Some((word.seq, word.record.as_ref()?)))
        };
        records()
            .filter(|(_, record)| !records().any(|(_, other)| record.ancestors.contains(&other.owner)))
            .max_by_key(|(seq, _)| *seq)
            .map(|(_, record)| record)
    }

    /// What a loss resumes: nothing while [`Programs::rearmed`] (a resume lost again within its early window).
    pub fn resumable(&self) -> Option<&Record> {
        if self.rearmed {
            return None;
        }
        self.choice()
    }

    /// Every record's owner.
    pub fn owners(&self) -> Vec<Identity> {
        self.words
            .values()
            .filter_map(|word| word.record.as_ref().map(|record| record.owner))
            .collect()
    }

    /// `owner` was seen `gone` (or running) at `now` (wall ms): a record whose owner is gone is kept for
    /// [`EXIT_GRACE_MS`], then dropped; one seen running again forgets it was gone. Returns whether it changed.
    pub fn check_exit(&mut self, owner: Identity, gone: bool, now: u64) -> bool {
        let Some(word) = self.words.get_mut(&owner.pid) else {
            return false;
        };
        let Some(record) = word.record.as_mut().filter(|record| record.owner == owner) else {
            return false;
        };
        match record.gone_since {
            Some(since) if gone && now.saturating_sub(since) >= EXIT_GRACE_MS => word.record = None,
            Some(_) if !gone => record.gone_since = None,
            None if gone => record.gone_since = Some(now),
            _ => return false,
        }
        true
    }

    /// The record of `owner` could not be launched: it no longer resumes, and its owner's word stays a removal (its
    /// older reports are still refused). Returns whether it was there.
    pub fn invalidate(&mut self, owner: Identity) -> bool {
        let word = self.words.get_mut(&owner.pid);
        let Some(word) = word.filter(|word| word.record.as_ref().is_some_and(|record| record.owner == owner)) else {
            return false;
        };
        word.record = None;
        true
    }

    /// The state serialized within `budget` bytes, for its file: while it is larger, records lose their command
    /// (each owner's word stays a removal), the least likely to be resumed first: those below another record's
    /// owner (never chosen while it is there), then the others oldest first, the [`Programs::choice`] last. Dropping
    /// in that order leaves the choice what it was while it is kept.
    pub fn fit(&mut self, budget: usize) -> serde_json::Result<Vec<u8>> {
        let text = serde_json::to_vec(self)?;
        if text.len() <= budget {
            return Ok(text);
        }
        let mut over = text.len() - budget;
        let owners = self.owners();
        let chosen = self.choice().map(|record| record.owner);
        let mut order: Vec<(u8, u64, u32)> = self
            .words
            .iter()
            .filter_map(|(pid, word)| {
                let record = word.record.as_ref()?;
                let rank = if Some(record.owner) == chosen {
                    2
                } else if record.ancestors.iter().any(|ancestor| owners.contains(ancestor)) {
                    0
                } else {
                    1
                };
                Some((rank, word.seq, *pid))
            })
            .collect();
        order.sort_unstable();
        for (_, _, pid) in order {
            let Some(record) = self.words.get_mut(&pid).and_then(|word| word.record.take()) else {
                continue;
            };
            over = over.saturating_sub(serde_json::to_vec(&record)?.len().saturating_sub(NULL));
            if over == 0 {
                break;
            }
        }
        serde_json::to_vec(self)
    }

    /// When the next exit check is due (wall ms): the end of the earliest grace still running.
    pub fn recheck_at(&self) -> Option<u64> {
        self.words
            .values()
            .filter_map(|word| word.record.as_ref()?.gone_since)
            .min()
            .map(|since| since.saturating_add(EXIT_GRACE_MS))
    }
}

/// The Codex thread a `codex resume <uuid> …` command reopens (D40: a spawned Codex agent's session id).
pub fn codex_thread(argv: &[String]) -> Option<&str> {
    match argv {
        [_, verb, id, ..] if verb == "resume" && is_uuid(id) => Some(id),
        _ => None,
    }
}

#[cfg(test)]
#[path = "program_tests.rs"]
mod tests;
