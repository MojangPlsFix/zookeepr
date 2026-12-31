//! Which lost terminals come back, and as what (D41, PLAN §Persistence and auto-resume). A terminal whose program
//! reported an OSC 7577 record ([`World::reported`], DECISIONS 2026-12-20) runs that command first of all: a shell
//! or command terminal as a login shell that then runs it, an agent terminal as its program, in the reported cwd
//! (no 7577 resume when that dir is gone), else the owner's, else as it would without it. A shell is a login shell
//! in its last cwd (else its start cwd, else home); a command never runs again: a fresh login shell in its last cwd
//! says so; an agent runs its harness's resume argv, built only from the harness table and the stored session id
//! (never from a stored argv), in its start cwd, or a fresh session when its session file is gone ([`agent_start`]).
//! That id is the one of the conversation it showed last ([`typed::shown`]), else the one it was started with; one
//! conversation comes back in one tab ([`open_elsewhere`]). A Codex agent without a captured id runs `resume --last` in
//! its worktree (D40), and at most one such guess per worktree runs at a time. A shell whose hand-typed agent ran with a
//! known session ([`TerminalRec::typed_agent`], reported by its hook) is a login shell in its last cwd that then
//! runs that harness's resume argv, queued like an agent; a record that does not validate, whose session file is
//! gone, that was lost again within its resume's early window, or whose session another shell of the plan resumes
//! already, leaves a plain shell, which forgets it (as its prompt's return would). Safe mode and
//! `[resume] enabled = false` stop everything. The record of an agent whose harness this build does not support stays as
//! it is ([`unsupported`]), so that the release that does brings it back.

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{TermKind, TermState, TerminalRec, TypedAgent};

use super::program::{Identity, codex_thread};
use crate::agent::harness::{self, Harness, Unrecorded};
use crate::agent::launch::Kind;
use crate::agent::options;
use crate::agent::typed::{self, Session};

/// `stopped` reasons of terminals that do not come back.
pub const SAFE_MODE: &str = "safe_mode";
pub const DISABLED: &str = "resume_disabled";
pub const WORKTREE_MISSING: &str = "worktree_missing";
pub const STILL_RUNNING: &str = "still_running";
/// A nonempty stored session id is not a canonical UUID: it is never put in an argv.
pub const SESSION_INVALID: &str = "session_invalid";
/// This build does not support the agent's harness. Never stored: what a tab is told instead of its state.
pub const HARNESS_UNSUPPORTED: &str = zookeepr_proto::model::HARNESS_UNSUPPORTED;
/// A second Codex terminal without a captured id in the same worktree: `resume --last` would guess the same one.
pub const SESSION_AMBIGUOUS: &str = "session_ambiguous";
/// Another tab has the agent's conversation open, or gets it back.
pub const SESSION_OPEN: &str = "session_open";
/// The agent would come back without a restriction it was started with.
pub const RESTRICTION_LOST: &str = zookeepr_proto::model::RESTRICTION_LOST;

/// The session an agent tab comes back with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentSession {
    /// The one it was started with, or Codex named over OSC 7577.
    Own(String),
    /// The one it showed last, as its harness's hook reported it: its id (empty when only its file is known) and its file.
    Shown { id: String, file: Option<String> },
}

impl AgentSession {
    pub fn id(&self) -> &str {
        match self {
            AgentSession::Own(id) | AgentSession::Shown { id, .. } => id,
        }
    }

    /// Its file, when the harness reported one.
    pub fn file(&self) -> Option<&str> {
        match self {
            AgentSession::Own(_) => None,
            AgentSession::Shown { file, .. } => file.as_deref(),
        }
    }
}

/// How a terminal comes back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Respawn {
    /// A login shell in `cwd`.
    Shell { cwd: String },
    /// A login shell in `cwd` in place of `command`, which is not run again.
    Command { cwd: String, command: String },
    /// `harness`'s resume of `session` (`None`: what its [`Unrecorded`] says, a new session or the latest one in
    /// `cwd`, its worktree), in `cwd`.
    Agent {
        harness: Harness,
        session: Option<AgentSession>,
        cwd: String,
    },
    /// A login shell in `cwd` that then runs `argv`, the table's resume of the agent of `harness` the user had
    /// typed into it.
    Typed {
        harness: Harness,
        argv: Vec<String>,
        cwd: String,
    },
    /// The command `argv` an OSC 7577 record of `owner` reported, in `cwd`: run by a login shell that stays when it
    /// ends (`in_shell`: a shell or command terminal), else as the agent terminal's own program. `harness` is the
    /// one the tab shows, when known.
    Reported {
        owner: Identity,
        harness: Option<Harness>,
        argv: Vec<String>,
        cwd: String,
        in_shell: bool,
    },
}

impl Respawn {
    /// Whether it waits for an agent slot: an agent, in its own terminal or inside its shell, or a reported
    /// program.
    pub fn is_agent(&self) -> bool {
        matches!(
            self,
            Respawn::Agent { .. } | Respawn::Typed { .. } | Respawn::Reported { .. }
        )
    }

    /// The harness whose program it starts, when it is a known one.
    pub fn harness(&self) -> Option<Harness> {
        match self {
            Respawn::Shell { .. } | Respawn::Command { .. } => None,
            Respawn::Agent { harness, .. } | Respawn::Typed { harness, .. } => Some(*harness),
            Respawn::Reported { harness, .. } => *harness,
        }
    }
}

/// How a [`Respawn::Agent`] with the stored `session` starts (Agent decisions 2026-12-21, retest 5): through its harness's
/// resume of that session while its file is there (`there` `Some(true)`) or zookeepr cannot tell (`None`); as a fresh
/// session when the file is gone (`Some(false)`), as after a `/clear` nobody wrote after; without an id, the latest
/// session in the worktree (D40). The caller of an [`Unrecorded::Fresh`] harness selects a fresh session itself.
pub fn agent_start(harness: Harness, session: Option<&AgentSession>, there: Option<bool>) -> Kind<'_> {
    match (session, there) {
        (Some(_), Some(false)) => Kind::New { prompt: None },
        (Some(AgentSession::Shown { id, file }), _) if harness.resumes_by_path() => {
            Kind::Reported(file.as_deref().unwrap_or(id))
        }
        (Some(session), _) => Kind::Resume(session.id()),
        (None, _) => Kind::Continue,
    }
}

/// The OSC 7577 record a lost terminal would resume ([`crate::resume::program::Programs::resumable`]), its owner no
/// longer running and its user this daemon's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reported {
    /// The first process of the run of the terminal the record was taken in.
    pub root: Identity,
    /// The process that reported it.
    pub owner: Identity,
    pub argv: Vec<String>,
    /// The report's `cwd`: required to exist.
    pub cwd: Option<String>,
    /// The owner's directory when the report was accepted.
    pub owner_cwd: Option<String>,
    /// The options its harness gives it on a resume, by its own command line, when they are known.
    pub options: Option<Vec<String>>,
}

/// The harness a reported command starts, by its program or the script that node runs.
pub fn program_harness(argv: &[String]) -> Option<Harness> {
    harness::supported().find(|harness| options::arguments(*harness, argv).is_some())
}

/// The command that a program in `rec` reported, by the options it was started with ([`options::added`]): an agent tab's are
/// those of its launch, those of one typed by hand its process's, else what its hook left on the record. `None` where a
/// restriction would be gone. In an agent tab that is another program's, which nobody could tell one: the tab comes back by
/// its harness's own resume.
fn as_started(rec: &TerminalRec, reported: &Reported, cwd: &str, world: &dyn World) -> Option<Vec<String>> {
    let argv = &reported.argv;
    let is_dir = |folder: &str| world.is_dir(&typed::from_cwd(cwd, folder));
    if let TermKind::Agent { harness, .. } = &rec.kind
        && let Some(harness) = Harness::from_key(harness)
    {
        let kept = options::repeated(harness, &rec.argv, &is_dir).ok()?;
        return options::added(harness, argv, &kept).or_else(|| {
            let lost = options::loses_restriction(harness, &kept, &[]);
            (!lost).then(|| argv.clone())
        });
    }
    let Some(harness) = program_harness(argv) else {
        return Some(argv.clone());
    };
    let kept = reported
        .options
        .as_deref()
        .or_else(|| held(rec, harness))
        .unwrap_or_default();
    let kept = options::keep(harness, kept, &is_dir);
    if options::restriction_lost(&kept) {
        return None;
    }
    options::added(harness, argv, &kept)
}

/// The options on the record of the agent of `harness` that was typed into `rec`.
fn held(rec: &TerminalRec, harness: Harness) -> Option<&[String]> {
    let typed = rec
        .typed_agent
        .as_ref()
        .filter(|typed| typed.harness == harness.key())?;
    Some(&typed.options)
}

/// The harness of the program that reported how it is resumed in the shell `rec`, and does not come back because a
/// restriction would be gone.
pub fn left_behind(rec: &TerminalRec, world: &dyn World) -> Option<Harness> {
    let reported = last_reported(rec, world)?;
    let harness = program_harness(&reported.argv)?;
    let options = reported.options.as_deref().or_else(|| held(rec, harness))?;
    options::restriction_lost(options).then_some(harness)
}

/// What the program in `rec`'s last run reported. A record belongs to the run whose first process `rec.pid_start` names: a
/// later run that could not replace the records file (a newer build's, left as it is) has another, so no build resumes an
/// earlier run's command.
fn last_reported(rec: &TerminalRec, world: &dyn World) -> Option<Reported> {
    let first = |reported: &Reported| (reported.root.pid, reported.root.start);
    world
        .reported(rec)
        .filter(|reported| rec.pid_start == Some(first(reported)))
}

/// The [`Respawn::Reported`] of `rec`, if its program reported one in the terminal's last run: in the reported cwd
/// (none when it is gone), else the owner's, else the first of `fallback` that is a dir, else home.
fn reported(rec: &TerminalRec, world: &dyn World, fallback: &[Option<&str>], in_shell: bool) -> Option<Respawn> {
    let reported = last_reported(rec, world)?;
    let cwd = match &reported.cwd {
        Some(cwd) if world.is_dir(cwd) => cwd.clone(),
        Some(_) => return None,
        None => match reported.owner_cwd.as_deref().filter(|cwd| world.is_dir(cwd)) {
            Some(cwd) => cwd.to_owned(),
            None => first_dir(world, fallback),
        },
    };
    reported.argv.first()?;
    let argv = as_started(rec, &reported, &cwd, world)?;
    Some(Respawn::Reported {
        owner: reported.owner,
        harness: program_harness(&argv),
        argv,
        cwd,
        in_shell,
    })
}

/// The hand-typed agent `rec` comes back with in `cwd` ([`crate::agent::typed::resume_argv`]): its harness and the
/// table's resume argv with its options; `None` when the record does not validate, names a session file that is gone, or
/// was relaunched and lost again within the early window.
fn typed(rec: &TerminalRec, world: &dyn World, cwd: &str) -> Option<(Harness, Vec<String>)> {
    let typed = rec.typed_agent.as_ref().filter(|typed| !typed.resumed)?;
    let is_dir = |folder: &str| world.is_dir(&typed::from_cwd(cwd, folder));
    let (harness, argv, path) = typed::resume_argv(typed, &is_dir)?;
    let there = |path| world.transcript(harness, path) == Some(true);
    path.is_none_or(there).then_some((harness, argv))
}

/// Whether there is nothing to say of `typed` when its shell comes back without it: its harness is supported and its
/// restrictions can all be repeated ([`options::restriction_lost`]).
fn quietly_left(typed: &TypedAgent) -> bool {
    Harness::from_key(&typed.harness).is_some() && !options::restriction_lost(&typed.options)
}

/// Whether `rec` is the tab of an agent whose harness this build does not support: retired, or only known to a newer one.
pub fn unsupported(rec: &TerminalRec) -> bool {
    matches!(&rec.kind, TermKind::Agent { harness, .. } if Harness::from_key(harness).is_none())
}

/// What makes two hand-typed agents one session: harness, id and file, and the cwd the shell comes back in.
type TypedKey = (String, String, Option<String>, String);

fn typed_key(rec: &TerminalRec, cwd: String) -> Option<TypedKey> {
    let typed = rec.typed_agent.as_ref()?;
    Some((typed.harness.clone(), typed.session_id.clone(), typed.path.clone(), cwd))
}

/// What a lost terminal does at start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Stop(&'static str),
    Respawn(Respawn),
}

/// Whether nothing, or everything, may resume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Resume,
    /// A crash-loop start (M3.A9).
    SafeMode,
    /// `[resume] enabled = false`.
    Disabled,
}

/// The facts a decision reads from the system.
pub trait World {
    fn is_dir(&self, path: &str) -> bool;
    /// Whether the session `harness` reported with the file `path` has one, there or wherever else it finds it; `None` when
    /// it cannot be told.
    fn transcript(&self, harness: Harness, path: &str) -> Option<bool>;
    /// `path` is a project worktree (a terminal whose worktree is gone belongs to nothing).
    fn is_worktree(&self, path: &str) -> bool;
    /// The first process of `rec`'s last run (`pid_start`) still runs (the duplicate guard).
    fn alive(&self, rec: &TerminalRec) -> bool;
    fn home(&self) -> &str;
    /// The OSC 7577 record `rec`'s program reported, if one resumes.
    fn reported(&self, rec: &TerminalRec) -> Option<Reported>;
}

/// Whether `id` is a canonical lowercase UUID (`8-4-4-4-12` hex digits).
pub fn is_uuid(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(at, b)| match at {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// The first of `paths` that is a directory, else home.
fn first_dir<'a>(world: &'a dyn World, paths: &[Option<&'a str>]) -> String {
    paths
        .iter()
        .flatten()
        .find(|path| world.is_dir(path))
        .copied()
        .unwrap_or_else(|| world.home())
        .to_owned()
}

/// How lost terminal `rec` comes back now, or why it does not.
pub fn decide(rec: &TerminalRec, world: &dyn World) -> Decision {
    let worktree = rec.worktree.as_str();
    if world.is_worktree(worktree) && !world.is_dir(worktree) {
        return Decision::Stop(WORKTREE_MISSING);
    }
    if world.alive(rec) {
        return Decision::Stop(STILL_RUNNING);
    }
    if unsupported(rec) {
        return Decision::Stop(HARNESS_UNSUPPORTED);
    }
    if let TermKind::Agent { harness, .. } = &rec.kind
        && let Some(harness) = Harness::from_key(harness)
        && options::repeated(harness, &rec.argv, &|_| true).is_err()
    {
        return Decision::Stop(RESTRICTION_LOST);
    }
    let last = rec.last_cwd.as_ref().map(|cwd| cwd.as_str());
    let start = Some(rec.start_cwd.as_str());
    let agent = matches!(rec.kind, TermKind::Agent { .. });
    let fallback = if agent { [start, Some(worktree)] } else { [last, start] };
    if let Some(respawn) = reported(rec, world, &fallback, !agent) {
        return Decision::Respawn(respawn);
    }
    Decision::Respawn(match &rec.kind {
        TermKind::Shell => {
            let cwd = first_dir(world, &[last, start]);
            match typed(rec, world, &cwd) {
                Some((harness, argv)) => Respawn::Typed { harness, argv, cwd },
                None => Respawn::Shell { cwd },
            }
        }
        TermKind::Unknown => return Decision::Stop(SESSION_INVALID),
        TermKind::Command { argv } => {
            let cwd = first_dir(world, &[last, start]);
            // Its tab may have come back as a shell before, into which he typed an agent.
            match typed(rec, world, &cwd) {
                Some((harness, argv)) => Respawn::Typed { harness, argv, cwd },
                None => Respawn::Command {
                    cwd,
                    command: argv.join(" "),
                },
            }
        }
        TermKind::Agent { harness, session_id } => {
            let Some(harness) = Harness::from_key(harness) else {
                return Decision::Stop(HARNESS_UNSUPPORTED);
            };
            let shown = typed::shown(rec).map(|shown| AgentSession::Shown {
                id: shown.id.to_owned(),
                file: shown.file.map(str::to_owned),
            });
            let (session, cwds) = match (shown, session_id.as_str(), harness.unrecorded()) {
                (Some(shown), ..) => (Some(shown), [start, Some(worktree)]),
                // A guess is made in the worktree, keeping two panes off one guessed session.
                (None, "", Unrecorded::Latest) => (None, [Some(worktree), None]),
                (None, "", Unrecorded::Fresh) => (None, [start, Some(worktree)]),
                (None, id, _) if is_uuid(id) => (Some(AgentSession::Own(id.to_owned())), [start, Some(worktree)]),
                _ => return Decision::Stop(SESSION_INVALID),
            };
            let Some(cwd) = cwds.into_iter().flatten().find(|p| world.is_dir(p)) else {
                return Decision::Stop(WORKTREE_MISSING);
            };
            Respawn::Agent {
                harness,
                session,
                cwd: cwd.to_owned(),
            }
        }
    })
}

/// The start's resume plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Lost terminals that end `stopped{reason}`.
    pub stops: Vec<(TerminalId, &'static str)>,
    /// Shells and commands, in record order.
    pub shells: Vec<TerminalId>,
    /// Agents, and shells with a hand-typed agent, most recently active first.
    pub agents: Vec<TerminalId>,
    /// The harness each of `agents` starts, when it is a known one.
    pub harnesses: Vec<(TerminalId, Harness)>,
    /// Shells whose hand-typed agent is dropped before they resume (they are among `shells`): it does not resume
    /// (see [`decide`]), or a more recently active shell resumes the same session.
    pub forget: Vec<TerminalId>,
}

impl Plan {
    /// Applies the plan to record `rec`, as stored when the plan is committed: `stopped{reason}` for a stop,
    /// `backoff` for a queued terminal whose retry is `deferred`, else `pending`; a shell in `forget` drops its
    /// hand-typed agent in the same change. Returns whether it did: not when the plan leaves the record, nor when
    /// it is no longer the version in `planned`, the records the plan was made from (its state, kind, hand-typed
    /// agent, retry or process changed: a resume, a stop or a close came first): it keeps that newer version.
    pub fn commit(
        &self,
        planned: &[TerminalRec],
        rec: &mut TerminalRec,
        deferred: impl Fn(&TerminalId) -> bool,
    ) -> bool {
        let taken = planned.iter().any(|read| {
            read.id == rec.id
                && read.state == rec.state
                && read.kind == rec.kind
                && read.typed_agent == rec.typed_agent
                && read.retry == rec.retry
                && read.pid_start == rec.pid_start
        });
        if !taken {
            return false;
        }
        if let Some((_, reason)) = self.stops.iter().find(|(id, _)| *id == rec.id) {
            rec.state = TermState::Stopped {
                reason: (*reason).to_owned(),
            };
        } else if self.shells.iter().chain(&self.agents).any(|id| *id == rec.id) {
            rec.state = if deferred(&rec.id) {
                TermState::Backoff
            } else {
                TermState::Pending
            };
        } else {
            return false;
        }
        if self.forget.contains(&rec.id) {
            rec.typed_agent = None;
        }
        true
    }
}

/// Whether `rec` takes part in a resume: `lost`, or (for `core.resume_all`) `stopped{safe_mode}`.
pub fn resumable(rec: &TerminalRec, with_safe_mode: bool) -> bool {
    match &rec.state {
        TermState::Lost => true,
        TermState::Stopped { reason } => with_safe_mode && reason == SAFE_MODE,
        _ => false,
    }
}

/// The worktree an agent without a session id would guess its session in ([`Unrecorded::Latest`]); `None` for
/// every other terminal.
fn guess_scope(rec: &TerminalRec) -> Option<&str> {
    match &rec.kind {
        TermKind::Agent { harness, session_id }
            if session_id.is_empty()
                && typed::shown(rec).is_none()
                && Harness::from_key(harness).is_some_and(|h| h.unrecorded() == Unrecorded::Latest) =>
        {
            Some(rec.worktree.as_str())
        }
        _ => None,
    }
}

/// Whether `rec`'s program runs or is about to (a resume is queued or backing off).
fn active(rec: &TerminalRec) -> bool {
    matches!(rec.state, TermState::Running | TermState::Pending | TermState::Backoff)
}

/// Whether another of `records` already holds the guess `rec` would make: a Codex agent without a captured id in
/// the same worktree that runs or is about to. Resuming `rec` with `resume --last` then could bind both panes to
/// one session (D40).
pub fn guess_taken(records: &[TerminalRec], rec: &TerminalRec) -> bool {
    guess_scope(rec).is_some_and(|scope| {
        records
            .iter()
            .any(|other| other.id != rec.id && active(other) && guess_scope(other) == Some(scope))
    })
}

/// The conversation `respawn` opens for `rec`: the one a reported `codex resume` names, else the record's of that harness.
fn opens<'a>(rec: &'a TerminalRec, respawn: &'a Respawn) -> Option<Session<'a>> {
    match respawn {
        Respawn::Agent { session: Some(_), .. } | Respawn::Typed { .. } => typed::session(rec),
        Respawn::Reported { harness, argv, .. } => {
            let harness = harness.as_ref()?.key();
            let named = codex_thread(argv).map(|id| Session {
                harness,
                id,
                file: None,
            });
            named.or_else(|| typed::session(rec).filter(|held| held.harness == harness))
        }
        _ => None,
    }
}

/// Whether `rec` is an agent's own tab.
fn is_tab(rec: &TerminalRec) -> bool {
    matches!(rec.kind, TermKind::Agent { .. })
}

/// Whether the shell comes back with what its program reported, whatever other tabs have open: there is nothing on the
/// record to take that from it.
fn insists(respawn: &Respawn) -> bool {
    matches!(respawn, Respawn::Reported { in_shell: true, .. })
}

/// The one of `records` that runs, or is about to, with the conversation `respawn` opens for `rec`: an agent tab has it, or
/// `rec` is one (two shells may each have one session, as their user typed it, unless one plan brings both back).
pub fn open_elsewhere<'a>(records: &'a [TerminalRec], rec: &TerminalRec, respawn: &Respawn) -> Option<&'a TerminalRec> {
    let session = opens(rec, respawn).filter(|_| !insists(respawn))?;
    records.iter().find(|other| {
        other.id != rec.id
            && active(other)
            && (is_tab(rec) || is_tab(other))
            && typed::session(other).is_some_and(|held| held.same(&session))
    })
}

/// [`decide`] right before the start: a conversation another tab has open by now is not opened a second time. An agent tab
/// stops, a shell comes back alone.
pub fn decide_among(records: &[TerminalRec], rec: &TerminalRec, world: &dyn World) -> Decision {
    match decide(rec, world) {
        Decision::Respawn(respawn) if open_elsewhere(records, rec, &respawn).is_some() => match respawn {
            Respawn::Typed { cwd, .. } => Decision::Respawn(Respawn::Shell { cwd }),
            _ => Decision::Stop(SESSION_OPEN),
        },
        decision => decision,
    }
}

/// The plan for `records` (those [`resumable`] with `with_safe_mode`) under `gate`. Agents are ordered by their
/// last status change, newest first; of several with one conversation only the most recent resumes it: another agent tab
/// stops `session_open`, another shell comes back alone. Of several Codex agents without a session id in one worktree
/// only the most recent resumes (`resume --last`), the others stop `session_ambiguous`, as does one whose worktree
/// already has a running or queued guess.
pub fn plan(records: &[TerminalRec], gate: Gate, with_safe_mode: bool, world: &dyn World) -> Plan {
    let mut plan = Plan::default();
    let mut agents: Vec<(&TerminalRec, Respawn)> = Vec::new();
    let concerned = |rec: &&TerminalRec| resumable(rec, with_safe_mode) && !unsupported(rec);
    for rec in records.iter().filter(concerned) {
        let decision = match gate {
            Gate::SafeMode => Decision::Stop(SAFE_MODE),
            Gate::Disabled => Decision::Stop(DISABLED),
            Gate::Resume => decide(rec, world),
        };
        match decision {
            Decision::Stop(reason) => plan.stops.push((rec.id.clone(), reason)),
            Decision::Respawn(respawn) if respawn.is_agent() => agents.push((rec, respawn)),
            // One left out for a reason the user is told stays on the record until its shell has said so.
            Decision::Respawn(Respawn::Shell { .. } | Respawn::Command { .. })
                if rec.typed_agent.as_ref().is_some_and(quietly_left) =>
            {
                plan.shells.push(rec.id.clone());
                plan.forget.push(rec.id.clone());
            }
            Decision::Respawn(_) => plan.shells.push(rec.id.clone()),
        }
    }
    agents.sort_by_key(|(rec, _)| std::cmp::Reverse(rec.status.since_ms));
    let mut typed: Vec<TypedKey> = Vec::new();
    let mut open: Vec<(&TerminalRec, Session<'_>)> = agents
        .iter()
        .filter(|(_, respawn)| insists(respawn))
        .filter_map(|(rec, respawn)| Some((*rec, opens(rec, respawn)?)))
        .collect();
    let mut kept = Vec::new();
    for (rec, respawn) in &agents {
        let key = match respawn {
            Respawn::Typed { cwd, .. } => typed_key(rec, cwd.clone()),
            _ => None,
        };
        let session = opens(rec, respawn).filter(|_| !insists(respawn));
        let taken = |session: &Session<'_>| {
            let mut open = open.iter();
            open.any(|(other, held)| (is_tab(rec) || is_tab(other)) && held.same(session))
        };
        if key.as_ref().is_some_and(|key| typed.contains(key))
            || session.as_ref().is_some_and(taken)
            || open_elsewhere(records, rec, respawn).is_some()
        {
            if is_tab(rec) {
                plan.stops.push((rec.id.clone(), SESSION_OPEN));
            } else {
                plan.shells.push(rec.id.clone());
                plan.forget.push(rec.id.clone());
            }
            continue;
        }
        typed.extend(key);
        open.extend(session.map(|session| (*rec, session)));
        kept.push((*rec, respawn.harness()));
    }
    let mut guessed: Vec<&str> = records
        .iter()
        .filter(|rec| active(rec))
        .filter_map(guess_scope)
        .collect();
    for (rec, harness) in kept {
        if let Some(scope) = guess_scope(rec) {
            if guessed.contains(&scope) {
                plan.stops.push((rec.id.clone(), SESSION_AMBIGUOUS));
                continue;
            }
            guessed.push(scope);
        }
        plan.agents.push(rec.id.clone());
        plan.harnesses.extend(harness.map(|harness| (rec.id.clone(), harness)));
    }
    plan
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
