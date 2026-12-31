//! The test-only extra harness that proves a harness is one table entry: `zk-fake-harness` plays it. It exists only
//! in `test-hooks` builds (`just no-test-hooks` greps the release binaries for its key). In unit tests, which look at the
//! real ones, it is the one zookeepr no longer supports.
//!
//! Images: it takes a pasted image path.

use zookeepr_proto::skill::SkillTarget;

use super::{Hook, Published, SessionId, Spec, Unrecorded, Updates, Version, operand_prompt, session_id_launch, words};
use crate::agent::options::Arg;

pub(super) const SPEC: Spec = Spec {
    key: "zk-test-harness",
    composer: None,
    zones: None,
    name: "Test Harness",
    app_ids: &["zk-test-harness"],
    min_versions: &[Version(1, 0, 0)],
    reports_done: true,
    launch: session_id_launch,
    prompt: operand_prompt,
    resume: |id| words(&["--session-id", id]),
    resumes_by_path: false,
    session_id: SessionId::Launch,
    uuid_sessions: true,
    unrecorded: Unrecorded::Fresh,
    transcript: None,
    folder_vars: &["OPENCODE_CONFIG_DIR"],
    hook: if cfg!(test) {
        Some((Hook::Extension, |roots| Some(&roots.opencode)))
    } else {
        None
    },
    packages: &[],
    own_version: None,
    options: &[("--model", Arg::Name), ("--tools", Arg::Name)],
    skill: SkillTarget::Agents,
    install_dir: None,
    joined_values: false,
    parent_session_env: None,
    statusline: false,
    shared_daemon: false,
    operand_commands: &[],
    prompt_signs: &[],
    shell_signs: &[],
    shell_skips: |_| false,
    updates: Some(Updates {
        source: |_| Published {
            url: "https://zk-test-harness.invalid/latest",
            field: None,
        },
        settings: None,
        argv: &["update"],
    }),
    retired: cfg!(test),
};
