//! Versions and updates of the installed harnesses (User decisions 2026-12-22, PLAN §Agent versions and updates): what
//! is installed, what is published, and running a harness's own updater. This module decides; [`sys`] does the IO and
//! `ipc::agent_update` connects both to the terminals.

pub mod gate;
pub mod install;
pub mod rounds;
pub mod sessions;
pub mod store;
pub mod sys;
pub mod tail;
pub mod version;

use serde_json::Value;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::msg::TerminalInfo;
use zookeepr_proto::update::{RunningIn, UpdateOutcome, UpdateParams, VersionState};

use crate::agent::harness::{ALL, Harness, Published};
use version::Release;

/// The harnesses `keys` name, each once.
pub fn named(keys: &[String]) -> Result<Vec<Harness>, ErrorBody> {
    let mut out = Vec::new();
    for key in keys {
        let harness = Harness::from_key(key).ok_or_else(|| ErrorBody::bad_request(format!("unknown harness {key}")))?;
        if !out.contains(&harness) {
            out.push(harness);
        }
    }
    Ok(out)
}

/// The harnesses an update asks for: the named ones or, by its own word, `all`; a request for neither or both is
/// refused, so nothing is updated that nobody named.
pub fn wanted(params: &UpdateParams) -> Result<Vec<Harness>, ErrorBody> {
    let named = named(&params.harnesses)?;
    match (named.is_empty(), params.all) {
        (true, true) => Ok(ALL.to_vec()),
        (false, false) => Ok(named),
        _ => Err(ErrorBody::bad_request("name the harnesses to update, or ask for all")),
    }
}

/// What to do about one installed harness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing: it is current.
    Current,
    /// Say how the user updates it.
    Manual,
    /// Run its updater.
    Run,
}

/// The step for a harness in `state`, `managed` by something else than its updater. One known to be current is left
/// alone when `all` were asked for; one asked for by name runs its updater all the same, which may know of a version
/// newer than the day's answer.
pub fn step(state: VersionState, managed: bool, all: bool) -> Step {
    match (state == VersionState::Current, managed) {
        (true, true) => Step::Current,
        (true, false) if all => Step::Current,
        (false, true) => Step::Manual,
        (_, false) => Step::Run,
    }
}

/// How `installed` compares with the published `latest`.
pub fn state(installed: Option<&Release>, latest: Option<&Release>) -> VersionState {
    match (installed, latest) {
        (Some(installed), Some(latest)) if latest > installed => VersionState::Newer,
        (Some(_), Some(_)) => VersionState::Current,
        _ => VersionState::Unknown,
    }
}

/// The version in the publisher's answer `body`.
pub fn answer(published: &Published, body: &[u8]) -> Option<Release> {
    let text = std::str::from_utf8(body).ok()?;
    match published.field {
        None => version::find(text.lines().next()?),
        Some(field) => version::find(serde_json::from_str::<Value>(text).ok()?.get(field)?.as_str()?),
    }
}

/// The warning of an installed version that reports no status to zookeepr.
pub fn too_old(harness: Harness, installed: Option<&Release>) -> Option<String> {
    let installed = installed?;
    let needed = harness.min_version(installed.numbers()[0]);
    (installed.numbers() < [needed.0, needed.1, needed.2]).then(|| {
        format!(
            "{} {installed} is too old to report its status to zookeepr ({}.{}.{} or newer does)",
            harness.name(),
            needed.0,
            needed.1,
            needed.2
        )
    })
}

/// Whether the program in front of a terminal is `harness`'s own (`claude`, `codex.exe`).
fn in_front(harness: Harness, foreground: Option<&str>) -> bool {
    foreground.is_some_and(|name| {
        let name = name.to_ascii_lowercase();
        name.strip_suffix(".exe").unwrap_or(&name) == harness.program()
    })
}

/// The terminals an agent of `harness` runs in: agent terminals, and shells the user typed it into, known by the
/// status it reports, by its program's name, or by the session its hook reported (`reported`) while something is in
/// front of the shell. Each as `describe` tells it ([`sessions::session`]).
pub fn running(
    harness: Harness,
    terminals: &[TerminalInfo],
    reported: &dyn Fn(&TerminalId) -> bool,
    describe: &dyn Fn(&TerminalInfo) -> RunningIn,
) -> Vec<RunningIn> {
    terminals
        .iter()
        .filter(|info| info.running)
        .filter(|info| {
            info.harness.as_deref() == Some(harness.key())
                || in_front(harness, info.foreground.as_deref())
                || (info.foreground.is_some() && reported(&info.id))
        })
        .map(describe)
        .collect()
}

/// The refusal while an agent of `harness` runs in `terminals`.
pub fn still_running(harness: Harness, terminals: &[RunningIn]) -> ErrorBody {
    let ids: Vec<&str> = terminals.iter().map(|at| at.terminal.as_str()).collect();
    ErrorBody::new(
        ErrorCode::Busy,
        format!("{} runs in {}", harness.name(), ids.join(", ")),
    )
    .with_hint("quit them first, or update on the Agents page, which ends them and brings them back")
}

/// How an updater's run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Exited(Option<i32>),
    /// Not started, or its end could not be observed.
    Broken,
    TimedOut,
    /// The core shuts down.
    Stopped,
}

/// The result of an updater that ended with `end` after `minutes` at most, by the versions read `before` and `after`:
/// a changed version is an update, whatever the exit code says; the same one never is.
pub fn outcome(
    harness: Harness,
    end: End,
    (before, after): (Option<&Release>, Option<&Release>),
    latest: Option<&Release>,
    minutes: u64,
) -> (UpdateOutcome, Option<ErrorBody>) {
    let name = harness.name();
    let failed = |code, message: String| (UpdateOutcome::Failed, Some(ErrorBody::new(code, message)));
    if after.is_some() && after != before {
        return (UpdateOutcome::Updated, None);
    }
    let still = after.map_or_else(String::new, |version| format!("; {name} is still {version}"));
    match end {
        End::Exited(Some(0)) => match after {
            None => failed(
                ErrorCode::UpdateFailed,
                format!("the updater of {name} ended, but {name} no longer says its version"),
            ),
            Some(_) if state(after, latest) == VersionState::Newer => failed(
                ErrorCode::UpdateFailed,
                format!(
                    "the updater of {name} ended without a change{still}, and {} is published",
                    latest.map(ToString::to_string).unwrap_or_default()
                ),
            ),
            Some(_) => (UpdateOutcome::Current, None),
        },
        End::Exited(code) => {
            let code = code.map_or_else(|| "a signal".to_owned(), |code| format!("exit code {code}"));
            failed(
                ErrorCode::UpdateFailed,
                format!("the updater of {name} ended with {code}{still}"),
            )
        }
        End::Broken => failed(
            ErrorCode::SpawnFailed,
            format!("the updater of {name} could not be run{still}"),
        ),
        End::TimedOut => failed(
            ErrorCode::Timeout,
            format!("the updater of {name} did not end within {minutes} min and was stopped{still}"),
        ),
        End::Stopped => failed(
            ErrorCode::Unavailable,
            format!("the core shut down and stopped the updater of {name}{still}"),
        ),
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
