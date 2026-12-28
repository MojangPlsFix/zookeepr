//! Codex.
//!
//! Images: it attaches a pasted single image path (`paste_input.rs` `copy_pasted_image_path`, shlex-unquoted).

use crate::term::look::{Around, Look};
use std::path::Path;

use zookeepr_proto::skill::SkillTarget;

use super::{
    Hook, Options, Published, SessionId, Setup, Spec, Start, Unrecorded, Updates, Version, operand_prompt, words,
};
use crate::agent::hooks::Roots;
use crate::agent::options::Arg;

pub(super) const SPEC: Spec = Spec {
    key: "codex",
    composer: Some(composer),
    zones: None,
    name: "Codex",
    app_ids: &["codex"],
    min_versions: &[Version(0, 163, 0)],
    reports_done: true,
    launch,
    prompt: operand_prompt,
    resume: |id| words(&["resume", id]),
    resumes_by_path: false,
    session_id: SessionId::ResumeCommand,
    uuid_sessions: true,
    unrecorded: Unrecorded::Latest,
    transcript: None,
    hook: Some((Hook::TrustedHooksJson, hook_dir)),
    packages: &["@openai/codex"],
    options: &[
        ("-m", Arg::Name),
        ("--model", Arg::Name),
        ("-p", Arg::Name),
        ("--profile", Arg::Name),
        ("--local-provider", Arg::Word),
        ("-s", Arg::Word),
        ("--sandbox", Arg::Word),
        ("-a", Arg::Word),
        ("--ask-for-approval", Arg::Word),
        ("--oss", Arg::Switch),
        ("--approve-for-me", Arg::Switch),
        ("--full-auto", Arg::Switch),
        ("--dangerously-bypass-approvals-and-sandbox", Arg::Switch),
        ("--yolo", Arg::Switch),
        ("--add-dir", Arg::Folder),
        ("-c", Arg::Config("model_reasoning_effort")),
        ("--config", Arg::Config("model_reasoning_effort")),
        ("--enable", Arg::Skipped),
        ("--disable", Arg::Name),
        ("--remote", Arg::Skipped),
        ("--remote-auth-token-env", Arg::Skipped),
        ("--env", Arg::Skipped),
        ("-i", Arg::Skipped),
        ("--image", Arg::Skipped),
        ("-C", Arg::Skipped),
        ("--cd", Arg::Skipped),
    ],
    skill: SkillTarget::Agents,
    // A Codex started from another Codex's shell carries its parent's, and must not report over it.
    parent_session_env: Some("CODEX_THREAD_ID"),
    statusline: false,
    shared_daemon: true,
    operand_commands: &[],
    at_prompt_is_file: false,
    updates: Some(Updates {
        source: published,
        settings: None,
        argv: &["update"],
    }),
};

/// Behind its prompt, with a dim hint, which an empty first row of a longer draft has not: tried with 0.180.0.
fn composer(around: &Around) -> Look {
    const PROMPT: &str = "› ";
    if around.before == PROMPT && around.rest.is_empty() {
        Look::Unknown
    } else if around.before == PROMPT && around.open_below() && around.hint() {
        Look::Empty
    } else if around.in_input(PROMPT) {
        Look::Text
    } else {
        Look::Unknown
    }
}

/// `codex update` runs the package manager that installed it, or the standalone installer, which takes the release
/// its own channel file names.
fn published(setup: &Setup<'_>) -> Published {
    if setup.from_npm() {
        Published {
            url: "https://registry.npmjs.org/@openai/codex/latest",
            field: Some("version"),
        }
    } else {
        Published {
            url: "https://releases.openai.com/codex/channels/latest",
            field: Some("tag_name"),
        }
    }
}

fn launch(start: Start<'_>, opts: &Options<'_>) -> Vec<String> {
    let mut args = if opts.codex_no_daemon {
        words(&["--no-daemon"])
    } else {
        Vec::new()
    };
    match start {
        Start::New { .. } => {}
        Start::Resume(id) => args.extend(words(&["resume", id])),
        Start::Continue => args.extend(words(&["resume", "--last"])),
    }
    args
}

fn hook_dir(roots: &Roots) -> Option<&Path> {
    Some(&roots.codex)
}
