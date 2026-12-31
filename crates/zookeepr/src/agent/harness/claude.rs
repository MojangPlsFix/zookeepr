//! Claude Code.
//!
//! Images: it attaches a pasted image path (its drag-and-drop) and reads the clipboard only on `Ctrl+V` (Linux,
//! WSL) or `Alt+V` (Windows, WSL), where WSL's BMP clipboard image fails (anthropics/claude-code#61609).

use crate::term::look::{Around, Look};
use std::path::{Path, PathBuf};

use zookeepr_proto::skill::SkillTarget;

use super::{
    Hook, Options, Published, SessionId, Setup, Spec, Start, Transcript, Unrecorded, Updates, Version, operand_prompt,
    words,
};
use crate::agent::hooks::Roots;
use crate::agent::options::Arg;

/// `--settings <json>`: the M4 statusline injection slot (D48).
const SETTINGS: &str = "--settings";
/// The longest project store name Claude Code uses as is; a longer one it shortens with a hash.
const PROJECT_MAX: usize = 200;

pub(super) const SPEC: Spec = Spec {
    key: "claude",
    composer: Some(composer),
    zones: None,
    name: "Claude Code",
    app_ids: &["claude-code"],
    min_versions: &[Version(2, 1, 295)],
    reports_done: true,
    launch,
    prompt: operand_prompt,
    resume: |id| words(&["--resume", id]),
    resumes_by_path: false,
    session_id: SessionId::Launch,
    uuid_sessions: true,
    unrecorded: Unrecorded::Fresh,
    transcript: Some(Transcript {
        dir: config_dir,
        file: transcript,
        plain_flags: &[
            ("--agent", true),
            ("--allow-dangerously-skip-permissions", false),
            ("--append-system-prompt", true),
            ("--chrome", false),
            ("--dangerously-skip-permissions", false),
            ("--effort", true),
            ("--fallback-model", true),
            ("--ide", false),
            ("--model", true),
            ("--permission-mode", true),
            ("--system-prompt", true),
            ("--verbose", false),
        ],
    }),
    folder_vars: &["CLAUDE_CONFIG_DIR"],
    hook: Some((Hook::SettingsJson, hook_dir)),
    packages: &["@anthropic-ai/claude-code"],
    own_version: None,
    options: &[
        ("--model", Arg::Name),
        ("--fallback-model", Arg::Name),
        ("--agent", Arg::Name),
        ("--effort", Arg::Word),
        ("--permission-mode", Arg::Word),
        ("--dangerously-skip-permissions", Arg::Switch),
        ("--allow-dangerously-skip-permissions", Arg::Switch),
        ("--restricted", Arg::Switch),
        ("--strict-mcp-config", Arg::Switch),
        ("--safe-mode", Arg::Switch),
        ("--disable-slash-commands", Arg::Switch),
        ("--no-chrome", Arg::Switch),
        ("--bare", Arg::Switch),
        ("--add-dir", Arg::Folders),
        ("--disallowedTools", Arg::Names),
        ("--disallowed-tools", Arg::Names),
        ("--tools", Arg::Names),
        ("--append-system-prompt", Arg::Skipped),
        ("--system-prompt", Arg::Skipped),
        ("--system-prompt-snapshot", Arg::Skipped),
        ("--settings", Arg::Name),
        ("--setting-sources", Arg::Name),
        ("--session-id", Arg::Skipped),
        ("-n", Arg::Skipped),
        ("--name", Arg::Skipped),
        ("--agents", Arg::Skipped),
        ("--betas", Arg::Skipped),
        ("--mcp-config", Arg::Skipped),
        ("--allowedTools", Arg::Skipped),
        ("--allowed-tools", Arg::Skipped),
        ("--plugin-dir", Arg::Skipped),
        ("--plugin-url", Arg::Skipped),
        ("--json-schema", Arg::Skipped),
        ("--input-format", Arg::Skipped),
        ("--output-format", Arg::Skipped),
        ("--max-budget-usd", Arg::Skipped),
        ("--debug-file", Arg::Skipped),
        ("--permission-prompt-tool", Arg::Skipped),
        ("--permission-prompts", Arg::Skipped),
        ("--file", Arg::Skipped),
        ("--environment", Arg::Skipped),
        ("--autocompact", Arg::Skipped),
        ("--remote-control-session-name-prefix", Arg::Skipped),
    ],
    skill: SkillTarget::Claude,
    install_dir: None,
    joined_values: false,
    parent_session_env: None,
    statusline: true,
    shared_daemon: false,
    // Claude's parser (commander) dispatches an operand that equals one exactly, case included (`claude --help`, CLI
    // reference); clap (Codex) and omp match none after `--`, and Pi checks only its first argument, which is never
    // the prompt.
    operand_commands: &[
        "agents",
        "attach",
        "auth",
        "auto-mode",
        "config",
        "daemon",
        "doctor",
        "gateway",
        "help",
        "import",
        "install",
        "kill",
        "logs",
        "mcp",
        "migrate-installer",
        "plugin",
        "plugins",
        "purge",
        "rc",
        "remote-control",
        "respawn",
        "rm",
        "self-hosted-runner",
        "setup-token",
        "stop",
        "udpate",
        "ultrareview",
        "update",
        "upgrade",
    ],
    prompt_signs: &[],
    shell_signs: &["!"],
    shell_skips: |_| false,
    updates: Some(Updates {
        source: published,
        settings: Some(|roots| config_dir(roots).join("settings.json")),
        argv: &["update"],
    }),
    retired: false,
};

/// Between two rules, behind its prompt: tried with 2.1.358. `!` puts it into another mode with another prompt.
fn composer(around: &Around) -> Look {
    if around.before == "❯ " && around.ruled() && (around.rest.is_empty() || around.hint()) {
        Look::Empty
    } else if around.framed() {
        Look::Text
    } else {
        Look::Unknown
    }
}

/// `claude update` follows `autoUpdatesChannel` (default `latest`): the native installer from its own release server,
/// an npm install from the package's dist-tags.
fn published(setup: &Setup<'_>) -> Published {
    let stable = setup
        .settings
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .is_some_and(|settings| settings["autoUpdatesChannel"] == "stable");
    if setup.from_npm() {
        return Published {
            url: "https://registry.npmjs.org/-/package/@anthropic-ai/claude-code/dist-tags",
            field: Some(if stable { "stable" } else { "latest" }),
        };
    }
    Published {
        url: if stable {
            "https://downloads.claude.ai/claude-code-releases/stable"
        } else {
            "https://downloads.claude.ai/claude-code-releases/latest"
        },
        field: None,
    }
}

fn launch(start: Start<'_>, opts: &Options<'_>) -> Vec<String> {
    let mut args = match start {
        Start::New { session, .. } => session.map_or_else(Vec::new, |id| words(&["--session-id", id])),
        Start::Resume(id) => words(&["--resume", id]),
        Start::Continue => words(&["--continue"]),
    };
    if let Some(settings) = opts.settings {
        args.extend(words(&[SETTINGS, settings]));
    }
    args
}

fn config_dir(roots: &Roots) -> &Path {
    &roots.claude
}

fn hook_dir(roots: &Roots) -> Option<&Path> {
    Some(config_dir(roots))
}

/// Claude Code's transcript `<config>/projects/<cwd, every UTF-16 unit but an ASCII letter or digit as '-'>/<id>.jsonl`
/// (Agent decisions 2026-12-21, retest 5), which it writes only at the session's first message; `None` for a cwd
/// whose store name Claude Code shortens.
fn transcript(config: &Path, cwd: &str, id: &str) -> Option<PathBuf> {
    let name: String = cwd
        .chars()
        .flat_map(|c| {
            let (keep, units) = if c.is_ascii_alphanumeric() {
                (c, 1)
            } else {
                ('-', c.len_utf16())
            };
            std::iter::repeat_n(keep, units)
        })
        .collect();
    (name.len() <= PROJECT_MAX).then(|| config.join("projects").join(name).join(format!("{id}.jsonl")))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Case, NPM_FILE, U, kept, new, plays, s, source};
    use super::super::*;
    use crate::usage::inject;

    const H: Harness = Harness::Claude;

    fn injection(user: Option<&str>, project: Option<&str>, enabled: bool) -> Option<String> {
        inject::settings(&inject::Inputs {
            enabled,
            exe: "/z/zookeepr",
            windows: false,
            user,
            project,
            local: None,
        })
    }

    #[test]
    fn its_arguments() {
        let extra = s(&["--model", "opus"]);
        let all = Options {
            codex_no_daemon: true,
            settings: Some("{}"),
            extra: &extra,
        };
        let plain = Options::default();
        let go = new(Some(U), Some("fix it"));
        let cases: &[Case] = &[
            (go, &plain, &["--session-id", U, "--", "fix it"]),
            (new(None, None), &plain, &[]),
            (
                go,
                &all,
                &["--session-id", U, "--settings", "{}", "--model", "opus", "--", "fix it"],
            ),
            (Start::Resume(U), &plain, &["--resume", U]),
            (
                Start::Resume(U),
                &all,
                &["--resume", U, "--settings", "{}", "--model", "opus"],
            ),
            (Start::Continue, &plain, &["--continue"]),
        ];
        for (start, opts, want) in cases {
            assert_eq!(argv(H, *start, opts), [&["claude"], *want].concat(), "{start:?}");
        }
    }

    #[test]
    fn its_facts() {
        // `claude` is its program; its reports say `claude-code`.
        assert_eq!(Harness::from_app("claude-code"), Some(H));
        assert_eq!(Harness::from_app("claude"), None);
        for major in [1, 2, 3] {
            assert_eq!(H.min_version(major), Version(2, 1, 295));
        }
        assert!(H.owns_session_id() && H.missing_transcript_is_fresh() && reports_done(Some("claude-code")));
        assert_eq!(H.unrecorded(), Unrecorded::Fresh);
        assert_eq!(typed_argv(H, SessionRef::Path("/s.jsonl")), None);
        assert!(H.operand_commands().contains(&"mcp"));
    }

    #[test]
    fn its_composer() {
        plays(H, include_str!("../../../tests/fixtures/composers/claude.json"));
    }

    #[test]
    fn the_statusline_is_injected_when_unset() {
        let json = injection(None, None, true).unwrap();
        assert_eq!(
            json,
            r#"{"statusLine":{"type":"command","command":"/z/zookeepr usage report-claude"}}"#
        );
        let opts = Options {
            settings: Some(&json),
            ..Options::default()
        };
        assert_eq!(
            argv(H, new(Some(U), Some("p")), &opts),
            ["claude", "--session-id", U, "--settings", &json, "--", "p"]
        );
        assert_eq!(
            argv(H, Start::Continue, &opts),
            ["claude", "--continue", "--settings", &json]
        );
        assert_eq!(injection(None, None, false), None);
    }

    #[test]
    fn the_statusline_chains_a_user_scoped_setting() {
        let user = r#"{"statusLine":{"type":"command","command":"echo hi"}}"#;
        let json = injection(Some(user), None, true).unwrap();
        assert!(json.contains("usage report-claude --chain ZWNobyBoaQ=="), "{json}");
        assert_eq!(injection(Some(user), Some(user), true), None);
    }

    #[test]
    fn its_session_file_follows_its_project_store_name() {
        // Agent decisions 2026-12-21, retest 5: the transcript a resume of a spawned Claude Code agent needs.
        let dir = std::path::Path::new("/c");
        let file = |cwd: &str| session_file(H, dir, cwd, U);
        let stored = |name: &str| Some(dir.join("projects").join(name).join(format!("{U}.jsonl")));
        assert_eq!(file("/home/u/zk-wt/.tmp/w1"), stored("-home-u-zk-wt--tmp-w1"));
        assert_eq!(file(r"C:\Users\fabro\Desktop"), stored("C--Users-fabro-Desktop"));
        // One dash per UTF-16 unit, as Claude Code's JavaScript replaces them: `ü` is one, `🦒` two.
        assert_eq!(file("/a ü🦒"), stored("-a----"));
        let at_most = format!("/{}", "a".repeat(199));
        assert!(file(&at_most).is_some());
        assert_eq!(file(&format!("{at_most}b")), None, "a shortened name is not derived");
    }

    #[test]
    fn its_version_source_follows_the_install_and_its_channel() {
        let stable = Some(r#"{"autoUpdatesChannel":"stable"}"#);
        let release = "https://downloads.claude.ai/claude-code-releases/";
        let native = "/home/u/.local/share/claude/versions/2.1.355";
        for (settings, channel) in [(None, "latest"), (Some("{broken"), "latest"), (stable, "stable")] {
            let want = (format!("{release}{channel}"), None);
            assert_eq!(source(H, native, "", settings), want, "{settings:?}");
            assert_eq!(source(H, NPM_FILE, "", settings).1, Some(channel), "{settings:?}");
        }
    }

    #[test]
    fn its_restrictions_come_back() {
        for typed in [
            &["--settings", "locked.json", "--strict-mcp-config"][..],
            &["--setting-sources", "project", "--permission-mode", "plan"],
            &["--disable-slash-commands", "--no-chrome"],
        ] {
            assert_eq!(kept(H, typed), typed);
        }
    }
}
