//! A shell tab's hand-typed agent (D41, User decisions 2026-12-18), the registry's side: what a starting shell
//! knows of it, its session read from the harness's own per-process record, and the resume line a resumed shell
//! types at its first prompt. The decisions live in [`crate::agent::typed`].

use std::ffi::OsString;

use zookeepr_proto::model::{TermKind, TypedAgent};

use super::super::control;
use super::super::session::Handle;
use super::super::spawn::{Os, Program};
use super::report::Report;
use super::{Info, Origin, lock};
use crate::agent::harness::{Harness, SessionSource};
use crate::agent::typed::{self, Syntax};
use crate::env::shell_integration::{self, Kind};

/// What a starting terminal knows of a hand-typed agent.
pub(super) struct Start {
    /// The harness the tab shows: an agent terminal's, or the one a resumed shell runs again.
    pub(super) harness: Option<String>,
    /// The agent its record holds (a resumed shell's).
    pub(super) typed: Option<TypedAgent>,
    /// The resume line it types.
    pub(super) run: Option<Vec<u8>>,
    /// Whether the line may be typed at once: the shell sends no prompt marks to wait for.
    pub(super) run_ready: bool,
}

/// The [`Start`] of a terminal from `origin`, recorded as `agent` when it is one, running `program` as `argv`
/// (`integrated`: with the shell-integration scripts). A shell's line is quoted for its language and waits for its
/// first prompt when it marks prompts (OSC 133 A).
pub(super) fn start(
    origin: &Origin,
    agent: Option<&TermKind>,
    program: Program<'_>,
    argv: &[OsString],
    integrated: bool,
) -> Start {
    let shell: Option<Kind> = match program {
        Program::Shell => argv
            .first()
            .and_then(|shell| shell_integration::kind_of(Os::HOST, shell)),
        Program::Argv(_) => None,
    };
    let (run, typed) = match (origin, program) {
        (Origin::Resume { run, rec, .. }, Program::Shell) => (run.as_ref(), rec.typed_agent.clone()),
        _ => (None, None),
    };
    let harness = match (agent, run) {
        (Some(TermKind::Agent { harness, .. }), _) => Some(harness.clone()),
        (_, Some((resumed, _))) => Some(resumed.key().to_owned()),
        _ => None,
    };
    Start {
        harness,
        typed,
        run: run.map(|(_, argv)| typed::line(Syntax::of(shell, Os::HOST), argv).into_bytes()),
        run_ready: !(integrated && shell.is_some_and(|kind| kind != Kind::Cmd)),
    }
}

impl Report {
    /// The session started as `handle`: a resume line that may already be typed is typed now.
    pub(super) fn attached(&self, handle: Handle) {
        // Set once, right after the spawn.
        let _ = self.handle.set(handle);
        let mut info = lock(&self.info);
        if info.run_ready {
            self.type_run(&mut info);
        }
    }

    /// Types the pending resume line, Enter after it, once the session is there.
    pub(super) fn type_run(&self, info: &mut Info) {
        let Some(handle) = self.handle.get() else {
            return;
        };
        if let Some(line) = info.run.take()
            && !handle.send_then(line, control::ENTER, control::ENTER_DELAY)
        {
            tracing::warn!("the resumed shell refused its agent's resume line");
        }
    }

    /// The session of hand-typed `harness` in front of the shell, read from the harness's own per-process record;
    /// `None` when there is none to read or it does not name a canonical session.
    pub(super) fn typed_session(&self, harness: Harness) -> Option<String> {
        let root = self.facts.session_root(harness)?;
        let pid = self.handle.get()?.front_pid()?;
        let text = match harness.session_source()? {
            SessionSource::PidFile => {
                std::fs::read_to_string(root.join("sessions").join(format!("{pid}.json"))).ok()?
            }
        };
        let start = crate::pty::sys_pid_start(pid).map(|(_, start)| start);
        typed::pid_file_session(&text, pid, start)
    }
}
