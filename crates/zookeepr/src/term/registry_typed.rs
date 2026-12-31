//! The session a harness's hook or extension reports (`agent.report_session`; D41, User decisions 2026-12-19), the
//! registry's side: stored on the record at once, for a shell tab's hand-typed agent and for an agent tab that shows
//! another session than the one it was started with; and the launch that brings a hand-typed one back inside a resumed
//! shell ([`crate::agent::relaunch`]). The decisions live in [`crate::agent::typed`].

use std::ffi::{OsStr, OsString};
use std::path::Path;

use zookeepr_proto::agent::SessionReport;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{TermKind, TypedAgent};
use zookeepr_proto::msg::{Settings, TerminalKind};
use zookeepr_proto::variables::{Named, Place};

use super::super::spawn::{self, EnvFacts, Launch, Os, Program, ShellFacts};
use super::super::{Facts, Relaunch};
use super::records::{record, upsert};
use super::{Files, Origin, PROC, Session, Terminals, lock, passwd_shell, settings};
use crate::agent::harness::{self, Harness};
use crate::agent::relaunch::{self, LaunchFile, Wrapped};
use crate::agent::{options, relaunch_sys, typed};
use crate::pty::Foreground;

/// What a starting terminal knows of a hand-typed agent.
pub(super) struct Start {
    /// The harness the tab shows: an agent terminal's, or the one a resumed shell runs again.
    pub(super) harness: Option<String>,
    /// The session its harness's hook had reported, which its record holds (a resumed terminal's).
    pub(super) typed: Option<TypedAgent>,
    /// A resumed shell runs again, inside it, what it ran before; false when it starts alone after all.
    pub(super) inside: bool,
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
        (Origin::Resume { rec, .. }, Program::Argv(_)) => (None, rec.typed_agent.clone()),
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
    let inside = relaunched.is_some();
    let harness = match (agent, relaunched) {
        (Some(TermKind::Agent { harness, .. }), _) => Some(harness.clone()),
        (_, Some(Some(resumed))) => Some(resumed.key().to_owned()),
        _ => None,
    };
    Start { harness, typed, inside }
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
    let wrapped = wrap(resume, launch, plain_env, env, integrated, path.as_os_str());
    if wrapped.is_none() {
        tracing::warn!(terminal = %id, "the shell cannot run the resume helper; it resumes without its agent");
        let _ = std::fs::remove_file(&path);
    }
    wrapped
}

/// The shell of `launch` around the resume helper, which reads the launch file `file`.
fn wrap(
    resume: &Relaunch,
    launch: &Launch,
    plain_env: Vec<(OsString, OsString)>,
    env: &[(OsString, OsString)],
    integrated: bool,
    file: &OsStr,
) -> Option<Wrapped> {
    relaunch::wrap(relaunch::Start {
        os: Os::HOST,
        launch: &launch.argv,
        login: launch.login,
        integrated,
        plain_env,
        env: env.to_vec(),
        helper: &resume.helper.to_string_lossy(),
        file,
    })
}

/// The options of the process in front of `session`, when it runs `harness` ([`options_of`]).
fn front_options(session: &Session, harness: Harness, told: Option<&[String]>) -> Option<Vec<String>> {
    options_of(&session.front(Path::new(PROC))?, harness, told)
}

/// The options of the process `front`, when it runs `harness`: those its resume repeats ([`options`]). What it `told` itself
/// counts where its command line does not hold them any more.
pub(super) fn options_of(front: &Foreground, harness: Harness, told: Option<&[String]>) -> Option<Vec<String>> {
    let cwd = front.cwd.to_string_lossy();
    let is_dir = |folder: &str| Path::new(&typed::from_cwd(&cwd, folder)).is_dir();
    if let Some(args) = options::arguments(harness, &front.cmdline) {
        return Some(options::keep(harness, args, &is_dir));
    }
    let told = told.filter(|_| options::overwritten(harness, &front.cmdline))?;
    Some(options::told(options::keep(harness, told, &is_dir)))
}

/// How a terminal's program starts: its argv and environment, shell integration applied, and the environment before that.
pub(super) struct Launched {
    pub(super) launch: Launch,
    pub(super) plain_env: Option<Vec<(OsString, OsString)>>,
    pub(super) env: Vec<(OsString, OsString)>,
    pub(super) integrated: bool,
    /// [`TerminalRec::folders`](zookeepr_proto::model::TerminalRec::folders).
    pub(super) folders: Named,
}

impl Terminals {
    /// The options of the agent of `harness` that runs in the shell of terminal `id` now; `None` when they cannot be read.
    pub fn front_options(&self, id: &TerminalId, harness: Harness) -> Option<Vec<String>> {
        let entry = self.find(id).ok()?;
        // From the record: a suspend asks with the terminal's lock held.
        let told = self.rec(id).and_then(|rec| rec.typed_agent);
        let told = told.filter(|typed| typed.harness == harness.key() && options::are_told(&typed.options));
        front_options(&entry.session, harness, told.as_ref().map(|typed| &typed.options[..]))
    }

    /// The user's own variables of the worktree that holds `folder` that move a harness's folder, as they are now.
    pub fn folders(&self, folder: &str, settings: &Settings) -> Named {
        harness::folders(
            &settings.variables,
            &self.records.place(folder),
            &self.facts.home.to_string_lossy(),
            Os::HOST == Os::Windows,
        )
    }

    /// How `program` starts in terminal `id` under `settings`, with the user's variables of the worktree that holds `folder`;
    /// those that move a harness's folder are `kept` instead, if given.
    pub(super) fn launch(
        &self,
        program: Program<'_>,
        id: &TerminalId,
        folder: &str,
        settings: &Settings,
        kept: Option<&Named>,
    ) -> Result<Launched, ErrorBody> {
        let passwd = passwd_shell();
        let shell = ShellFacts {
            os: Os::HOST,
            configured: settings::configured_shell(settings),
            passwd_shell: passwd.as_deref(),
        };
        let login_path = self.facts.probe.as_deref().and_then(|probe| probe.login_path());
        let mut base = spawn::with_login_path(Os::HOST, crate::pty::base_env(), login_path.map(OsStr::new));
        let variables = &settings.variables;
        let place = match variables.has_places() {
            true => self.records.place(folder),
            false => Place::default(),
        };
        let home = self.facts.home.to_string_lossy();
        for name in variables.left_out(&place, &home, cfg!(windows)) {
            tracing::warn!(terminal = %id, name, "a variable is too long for this system; the terminal starts without it");
        }
        let folders = spawn::set_variables(&mut base, variables, &place, kept, (&home, Os::HOST));
        let mut env = spawn::env(
            base,
            &EnvFacts {
                os: Os::HOST,
                terminal: id,
                env: &self.facts.env,
                socket: &self.facts.socket,
                bin_dir: &self.facts.bin_dir,
            },
        );
        let shell_dir = if settings.shell_integration {
            self.scripts()
        } else {
            None
        };
        let plain_env = Some(env.clone());
        let launch = spawn::launch_integrated(program, &shell, &Files, shell_dir, &mut env)
            .map_err(|err| ErrorBody::new(ErrorCode::SpawnFailed, err.to_string()))?;
        Ok(Launched {
            launch,
            plain_env,
            env,
            integrated: shell_dir.is_some(),
            folders,
        })
    }

    /// Whether a shell that starts under `settings` can run `argv` inside it in `cwd` ([`start`]): what brings a
    /// hand-typed agent back. Its shell may be none zookeepr knows, or be gone.
    pub fn runs_inside(&self, argv: &[String], cwd: &str, settings: &Settings) -> bool {
        let Some(resume) = &self.facts.resume else {
            return false;
        };
        let file = LaunchFile {
            argv: argv.to_vec(),
            cwd: cwd.to_owned(),
        };
        // Only its shape matters: nothing is started.
        let id = TerminalId::from_u32(0);
        let Ok(shell) = self.launch(Program::Shell, &id, cwd, settings, None) else {
            return false;
        };
        let plain_env = shell.plain_env.unwrap_or_default();
        let file_name = resume.dir.join(id.as_str());
        let wrapped = wrap(
            resume,
            &shell.launch,
            plain_env,
            &shell.env,
            shell.integrated,
            file_name.as_os_str(),
        );
        file.runnable()
            && wrapped.is_some_and(|wrapped| {
                let program = wrapped.argv.first().cloned().unwrap_or_default();
                spawn::resolve(Os::HOST, &program, &wrapped.env, &crate::pty::executable).is_some()
            })
    }

    /// `agent.report_session`: the session hook or extension of the agent in tab `report.terminal`, typed into a shell or
    /// the tab's own, names its session. A valid report newer than the one held replaces the record's `typed_agent`
    /// (durably) at once. An agent tab has one from the moment it shows another session than the one it was started with. A
    /// terminal that ended or runs no agent of that harness, a report that does not validate, and one of an agent started
    /// inside an agent tab ([`typed::nested`]) are refused.
    pub fn typed_report(&self, report: &SessionReport) -> Result<(), ErrorBody> {
        let new = typed::validate(report).map_err(|why| ErrorBody::bad_request(why.message()))?;
        if !self.is_live(&report.terminal) {
            // The agent of a terminal that comes back may report before it is listed: its start writes to the disk in between.
            drop(lock(&self.lifecycle));
        }
        let entry = self.find(&report.terminal)?;
        // An agent tab comes back with the arguments it was spawned with; a typed agent with those of its process.
        let shell = lock(&entry.info).kind == TerminalKind::Shell;
        let harness = Harness::from_key(&new.harness).filter(|_| shell);
        let found = match harness {
            Some(harness) => front_options(&entry.session, harness, report.options.as_deref()),
            None => Some(Vec::new()),
        };
        let mut info = lock(&entry.info);
        let own = self.rec(&report.terminal).and_then(|rec| match rec.kind {
            TermKind::Agent { harness, session_id } if harness == new.harness => Some(session_id),
            _ => None,
        });
        let heard = info.kind == TerminalKind::Shell || own.is_some();
        if !heard || info.exit.is_some() || info.removed || info.suspended {
            return Err(ErrorBody::new(
                ErrorCode::NotRunning,
                format!("terminal {} runs no agent of this harness", report.terminal),
            ));
        }
        if let Some(own) = &own {
            let shown = info.typed.as_ref().map_or(own, |typed| &typed.session_id);
            if typed::nested(report, shown) {
                return Err(ErrorBody::bad_request(typed::Refused::Nested.message()));
            }
            if info.typed.is_none() && *own == new.session_id && !own.is_empty() {
                return Ok(());
            }
        }
        let kept =
            typed::accept(info.typed.as_ref(), new, found).map_err(|why| ErrorBody::bad_request(why.message()))?;
        self.records
            .update(&report.terminal, &mut |rec| typed::show(rec, &kept))?;
        let session = |typed: &TypedAgent| (typed.harness.clone(), typed.session_id.clone(), typed.path.clone());
        let before = info.typed.replace(kept);
        // Another session, `/clear`'s too, may come back where the last one would not, or the other way round.
        if before.as_ref().map(session) != info.typed.as_ref().map(session) {
            info.sessions = info.sessions.saturating_add(1);
            self.host.publish(&upsert(&record(&entry.id, &info, &self.facts)));
        }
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
