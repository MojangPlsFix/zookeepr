//! A shell tab's hand-typed agent (D41, User decisions 2026-12-19), the registry's side: the session its harness's
//! hook or extension reports (`agent.report_session`), stored on the record at once, and the launch that brings it
//! back inside a resumed shell ([`crate::agent::relaunch`]). The decisions live in [`crate::agent::typed`].

use std::ffi::OsString;
use std::path::Path;

use zookeepr_proto::agent::SessionReport;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{TermKind, TypedAgent};
use zookeepr_proto::msg::TerminalKind;

use super::super::Facts;
use super::super::spawn::{Launch, Os, Program};
use super::{Origin, Terminals, lock};
use crate::agent::relaunch::{self, LaunchFile, Wrapped};
use crate::agent::{relaunch_sys, typed};

/// What a starting terminal knows of a hand-typed agent.
pub(super) struct Start {
    /// The harness the tab shows: an agent terminal's, or the one a resumed shell runs again.
    pub(super) harness: Option<String>,
    /// The agent its record holds (a resumed shell's).
    pub(super) typed: Option<TypedAgent>,
}

/// The shell a terminal starts: its launch (shell integration applied), its environment before shell integration
/// changed it (kept only for a resume that brings an agent back) and after, and whether it is integrated.
pub(super) struct Shell<'a> {
    pub(super) launch: &'a mut Launch,
    pub(super) plain_env: Option<Vec<(OsString, OsString)>>,
    pub(super) env: &'a mut Vec<(OsString, OsString)>,
    pub(super) integrated: bool,
}

/// The [`Start`] of terminal `id` from `origin` in `cwd`, recorded as `agent` when it is one, running `program`. A
/// resumed shell whose hand-typed agent comes back gets its launch file and the argv that runs it ([`relaunch`]);
/// when either fails, it starts as a plain shell.
pub(super) fn start(
    facts: &Facts,
    origin: &Origin,
    agent: Option<&TermKind>,
    program: Program<'_>,
    shell: Shell<'_>,
    (id, cwd): (&TerminalId, &Path),
) -> Start {
    let (run, typed) = match (origin, program) {
        (Origin::Resume { run, rec, .. }, Program::Shell) => (run.inside.as_ref(), rec.typed_agent.clone()),
        _ => (None, None),
    };
    let relaunched = run.zip(shell.plain_env).and_then(|((harness, argv), plain_env)| {
        let wrapped = relaunch(
            facts,
            shell.launch,
            plain_env,
            shell.env,
            shell.integrated,
            (id, cwd),
            argv,
        )?;
        shell.launch.argv = wrapped.argv;
        *shell.env = wrapped.env;
        Some(*harness)
    });
    let harness = match (agent, relaunched) {
        (Some(TermKind::Agent { harness, .. }), _) => Some(harness.clone()),
        (_, Some(Some(resumed))) => Some(resumed.key().to_owned()),
        _ => None,
    };
    Start { harness, typed }
}

/// Writes terminal `id`'s launch file for `argv` in `cwd` and wraps its shell around the helper; `None` (logged)
/// when there is no launch dir (not `core serve`), the file cannot be written or the shell is unknown.
fn relaunch(
    facts: &Facts,
    launch: &Launch,
    plain_env: Vec<(OsString, OsString)>,
    env: &[(OsString, OsString)],
    integrated: bool,
    (id, cwd): (&TerminalId, &Path),
    argv: &[String],
) -> Option<Wrapped> {
    let resume = facts.resume.as_ref()?;
    let file = LaunchFile {
        argv: argv.to_vec(),
        cwd: cwd.to_string_lossy().into_owned(),
    };
    let path = relaunch_sys::write(&resume.dir, id.as_str(), &file)
        .inspect_err(
            |err| tracing::warn!(terminal = %id, %err, "cannot write the launch file; the shell resumes alone"),
        )
        .ok()?;
    let wrapped = relaunch::wrap(relaunch::Start {
        os: Os::HOST,
        launch: &launch.argv,
        login: launch.login,
        integrated,
        plain_env,
        env: env.to_vec(),
        helper: &resume.helper.to_string_lossy(),
        file: path.as_os_str(),
    });
    if wrapped.is_none() {
        tracing::warn!(terminal = %id, "the shell cannot run the resume helper; it resumes without its agent");
        let _ = std::fs::remove_file(&path);
    }
    wrapped
}

impl Terminals {
    /// `agent.report_session`: the session hook or extension of the agent typed into shell tab `report.terminal`
    /// names its session. A valid report newer than the one held replaces the record's `typed_agent` (durably)
    /// at once; a terminal that is not a running shell tab, or a report that does not validate, is refused.
    pub fn typed_report(&self, report: &SessionReport) -> Result<(), ErrorBody> {
        let new = typed::validate(report).map_err(|why| ErrorBody::bad_request(why.message()))?;
        let entry = self.find(&report.terminal)?;
        let mut info = lock(&entry.info);
        if info.kind != TerminalKind::Shell || info.exit.is_some() || info.removed || info.suspended {
            return Err(ErrorBody::new(
                ErrorCode::NotRunning,
                format!("terminal {} is not a running shell tab", report.terminal),
            ));
        }
        let kept = typed::accept(info.typed.as_ref(), new).map_err(|why| ErrorBody::bad_request(why.message()))?;
        self.records
            .update(&report.terminal, &mut |rec| rec.typed_agent = Some(kept.clone()))?;
        info.typed = Some(kept);
        Ok(())
    }

    /// Terminal `id`'s resume outlived its early window: the hand-typed agent it brought back is no longer marked
    /// as just relaunched, on its record and in what later reports are compared with.
    pub fn typed_recovered(&self, id: &TerminalId) {
        let Ok(entry) = self.find(id) else {
            return;
        };
        if let Some(program) = &entry.program {
            program.settle();
        }
        let mut info = lock(&entry.info);
        let Some(typed) = info.typed.as_mut().filter(|typed| typed.resumed) else {
            return;
        };
        typed.resumed = false;
        let settled = info.typed.clone();
        if let Err(err) = self.records.update(id, &mut |rec| rec.typed_agent.clone_from(&settled)) {
            tracing::warn!(terminal = %id, error = %err.message, "cannot record a settled hand-typed agent");
        }
    }
}
