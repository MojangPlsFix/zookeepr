//! Pi.
//!
//! Images: its own image paste saves the image and inserts its path, which the model reads with its `read` tool: a
//! pasted path is the same.

use std::path::Path;

use zookeepr_proto::skill::SkillTarget;

use super::{Hook, Spec, Unrecorded, Version, session_id_launch, words};
use crate::agent::hooks::Roots;

pub(super) const SPEC: Spec = Spec {
    key: "pi",
    name: "Pi",
    app_ids: &["pi"],
    min_version: Version(1, 1, 0),
    launch: session_id_launch,
    resume: |value| words(&["--session", value]),
    resumes_by_path: true,
    owns_session_id: true,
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
};

fn hook_dir(roots: &Roots) -> Option<&Path> {
    Some(&roots.pi)
}
