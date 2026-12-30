//! How the agent of a tab of its own starts again by its harness's resume ([`Respawn::Agent`](crate::resume::plan::Respawn)).

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::model::{TermKind, TerminalRec};
use zookeepr_proto::msg::Settings;

use super::restart::options_again;
use super::world::Real;
use super::{Shared, folders};
use crate::agent::harness::{Harness, Unrecorded};
use crate::agent::launch::Kind;
use crate::agent::sys::{Request, launch_settings};
use crate::resume::plan::{self, AgentSession};
use crate::resume::returns::there;
use crate::term::registry::Resumed;

/// The argv of `rec`'s agent of `harness` with its `session` in `cwd`; `rec` and `run` say what it is started as and with. In
/// place of a session nobody wrote to a fresh one starts, with the user's variables of now.
pub(super) fn launch(
    shared: &Shared,
    settings: &Settings,
    rec: &mut TerminalRec,
    run: &mut Resumed,
    (harness, session, cwd): (Harness, Option<&AgentSession>, &str),
) -> Result<Vec<String>, ErrorBody> {
    let on_disk = |rec: &TerminalRec, harness, cwd: &str, id: &str| folders::on_disk(shared, rec, harness, cwd, id);
    let there = session.and_then(|session| there(rec, harness, session, cwd, &Real::of(shared), &on_disk));
    let kind = if harness.unrecorded() == Unrecorded::Fresh && session.is_none() {
        Kind::New { prompt: None }
    } else {
        plan::agent_start(harness, session, there)
    };
    let fresh = matches!(kind, Kind::New { .. });
    run.folders = match session {
        _ if fresh => None,
        Some(session) => Some(folders::of(shared, rec, harness, cwd, (session.id(), session.file()))),
        // The latest one of its folder.
        None => rec.folders.clone(),
    };
    let own = match &run.folders {
        Some(folders) => folders.clone(),
        None => shared.terminals.folders(rec.worktree.as_str(), settings),
    };
    let roots = shared.setup.terminal_roots(&own, cwd);
    let injected = launch_settings(harness, &settings.usage.claude, roots.as_ref(), Some(cwd));
    let flags = options_again(harness, &rec.argv, cwd, fresh).map_err(ErrorBody::bad_request)?;
    let launch = shared.agents.plan(&Request {
        harness,
        kind,
        codex_no_daemon: settings.agents.codex_no_daemon,
        settings: injected.as_deref(),
        extra: &flags,
    })?;
    if fresh || !matches!(session, Some(AgentSession::Shown { .. })) {
        rec.typed_agent = None;
    }
    if session.is_none() && harness.unrecorded() == Unrecorded::Latest {
        rec.session_ambiguous = true;
    }
    if fresh {
        rec.session_ambiguous = false;
        tracing::info!(terminal = %rec.id, harness = harness.key(), "no resumable session; the agent starts a fresh session");
        rec.kind = TermKind::Agent {
            harness: harness.key().to_owned(),
            // Codex names its new one itself.
            session_id: launch.session_id.clone().unwrap_or_default(),
        };
    }
    Ok(launch.argv)
}
