//! The connection side of `agent.spawn` (M3.A4–A6): where it starts, the prompt text, the launch plan
//! ([`crate::agent::sys::Agents::plan`]) and the agent terminal. A plan that fails (missing harness, a prompt the
//! command line cannot carry) creates no terminal.

use zookeepr_proto::agent::{AgentSpawn, AgentSpawned};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::model::{Creator, TermKind};
use zookeepr_proto::msg::TerminalNew;

use super::server::Shared;
use super::term_ops;
use crate::agent::harness::Harness;
use crate::agent::launch::Kind;
use crate::agent::sys::Request;
use crate::core::app;

/// The prompt text: `prompt`, or the UTF-8 contents of `prompt_file`.
fn prompt(params: &AgentSpawn) -> Result<Option<String>, ErrorBody> {
    match (&params.prompt, &params.prompt_file) {
        (Some(_), Some(_)) => Err(ErrorBody::bad_request("give --prompt or --prompt-file, not both")),
        (Some(text), None) => Ok(Some(text.clone())),
        (None, Some(file)) => match std::fs::read(file) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| ErrorBody::new(ErrorCode::PromptUnencodable, format!("{file} is not UTF-8 text"))),
            Err(err) => Err(ErrorBody::bad_request(format!("cannot read {file}: {err}"))),
        },
        (None, None) => Ok(None),
    }
}

/// The root of project `reference`.
fn project_root(shared: &Shared, reference: &str) -> Result<String, ErrorBody> {
    let guard = shared.projects.lock();
    let model = guard
        .as_ref()
        .ok_or_else(|| ErrorBody::new(ErrorCode::Internal, "this server has no workspace model"))?;
    let workspace = model.workspace();
    let at = workspace.resolve(reference)?;
    Ok(workspace.projects[at].root.as_str().to_owned())
}

/// `agent.spawn` for connection `by`, whose `hello` caller is `caller`.
pub fn spawn(shared: &Shared, params: AgentSpawn, by: Creator, caller: &Caller) -> Result<AgentSpawned, ErrorBody> {
    let harness = Harness::from_key(&params.harness)
        .ok_or_else(|| ErrorBody::bad_request(format!("unknown harness {}", params.harness)))?;
    let text = prompt(&params)?;
    let cwd = match &params.project {
        Some(project) => Some(project_root(shared, project)?),
        None => params.cwd.clone(),
    };
    let new = TerminalNew {
        cwd,
        title: params.title.clone(),
        focus: params.focus,
        ..TerminalNew::default()
    };
    let mut new = term_ops::placed(shared, new, params.worktree.as_deref(), caller)?;
    let (settings, display) = shared.prefs_now();
    let plan = shared.agents.plan(&Request {
        harness,
        kind: Kind::New {
            prompt: text.as_deref(),
        },
        codex_no_daemon: settings.agents.codex_no_daemon,
        settings: None,
        extra: &params.extra,
    })?;
    new.argv = plan.argv;
    let kind = TermKind::Agent {
        harness: harness.key().to_owned(),
        session_id: plan.session_id.clone().unwrap_or_default(),
    };
    let terminal = shared
        .terminals
        .create_agent(new, kind, by, &settings, display.as_ref())?;
    let focused = params.focus
        && shared.hub.to_app(&app::focus_requested(
            &shared.info.env.id,
            None,
            None,
            Some(terminal.id.clone()),
        ));
    Ok(AgentSpawned {
        persistence: terminal.persistence,
        terminal,
        session_id: plan.session_id,
        prompt: plan.prompt,
        focused,
    })
}
