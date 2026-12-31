//! OpenCode 1 (npm `opencode-ai`) and OpenCode 2 (npm `@opencode/cli`), two programs of one name of which a user has one
//! (research/agents.md §2b). Both take the arguments below. What differs by version: 2 reports OSC 7501 itself and 1
//! through the plugin of its hook, which reports the session for both; and where updates are published.
//!
//! 2 runs one background service for all its terminals and keeps the environment of each: it is left as the user has
//! it, since the plugin runs in the terminal's own process.
//!
//! Images: both attach a pasted image path (`component/prompt`: `resolvePastedAttachments` in 2, `onPaste` in 1).

use crate::term::look::{Around, Look};
use std::path::Path;

use zookeepr_proto::skill::SkillTarget;

use super::{Hook, Options, Published, SessionId, Setup, Spec, Start, Unrecorded, Updates, Version, words};
use crate::agent::hooks::Roots;
use crate::agent::options::Arg;

pub(super) const SPEC: Spec = Spec {
    key: "opencode",
    composer: Some(composer),
    zones: None,
    name: "OpenCode",
    app_ids: &["opencode"],
    min_versions: &[Version(1, 15, 0), Version(2, 1, 0)],
    // 2 says `done` only as an experiment its user turns on.
    reports_done: false,
    launch,
    // One word: a prompt of its own word that starts with `-` is an option to both, and an operand is a folder.
    prompt: |prompt| vec![format!("--prompt={prompt}")],
    resume: |id| words(&["--session", id]),
    resumes_by_path: false,
    // 2 would create a session with an id of ours, 1 refuses one it does not know.
    session_id: SessionId::Hook,
    uuid_sessions: false,
    // It has no session before its first message.
    unrecorded: Unrecorded::Fresh,
    transcript: None,
    folder_vars: &[
        "OPENCODE_CONFIG_DIR",
        "OPENCODE_DB",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
    ],
    hook: Some((Hook::TuiPlugin, hook_dir)),
    packages: &["opencode-ai", "@opencode/cli"],
    own_version: None,
    options: &[
        ("-m", Arg::Name),
        ("--model", Arg::Name),
        ("--agent", Arg::Name),
        ("--pure", Arg::Switch),
        ("--auto", Arg::Switch),
        ("--yolo", Arg::Switch),
        ("--dangerously-skip-permissions", Arg::Switch),
        ("--prompt", Arg::Skipped),
        ("-s", Arg::Skipped),
        ("--session", Arg::Skipped),
        ("--server", Arg::Skipped),
        ("--port", Arg::Skipped),
        ("--hostname", Arg::Skipped),
        ("--log-level", Arg::Skipped),
    ],
    skill: SkillTarget::Agents,
    install_dir: Some(".opencode/bin"),
    joined_values: false,
    parent_session_env: None,
    statusline: false,
    shared_daemon: false,
    operand_commands: &[],
    prompt_signs: &[],
    shell_signs: &[],
    shell_skips: |_| false,
    updates: Some(Updates {
        source: published,
        settings: None,
        // Never `--major`, which replaces 1 with 2.
        argv: &["upgrade"],
    }),
    retired: false,
};

/// A box with an edge at its left, in it the input between two blank rows and the model below: tried with 2.6.7.
fn composer(around: &Around) -> Look {
    let inside = |row: &str| row.trim_start().strip_prefix('┃').map(|text| text.trim().to_owned());
    let blank = |row: Option<String>| row.and_then(|row| inside(&row)).is_some_and(|text| text.is_empty());
    let end = |row: &String| row.trim_start().starts_with('╹');
    let single = || {
        blank(around.above(1))
            && around.above(2).is_none_or(|row| inside(&row).is_none())
            && blank(around.below(1))
            && around.below(3).as_ref().is_some_and(end)
    };
    // Before the first prompt it shows examples.
    let rest: String = around.rest.iter().map(|cell| cell.text.as_str()).collect();
    let example = rest.is_empty() || rest.starts_with("Ask anything…");
    match inside(&around.before) {
        Some(text) if text.is_empty() && example && single() => Look::Empty,
        Some(_) => {
            let after = (1..).map_while(|n| around.below(n)).find(|row| inside(row).is_none());
            if after.as_ref().is_some_and(end) {
                Look::Text
            } else {
                Look::Unknown
            }
        }
        None => Look::Unknown,
    }
}

/// `opencode upgrade` of 1 takes every install's version from its npm package, which has no 2; that of 2 asks its own
/// update service.
fn published(setup: &Setup<'_>) -> Published {
    Published {
        url: if setup.version.is_some_and(|version| version.numbers()[0] >= 2) {
            "https://opencode.ai/update/api/latest/cli/npm"
        } else {
            "https://registry.npmjs.org/opencode-ai/latest"
        },
        field: Some("version"),
    }
}

fn launch(start: Start<'_>, _: &Options<'_>) -> Vec<String> {
    match start {
        Start::New { .. } => Vec::new(),
        Start::Resume(id) => words(&["--session", id]),
        Start::Continue => words(&["--continue"]),
    }
}

fn hook_dir(roots: &Roots) -> Option<&Path> {
    Some(&roots.opencode)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Case, NPM_FILE, U, kept, new, plays, s, source};
    use super::super::*;
    use crate::agent::launch::unix_install_dirs;
    use crate::agent::update::{too_old, version};

    const H: Harness = Harness::OpenCode;

    #[test]
    fn its_arguments() {
        let extra = s(&["--model", "opus"]);
        let more = Options {
            codex_no_daemon: true,
            settings: Some("{}"),
            extra: &extra,
        };
        let plain = Options::default();
        // It picks its session itself, and its operand is a folder.
        let go = new(Some(U), Some("fix it"));
        let cases: &[Case] = &[
            (go, &plain, &["--prompt=fix it"]),
            (go, &more, &["--model", "opus", "--prompt=fix it"]),
            (
                Start::Resume("ses_1"),
                &more,
                &["--session", "ses_1", "--model", "opus"],
            ),
            (Start::Continue, &plain, &["--continue"]),
        ];
        for (start, opts, want) in cases {
            assert_eq!(argv(H, *start, opts), [&["opencode"], *want].concat(), "{start:?}");
        }
    }

    #[test]
    fn its_facts() {
        assert_eq!(Harness::from_app("opencode"), Some(H));
        // D38: `idle` ends its turn.
        assert!(!reports_done(Some("opencode")));
        // Its session comes from its hook alone: a `codex resume` that a Codex inside it reports is not its session.
        assert!(!H.owns_session_id() && !captures_session("opencode"));
        assert_eq!(H.unrecorded(), Unrecorded::Fresh);
        assert_eq!(typed_argv(H, SessionRef::Path("/s.jsonl")), None);
        // Its ids are no UUIDs, and its hook names one alone.
        assert_eq!(reported_argv(H, "ses_1aB"), ["opencode", "--session", "ses_1aB"]);
        assert_eq!(unix_install_dirs("/h", &[]).last().unwrap(), "/h/.opencode/bin");
    }

    #[test]
    fn its_composer() {
        plays(H, include_str!("../../../tests/fixtures/composers/opencode.json"));
    }

    /// The version decides, not the install: 1 is never told of a 2, whose package is another.
    #[test]
    fn its_version_source_follows_the_version() {
        let one = "https://registry.npmjs.org/opencode-ai/latest";
        let two = "https://opencode.ai/update/api/latest/cli/npm";
        for (installed, want) in [("1.19.6", one), ("", one), ("2.0.0", two), ("3.1.0", two)] {
            let want = (want.to_owned(), Some("version"));
            assert_eq!(source(H, NPM_FILE, installed, None), want, "{installed}");
        }
    }

    /// Two programs of one name, each with a first version of its own.
    #[test]
    fn each_of_the_two_has_its_first_version() {
        let first = [0, 1, 2, 3].map(|major| H.min_version(major));
        assert_eq!(first[..2], [Version(1, 15, 0); 2]);
        assert_eq!(first[2..], [Version(2, 1, 0); 2]);
        for (installed, needed) in [("1.14.9", "1.15.0"), ("2.0.32", "2.1.0")] {
            let warning = too_old(H, version::find(installed).as_ref()).expect(installed);
            assert!(warning.contains(&format!("({needed} or newer does)")), "{warning}");
        }
        for fine in ["1.15.0", "1.19.6", "2.1.0"] {
            assert_eq!(too_old(H, version::find(fine).as_ref()), None, "{fine}");
        }
    }

    #[test]
    fn its_options_come_back() {
        let typed = [
            "/c",
            "--prompt",
            "--auto",
            "--session",
            "s1",
            "-m",
            "anthropic/claude",
            "--continue",
        ];
        assert_eq!(kept(H, &typed), ["-m", "anthropic/claude"]);
    }
}
