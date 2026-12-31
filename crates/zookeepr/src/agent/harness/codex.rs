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
    folder_vars: &["CODEX_HOME", "CODEX_SQLITE_HOME"],
    hook: Some((Hook::TrustedHooksJson, hook_dir)),
    packages: &["@openai/codex"],
    own_version: None,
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
    install_dir: None,
    joined_values: true,
    // A Codex started from another Codex's shell carries its parent's, and must not report over it.
    parent_session_env: Some("CODEX_THREAD_ID"),
    statusline: false,
    shared_daemon: true,
    operand_commands: &[],
    prompt_signs: &['!'],
    // It drops control characters where it reads a paste; behind a blank `!` is text.
    runs: |text| {
        let dropped = |c: char| c.is_control() && !matches!(c, '\t' | '\n' | '\r');
        text.trim_start_matches(dropped).starts_with('!')
    },
    updates: Some(Updates {
        source: published,
        settings: None,
        argv: &["update"],
    }),
    retired: false,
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

#[cfg(test)]
mod tests {
    use super::super::tests::{Case, NPM_FILE, U, kept, new, plays, s, source};
    use super::super::*;
    use crate::agent::options::RESTRICTION_LOST;

    const H: Harness = Harness::Codex;

    #[test]
    fn its_arguments() {
        let extra = s(&["--model", "gpt-6"]);
        let plain = Options::default();
        let no_daemon = Options {
            codex_no_daemon: true,
            ..Options::default()
        };
        let all = Options {
            settings: Some("{}"),
            extra: &extra,
            ..no_daemon
        };
        // It picks its session itself.
        let go = new(Some(U), Some("fix it"));
        let cases: &[Case] = &[
            (go, &plain, &["--", "fix it"]),
            (go, &no_daemon, &["--no-daemon", "--", "fix it"]),
            (Start::Resume(U), &plain, &["resume", U]),
            (
                Start::Resume(U),
                &all,
                &["--no-daemon", "resume", U, "--model", "gpt-6"],
            ),
            (Start::Continue, &plain, &["resume", "--last"]),
            (Start::Continue, &no_daemon, &["--no-daemon", "resume", "--last"]),
        ];
        for (start, opts, want) in cases {
            assert_eq!(argv(H, *start, opts), [&["codex"], *want].concat(), "{start:?}");
        }
    }

    #[test]
    fn its_facts() {
        assert_eq!(Harness::from_app("codex"), Some(H));
        assert_eq!(H.min_version(0), Version(0, 163, 0));
        // It alone names its session itself, over OSC 7577.
        assert!(captures_session("codex") && !H.owns_session_id() && reports_done(Some("codex")));
        assert_eq!(H.unrecorded(), Unrecorded::Latest);
        assert_eq!(typed_argv(H, SessionRef::Path("/s.jsonl")), None);
    }

    #[test]
    fn its_composer() {
        plays(H, include_str!("../../../tests/fixtures/composers/codex.json"));
    }

    #[test]
    fn its_version_source_follows_the_install() {
        let native = "/home/u/.codex/packages/standalone/x/codex";
        assert!(source(H, native, "", None).0.contains("openai.com"));
        let windows = r"C:\Users\u\AppData\Roaming\npm\node_modules\@openai\codex\bin\codex.js";
        for file in [NPM_FILE, windows] {
            assert!(source(H, file, "", None).0.contains("registry.npmjs.org"), "{file}");
        }
    }

    #[test]
    fn its_options_come_back() {
        let typed = [
            "resume",
            "0150dfa9-cfda-469c-aca4-03b1d25b2a8f",
            "-m",
            "gpt-6",
            "-p",
            "work",
            "-c",
            "model_reasoning_effort=\"high\"",
            "-c",
            "model_providers.x.api_key=abc",
            "--config=model_reasoning_effort=low",
            "-a",
            "never",
            "-s",
            "read-only",
            "--add-dir",
            "/c",
            "--add-dir",
            "/gone",
            "--remote",
            "ws://h",
            "--search",
        ];
        assert_eq!(
            kept(H, &typed),
            [
                "-m",
                "gpt-6",
                "-p",
                "work",
                "-c",
                "model_reasoning_effort=\"high\"",
                "--config=model_reasoning_effort=low",
                "-a",
                "never",
                "-s",
                "read-only",
                "--add-dir",
                "/c",
            ]
        );
    }

    /// Every form it takes a restriction in comes back, or ends the resume.
    #[test]
    fn its_restrictions_come_back() {
        for typed in [
            &["-c", "sandbox_mode=read-only"][..],
            &["--config=approval_policy=\"on-request\""],
            &["-csandbox_workspace_write.network_access=false"],
            &["-sread-only", "-anever"],
            &["--disable", "shell_tool"],
        ] {
            assert_eq!(kept(H, typed), typed);
        }
        let secret = "mcp_servers.x.env.TOKEN=abcdefghij0123456789xyz";
        assert_eq!(kept(H, &["-c", secret]), [RESTRICTION_LOST]);
        assert!(kept(H, &["-c", "model_provider=x"]).is_empty());
    }
}
