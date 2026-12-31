//! Pi.
//!
//! Images: its own image paste saves the image and inserts its path, which the model reads with its `read` tool: a
//! pasted path is the same.

use crate::term::look::{Around, Look};
use std::path::Path;

use zookeepr_proto::skill::SkillTarget;

use super::{Hook, Published, SessionId, Spec, Unrecorded, Updates, Version, operand_prompt, session_id_launch, words};
use crate::agent::hooks::Roots;
use crate::agent::options::Arg;

use crate::term::own_marks::Zones;

pub(super) const SPEC: Spec = Spec {
    key: "pi",
    composer: Some(composer),
    zones: Some(Zones::Open),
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
    folder_vars: &["PI_CODING_AGENT_DIR", "PI_CODING_AGENT_SESSION_DIR"],
    hook: Some((Hook::Extension, hook_dir)),
    packages: &["@earendil-works/pi-coding-agent", "@mariozechner/pi-coding-agent"],
    own_version: None,
    options: &[
        ("--model", Arg::Name),
        ("--models", Arg::Name),
        ("-t", Arg::Name),
        ("--tools", Arg::Name),
        ("-xt", Arg::Name),
        ("--exclude-tools", Arg::Name),
        ("--thinking", Arg::Word),
        ("--provider", Arg::Word),
        ("-nt", Arg::Switch),
        ("--no-tools", Arg::Switch),
        ("-nbt", Arg::Switch),
        ("--no-builtin-tools", Arg::Switch),
        ("-ne", Arg::Switch),
        ("--no-extensions", Arg::Switch),
        ("--no-mcp", Arg::Switch),
        ("-ns", Arg::Switch),
        ("--no-skills", Arg::Switch),
        ("-nc", Arg::Switch),
        ("--no-context-files", Arg::Switch),
        ("--offline", Arg::Switch),
        ("-a", Arg::Switch),
        ("--approve", Arg::Switch),
        ("-na", Arg::Switch),
        ("--no-approve", Arg::Switch),
        ("--api-key", Arg::Skipped),
        ("--system-prompt", Arg::Skipped),
        ("--append-system-prompt", Arg::Skipped),
        ("--session", Arg::Skipped),
        ("--session-id", Arg::Skipped),
        ("--session-dir", Arg::Skipped),
        ("--fork", Arg::Skipped),
        ("-n", Arg::Skipped),
        ("--name", Arg::Skipped),
        ("--mode", Arg::Skipped),
        ("--export", Arg::Skipped),
        ("-e", Arg::Name),
        ("--extension", Arg::Name),
        ("--skill", Arg::Skipped),
        ("--prompt-template", Arg::Skipped),
        ("--theme", Arg::Skipped),
        ("--use-theme", Arg::Skipped),
        ("--tui-mode", Arg::Skipped),
        ("--agent-dir", Arg::Skipped),
    ],
    skill: SkillTarget::Agents,
    install_dir: None,
    joined_values: false,
    parent_session_env: None,
    statusline: false,
    shared_daemon: false,
    operand_commands: &[],
    // Pi attaches `@<file>` even after `--`.
    prompt_signs: &['@'],
    shell_signs: &["!"],
    shell_skips: super::any_blank,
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
    retired: false,
};

/// Between two rules, with no prompt: tried with 1.12.0.
fn composer(around: &Around) -> Look {
    if around.before.is_empty() && around.rest.is_empty() && around.ruled() {
        Look::Empty
    } else if around.framed() {
        Look::Text
    } else {
        Look::Unknown
    }
}

fn hook_dir(roots: &Roots) -> Option<&Path> {
    Some(&roots.pi)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Case, U, kept, new, plays, s};
    use super::super::*;
    use crate::agent::options::RESTRICTION_LOST;

    const H: Harness = Harness::Pi;

    #[test]
    fn its_arguments() {
        let extra = s(&["--model", "opus"]);
        let plain = Options::default();
        let more = Options {
            extra: &extra,
            ..Options::default()
        };
        let go = new(Some(U), Some("fix it"));
        let cases: &[Case] = &[
            (go, &plain, &["--session-id", U, "--", "fix it"]),
            (new(None, Some("fix it")), &plain, &["--", "fix it"]),
            (go, &more, &["--session-id", U, "--model", "opus", "--", "fix it"]),
            (Start::Resume(U), &plain, &["--session-id", U]),
            (Start::Continue, &plain, &["--continue"]),
        ];
        for (start, opts, want) in cases {
            assert_eq!(argv(H, *start, opts), [&["pi"], *want].concat(), "{start:?}");
        }
    }

    #[test]
    fn its_facts() {
        assert_eq!(Harness::from_app("pi"), Some(H));
        assert_eq!(H.min_version(1), Version(1, 1, 0));
        assert!(H.owns_session_id() && reports_done(Some("pi")));
        assert_eq!(H.unrecorded(), Unrecorded::Invalid);
        assert!(typed_argv(H, SessionRef::Path("/s.jsonl")).is_some());
    }

    #[test]
    fn its_composer() {
        plays(H, include_str!("../../../tests/fixtures/composers/pi.json"));
    }

    #[test]
    fn its_options_and_restrictions_come_back() {
        let typed = ["--model", "sonnet:high", "--no-tools", "--api-key=x", "-c"];
        assert_eq!(kept(H, &typed), ["--model", "sonnet:high", "--no-tools"]);
        let typed = [
            "-ne",
            "--no-mcp",
            "-ns",
            "--no-context-files",
            "--offline",
            "-e",
            "gate.ts",
        ];
        assert_eq!(kept(H, &typed), typed);
        let key_like = "WebFetch(domain:abcdefghij0123456789xyz.example)";
        assert_eq!(kept(H, &["-xt", key_like]), [RESTRICTION_LOST]);
    }
}
