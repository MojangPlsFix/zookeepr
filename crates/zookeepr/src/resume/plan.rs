//! Which lost terminals come back, and as what (D41, PLAN §Persistence and auto-resume). A terminal whose program
//! reported an OSC 7577 record ([`World::reported`], DECISIONS 2026-12-20) runs that command first of all: a shell
//! or command terminal as a login shell that then runs it, an agent terminal as its program, in the reported cwd
//! (no 7577 resume when that dir is gone), else the owner's, else as it would without it. A shell is a login shell
//! in its last cwd (else its start cwd, else home); a command never runs again: a fresh login shell in its last cwd
//! says so; an agent runs its harness's resume argv, built only from the harness table and the stored session id
//! (never from a stored argv), in its start cwd, or a fresh session when its session file is gone ([`agent_start`]);
//! a Codex agent without a captured id runs `resume --last` in its worktree (D40), and at most one such guess per
//! worktree runs at a time. A shell whose hand-typed agent ran with a
//! known session ([`TerminalRec::typed_agent`], reported by its hook) is a login shell in its last cwd that then
//! runs that harness's resume argv, queued like an agent; a record that does not validate, whose session file is
//! gone, that was lost again within its resume's early window, or whose session another shell of the plan resumes
//! already, leaves a plain shell, which forgets it (as its prompt's return would). Safe mode and
//! `[resume] enabled = false` stop everything.

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{TermKind, TermState, TerminalRec};

use super::program::Identity;
use crate::agent::harness::{Harness, Unrecorded};
use crate::agent::launch::Kind;

/// `stopped` reasons of terminals that do not come back.
pub const SAFE_MODE: &str = "safe_mode";
pub const DISABLED: &str = "resume_disabled";
pub const WORKTREE_MISSING: &str = "worktree_missing";
pub const STILL_RUNNING: &str = "still_running";
/// A nonempty stored session id is not a canonical UUID (or the harness is unknown): it is never put in an argv.
pub const SESSION_INVALID: &str = "session_invalid";
/// A second Codex terminal without a captured id in the same worktree: `resume --last` would guess the same one.
pub const SESSION_AMBIGUOUS: &str = "session_ambiguous";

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
        session: Option<String>,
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
/// resume of that id while its session file is there (`on_disk` `Some(true)`) or zookeepr cannot tell (`None`);
/// as a fresh session when the file is gone (`Some(false)`); without an id, the latest session in the worktree
/// (D40). The caller of an [`Unrecorded::Fresh`] harness selects a fresh session itself.
pub fn agent_start(session: Option<&str>, on_disk: Option<bool>) -> Kind<'_> {
    match (session, on_disk) {
        (Some(_), Some(false)) => Kind::New { prompt: None },
        (Some(id), _) => Kind::Resume(id),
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
}

/// The harness a reported command starts, by its program's name.
pub fn program_harness(argv: &[String]) -> Option<Harness> {
    let name = argv.first()?.rsplit(['/', '\\']).next().unwrap_or_default();
    Harness::from_key(name.strip_suffix(".exe").unwrap_or(name))
}

/// The [`Respawn::Reported`] of `rec`, if its program reported one in the terminal's last run: in the reported cwd
/// (none when it is gone), else the owner's, else the first of `fallback` that is a dir, else home.
///
/// A record belongs to the run whose first process `rec.pid_start` names. A later run that could not replace the
/// records file (a newer build's, left as it is) has another, so no build resumes an earlier run's command.
fn reported(rec: &TerminalRec, world: &dyn World, fallback: &[Option<&str>], in_shell: bool) -> Option<Respawn> {
    let reported = world.reported(rec)?;
    if rec.pid_start != Some((reported.root.pid, reported.root.start)) {
        return None;
    }
    let cwd = match &reported.cwd {
        Some(cwd) if world.is_dir(cwd) => cwd.clone(),
        Some(_) => return None,
        None => match reported.owner_cwd.as_deref().filter(|cwd| world.is_dir(cwd)) {
            Some(cwd) => cwd.to_owned(),
            None => first_dir(world, fallback),
        },
    };
    reported.argv.first()?;
    Some(Respawn::Reported {
        owner: reported.owner,
        harness: program_harness(&reported.argv),
        argv: reported.argv,
        cwd,
        in_shell,
    })
}

/// The hand-typed agent `rec` comes back with ([`crate::agent::typed::resume_argv`]): its harness and the table's
/// resume argv; `None` when the record does not validate, names a session file that is gone, or was relaunched and
/// lost again within the early window.
fn typed(rec: &TerminalRec, world: &dyn World) -> Option<(Harness, Vec<String>)> {
    let typed = rec.typed_agent.as_ref().filter(|typed| !typed.resumed)?;
    let (harness, argv, path) = crate::agent::typed::resume_argv(typed)?;
    path.is_none_or(|path| world.is_file(path)).then_some((harness, argv))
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
    /// `path` is a file (a hand-typed agent's session file).
    fn is_file(&self, path: &str) -> bool;
    /// `path` is a project worktree (a terminal whose worktree is gone belongs to nothing).
    fn is_worktree(&self, path: &str) -> bool;
    /// The process `pid` started at `start` still runs (Unix duplicate guard; always `false` elsewhere).
    fn alive(&self, pid_start: (u32, u64)) -> bool;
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
    if rec.pid_start.is_some_and(|pid_start| world.alive(pid_start)) {
        return Decision::Stop(STILL_RUNNING);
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
            match typed(rec, world) {
                Some((harness, argv)) => Respawn::Typed { harness, argv, cwd },
                None => Respawn::Shell { cwd },
            }
        }
        TermKind::Unknown => return Decision::Stop(SESSION_INVALID),
        TermKind::Command { argv } => Respawn::Command {
            cwd: first_dir(world, &[last, start]),
            command: argv.join(" "),
        },
        TermKind::Agent { harness, session_id } => {
            let Some(harness) = Harness::from_key(harness) else {
                return Decision::Stop(SESSION_INVALID);
            };
            let (session, cwds) = match (session_id.as_str(), harness.unrecorded()) {
                // A guess is made in the worktree, keeping two panes off one guessed session.
                ("", Unrecorded::Latest) => (None, [Some(worktree), None]),
                ("", Unrecorded::Fresh) => (None, [start, Some(worktree)]),
                (id, _) if is_uuid(id) => (Some(id.to_owned()), [start, Some(worktree)]),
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

/// The plan for `records` (those [`resumable`] with `with_safe_mode`) under `gate`. Agents are ordered by their
/// last status change, newest first; of several Codex agents without a session id in one worktree only the most
/// recent resumes (`resume --last`), the others stop `session_ambiguous`, as does one whose worktree already has
/// a running or queued guess.
pub fn plan(records: &[TerminalRec], gate: Gate, with_safe_mode: bool, world: &dyn World) -> Plan {
    let mut plan = Plan::default();
    let mut agents: Vec<(&TerminalRec, Option<Harness>, Option<String>)> = Vec::new();
    for rec in records.iter().filter(|rec| resumable(rec, with_safe_mode)) {
        let decision = match gate {
            Gate::SafeMode => Decision::Stop(SAFE_MODE),
            Gate::Disabled => Decision::Stop(DISABLED),
            Gate::Resume => decide(rec, world),
        };
        match decision {
            Decision::Stop(reason) => plan.stops.push((rec.id.clone(), reason)),
            Decision::Respawn(Respawn::Typed { harness, cwd, .. }) => agents.push((rec, Some(harness), Some(cwd))),
            Decision::Respawn(respawn) if respawn.is_agent() => agents.push((rec, respawn.harness(), None)),
            Decision::Respawn(Respawn::Shell { .. }) if rec.typed_agent.is_some() => {
                plan.shells.push(rec.id.clone());
                plan.forget.push(rec.id.clone());
            }
            Decision::Respawn(_) => plan.shells.push(rec.id.clone()),
        }
    }
    agents.sort_by_key(|(rec, ..)| std::cmp::Reverse(rec.status.since_ms));
    let mut sessions: Vec<TypedKey> = Vec::new();
    let mut kept = Vec::new();
    for (rec, harness, cwd) in agents {
        match cwd.and_then(|cwd| typed_key(rec, cwd)) {
            Some(key) if sessions.contains(&key) => {
                plan.shells.push(rec.id.clone());
                plan.forget.push(rec.id.clone());
            }
            key => {
                sessions.extend(key);
                kept.push((rec, harness));
            }
        }
    }
    let agents = kept;
    let mut guessed: Vec<&str> = records
        .iter()
        .filter(|rec| active(rec))
        .filter_map(guess_scope)
        .collect();
    for (rec, harness) in agents {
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
