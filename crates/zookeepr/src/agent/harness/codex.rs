//! Codex.
//!
//! Images: it attaches a pasted single image path (`paste_input.rs` `copy_pasted_image_path`, shlex-unquoted).

use std::path::Path;

use zookeepr_proto::skill::SkillTarget;

use super::{Hook, Options, Spec, Start, Unrecorded, Version, words};
use crate::agent::hooks::Roots;

pub(super) const SPEC: Spec = Spec {
    key: "codex",
    name: "Codex",
    app_ids: &["codex"],
    min_version: Version(0, 163, 0),
    launch,
    resume: |id| words(&["resume", id]),
    resumes_by_path: false,
    owns_session_id: false,
    uuid_sessions: true,
    unrecorded: Unrecorded::Latest,
    transcript: None,
    hook: Some((Hook::TrustedHooksJson, hook_dir)),
    skill: SkillTarget::Agents,
    // A Codex started from another Codex's shell carries its parent's, and must not report over it.
    parent_session_env: Some("CODEX_THREAD_ID"),
    statusline: false,
    shared_daemon: true,
    operand_commands: &[],
    at_prompt_is_file: false,
};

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
