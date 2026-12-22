//! The test-only fifth harness that proves a harness is one table entry: `zk-fake-harness` plays it. It exists only
//! in `test-hooks` builds (`just no-test-hooks` greps the release binaries for its key).
//!
//! Images: it takes a pasted image path.

use zookeepr_proto::skill::SkillTarget;

use super::{Spec, Unrecorded, Version, session_id_launch, words};

pub(super) const SPEC: Spec = Spec {
    key: "zk-test-harness",
    name: "Test Harness",
    app_ids: &["zk-test-harness"],
    min_version: Version(1, 0, 0),
    launch: session_id_launch,
    resume: |id| words(&["--session-id", id]),
    resumes_by_path: false,
    owns_session_id: true,
    uuid_sessions: true,
    unrecorded: Unrecorded::Fresh,
    transcript: None,
    hook: None,
    skill: SkillTarget::Agents,
    parent_session_env: None,
    statusline: false,
    shared_daemon: false,
    operand_commands: &[],
    at_prompt_is_file: false,
};
