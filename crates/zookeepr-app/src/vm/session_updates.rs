//! The harnesses a core updates together with their sessions (User decisions 2026-12-22, "Update before the restore"), as
//! its `core` event tells them: the question about the ones whose sessions wait for an answer, what the Agents page says
//! of the ones with open sessions, and the notice about one that failed. The core decides and performs all of it.

use zookeepr_proto::update::{RunningIn, SessionPhase, SessionUpdate, SessionUpdateOf};

use crate::vm::close::{Action, Alternate, Dialog};
use crate::vm::conn_state::RESTART_CORE;
use crate::vm::harness_versions::titles;
use crate::vm::rail::EnvState;
use crate::vm::remove::sentence;
use crate::vm::trust::is_server;

/// `copy.update_first_title`, `copy.update_first_body` and `copy.update_first_answers`.
pub const TITLE: &str = "Update agents before they resume?";
pub const BODY: &str = "A newer version is there. Their sessions wait for your answer; everything else is back.";
pub const UPDATE: &str = "Update and resume";
pub const RESUME: &str = "Resume without updating";

/// `motion.update_first_wait_ms`: the question waits this long for an environment that is starting, so that one question
/// names them all.
pub const WAIT_MS: u64 = 8_000;

/// How many failed updates wait to be told, the latest ones.
const UNTOLD_MAX: usize = 32;

/// One environment's word.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionUpdates {
    updates: Vec<SessionUpdate>,
    /// Failed ones the user was not told of yet.
    untold: Vec<SessionUpdate>,
    /// The rounds the user answered for, until the core has taken the answer.
    answered: Vec<u64>,
}

impl SessionUpdates {
    /// The core tells `updates` now. `None`: that is no news. Else the ones that are over: failed, or gone after their
    /// updater ran.
    pub fn told(&mut self, updates: &[SessionUpdate]) -> Option<Vec<SessionUpdate>> {
        if self.updates == updates {
            return None;
        }
        let before = std::mem::replace(&mut self.updates, updates.to_vec());
        let failed = |one: &&SessionUpdate| one.phase == SessionPhase::Failed && !before.contains(one);
        let failed: Vec<SessionUpdate> = updates.iter().filter(failed).cloned().collect();
        self.untold.extend(failed.iter().cloned());
        // Told with the next window; a core has a handful of harnesses.
        let over = self.untold.len().saturating_sub(UNTOLD_MAX);
        self.untold.drain(..over);
        let gone = |one: &SessionUpdate| {
            one.phase == SessionPhase::Updating && !updates.iter().any(|now| now.harness == one.harness)
        };
        let updated = before.into_iter().filter(gone);
        self.answered
            .retain(|round| updates.iter().any(|one| one.round == *round));
        Some(updated.chain(failed).collect())
    }

    /// The link is gone: the core tells everything again on the next one.
    pub fn lost(&mut self) {
        *self = SessionUpdates::default();
    }

    fn of(&self, harness: &str) -> Option<&SessionUpdate> {
        self.updates.iter().find(|one| one.harness == harness)
    }

    /// Whether sessions of `harness` have ended and its updater runs.
    pub fn updates(&self, harness: &str) -> bool {
        self.of(harness).is_some_and(|one| one.phase == SessionPhase::Updating)
    }

    /// Whether it is asked about, waited for or being updated.
    pub fn holds(&self, harness: &str) -> bool {
        self.of(harness).is_some_and(|one| one.phase != SessionPhase::Failed)
    }

    /// The agents an update of `harness` waits for, while it waits.
    pub fn waits(&self, harness: &str) -> Option<&[RunningIn]> {
        let one = self.of(harness).filter(|one| one.phase == SessionPhase::Waiting)?;
        Some(&one.waiting_for)
    }

    /// The user's answer for `rounds` is on its way: they are not asked about again.
    pub fn answered(&mut self, rounds: &[SessionUpdateOf]) {
        self.answered.extend(rounds.iter().map(|of| of.round));
    }

    /// The round of `harness` that runs or failed.
    pub fn round(&self, harness: &str) -> Option<SessionUpdateOf> {
        self.of(harness).map(named)
    }

    /// Whether a version is still being read whose sessions may be asked about.
    fn checks(&self) -> bool {
        self.updates.iter().any(|one| one.phase == SessionPhase::Checking)
    }

    fn asking(&self) -> impl Iterator<Item = &SessionUpdate> {
        let asks = |one: &&SessionUpdate| one.phase == SessionPhase::Asking && !self.answered.contains(&one.round);
        self.updates.iter().filter(asks)
    }

    /// Whether sessions wait for the user's answer.
    pub fn asks(&self) -> bool {
        self.asking().next().is_some()
    }

    /// How many sessions wait for the user's answer.
    pub fn unanswered(&self) -> usize {
        self.asking().map(|one| one.sessions as usize).sum()
    }

    /// The failed ones the user is to be told of, once.
    pub fn take_failed(&mut self) -> Vec<SessionUpdate> {
        std::mem::take(&mut self.untold)
    }
}

/// `copy.skills_sessions_end`: what Update does with the open sessions `at`.
pub fn ends(at: &[RunningIn]) -> String {
    let mut text = match at.len() {
        1 => "1 open session ends and comes back in its tab.".to_owned(),
        count => format!("{count} open sessions end and come back in their tabs."),
    };
    text.push_str(" Unsent text and earlier output are lost.");
    // One that works by now has got its first message.
    let empty: Vec<&RunningIn> = at.iter().filter(|at| at.empty && !at.busy).collect();
    if !empty.is_empty() {
        let starts = if empty.len() == 1 { "starts" } else { "start" };
        text.push_str(&format!(" {} {starts} empty.", titles(empty.into_iter())));
    }
    if at.iter().any(|at| at.in_shell) {
        text.push_str(" Anything else in the tab ends too.");
    }
    let busy: Vec<&RunningIn> = at.iter().filter(|at| at.busy).collect();
    if !busy.is_empty() {
        let is = is(busy.len());
        text.push_str(&format!(" Waits while {} {is} busy.", titles(busy.into_iter())));
    }
    text
}

fn is(count: usize) -> &'static str {
    if count == 1 { "is" } else { "are" }
}

/// `copy.skills_waits_for`: whom an update waits for.
pub fn waits_for(at: &[RunningIn]) -> String {
    if at.is_empty() {
        return "Starts in a moment.".to_owned();
    }
    let is = is(at.len());
    format!("Starts once {} {is} done. Waits 10 minutes at most.", titles(at.iter()))
}

/// `copy.skills_sessions_stuck` and `copy.skills_sessions_limited`: the tabs among `at` that keep an update from ending the
/// others, why, and what helps.
pub fn stands_in_the_way(at: &[RunningIn]) -> String {
    let stuck = at.iter().filter(|at| !at.comes_back());
    let (limited, without): (Vec<&RunningIn>, Vec<&RunningIn>) = stuck.partition(|at| at.limited);
    let mut why = Vec::new();
    if !without.is_empty() {
        let (has, it) = match without.len() {
            1 => ("has", "it"),
            _ => ("have", "them"),
        };
        let names = titles(without.into_iter());
        why.push(format!(
            "{names} {has} no session to come back to. Send {it} a message or close {it}, then update."
        ));
    }
    if !limited.is_empty() {
        let (keeps, was, it) = match limited.len() {
            1 => ("keeps running as it is", "it was", "it"),
            _ => ("keep running as they are", "they were", "them"),
        };
        let names = titles(limited.into_iter());
        why.push(format!(
            "{names} {keeps}: the limits {was} started with cannot be set again. Close {it}, then update."
        ));
    }
    why.join(" ")
}

/// `copy.skills_runs_in_restart` or `copy.skills_runs_in`: where the harness runs under a core that cannot say what would
/// come back, and what helps; `restart`: a newer core is on offer.
pub fn runs_in(at: &[RunningIn], restart: bool) -> String {
    let (names, it) = (titles(at.iter()), if at.len() == 1 { "it" } else { "them" });
    if restart {
        format!("Runs in {names}. Click {RESTART_CORE} above the terminal, then update here with {it} open.")
    } else {
        format!("Runs in {names}. Quit {it} there to update.")
    }
}

/// `copy.skills_sessions_updating`: beside an update whose sessions have ended.
pub const COME_BACK: &str = "Its sessions come back when this ends. The updater is stopped after 10 minutes.";

/// One environment of the rail.
#[derive(Clone, Copy, Debug)]
pub struct Env<'a> {
    pub id: &'a str,
    /// As a sentence names it.
    pub name: &'a str,
    pub state: EnvState,
    pub sessions: &'a SessionUpdates,
}

/// The rounds an answer covers, by environment: those the question named.
pub type Named = Vec<(String, Vec<SessionUpdateOf>)>;

/// `one` as the user's word names it.
pub fn named(one: &SessionUpdate) -> SessionUpdateOf {
    SessionUpdateOf {
        harness: one.harness.clone(),
        round: one.round,
    }
}

/// The question about every connected environment's waiting sessions; `None` while none waits.
pub fn question(envs: &[Env<'_>]) -> Option<Dialog> {
    let many = envs.len() > 1;
    let mut lines = vec![BODY.to_owned()];
    let mut rounds = Named::new();
    for env in envs.iter().filter(|env| env.state == EnvState::Connected) {
        let asking: Vec<&SessionUpdate> = env.sessions.asking().collect();
        if asking.is_empty() {
            continue;
        }
        lines.extend(asking.iter().map(|one| line(one, many.then_some(env.name))));
        rounds.push((env.id.to_owned(), asking.into_iter().map(named).collect()));
    }
    if rounds.is_empty() {
        return None;
    }
    let answer = |update| Action::UpdateFirst {
        update,
        named: rounds.clone(),
    };
    Some(Dialog {
        title: TITLE.to_owned(),
        body: lines.join("\n"),
        confirm: UPDATE.to_owned(),
        action: answer(true),
        alternate: None,
        decline: Some(Box::new(Alternate {
            label: RESUME.to_owned(),
            action: answer(false),
        })),
        option: None,
    })
}

/// `Claude Code in Ubuntu: 2.1.356 → 2.1.360, 3 sessions`.
fn line(one: &SessionUpdate, env: Option<&str>) -> String {
    let place = env.map(|env| format!(" in {env}")).unwrap_or_default();
    let versions = match (&one.from, &one.to) {
        (Some(from), Some(to)) => format!("{from} → {to}, "),
        _ => String::new(),
    };
    let sessions = if one.sessions == 1 { "session" } else { "sessions" };
    format!("{}{place}: {versions}{} {sessions}", one.name, one.sessions)
}

/// Whether the question waits for a version one of `envs` still reads, so that one question names them all: a core tells
/// each within the 10 s its `--version` has. A server is not waited for.
pub fn checking(envs: &[Env<'_>]) -> bool {
    let mut served = envs
        .iter()
        .filter(|env| env.state == EnvState::Connected && !is_server(env.id));
    served.any(|env| env.sessions.checks())
}

/// When the question, due since `since`, may be asked at `now`: `None` now, else at the time given. An environment that
/// is starting may have something to ask too; a server that is being connected is asked about when it comes.
pub fn asked_at(envs: &[Env<'_>], since: u64, now: u64) -> Option<u64> {
    let starting = envs
        .iter()
        .any(|env| env.state == EnvState::Starting && !is_server(env.id));
    Some(since.saturating_add(WAIT_MS)).filter(|&at| starting && now < at)
}

/// `copy.update_first_failed`: what the notice says of `one` that failed, in `env` when there are several.
pub fn failed(one: &SessionUpdate, env: Option<&str>) -> String {
    let place = env.map(|env| format!(" in {env}")).unwrap_or_default();
    let why = one
        .error
        .as_ref()
        .map(|error| sentence(&error.message))
        .unwrap_or_default();
    format!("{}{place} was not updated: {why}", one.name)
}

#[cfg(test)]
#[path = "session_updates_tests.rs"]
mod tests;
