//! The system facts of resume decisions ([`World`]).

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use zookeepr_proto::model::TerminalRec;

use super::returns;
use crate::agent::harness::Harness;
use crate::core::startup::Run;
use crate::ipc::server::Shared;
use crate::resume::plan::{Reported, World};
use crate::resume::program::Proc;
use crate::term::registry::Terminals;

/// How long the duplicate guard waits, in all, for old programs to end: the hangup of the previous daemon's PTYs
/// races its successor's start.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// How often it looks.
const EXIT_POLL: Duration = Duration::from_millis(50);

/// The system facts of resume decisions.
pub(super) struct Real<'a> {
    terminals: &'a Terminals,
    worktrees: Vec<String>,
    home: String,
    /// The runs a boot ended ([`super::Resumer`]).
    ended: &'a [Run],
    /// The end of the duplicate guard's wait.
    grace: Instant,
}

impl Real<'_> {
    pub(super) fn of(shared: &Shared) -> Real<'_> {
        Real {
            terminals: &shared.terminals,
            worktrees: shared.projects.worktree_paths(),
            home: shared.info.env.home.clone(),
            ended: shared.resumer.ended.get().map_or(&[], Vec::as_slice),
            grace: Instant::now() + EXIT_GRACE,
        }
    }

    /// Whether the last run of `rec` ended with a boot.
    fn ended(&self, rec: &TerminalRec) -> bool {
        let mut ended = self.ended.iter();
        ended.any(|(id, first)| *id == rec.id && Some(*first) == rec.pid_start)
    }

    /// The OSC 7577 record of `rec`'s last run that a loss resumes, whether or not its owner still runs.
    pub(super) fn record(&self, rec: &TerminalRec) -> Option<Reported> {
        let programs = self.terminals.program_records(&rec.id)?;
        if crate::pty::sys_resume_user().as_ref() != Some(&programs.user) {
            return None;
        }
        let record = programs.resumable()?;
        Some(Reported {
            root: programs.root?,
            owner: record.owner,
            argv: record.argv.clone(),
            cwd: record.reported_cwd.clone(),
            owner_cwd: record.owner_cwd.clone(),
            options: record.options.clone(),
        })
    }
}

impl World for Real<'_> {
    fn reported(&self, rec: &TerminalRec) -> Option<Reported> {
        // Its owner still runs (a terminal no core adopted): it is not started twice.
        self.record(rec).filter(|reported| {
            self.ended(rec)
                || !matches!(crate::pty::sys_process(reported.owner.pid), Proc::Alive { identity, .. } if identity == reported.owner)
        })
    }

    fn is_dir(&self, path: &str) -> bool {
        Path::new(path).is_dir()
    }

    fn transcript(&self, harness: Harness, path: &str) -> Option<bool> {
        returns::transcript(harness, Path::new(path))
    }

    fn is_worktree(&self, path: &str) -> bool {
        self.worktrees.iter().any(|worktree| worktree == path)
    }

    fn alive(&self, rec: &TerminalRec) -> bool {
        let Some(first) = rec.pid_start.filter(|_| !self.ended(rec)) else {
            return false;
        };
        loop {
            if crate::pty::sys_pid_start(first.0) != Some(first) {
                return false;
            }
            if Instant::now() >= self.grace {
                return true;
            }
            thread::sleep(EXIT_POLL);
        }
    }

    fn home(&self) -> &str {
        &self.home
    }
}
