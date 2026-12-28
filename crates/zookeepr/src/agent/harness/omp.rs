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
    hook: Some((Hook::Extension, hook_dir)),
    packages: &["@oh-my-pi/pi-coding-agent"],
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
    parent_session_env: None,
    statusline: false,
    shared_daemon: false,
    operand_commands: &[],
    at_prompt_is_file: false,
    updates: Some(Updates {
        source: published,
        settings: None,
        argv: &["update"],
    }),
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
