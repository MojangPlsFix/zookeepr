//! The connection side of `agent.spawn` (M3.A4–A6): where it starts, the prompt text, the launch plan
//! ([`crate::agent::sys::Agents::plan`]) and the agent terminal. A plan that fails (missing harness, a prompt the
//! command line cannot carry) creates no terminal. `worktree create --agent` (M3.A12) plans before it touches git
//! and starts the agent in the worktree after.

use crate::ipc::hub::{ClientId, Focused};
use std::fs::File;
use std::io::{self, Read};
use zookeepr_proto::msg::Activate;

use zookeepr_proto::agent::{AgentSpawn, AgentSpawned};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::model::{Creator, TermKind};
use zookeepr_proto::msg::{TerminalInfo, TerminalNew};

use super::server::Shared;
use super::term_ops;
use crate::agent::harness::Harness;
use crate::agent::launch::{Kind, Plan};
use crate::agent::prompt::{self, PromptError, UNIX_ARG_LIMIT};
use crate::agent::sys::{Request, launch_settings};
use crate::core::app;

/// The prompt text: `prompt`, or the UTF-8 contents of `prompt_file`.
fn prompt(params: &AgentSpawn) -> Result<Option<String>, ErrorBody> {
    match (&params.prompt, &params.prompt_file) {
        (Some(_), Some(_)) => Err(ErrorBody::bad_request("give --prompt or --prompt-file, not both")),
        (Some(text), None) => Ok(Some(text.clone())),
        (None, Some(file)) => prompt_file(file).map(Some),
        (None, None) => Ok(None),
    }
}

/// The text of the prompt file `file`: a regular file (a FIFO or a device could hold this worker forever), of
/// which no more than the longest prompt is read.
fn prompt_file(file: &str) -> Result<String, ErrorBody> {
    let cannot = |err: io::Error| ErrorBody::bad_request(format!("cannot read {file}: {err}"));
    let not_regular = || ErrorBody::bad_request(format!("{file} is not a regular file"));
    if !std::fs::metadata(file).map_err(cannot)?.is_file() {
        return Err(not_regular());
    }
    let opened = File::open(file).map_err(cannot)?;
    if !opened.metadata().map_err(cannot)?.is_file() {
        return Err(not_regular());
    }
    let mut bytes = Vec::new();
    opened
        .take(UNIX_ARG_LIMIT as u64)
        .read_to_end(&mut bytes)
        .map_err(cannot)?;
    prompt::file_text(bytes).map_err(|err| match err {
        PromptError::Unencodable => ErrorBody::new(ErrorCode::PromptUnencodable, format!("{file} is not UTF-8 text")),
        err => err.into(),
    })
}

/// The root of project `reference`.
fn project_root(shared: &Shared, reference: &str) -> Result<String, ErrorBody> {
    let guard = shared.projects.lock();
    let model = guard.as_ref().ok_or_else(|| shared.no_model())?;
    let workspace = model.workspace();
    let at = workspace.resolve(reference)?;
    Ok(workspace.projects[at].root.as_str().to_owned())
}

/// The new-session launch of harness `key` with `prompt` and the user's `extra` arguments; a missing harness or a
/// prompt the command line cannot carry fails here, before anything is created, and so does one being updated (`busy`:
/// an update may take minutes, longer than a caller waits, and its agent would start when nobody expects it).
pub fn plan(
    shared: &Shared,
    key: &str,
    prompt: Option<&str>,
    extra: &[String],
    cwd: Option<&str>,
) -> Result<(Harness, Plan), ErrorBody> {
    let harness = Harness::from_key(key).ok_or_else(|| ErrorBody::bad_request(format!("unknown harness {key}")))?;
    shared.updates.gate.check(harness)?;
    let settings = shared.prefs_now().0;
    let injected = launch_settings(harness, &settings.usage.claude, cwd);
    let plan = shared.agents.plan(&Request {
        harness,
        kind: Kind::New { prompt },
        codex_no_daemon: settings.agents.codex_no_daemon,
        settings: injected.as_deref(),
        extra,
    })?;
    Ok((harness, plan))
}

/// Starts `plan` of `harness` as the agent terminal `new` places, recorded as created by `by`.
pub fn start(
    shared: &Shared,
    harness: Harness,
    plan: &Plan,
    mut new: TerminalNew,
    quiet: bool,
    by: Creator,
) -> Result<TerminalInfo, ErrorBody> {
    let _starting = shared.updates.gate.start(harness)?;
    let (settings, display) = shared.prefs_now();
    new.argv.clone_from(&plan.argv);
    let kind = TermKind::Agent {
        harness: harness.key().to_owned(),
        session_id: plan.session_id.clone().unwrap_or_default(),
    };
    shared
        .terminals
        .create_agent(new, kind, quiet, by, &settings, display.as_ref())
}

/// `agent.spawn` of connection `from` for `by`, whose `hello` caller is `caller`.
pub(crate) fn spawn(
    shared: &Shared,
    params: AgentSpawn,
    from: ClientId,
    by: Creator,
    caller: &Caller,
) -> Result<AgentSpawned, ErrorBody> {
    if Harness::from_key(&params.harness).is_none() {
        return Err(ErrorBody::bad_request(format!("unknown harness {}", params.harness)));
    }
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
    let new = term_ops::placed(shared, new, params.worktree.as_deref(), caller)?;
    let (harness, plan) = plan(
        shared,
        &params.harness,
        text.as_deref(),
        &params.extra,
        new.cwd.as_deref(),
    )?;
    let terminal = start(shared, harness, &plan, new, params.quiet, by)?;
    let focused = if params.focus {
        let target = Activate {
            terminal: Some(terminal.id.clone()),
            ..Activate::default()
        };
        shared.hub.focus(from, &shared.info.env.id, target)
    } else {
        Focused::default()
    };
    Ok(AgentSpawned {
        persistence: terminal.persistence,
        terminal,
        harness: harness.key().to_owned(),
        session_id: plan.session_id,
        prompt: plan.prompt,
        focused: focused.focused,
        focus: focused.outcome,
    })
}
