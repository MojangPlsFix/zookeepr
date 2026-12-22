//! omp.
//!
//! Images: it attaches pasted image paths (#3506) and reads the clipboard on its own key too.

use std::path::Path;

use zookeepr_proto::skill::SkillTarget;

use super::{Hook, Spec, Unrecorded, Version, session_id_launch};
use crate::agent::hooks::Roots;

pub(super) const SPEC: Spec = Spec {
    key: "omp",
    name: "omp",
    app_ids: &["omp", "oh-my-pi"],
    min_version: Version(18, 10, 3),
    launch: session_id_launch,
    // omp's resume takes an id prefix or a file in one word; it has no `--session`.
    resume: |value| vec![format!("--resume={value}")],
    resumes_by_path: true,
    owns_session_id: true,
    uuid_sessions: false,
    unrecorded: Unrecorded::Invalid,
    transcript: None,
    // No dir when it shares Pi's: one extension dir cannot tell the two apart.
    hook: Some((Hook::Extension, hook_dir)),
    skill: SkillTarget::Agents,
    parent_session_env: None,
    statusline: false,
    shared_daemon: false,
    operand_commands: &[],
    at_prompt_is_file: false,
};

fn hook_dir(roots: &Roots) -> Option<&Path> {
    roots.omp.as_deref()
}
