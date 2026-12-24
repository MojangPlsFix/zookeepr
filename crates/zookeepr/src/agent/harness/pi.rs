//! Pi.
//!
//! Images: its own image paste saves the image and inserts its path, which the model reads with its `read` tool: a
//! pasted path is the same.

use std::path::Path;

use zookeepr_proto::skill::SkillTarget;

use super::{Hook, Published, SessionId, Spec, Unrecorded, Updates, Version, operand_prompt, session_id_launch, words};
use crate::agent::hooks::Roots;

pub(super) const SPEC: Spec = Spec {
    key: "pi",
    name: "Pi",
    app_ids: &["pi"],
    min_versions: &[Version(1, 1, 0)],
    reports_done: true,
    launch: session_id_launch,
    prompt: operand_prompt,
    resume: |value| words(&["--session", value]),
    resumes_by_path: true,
    session_id: SessionId::Launch,
    uuid_sessions: false,
    unrecorded: Unrecorded::Invalid,
    transcript: None,
    hook: Some((Hook::Extension, hook_dir)),
    skill: SkillTarget::Agents,
    parent_session_env: None,
    statusline: false,
    shared_daemon: false,
    operand_commands: &[],
    // Pi attaches `@<file>` even after `--`.
    at_prompt_is_file: true,
    // `pi update` updates Pi alone (not its extensions) and asks this address for the version, however it was
    // installed (`utils/version-check.ts`).
    updates: Some(Updates {
        source: |_| Published {
            url: "https://pi.dev/api/latest-version",
            field: Some("version"),
        },
        settings: None,
        argv: &["update"],
    }),
};

fn hook_dir(roots: &Roots) -> Option<&Path> {
    Some(&roots.pi)
}
