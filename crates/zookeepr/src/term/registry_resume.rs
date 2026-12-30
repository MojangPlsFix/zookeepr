//! The record-local transition of a resume's start: what it writes on the record before the program starts, and
//! the undo of a start whose program does not spawn.

use zookeepr_proto::model::{TermState, TerminalRec};
use zookeepr_proto::variables::Named;

use crate::status;

/// What a resume's start runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Runs {
    /// A plain shell or command.
    Shell,
    /// A shell, and in it the agent or the command it ran before.
    Inside,
    Agent,
}

/// A record taken for a resume's start: as it was, and as the start left it.
pub(super) struct Taken {
    before: TerminalRec,
    pub(super) after: TerminalRec,
}

impl Taken {
    /// Makes `stored` the running record of the start decided on `rec`, whose program `argv` starts at `size` with the harness `folders`:
    /// with `rec`'s kind, retry state, ambiguity label and hand-typed agent, and without an earlier run's process
    /// and what is over of its program's status. `None`, `stored` unchanged, when it left the state
    /// `rec` was read in (a stop or close came first).
    pub(super) fn take(
        stored: &mut TerminalRec,
        rec: &TerminalRec,
        (argv, folders): (&[String], &Named),
        size: (u16, u16),
        runs: Runs,
        now_ms: u64,
    ) -> Option<Taken> {
        if stored.state != rec.state {
            return None;
        }
        let before = stored.clone();
        stored.kind.clone_from(&rec.kind);
        stored.argv = argv.to_vec();
        stored.folders = Some(folders.clone());
        stored.size = size;
        stored.state = TermState::Running;
        stored.pid_start = None;
        stored.retry.clone_from(&rec.retry);
        stored.session_ambiguous = rec.session_ambiguous;
        stored.typed_agent.clone_from(&rec.typed_agent);
        match runs {
            Runs::Shell => {
                status::lost(&mut stored.status, now_ms);
            }
            Runs::Inside => status::came_back(&mut stored.status, now_ms),
            Runs::Agent => {}
        }
        Some(Taken {
            before,
            after: stored.clone(),
        })
    }

    /// The program never started: every field of `stored` the start changed is what it was again, unless written
    /// since. The retry state goes with the state: a stop or a loss since the start keeps both.
    pub(super) fn undo(&self, stored: &mut TerminalRec) {
        let (before, after) = (&self.before, &self.after);
        if stored.state == after.state {
            stored.state.clone_from(&before.state);
            restore(&mut stored.retry, &before.retry, &after.retry);
        }
        restore(&mut stored.kind, &before.kind, &after.kind);
        restore(&mut stored.argv, &before.argv, &after.argv);
        restore(&mut stored.folders, &before.folders, &after.folders);
        restore(&mut stored.size, &before.size, &after.size);
        restore(&mut stored.pid_start, &before.pid_start, &after.pid_start);
        restore(
            &mut stored.session_ambiguous,
            &before.session_ambiguous,
            &after.session_ambiguous,
        );
        restore(&mut stored.typed_agent, &before.typed_agent, &after.typed_agent);
        restore(&mut stored.status, &before.status, &after.status);
    }
}

/// `field` is `before` again while it still holds what the start wrote (`after`).
fn restore<T: PartialEq + Clone>(field: &mut T, before: &T, after: &T) {
    if field == after {
        field.clone_from(before);
    }
}
