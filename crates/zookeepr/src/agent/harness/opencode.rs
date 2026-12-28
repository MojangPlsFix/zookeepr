//! OpenCode 1 (npm `opencode-ai`) and OpenCode 2 (npm `@opencode/cli`), two programs of one name of which a user has one
//! (research/agents.md §2b). Both take the arguments below. What differs by version: 2 reports OSC 7501 itself and 1
//! through the plugin of its hook, which reports the session for both; and where updates are published.
//!
//! 2 runs one background service for all its terminals and keeps the environment of each: it is left as the user has
//! it, since the plugin runs in the terminal's own process.
//!
//! Images: both attach a pasted image path (`component/prompt`: `resolvePastedAttachments` in 2, `onPaste` in 1).

use crate::term::look::{Around, Look};
use std::path::Path;

use zookeepr_proto::skill::SkillTarget;

use super::{Hook, Options, Published, SessionId, Setup, Spec, Start, Unrecorded, Updates, Version, words};
use crate::agent::hooks::Roots;
use crate::agent::options::Arg;

pub(super) const SPEC: Spec = Spec {
    key: "opencode",
    composer: Some(composer),
    name: "OpenCode",
    app_ids: &["opencode"],
    min_versions: &[Version(1, 15, 0), Version(2, 1, 0)],
    // 2 says `done` only as an experiment its user turns on.
    reports_done: false,
    launch,
    // One word: a prompt of its own word that starts with `-` is an option to both, and an operand is a folder.
    prompt: |prompt| vec![format!("--prompt={prompt}")],
    resume: |id| words(&["--session", id]),
    resumes_by_path: false,
    // 2 would create a session with an id of ours, 1 refuses one it does not know.
    session_id: SessionId::Hook,
    uuid_sessions: false,
    // It has no session before its first message.
    unrecorded: Unrecorded::Fresh,
    transcript: None,
    hook: Some((Hook::TuiPlugin, hook_dir)),
    packages: &["opencode-ai", "@opencode/cli"],
    options: &[
        ("-m", Arg::Name),
        ("--model", Arg::Name),
        ("--agent", Arg::Name),
        ("--auto", Arg::Switch),
        ("--yolo", Arg::Switch),
        ("--dangerously-skip-permissions", Arg::Switch),
        ("--prompt", Arg::Skipped),
        ("-s", Arg::Skipped),
        ("--session", Arg::Skipped),
        ("--server", Arg::Skipped),
        ("--port", Arg::Skipped),
        ("--hostname", Arg::Skipped),
        ("--log-level", Arg::Skipped),
    ],
    skill: SkillTarget::Agents,
    parent_session_env: None,
    statusline: false,
    shared_daemon: false,
    operand_commands: &[],
    at_prompt_is_file: false,
    updates: Some(Updates {
        source: published,
        settings: None,
        // Never `--major`, which replaces 1 with 2.
        argv: &["upgrade"],
    }),
};

/// A box with an edge at its left, in it the input between two blank rows and the model below: tried with 2.6.7.
fn composer(around: &Around) -> Look {
    let inside = |row: &String| row.trim_start().strip_prefix('┃').map(|text| text.trim().to_owned());
    let blank = |row: Option<&String>| row.and_then(inside).is_some_and(|text| text.is_empty());
    let empty = blank(around.above.first())
        && around.above.get(1).is_none_or(|row| inside(row).is_none())
        && blank(around.below.first())
        && around.below.get(2).is_some_and(|row| row.trim_start().starts_with('╹'));
    // Before the first prompt it shows examples.
    let rest: String = around.rest.iter().map(|cell| cell.text.as_str()).collect();
    let before = around.before.trim_start().strip_prefix('┃').map(str::trim);
    match before {
        Some("") if empty && (rest.is_empty() || rest.starts_with("Ask anything…")) => Look::Empty,
        Some(text) if !text.is_empty() && empty => Look::Text,
        _ => Look::Unknown,
    }
}

/// `opencode upgrade` of 1 takes every install's version from its npm package, which has no 2; that of 2 asks its own
/// update service.
fn published(setup: &Setup<'_>) -> Published {
    Published {
        url: if setup.version.is_some_and(|version| version.numbers()[0] >= 2) {
            "https://opencode.ai/update/api/latest/cli/npm"
        } else {
            "https://registry.npmjs.org/opencode-ai/latest"
        },
        field: Some("version"),
    }
}

fn launch(start: Start<'_>, _: &Options<'_>) -> Vec<String> {
    match start {
        Start::New { .. } => Vec::new(),
        Start::Resume(id) => words(&["--session", id]),
        Start::Continue => words(&["--continue"]),
    }
}

fn hook_dir(roots: &Roots) -> Option<&Path> {
    Some(&roots.opencode)
}
