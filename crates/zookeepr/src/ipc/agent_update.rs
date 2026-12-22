//! The connection side of `agent.versions` and `agent.update` (User decisions 2026-12-22, PLAN §Agent versions and
//! updates): the installed harnesses of this environment, the terminals their agents run in, and one update after the
//! other. An update holds its harness's gate from before the running agents are read until the new version is, and
//! every start of an agent holds it until its terminal is listed ([`crate::agent::update::gate`]).

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::update::{
    AgentUpdated, AgentVersions, HarnessVersion, RunningIn, UpdateOutcome, UpdateParams, UpdateResult, VersionState,
    VersionsParams,
};

use super::server::Shared;
use crate::agent::harness::{ALL, Harness};
use crate::agent::update::sys::{self, Found, Place};
use crate::agent::update::{outcome, running, state, still_running, too_old};

/// The harnesses `keys` name, each once.
fn named(keys: &[String]) -> Result<Vec<Harness>, ErrorBody> {
    let mut out = Vec::new();
    for key in keys {
        let harness = Harness::from_key(key).ok_or_else(|| ErrorBody::bad_request(format!("unknown harness {key}")))?;
        if !out.contains(&harness) {
            out.push(harness);
        }
    }
    Ok(out)
}

/// What a harness runs with here, outside a terminal.
fn place(shared: &Shared) -> Place {
    let instance = crate::layout::resolve_current().ok().and_then(|layout| layout.home);
    Place::new(
        shared.terminals.tool_env(),
        PathBuf::from(&shared.info.env.home),
        instance,
    )
}

/// The installed ones of `harnesses`, looked at side by side, their publishers asked when an answer is due.
fn survey(shared: &Shared, harnesses: &[Harness], place: &Place) -> Vec<Found> {
    let roots = shared.hooks.roots();
    let found: Vec<Found> = thread::scope(|scope| {
        let looks: Vec<_> = harnesses
            .iter()
            .filter_map(|&harness| Some((harness, shared.agents.locate(harness)?)))
            .map(|(harness, located)| {
                let roots = roots.as_ref();
                scope.spawn(move || sys::look(harness, located, roots, place, &shared.updates.stop))
            })
            .collect();
        looks.into_iter().filter_map(|look| look.join().ok()).collect()
    });
    if shared.prefs_now().0.agents.check_updates {
        shared.updates.ask(&found, shared.clock.wall_ms());
    }
    found
}

/// The terminals an agent of `harness` runs in now.
fn in_terminals(shared: &Shared, harness: Harness) -> Vec<RunningIn> {
    let records = shared.terminals.records();
    let terminals = shared.terminals.list();
    running(harness, &terminals, &|id| {
        records
            .iter()
            .find(|rec| rec.id == *id)
            .and_then(|rec| rec.typed_agent.as_ref())
            .is_some_and(|typed| typed.harness == harness.key())
    })
}

/// `agent.versions`.
pub fn versions(shared: &Shared, params: &VersionsParams) -> Result<AgentVersions, ErrorBody> {
    let wanted = named(&params.harnesses)?;
    let wanted = if wanted.is_empty() { ALL.to_vec() } else { wanted };
    let found = survey(shared, &wanted, &place(shared));
    let rows = found.iter().map(|found| {
        let harness = found.harness;
        let latest = shared.updates.latest(found);
        HarnessVersion {
            harness: harness.key().to_owned(),
            name: harness.name().to_owned(),
            installed: found.version.as_ref().map(ToString::to_string),
            state: state(found.version.as_ref(), latest.as_ref().map(|(version, _)| version)),
            checked_ms: latest.as_ref().map(|(_, at)| *at),
            latest: latest.map(|(version, _)| version.to_string()),
            updatable: found.manual.is_none(),
            manual: found.manual.clone(),
            updating: shared.updates.gate.updating(harness),
            running: in_terminals(shared, harness),
            warning: too_old(harness, found.version.as_ref()),
        }
    });
    Ok(AgentVersions {
        harnesses: rows.collect(),
        check: shared.updates.online() && shared.prefs_now().0.agents.check_updates,
    })
}

/// `agent.update`: one after the other, since two updaters may use one package manager.
pub fn update(shared: &Shared, params: &UpdateParams) -> Result<AgentUpdated, ErrorBody> {
    let wanted = named(&params.harnesses)?;
    if wanted.is_empty() != params.all {
        return Err(ErrorBody::bad_request("name the harnesses to update, or ask for all"));
    }
    let wanted = if params.all { ALL.to_vec() } else { wanted };
    let place = place(shared);
    let found = survey(shared, &wanted, &place);
    let results = wanted
        .into_iter()
        .filter_map(|harness| match found.iter().find(|found| found.harness == harness) {
            Some(found) => Some(update_one(shared, found, &place, params.all)),
            None if params.all => None,
            None => Some(refused(
                row(harness),
                ErrorBody::new(
                    ErrorCode::HarnessNotFound,
                    format!("{} was not found on this environment's PATH", harness.program()),
                ),
            )),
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

/// Updates `found`. One known to be current is left alone when `all` were asked for; one asked for by name runs its
/// updater all the same, which may know of a version newer than the day's answer.
fn update_one(shared: &Shared, found: &Found, place: &Place, all: bool) -> UpdateResult {
    let harness = found.harness;
    let latest = shared.updates.latest(found).map(|(version, _)| version);
    let current = state(found.version.as_ref(), latest.as_ref()) == VersionState::Current;
    let row = UpdateResult {
        from: found.version.as_ref().map(ToString::to_string),
        ..row(harness)
    };
    if current && (all || found.manual.is_some()) {
        return UpdateResult {
            outcome: UpdateOutcome::Current,
            ..row
        };
    }
    let Some(updates) = found.updates.filter(|_| found.manual.is_none()) else {
        return UpdateResult {
            outcome: UpdateOutcome::Manual,
            manual: found.manual.clone(),
            ..row
        };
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
    let read = || {
        let located = shared.agents.locate(harness)?;
        sys::version_of(&located, place, &shared.updates.stop)
    };
    // Read again: it may have updated itself since the survey.
    let before = read();
    tracing::info!(harness = harness.key(), from = ?before, "updating a harness");
    let (end, log) = sys::run_updater(found, updates, place, &shared.updates.stop);
    shared.agents.updated(harness);
    let after = read();
    let minutes = sys::update_timeout().as_secs().div_ceil(60);
    let (outcome, error) = outcome(
        harness,
        end,
        (before.as_ref(), after.as_ref()),
        latest.as_ref(),
        minutes,
    );
    tracing::info!(harness = harness.key(), ?outcome, ?end, to = ?after, "harness update ended");
    let clean = error.is_none() && end == crate::agent::update::End::Exited(Some(0));
    UpdateResult {
        outcome,
        from: before.map(|version| version.to_string()),
        to: after.map(|version| version.to_string()),
        error,
        log: if clean { Vec::new() } else { log },
        ..row
    }
}

impl Shared {
    /// An app shows this environment: the publishers whose answer ran out are asked in the background, so the page has
    /// it when it opens. No timer: an environment nobody looks at asks nothing.
    pub(crate) fn agents_viewed(self: &Arc<Self>) {
        let visible = self.hub.app_view().is_some_and(|view| view.visible);
        if !visible || !self.updates.online() || !self.prefs_now().0.agents.check_updates {
            return;
        }
        if !self.updates.take_look(self.clock.wall_ms()) {
            return;
        }
        let shared = Arc::clone(self);
        let spawned = thread::Builder::new().name("zk-agent-check".to_owned()).spawn(move || {
            let found = survey(&shared, &ALL, &place(&shared));
            for warning in found.iter().filter_map(|f| too_old(f.harness, f.version.as_ref())) {
                tracing::warn!("{warning}");
            }
            shared.updates.looked(&found, shared.clock.wall_ms());
        });
        if let Err(err) = spawned {
            tracing::warn!(%err, "cannot check for newer agent versions");
        }
    }
}
