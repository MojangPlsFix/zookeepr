//! omp.
//!
//! Images: it attaches pasted image paths (#3506) and reads the clipboard on its own key too.

use std::path::Path;

use zookeepr_proto::skill::SkillTarget;
use zookeepr_vt::Color;

use super::{Hook, Published, SessionId, Setup, Spec, Unrecorded, Updates, Version, operand_prompt, session_id_launch};
use crate::agent::hooks::Roots;
use crate::agent::options::Arg;
use crate::term::look::{Around, Look, trim};
use crate::term::own_marks::Zones;

pub(super) const SPEC: Spec = Spec {
    key: "omp",
    composer: Some(composer),
    zones: Some(Zones::Closed),
    name: "omp",
    app_ids: &["omp", "oh-my-pi"],
    min_versions: &[Version(18, 10, 3)],
    reports_done: true,
    launch: session_id_launch,
    prompt: operand_prompt,
    // omp's resume takes an id prefix or a file in one word; it has no `--session`.
    resume: |value| vec![format!("--resume={value}")],
    resumes_by_path: true,
    session_id: SessionId::Launch,
    uuid_sessions: false,
    unrecorded: Unrecorded::Invalid,
    transcript: None,
    // No dir when it shares Pi's: one extension dir cannot tell the two apart.
    folder_vars: &[
        "PI_CODING_AGENT_DIR",
        "PI_CODING_AGENT_SESSION_DIR",
        "PI_CONFIG_DIR",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
    ],
    hook: Some((Hook::Extension, hook_dir)),
    packages: &["@oh-my-pi/pi-coding-agent"],
    own_version: None,
    options: &[
        ("--model", Arg::Name),
        ("--smol", Arg::Name),
        ("--slow", Arg::Name),
        ("--plan", Arg::Name),
        ("--models", Arg::Name),
        ("--preset", Arg::Name),
        ("--profile", Arg::Name),
        ("--tools", Arg::Name),
        ("--thinking", Arg::Word),
        ("--approval-mode", Arg::Word),
        ("--provider", Arg::Word),
        ("--auto-approve", Arg::Switch),
        ("--no-tools", Arg::Switch),
        ("--no-extensions", Arg::Switch),
        ("--no-skills", Arg::Switch),
        ("--no-rules", Arg::Switch),
        ("--no-context-files", Arg::Switch),
        ("--no-lsp", Arg::Switch),
        ("--no-pty", Arg::Switch),
        ("--offline", Arg::Switch),
        ("--untrusted-project", Arg::Switch),
        ("--no-judge", Arg::Switch),
        ("--no-spotlight", Arg::Switch),
        ("--max-cost", Arg::Name),
        ("--warn-cost", Arg::Name),
        ("--add-dir", Arg::Folder),
        ("--api-key", Arg::Skipped),
        ("--system-prompt", Arg::Skipped),
        ("--system-prompt-template", Arg::Skipped),
        ("--append-system-prompt", Arg::Skipped),
        ("--agent-name", Arg::Skipped),
        ("--goal", Arg::Skipped),
        ("--session", Arg::Skipped),
        ("--session-id", Arg::Skipped),
        ("--session-dir", Arg::Skipped),
        ("--fork", Arg::Skipped),
        ("--restore", Arg::Skipped),
        ("--provider-session-id", Arg::Skipped),
        ("--prompt-cache-key", Arg::Skipped),
        ("--config", Arg::Name),
        ("--hook", Arg::Name),
        ("-e", Arg::Name),
        ("--extension", Arg::Name),
        ("--trusted-extension", Arg::Name),
        ("--plugin-dir", Arg::Skipped),
        ("--skill", Arg::Skipped),
        ("--skills", Arg::Skipped),
        ("--only-mcp", Arg::Name),
        ("--export", Arg::Skipped),
        ("--mode", Arg::Skipped),
        ("--cwd", Arg::Skipped),
        ("--alias", Arg::Skipped),
        ("--max-time", Arg::Skipped),
        ("--output-schema", Arg::Skipped),
        ("--output-schema-mode", Arg::Skipped),
        ("--service-tier", Arg::Skipped),
        ("--prewalk-into", Arg::Skipped),
        ("--plan-yolo-into", Arg::Skipped),
        ("--spinner-interval", Arg::Skipped),
        ("--max-fps", Arg::Skipped),
        ("--motion", Arg::Skipped),
        ("--prepaint", Arg::Skipped),
    ],
    skill: SkillTarget::Agents,
    install_dir: None,
    joined_values: false,
    parent_session_env: None,
    statusline: false,
    shared_daemon: false,
    operand_commands: &[],
    prompt_signs: &[],
    runs,
    updates: Some(Updates {
        source: published,
        settings: None,
        argv: &["update"],
    }),
    retired: false,
};

/// Behind the prompt of the shape chosen for it ([`SHAPES`]), or between two lines (`pi`), with a hint on keys at the right
/// or a suggested message, which is written in the colour of the mark in the status line: tried with 19.8.14. It leaves
/// the cursor behind text it puts there itself.
fn composer(around: &Around) -> Look {
    let shape = SHAPES.iter().find(|(prompt, _)| around.in_input(prompt));
    let single = match shape {
        Some(&(prompt, edge)) => {
            let edge = |row: Option<String>| edge.is_some_and(|edge| row.is_some_and(|row| row.starts_with(edge)));
            around.before == prompt
                && !(edge(around.above(1)) || edge(around.below(1)))
                && (around.ruled() || !around.goes_on_below(prompt))
        }
        None if around.before.starts_with("│  ") => false,
        None if around.framed() => around.before == " " && around.ruled(),
        None => return Look::Unknown,
    };
    if !single {
        return Look::Text;
    }
    let mut rest = around.rest.clone();
    // The right side of a shape that closes its rows.
    while rest.last().is_some_and(|cell| "─╯▌".contains(cell.text.as_str())) {
        rest.pop();
    }
    trim(&mut rest);
    if rest.is_empty() || around.far_right() {
        return Look::Empty;
    }
    let mark = [around.cells_above(1), around.cells_below(1), around.cells_below(2)]
        .into_iter()
        .flatten()
        .find_map(|row| row.into_iter().find(|cell| MARKS.contains(&cell.text.as_str())));
    // At work it shows another one, and without colours all looks the same.
    let Some(mark) = mark.filter(|mark| mark.color != Color::Default) else {
        return Look::Hint;
    };
    if rest.iter().all(|cell| cell.blank() || cell.color == mark.color) {
        Look::Empty
    } else {
        Look::Text
    }
}

/// The prompts its composer's shapes have, and what begins their other rows where those have an edge.
const SHAPES: [(&str, Option<char>); 4] = [("╰─ ", Some('│')), ("❯ ", None), ("▐ ", Some('▐')), ("▎ ", Some('▎'))];
/// Its mark in the status line, dim while it waits.
const MARKS: [&str; 2] = ["π", "󰵗"];

/// `omp update` resolves every install's version from the npm registry, by its channel's dist-tag. A canary build is
/// on the canary channel.
fn published(setup: &Setup<'_>) -> Published {
    let canary = setup
        .version
        .and_then(|version| version.pre())
        .is_some_and(|pre| pre.starts_with("canary"));
    Published {
        url: "https://registry.npmjs.org/-/package/@oh-my-pi/pi-coding-agent/dist-tags",
        field: Some(if canary { "canary" } else { "latest" }),
    }
}

fn hook_dir(roots: &Roots) -> Option<&Path> {
    roots.omp.as_deref()
}

/// `!…` runs in a shell, `$ …` and `$$ …` as Python; not a `$ …` that looks like a line copied from a shell, by the list in
/// its `input-controller.ts` (19.9.0).
fn runs(text: &str) -> bool {
    let Some(code) = super::trimmed(text).strip_prefix('$') else {
        return super::runs_bang(text);
    };
    let hidden = code.strip_prefix('$');
    let code = hidden.unwrap_or(code);
    code.starts_with([' ', '\t', '\n', '\r']) && (hidden.is_some() || !is_shell_line(code.trim()))
}

fn is_shell_line(code: &str) -> bool {
    const PROGRAMS: [&str; 13] = [
        "cd", "sudo", "git", "bun", "npm", "pnpm", "yarn", "node", "cargo", "go", "make", "docker", "kubectl",
    ];
    let line = code.lines().next().unwrap_or_default();
    let program = line.split_whitespace().next().unwrap_or_default();
    let python = program.strip_prefix("python");
    ["/", "./", "../", "~/"].iter().any(|path| line.starts_with(path))
        || PROGRAMS.contains(&program)
        || python.is_some_and(|version| version.chars().all(|c| c.is_ascii_digit()))
        || line
            .split_whitespace()
            .any(|word| matches!(word, "&&" | "||" | "|" | "2>&1" | "<" | ">" | "<<" | ">>" | "<>" | "><"))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Case, NPM_FILE, U, kept, new, plays, source};
    use super::super::*;
    use super::{Around, Look};

    const H: Harness = Harness::Omp;

    #[test]
    fn its_arguments() {
        let plain = Options::default();
        let cases: &[Case] = &[
            (new(Some(U), None), &plain, &["--session-id", U]),
            (Start::Resume(U), &plain, &["--session-id", U]),
            (Start::Continue, &plain, &["--continue"]),
        ];
        for (start, opts, want) in cases {
            assert_eq!(argv(H, *start, opts), [&["omp"], *want].concat(), "{start:?}");
        }
    }

    #[test]
    fn its_facts() {
        for app in ["omp", "oh-my-pi"] {
            assert_eq!(Harness::from_app(app), Some(H));
            assert!(reports_done(Some(app)));
        }
        assert_eq!(H.min_version(18), Version(18, 10, 3));
        assert!(H.owns_session_id());
        assert_eq!(H.unrecorded(), Unrecorded::Invalid);
        assert!(typed_argv(H, SessionRef::Path("/s.jsonl")).is_some());
    }

    #[test]
    fn its_composers() {
        plays(H, include_str!("../../../tests/fixtures/composers/omp.json"));
        plays(H, include_str!("../../../tests/fixtures/composers/omp_shapes.json"));
    }

    /// Without a mark whose colour its hints have, or without colours, nobody can say whose the text behind the cursor is.
    #[test]
    fn a_text_behind_its_cursor_may_be_a_hint() {
        for (row, status, look) in [
            ("\x1b[38;5;8mnext", " \x1b[38;5;8mπ\x1b[0m · model", Look::Empty),
            ("half", " \x1b[38;5;8mπ\x1b[0m · model", Look::Text),
            ("\x1b[38;5;8mnext", " \x1b[38;5;8m⠙\x1b[0m · model", Look::Hint),
            ("next", " π · model", Look::Hint),
            ("", " model", Look::Empty),
        ] {
            let mut vt = zookeepr_vt::Terminal::new(40, 6, zookeepr_vt::Hooks::new()).unwrap();
            vt.write(format!("❯ {row}\x1b[0m\r\n{status}\x1b[1;3H").as_bytes());
            assert_eq!(super::composer(&Around::of(&vt).unwrap()), look, "{row:?} {status:?}");
        }
    }

    #[test]
    fn its_version_source_follows_the_channel() {
        assert_eq!(source(H, NPM_FILE, "19.8.10", None).1, Some("latest"));
        assert_eq!(source(H, NPM_FILE, "19.4.11-canary.1", None).1, Some("canary"));
    }

    #[test]
    fn its_options_and_restrictions_come_back() {
        let typed = [
            "--profile=work",
            "--thinking",
            "max",
            "--api-key",
            "k",
            "--resume=abc",
            "--approval-mode=write",
            "@notes.md",
        ];
        assert_eq!(
            kept(H, &typed),
            ["--profile=work", "--thinking", "max", "--approval-mode=write"]
        );
        // What takes services or spending away too.
        for typed in [
            &["--config", "careful.yml", "--only-mcp", "docs", "--no-extensions"][..],
            &[
                "--offline",
                "--no-judge",
                "--no-spotlight",
                "--no-pty",
                "--no-lsp",
                "--no-skills",
                "--no-rules",
                "--no-context-files",
                "--max-cost=2.50",
                "--warn-cost",
                "1",
            ],
        ] {
            assert_eq!(kept(H, typed), typed);
        }
    }
}
