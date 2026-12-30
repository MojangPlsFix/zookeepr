//! The connection side of `agent.versions` and `agent.update` (User decisions 2026-12-22, PLAN §Agent versions and
//! updates): the installed harnesses of this environment, the terminals their agents run in, and one update after the
//! other. An update holds its harness's gate from before the running agents are read until the new version is, and
//! every start of an agent holds it until its terminal is listed ([`crate::agent::update::gate`]).

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::update::{
    AgentUpdated, AgentVersions, HarnessVersion, RunningIn, UpdateOutcome, UpdateParams, UpdateResult, VersionState,
    VersionsParams,
};

use super::resumer::{refusal, returning};
use super::server::Shared;
use crate::agent::harness::{Harness, Updates, supported};
use crate::agent::update::gate::Updating;
use crate::agent::update::sessions::session;
use crate::agent::update::sys::{self, Found, Place};
use crate::agent::update::version::Release;
use crate::agent::update::{Step, named, outcome, running, state, step, still_running, too_old, wanted};

/// What a harness runs with here, outside a terminal.
fn place(shared: &Shared) -> Place {
    let instance = crate::layout::resolve_current().ok().and_then(|layout| layout.home);
    Place::new(
        shared.terminals.tool_env(),
        PathBuf::from(&shared.info.env.home),
        instance,
    )
}

/// Whether this core compares with what is published: `[agents] check_updates`.
fn checks(shared: &Shared) -> bool {
    shared.prefs_now().0.agents.check_updates
}

/// The newest version published for `found`, and when it was read; with the check off an earlier answer does not count.
fn latest(shared: &Shared, found: &Found) -> Option<(Release, u64)> {
    checks(shared).then(|| shared.updates.latest(found)).flatten()
}

/// The installed ones of `harnesses`, looked at side by side, their publishers asked when an answer is due.
fn survey(shared: &Shared, harnesses: &[Harness], place: &Place) -> Vec<Found> {
    let roots = shared.setup.login_roots();
    let found: Vec<Found> = thread::scope(|scope| {
        let looks: Vec<_> = harnesses
            .iter()
            .map(|&harness| {
                let roots = roots.as_ref();
                scope.spawn(move || {
                    let locate = || shared.agents.locate(harness);
                    shared.updates.look(harness, locate, roots, place)
                })
            })
            .collect();
        looks.into_iter().filter_map(|look| look.join().ok()?).collect()
    });
    if checks(shared) {
        shared.updates.ask(&found, shared.clock.wall_ms());
    }
    found
}

/// The terminals an agent of `harness` runs in now.
pub(super) fn in_terminals(shared: &Shared, harness: Harness) -> Vec<RunningIn> {
    let records = shared.terminals.records();
    let terminals = shared.terminals.list();
    let record = |id: &TerminalId| records.iter().find(|rec| rec.id == *id);
    let reported = |id: &TerminalId| {
        let typed = record(id).and_then(|rec| rec.typed_agent.as_ref());
        typed.is_some_and(|typed| typed.harness == harness.key())
    };
    let live: Vec<_> = terminals.iter().filter(|info| info.running).collect();
    let live: Vec<_> = live.iter().filter_map(|info| record(&info.id).cloned()).collect();
    let returning = returning(shared, &live);
    running(harness, &terminals, &reported, &|info| {
        let mut back = returning.iter();
        let back = back.find(|(id, of, _)| *id == info.id && *of == harness);
        let limited = || record(&info.id).is_some_and(|rec| refusal(shared, rec).is_some());
        session(info, back.map(|(.., back)| *back), back.is_none() && limited())
    })
}

/// The installed and the published version of `harness` when an updater of ours can install a newer one. Its version is
/// read; nobody is asked for the published one.
pub(super) fn outdated(shared: &Shared, harness: Harness) -> Option<(String, String)> {
    let roots = shared.setup.login_roots();
    let locate = || shared.agents.locate(harness);
    let found = shared.updates.look(harness, locate, roots.as_ref(), &place(shared))?;
    let (latest, _) = latest(shared, &found)?;
    let newer = !found.updating && state(found.version.as_ref(), Some(&latest)) == VersionState::Newer;
    let from = found.version.filter(|_| newer && found.manual.is_none())?;
    Some((from.to_string(), latest.to_string()))
}

/// A harness whose updater can run now. No agent of it starts until this is gone.
pub(super) struct Ready<'a> {
    found: Found,
    updates: &'a Updates,
    latest: Option<Release>,
    place: Place,
    _updating: Updating,
}

/// Takes the update of `harness`; `None` when it is known to be current.
pub(super) fn ready(shared: &Shared, harness: Harness) -> Result<Option<Ready<'static>>, ErrorBody> {
    let place = place(shared);
    let found = survey(shared, &[harness], &place).pop();
    let Some(found) = found else {
        return Err(missing(shared, harness));
    };
    let latest = latest(shared, &found).map(|(version, _)| version);
    let known = state(found.version.as_ref(), latest.as_ref());
    match (step(known, found.manual.is_some(), true), found.updates) {
        (Step::Run, Some(_)) if !shared.updates.records() => {
            Err(ErrorBody::new(ErrorCode::UpdateFailed, sys::NO_RECORD))
        }
        (Step::Run, Some(updates)) => Ok(Some(Ready {
            _updating: shared.updates.gate.update(harness)?,
            found,
            updates,
            latest,
            place,
        })),
        (Step::Current, _) => Ok(None),
        (Step::Manual | Step::Run, _) => {
            let reason = found.manual.map(|manual| manual.reason).unwrap_or_default();
            Err(ErrorBody::new(ErrorCode::UpdateFailed, reason))
        }
    }
}

impl Ready<'_> {
    pub(super) fn harness(&self) -> Harness {
        self.found.harness
    }

    /// Runs the updater and reads the version again.
    pub(super) fn run(self, shared: &Shared) -> UpdateResult {
        replace(shared, &self.found, self.updates, &self.place, self.latest.as_ref())
    }
}

/// Why nothing was read of `harness`: its updater may still run from before this core, or it is not there.
fn missing(shared: &Shared, harness: Harness) -> ErrorBody {
    if let Err(err) = shared.updates.gate.check(harness) {
        return err;
    }
    ErrorBody::new(
        ErrorCode::HarnessNotFound,
        format!("{} was not found on this environment's PATH", harness.program()),
    )
}

/// `agent.versions`.
pub fn versions(shared: &Shared, params: &VersionsParams) -> Result<AgentVersions, ErrorBody> {
    let wanted = named(&params.harnesses)?;
    let wanted = if wanted.is_empty() {
        supported().collect()
    } else {
        wanted
    };
    let found = survey(shared, &wanted, &place(shared));
    let rows = found.iter().map(|found| {
        let harness = found.harness;
        let latest = latest(shared, found);
        HarnessVersion {
            harness: harness.key().to_owned(),
            name: harness.name().to_owned(),
            installed: found.version.as_ref().map(ToString::to_string),
            state: state(found.version.as_ref(), latest.as_ref().map(|(version, _)| version)),
            checked_ms: latest.as_ref().map(|(_, at)| *at),
            latest: latest.map(|(version, _)| version.to_string()),
            updatable: found.manual.is_none(),
            manual: found.manual.clone(),
            updating: found.updating || shared.updates.gate.updating(harness),
            running: in_terminals(shared, harness),
            warning: too_old(harness, found.version.as_ref()),
        }
    });
    // One whose updater runs since before this core was never read here.
    let unread = wanted.iter().filter(|harness| {
        shared.updates.gate.updating(**harness) && !found.iter().any(|found| found.harness == **harness)
    });
    let unread = unread.map(|harness| HarnessVersion {
        harness: harness.key().to_owned(),
        name: harness.name().to_owned(),
        updating: true,
        ..HarnessVersion::default()
    });
    Ok(AgentVersions {
        harnesses: rows.chain(unread).collect(),
        check: shared.updates.online() && checks(shared),
    })
}

/// `agent.update`: one after the other, since two updaters may use one package manager.
pub fn update(shared: &Shared, params: &UpdateParams) -> Result<AgentUpdated, ErrorBody> {
    let wanted = wanted(params)?;
    let place = place(shared);
    let found = survey(shared, &wanted, &place);
    let results = wanted
        .into_iter()
        .filter_map(|harness| match found.iter().find(|found| found.harness == harness) {
            Some(found) => Some(update_one(shared, found, &place, params.all)),
            None if params.all => None,
            None => Some(refused(row(harness), missing(shared, harness))),
        })
        .collect();
    Ok(AgentUpdated { results })
}

fn row(harness: Harness) -> UpdateResult {
    UpdateResult {
        harness: harness.key().to_owned(),
        name: harness.name().to_owned(),
        ..UpdateResult::default()
    }
}

fn refused(row: UpdateResult, error: ErrorBody) -> UpdateResult {
    UpdateResult {
        outcome: UpdateOutcome::Refused,
        error: Some(error),
        ..row
    }
}

/// Updates `found` as far as [`step`] says.
fn update_one(shared: &Shared, found: &Found, place: &Place, all: bool) -> UpdateResult {
    let harness = found.harness;
    let latest = latest(shared, found).map(|(version, _)| version);
    let row = UpdateResult {
        from: found.version.as_ref().map(ToString::to_string),
        ..row(harness)
    };
    let known = state(found.version.as_ref(), latest.as_ref());
    // Without an updater there is always a `manual`.
    let updates = match (step(known, found.manual.is_some(), all), found.updates) {
        (Step::Run, Some(_)) if !shared.updates.records() => {
            return refused(row, ErrorBody::new(ErrorCode::UpdateFailed, sys::NO_RECORD));
        }
        (Step::Run, Some(updates)) => updates,
        (Step::Current, _) => {
            return UpdateResult {
                outcome: UpdateOutcome::Current,
                ..row
            };
        }
        (Step::Manual | Step::Run, _) => {
            return UpdateResult {
                outcome: UpdateOutcome::Manual,
                manual: found.manual.clone(),
                ..row
            };
        }
    };
    let _updating = match shared.updates.gate.update(harness) {
        Ok(updating) => updating,
        Err(err) => return refused(row, err),
    };
    let terminals = in_terminals(shared, harness);
    if !terminals.is_empty() {
        let error = still_running(harness, &terminals);
        return UpdateResult {
            running: terminals,
            ..refused(row, error)
        };
    }
    replace(shared, found, updates, place, latest.as_ref())
}

/// Runs the updater of `found`, whose update the caller holds, and reads the version again.
fn replace(shared: &Shared, found: &Found, updates: &Updates, place: &Place, latest: Option<&Release>) -> UpdateResult {
    let harness = found.harness;
    let read = || {
        let located = shared.agents.locate(harness)?;
        sys::version_of(&located, place, &shared.updates.stop)
    };
    // Read again: it may have updated itself since the survey.
    let before = read();
    tracing::info!(harness = harness.key(), from = ?before, "updating a harness");
    let (end, log) = shared.updates.run(found, updates, place, shared.clock.wall_ms());
    shared.agents.updated(harness);
    let after = read();
    shared.updates.note_installed(found, after.as_ref());
    let minutes = sys::update_timeout().as_secs().div_ceil(60);
    let (outcome, error) = outcome(harness, end, (before.as_ref(), after.as_ref()), latest, minutes);
    tracing::info!(harness = harness.key(), ?outcome, ?end, to = ?after, "harness update ended");
    let clean = error.is_none() && end == crate::agent::update::End::Exited(Some(0));
    UpdateResult {
        outcome,
        from: before.map(|version| version.to_string()),
        to: after.map(|version| version.to_string()),
        error,
        log: if clean { Vec::new() } else { log },
        ..row(harness)
    }
}

impl Shared {
    /// An app shows this environment: the publishers whose answer ran out are asked in the background, so the page has
    /// it when it opens. No timer: an environment nobody looks at asks nothing.
    pub(crate) fn agents_viewed(self: &Arc<Self>) {
        let visible = self.hub.any_view(|view| view.visible);
        if !visible || !self.updates.online() || !checks(self) {
            return;
        }
        if !self.updates.take_look(self.clock.wall_ms()) {
            return;
        }
        let shared = Arc::clone(self);
        let spawned = thread::Builder::new().name("zk-agent-check".to_owned()).spawn(move || {
            let every: Vec<Harness> = supported().collect();
            let found = survey(&shared, &every, &place(&shared));
            for found in &found {
                if let Some(warning) = too_old(found.harness, found.version.as_ref()) {
                    tracing::warn!("{warning}: zookeepr agent update {}", found.harness.key());
                }
            }
            shared.updates.looked(&found, shared.clock.wall_ms());
        });
        if let Err(err) = spawned {
            tracing::warn!(%err, "cannot check for newer agent versions");
        }
    }
}
