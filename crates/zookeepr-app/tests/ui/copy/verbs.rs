//! COPY action titles and buttons start with a verb (AC-COPY-03).

use super::*;

/// Imperative verbs an action title or button label may start with (AC-COPY-03): the statement's examples and
/// the other verbs the app's actions use. A new verb is added here; a noun never is.
const VERBS: [&str; 48] = [
    "Close", "Open", "New", "Create", "Edit", "Rename", "Move", "Remove", "Next", "Previous", "Add", "Search",
    "Reload", "Restart", "Resume", "Start", "Quit", "Save", "Cancel", "Choose", "Hide", "Show", "Reset", "Set up",
    "Update", "Manage", "Filter", "Focus", "Toggle", "Zoom", "Scroll", "Find", "Check", "Compare", "Stage", "Unstage",
    "Give", "Copy", "Comment", "Mark", "Ask", "Reopen", "Pin", "Unpin", "Clear", "Enter", "Leave", "Undo",
];

fn starts_with_verb(label: &str) -> bool {
    VERBS
        .iter()
        .any(|v| label == *v || label.strip_prefix(v).is_some_and(|rest| rest.starts_with(' ')))
}

/// The `[copy]` row templates of the `<Setting>: <value>` shape (`Zoom: {percent} %`), as (prefix, suffix)
/// around their one placeholder.
fn choice_templates() -> Vec<(String, String)> {
    let copy = Spec::get().raw["copy"].as_table().expect("[copy]");
    copy.values()
        .filter_map(|v| v.as_str())
        .filter_map(|t| {
            let (prefix, rest) = t.split_once('{')?;
            let (var, suffix) = rest.split_once('}')?;
            let label = prefix.strip_suffix(": ")?;
            let shaped = label.starts_with(char::is_uppercase)
                && !label.contains(['{', '}'])
                && var.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                && !suffix.contains('{');
            shaped.then(|| (prefix.to_owned(), suffix.to_owned()))
        })
        .collect()
}

/// A choice row: a value to pick, built from a `Label: value` template, not an action (exempt from AC-COPY-03).
fn choice_row(title: &str, templates: &[(String, String)]) -> bool {
    templates
        .iter()
        .any(|(p, s)| title.len() > p.len() + s.len() && title.starts_with(p.as_str()) && title.ends_with(s.as_str()))
}

/// The chrome lines of `shot`'s palette, key legends left out.
fn palette_lines(shot: &Shot) -> Vec<String> {
    assert!(
        !shot.ids_matching("palette.row:").is_empty(),
        "{}: no palette rows",
        shot.scenario
    );
    shot.text().flow().into_iter().filter(|l| !chord(l)).collect()
}

/// Command palette rows: the Actions group, up to the next heading.
fn palette_actions_start_with_a_verb(name: &str, scenario: &str) {
    case(name, Some("AC-COPY-03"), scenario, "text", || {
        let mut bad = Vec::new();
        let shot = Scenario::new(scenario).render();
        let flow = palette_lines(&shot);
        let actions = copy("group_actions");
        let headings = [
            copy("group_actions"),
            copy("group_worktrees"),
            copy("group_local"),
            copy("group_remote"),
        ];
        let start = flow
            .iter()
            .position(|l| *l == actions)
            .unwrap_or_else(|| panic!("{scenario}: no {actions:?} heading in {flow:?}"));
        let titles: Vec<&String> = flow[start + 1..].iter().take_while(|l| !headings.contains(l)).collect();
        assert!(titles.len() > 3, "{scenario}: palette action titles {titles:?}");
        for heading in flow.iter().filter(|l| headings.contains(l)) {
            if starts_with_verb(heading) {
                bad.push(format!("{scenario}: header {heading:?} is not a noun"));
            }
        }
        let templates = choice_templates();
        assert!(templates.len() >= 3, "choice row templates: {templates:?}");
        bad.extend(
            titles
                .iter()
                .filter(|t| !starts_with_verb(t) && !choice_row(t, &templates))
                .map(|t| format!("{scenario}: action {t:?}")),
        );
        assert!(bad.is_empty(), "not verb-first (AC-COPY-03): {bad:#?}");
    });
}

/// Buttons of the Edit modal and the confirmation dialog.
fn buttons_start_with_a_verb(name: &str, scenario: &str, prefix: &str) {
    case(name, Some("AC-COPY-03"), scenario, "text", || {
        let mut bad: Vec<String> = Vec::new();
        let shot = Scenario::new(scenario).render();
        let flow = shot.text().flow();
        let buttons = shot.ids_matching(prefix).len();
        assert!(buttons >= 2, "{scenario}: {buttons} buttons");
        let labels: Vec<&String> = flow
            .iter()
            .filter(|l| {
                [
                    copy("modal_cancel"),
                    copy("modal_save"),
                    copy("confirm_action_close_tab"),
                ]
                .contains(l)
            })
            .collect();
        assert_eq!(
            labels.len(),
            buttons,
            "{scenario}: button labels {labels:?} in {flow:?}"
        );
        bad.extend(
            labels
                .iter()
                .filter(|l| !starts_with_verb(l))
                .map(|l| format!("{scenario}: button {l:?}")),
        );
        assert!(bad.is_empty(), "not verb-first (AC-COPY-03): {bad:#?}");
    });
}

#[test]
fn ac_copy_03_action_titles_and_buttons_start_with_a_verb() {
    palette_actions_start_with_a_verb(
        "ac_copy_03_action_titles_and_buttons_start_with_a_verb",
        "s-palette-empty",
    );
}

#[test]
fn ac_copy_03_the_f3_palettes_actions_start_with_a_verb() {
    palette_actions_start_with_a_verb("ac_copy_03_the_f3_palettes_actions_start_with_a_verb", "f3-palette");
}

#[test]
fn ac_copy_03_the_edit_modals_buttons_start_with_a_verb() {
    buttons_start_with_a_verb(
        "ac_copy_03_the_edit_modals_buttons_start_with_a_verb",
        "c3-edit-project",
        "modal.btn:",
    );
}

#[test]
fn ac_copy_03_the_dialogs_buttons_start_with_a_verb() {
    buttons_start_with_a_verb(
        "ac_copy_03_the_dialogs_buttons_start_with_a_verb",
        "s-confirm-shell-child",
        "dialog.btn:",
    );
}
