//! GitHub Copilot CLI (npm `@github/copilot`, winget, the script of gh.io/copilot-install), tried with 1.0.129
//! (research/agents.md §2c). It reports its state (OSC 7501) and the command that resumes its session (OSC 7577) itself; the
//! hook alone names the session of one typed by hand whose config is not in the default folder, for which it reports none.
//!
//! Its usage is `usage/copilot.rs`.
//!
//! Images: it attaches a pasted path of an image (`copilot help input`).

use std::path::Path;

use zookeepr_proto::skill::SkillTarget;

use super::{Hook, Published, SessionId, Setup, Spec, Unrecorded, Updates, Version, session_id_launch};
use crate::agent::hooks::Roots;
use crate::agent::options::Arg;
use crate::agent::update::version::{self, Release};
use crate::term::look::{Around, Look};

pub(super) const SPEC: Spec = Spec {
    key: "copilot",
    composer: Some(composer),
    zones: None,
    name: "Copilot",
    app_ids: &["copilot"],
    min_versions: &[Version(1, 0, 107)],
    reports_done: true,
    // It opens or creates the id, also after a quit before the first message.
    launch: session_id_launch,
    // One word; it has no operand for a prompt.
    prompt: |prompt| vec![format!("--interactive={prompt}")],
    // Its value is optional, so only one in the same word is one.
    resume: |id| vec![format!("--resume={id}")],
    resumes_by_path: false,
    session_id: SessionId::Launch,
    uuid_sessions: true,
    unrecorded: Unrecorded::Invalid,
    transcript: None,
    folder_vars: &["COPILOT_HOME"],
    hook: Some((Hook::HooksFile, hook_dir)),
    packages: &["@github/copilot"],
    own_version: Some(own_version),
    // What allows more (`--allow-…`, `--yolo`, `--autopilot`) is not in the list, so it never comes back; nor is what takes a
    // value or none, whose next word may be an option.
    options: &[
        ("--model", Arg::Name),
        ("--agent", Arg::Name),
        ("--reasoning-effort", Arg::Word),
        ("--context", Arg::Word),
        ("--auto-tier", Arg::Word),
        ("--plan", Arg::Switch),
        ("--add-dir", Arg::Folder),
        ("--deny-tool", Arg::Names),
        ("--deny-url", Arg::Names),
        ("--available-tools", Arg::Names),
        ("--excluded-tools", Arg::Names),
        ("--secret-env-vars", Arg::Names),
        ("--additional-content-exclusion-policies", Arg::Name),
        ("--disable-builtin-mcps", Arg::Switch),
        ("--disable-mcp-server", Arg::Name),
        ("--disallow-temp-dir", Arg::Switch),
        ("--no-custom-instructions", Arg::Switch),
        ("--sandbox", Arg::Switch),
        ("--max-ai-credits", Arg::Word),
        ("--max-autopilot-continues", Arg::Word),
        ("--no-ask-user", Arg::Switch),
        ("--no-auto-update", Arg::Switch),
        ("--no-color", Arg::Switch),
        ("--screen-reader", Arg::Switch),
        ("--stream", Arg::Word),
        ("--sync-session", Arg::Word),
        ("--log-level", Arg::Word),
        ("--mode", Arg::Skipped),
        ("-i", Arg::Skipped),
        ("--interactive", Arg::Skipped),
        ("-p", Arg::Skipped),
        ("--prompt", Arg::Skipped),
        ("-n", Arg::Skipped),
        ("--name", Arg::Skipped),
        ("-C", Arg::Skipped),
        ("--session-id", Arg::Skipped),
        ("--log-dir", Arg::Skipped),
        ("--plugin-dir", Arg::Skipped),
        ("--additional-mcp-config", Arg::Skipped),
        ("--mcp-github-auth", Arg::Skipped),
        ("--attachment", Arg::Skipped),
        ("--usage-output-file", Arg::Skipped),
    ],
    skill: SkillTarget::Agents,
    install_dir: None,
    joined_values: true,
    // In the shell of an agent; a Copilot started there has it too, and its hooks.
    parent_session_env: Some("COPILOT_AGENT_SESSION_ID"),
    statusline: false,
    shared_daemon: false,
    operand_commands: &[],
    prompt_signs: &['!'],
    shell_signs: &["!"],
    shell_skips: super::any_blank,
    updates: Some(Updates {
        source: published,
        settings: None,
        argv: &["update"],
    }),
    retired: false,
};

/// With colours (`COLORTERM`, and the terminal says its background) a box of half blocks, `┃` before each row; else the row
/// behind `❯` between two rules, or a box of rows for a longer text. Tried with 1.0.107 and 1.0.129.
fn composer(around: &Around) -> Look {
    let (top, foot) = (|row: String| row.starts_with("╻▄"), |row: String| row.starts_with("╹▀"));
    if around.before.starts_with('┃') && (1..).map_while(|n| around.above(n)).any(top) {
        let single = around.above(1).is_some_and(top) && around.below(1).is_some_and(foot);
        return if around.before == "┃ " && around.rest.is_empty() && single {
            Look::Empty
        } else {
            Look::Text
        };
    }
    if around.before == "❯ " && around.rest.is_empty() && around.ruled() {
        Look::Empty
    } else if around.framed() {
        Look::Text
    } else {
        Look::Unknown
    }
}

/// Its updater takes the newest release of its repository, whatever installed it.
fn published(_: &Setup<'_>) -> Published {
    Published {
        url: "https://api.github.com/repos/github/copilot-cli/releases/latest",
        field: Some("tag_name"),
    }
}

/// The version in `GitHub Copilot CLI 1.0.129.`; the first releases print the number alone. AWS has a `copilot` too, which
/// says `copilot version: v1.34.1`.
fn own_version(printed: &str) -> Option<Release> {
    let named = printed.split_once("GitHub Copilot CLI ").map(|(_, rest)| rest);
    let line = named.unwrap_or(printed).lines().next()?;
    let release = version::find(line)?;
    (named.is_some() || line.trim() == release.to_string()).then_some(release)
}

fn hook_dir(roots: &Roots) -> Option<&Path> {
    Some(&roots.copilot)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Case, NPM_FILE, U, kept, new, plays, s, source};
    use super::super::*;
    use super::own_version;
    use crate::agent::options::{RESTRICTION_LOST, restriction_lost};

    const H: Harness = Harness::Copilot;

    #[test]
    fn its_arguments() {
        let extra = s(&["--model", "gpt-5"]);
        let more = Options {
            codex_no_daemon: true,
            settings: Some("{}"),
            extra: &extra,
        };
        let plain = Options::default();
        let cases: &[Case] = &[
            (new(Some(U), None), &plain, &["--session-id", U]),
            (
                new(Some(U), Some("fix it")),
                &more,
                &["--session-id", U, "--model", "gpt-5", "--interactive=fix it"],
            ),
            (Start::Resume(U), &more, &["--session-id", U, "--model", "gpt-5"]),
        ];
        for (start, opts, want) in cases {
            assert_eq!(argv(H, *start, opts), [&["copilot"], *want].concat(), "{start:?}");
        }
    }

    #[test]
    fn its_facts() {
        assert_eq!(Harness::from_app("copilot"), Some(H));
        assert!(H.owns_session_id() && reports_done(Some("copilot")));
        assert_eq!(H.min_version(1), Version(1, 0, 107));
        assert_eq!(typed_argv(H, SessionRef::Path("/s.jsonl")), None);
        assert_eq!(reported_argv(H, U), s(&["copilot", &format!("--resume={U}")]));
    }

    #[test]
    fn its_composer() {
        plays(H, include_str!("../../../tests/fixtures/composers/copilot.json"));
        plays(H, include_str!("../../../tests/fixtures/composers/copilot_plain.json"));
    }

    #[test]
    fn another_program_of_its_name_is_not_it() {
        let own = |text: &str| own_version(text).map(|release| release.to_string());
        let real = "Loading nvm 0.40.1\nGitHub Copilot CLI 1.0.129.\nRun 'copilot update' to check for updates.\n";
        assert_eq!(own(real).as_deref(), Some("1.0.129"));
        assert_eq!(own("0.0.360\n").as_deref(), Some("0.0.360"));
        for other in [
            "copilot version: v1.34.1\n",
            "",
            "Error: unknown flag: --version",
            "1.0",
        ] {
            assert_eq!(own(other), None, "{other}");
        }
    }

    /// The same for each install; never the npm registry, which can be ahead of what `copilot update` installs.
    #[test]
    fn its_version_source_is_its_repository() {
        for file in [NPM_FILE, "/home/u/.local/bin/copilot", r"C:\x\copilot.exe"] {
            let (url, field) = source(H, file, "1.0.129", None);
            assert_eq!(url, "https://api.github.com/repos/github/copilot-cli/releases/latest");
            assert_eq!(field, Some("tag_name"));
        }
    }

    /// AC-AGENT-58: a restriction comes back whole or not at all, what allows more never does.
    #[test]
    fn its_options_that_come_back() {
        let given = [
            "--model=gpt-5",
            "--deny-tool",
            "shell(git push)",
            "write(.env)",
            "--sandbox",
            "--add-dir",
            "/a",
            "--resume",
            "--deny-url=example.com",
        ];
        let back: Vec<_> = given.into_iter().filter(|arg| *arg != "--resume").collect();
        assert_eq!(kept(H, &given), s(&back));
        let more = [
            "--allow-all",
            "--allow-all-tools",
            "--allow-all-paths",
            "--allow-all-urls",
            "--allow-tool",
            "shell(rm:*)",
            "--allow-url=example.com",
            "--yolo",
            "--autopilot",
            "--mode",
            "autopilot",
            "-ihello",
            "-p",
            "--sandbox",
        ];
        assert_eq!(kept(H, &more), Vec::<String>::new());
        let lost = kept(H, &["--deny-tool", "shell(curl ghp_abc)"]);
        assert!(restriction_lost(&lost), "{lost:?}");
        assert_eq!(lost, [RESTRICTION_LOST]);
    }
}
