//! COPY area (TEST-PLAN §3.8 `text`, §3.5 `golden`): sentence case (AC-COPY-01), no uppercase micro-labels
//! (AC-COPY-02), no `!` or `please` (AC-COPY-05), no forbidden phrase (AC-COPY-06), fixture realism (AC-COPY-07)
//! and every bound `[copy]` string verbatim (AC-COPY-10) on every available mockup scenario, one test each;
//! verbs first (AC-COPY-03), placeholders (AC-COPY-08), one state per full frame (AC-COPY-11) and an unmarked
//! normal state (AC-COPY-12).

use std::time::{Duration, UNIX_EPOCH};

use gpui::AppContext as _;
use zookeepr_app::{
    ui::{
        agents::{AgentsView, PanelAgents},
        clock::WallClock,
        palette::PaletteView,
    },
    vm::{
        agents::{Session, agents, by_recency},
        metrics::ZoomStep,
        palette::{Mode, Palette, PaletteItem},
        sections::Caps,
        session::{item as session_item, rank},
        tabs::{Harness, TabStatus},
    },
};

use crate::harness::{
    Backend, Scenario, Spec, case,
    fake_core::try_real_id,
    fixture_data::ScenarioData,
    mockups,
    render::{Driver, Shot, new_context},
    scenario::Fixture,
    ui_dir,
};

fn copy(key: &str) -> String {
    Spec::get().raw["copy"][key]
        .as_str()
        .unwrap_or_else(|| panic!("ui-spec has no copy.{key}"))
        .to_owned()
}

fn copy_list(key: &str) -> Vec<String> {
    Spec::get().raw["copy"][key]
        .as_array()
        .unwrap_or_else(|| panic!("ui-spec has no copy.{key}"))
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// Whether `word` is one of `copy.proper_nouns` or a word of a multi-word one (`Claude Code`).
fn proper(word: &str) -> bool {
    copy_list("proper_nouns")
        .iter()
        .any(|p| p == word || p.split(' ').any(|w| w == word))
}

/// A key legend (`Ctrl+Shift+N`, `Ctrl+=`).
fn chord(word: &str) -> bool {
    ["Ctrl+", "Shift+", "Alt+", "Super+"]
        .iter()
        .any(|m| word.starts_with(m))
}

/// A data token rather than copy: one lowercase word built like a name (`md-language_rust`, `e7a8`,
/// `fix/login-firefox`), with a digit or a `-`, `_`, `/` or `.` in it.
fn identifier(line: &str) -> bool {
    !line.contains(' ')
        && line
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_/.#".contains(c))
        && line.chars().any(|c| c.is_ascii_digit() || "-_/.".contains(c))
}

/// Whether `want` is painted character for character: one read line, or consecutive pieces each painted as its
/// own line (GPUI shapes a line once per frame however often it is drawn, so a repeated piece is recorded once).
fn painted(want: &str, flow: &[String], lines: &[String]) -> bool {
    if flow.iter().any(|l| l == want) {
        return true;
    }
    // reach[i]: `want[..i]` is a sequence of painted lines.
    let mut reach = vec![false; want.len() + 1];
    reach[0] = true;
    for i in 0..want.len() {
        if !reach[i] {
            continue;
        }
        for line in lines.iter().filter(|l| !l.is_empty()) {
            if want[i..].starts_with(line.as_str()) {
                reach[i + line.len()] = true;
            }
        }
    }
    reach[want.len()]
}

/// A word of a chrome line with the punctuation around it removed.
fn bare(word: &str) -> &str {
    word.trim_matches(|c: char| matches!(c, '.' | ',' | '?' | '!' | ':' | ';' | '…' | '(' | ')' | '"' | '\''))
}

/// AC-COPY-01: sentence case. A line starts with a capital letter or a proper noun; later words are lowercase
/// unless they are proper nouns, user data, branches or paths. A sentence begins again after `.`, `?` or `!`.
fn sentence_case(line: &str, data: &ScenarioData) -> Result<(), String> {
    if data.is_data(line) || !line.starts_with(char::is_alphabetic) || chord(line) || identifier(line) {
        return Ok(());
    }
    let mut start = true;
    for raw in line.split_whitespace() {
        let word = bare(raw);
        let exempt = word.is_empty()
            || proper(word)
            || data.has_word(word)
            || data.is_branch(word)
            || chord(word)
            || word.starts_with("~/")
            || word.starts_with(r"~\")
            || !word.starts_with(char::is_alphabetic);
        if !exempt {
            let first_upper = word.starts_with(char::is_uppercase);
            if start && !first_upper {
                return Err(format!("{line:?}: {word:?} starts a sentence in lowercase"));
            }
            if !start && word.chars().any(char::is_uppercase) {
                return Err(format!("{line:?}: {word:?} is capitalised mid-sentence"));
            }
        }
        start = raw.ends_with(['.', '?', '!']);
    }
    Ok(())
}

/// AC-COPY-02: no chrome run of two or more letters in capitals, except `copy.proper_nouns` acronyms. A line that
/// is user data (an agent's status message, a name) is not chrome, nor is a word of one.
fn no_caps_label(line: &str, data: &ScenarioData) -> Result<(), String> {
    if data.is_data(line) {
        return Ok(());
    }
    for raw in line.split_whitespace() {
        if data.has_word(bare(raw)) || data.is_branch(bare(raw)) || chord(raw) {
            continue;
        }
        for letters in raw
            .split(|c: char| !c.is_alphabetic())
            .filter(|w| w.chars().count() >= 2)
        {
            if letters.chars().all(char::is_uppercase) && !proper(letters) {
                return Err(format!("{line:?}: {letters:?} is an uppercase label"));
            }
        }
    }
    Ok(())
}

/// Whether `phrase` occurs in `line` as whole words.
fn has_phrase(line: &str, phrase: &str) -> bool {
    line.match_indices(phrase).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + phrase.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// AC-COPY-05 and AC-COPY-06: no `!` (the blocked status glyph is a glyph run, not copy), no `please`, no
/// `copy.forbidden_phrases` entry.
fn no_forbidden_copy(shot: &Shot) -> Vec<String> {
    let blocked = Spec::get().raw["status"]["blocked"]["size"]
        .as_integer()
        .map(|s| s as f32);
    let phrases = copy_list("forbidden_phrases");
    let mut bad = Vec::new();
    for run in shot.text().text_runs() {
        if run.text.contains('!') && !(run.text == "!" && Some(run.size) == blocked) {
            bad.push(format!("AC-COPY-05: {:?} contains `!`", run.line));
        }
    }
    for line in shot.text().flow() {
        if line.to_lowercase().contains("please") {
            bad.push(format!("AC-COPY-05: {line:?} says please"));
        }
        for phrase in phrases.iter().filter(|p| has_phrase(&line, p)) {
            bad.push(format!("AC-COPY-06: {line:?} contains {phrase:?}"));
        }
    }
    bad
}

/// AC-COPY-07, painted part: no `copy.realism_forbidden` marker, accounts only from `copy.fixture_accounts`, and
/// no displayed minute age of 10 or more that is a multiple of 10.
fn realistic_painted(shot: &Shot) -> Vec<String> {
    let markers = copy_list("realism_forbidden");
    let accounts = copy_list("fixture_accounts");
    let mut bad = Vec::new();
    for line in shot.text().flow() {
        let lower = line.to_lowercase();
        bad.extend(
            markers
                .iter()
                .filter(|m| lower.contains(m.as_str()))
                .map(|m| format!("AC-COPY-07: {line:?} has {m:?}")),
        );
        for word in line.split_whitespace().map(bare) {
            if word.contains('@') && word.contains('.') && !accounts.iter().any(|a| a == word) {
                bad.push(format!(
                    "AC-COPY-07: account {word:?} is not a copy.fixture_accounts entry"
                ));
            }
            if let Some(n) = word.strip_suffix('m').and_then(|n| n.parse::<u32>().ok())
                && n >= 10
                && n % 10 == 0
            {
                bad.push(format!("AC-COPY-07: age {word:?} is a round number"));
            }
        }
    }
    bad
}

/// The `[copy]` strings each mockup scenario shows (AC-COPY-10), templates filled with the fixture's values.
fn bound(scenario: &str) -> Vec<String> {
    let fill = |key: &str, pairs: &[(&str, &str)]| {
        pairs
            .iter()
            .fold(copy(key), |text, (k, v)| text.replace(&format!("{{{k}}}"), v))
    };
    let tree = || vec![copy("panel_filter_placeholder"), copy("section_projects")];
    let modal = |title: String, primary: &str| {
        let mut v = vec![title, copy("modal_cancel"), copy(primary)];
        v.extend(
            [
                "modal_icon_label",
                "modal_colour_label",
                "modal_custom_icon",
                "modal_custom_colour",
            ]
            .map(copy),
        );
        v
    };
    match scenario {
        "c3-main" | "c3-keyboard" => tree(),
        // The query `log` replaces the placeholder.
        "c3-filter" => vec![copy("section_projects")],
        "c3-collapsed" => vec![],
        "c3-rename" => {
            let mut v = modal(
                fill("modal_new_group", &[("project", "zookeepr")]),
                "modal_create_group",
            );
            v.push(fill("error_duplicate_group", &[("name", "Experiments")]));
            v
        }
        "c3-edit-project" => modal(copy("modal_edit_project"), "modal_save"),
        "c3-edit-worktree" => vec![copy("modal_rename_worktree"), copy("modal_cancel"), copy("modal_save")],
        "c3-edit-custom-icon" => vec![
            copy("modal_choose_image"),
            copy("modal_colour_label"),
            copy("modal_custom_colour"),
            copy("modal_cancel"),
            copy("modal_save"),
        ],
        "c3-edit-custom-color" => vec![copy("modal_colour_label"), copy("modal_cancel"), copy("modal_save")],
        "f3-palette" => vec![copy("group_actions"), copy("group_worktrees")],
        "f3-new-worktree" => vec![
            copy("palette_new_worktree_path"),
            fill("create_branch_row", &[("name", "login-fix"), ("base", "origin/main")]),
            fill("create_branch_from_row", &[("name", "login-fix")]),
            copy("group_local"),
            copy("group_remote"),
            copy("open_worktree_end"),
        ],
        "f3-reuse" => vec![
            copy("palette_new_worktree_path"),
            copy("group_local"),
            copy("group_remote"),
            copy("open_worktree_end"),
        ],
        "f3-empty" => vec![
            copy("empty_projects"),
            copy("empty_projects_action"),
            copy("section_projects"),
        ],
        // The query `plan` replaces the palette placeholder; the panel behind keeps its filter and header.
        "f3-go-to-session" => tree(),
        "f3-confirm" => vec![
            copy("confirm_title_working"),
            fill(
                "confirm_body_working",
                &[("harness", "Codex"), ("worktree", "Login rework")],
            ),
            copy("modal_cancel"),
            copy("confirm_action_close_tab"),
        ],
        // The page's heading, intro and targets (the rows' statuses depend on the core under test).
        "s4-skills" | "s4-skills-installed" => ["skills_title", "skills_about", "skills_target_claude"]
            .map(copy)
            .to_vec(),
        other => panic!("AC-COPY-10: no [copy] binding for {other}"),
    }
}

pub(crate) fn copy_audit(name: &str, scenario: &str) {
    case(name, Some("AC-COPY-01"), scenario, "text", || {
        let shot = Scenario::new(scenario).render();
        let data = ScenarioData::of(scenario);
        let flow = shot.text().flow();
        assert!(!flow.is_empty(), "{scenario}: no painted text");
        let mut bad: Vec<String> = Vec::new();
        for line in &flow {
            bad.extend(sentence_case(line, &data).err().map(|e| format!("AC-COPY-01: {e}")));
            bad.extend(no_caps_label(line, &data).err().map(|e| format!("AC-COPY-02: {e}")));
        }
        bad.extend(no_forbidden_copy(&shot));
        bad.extend(realistic_painted(&shot));
        let lines = shot.text().raw_lines();
        for want in bound(scenario) {
            if !painted(&want, &flow, &lines) {
                bad.push(format!("AC-COPY-10: {want:?} is not painted verbatim"));
            }
        }
        assert!(bad.is_empty(), "{scenario}: {bad:#?}\npainted: {flow:#?}");
    });
}

const COVERED: [&str; 17] = [
    "c3-main",
    "c3-filter",
    "c3-collapsed",
    "c3-keyboard",
    "c3-rename",
    "c3-edit-project",
    "c3-edit-worktree",
    "c3-edit-custom-icon",
    "c3-edit-custom-color",
    "f3-palette",
    "f3-go-to-session",
    "f3-new-worktree",
    "f3-reuse",
    "f3-empty",
    "f3-confirm",
    "s4-skills",
    "s4-skills-installed",
];

#[test]
fn ac_copy_01_02_05_06_07_10_11_cover_every_mockup_scenario() {
    mockups::assert_covers_every_mockup("AC-COPY-01/02/05/06/07/10/11", &COVERED);
}

/// Minutes since the epoch of `2026-12-13T14:30:00+00:00` (UTC offsets only).
fn minutes(stamp: &str) -> Option<i64> {
    let (date, time) = stamp.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut t = time.get(..5)?.split(':').map(|p| p.parse::<i64>().ok());
    let (hh, mm) = (t.next()??, t.next()??);
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 1440 + hh * 60 + mm)
}

fn walk_fixture(
    value: &toml::Value,
    key: &str,
    file: &str,
    now: Option<i64>,
    round_checked: bool,
    bad: &mut Vec<String>,
) {
    let markers = copy_list("realism_forbidden");
    match value {
        toml::Value::String(s) => {
            let lower = s.to_lowercase();
            bad.extend(
                markers
                    .iter()
                    .filter(|m| lower.contains(m.as_str()))
                    .map(|m| format!("{file}: {key} {s:?} has {m:?}")),
            );
            if key == "account" && !copy_list("fixture_accounts").contains(s) {
                bad.push(format!("{file}: account {s:?} is not a copy.fixture_accounts entry"));
            }
            if round_checked
                && key == "since"
                && let (Some(now), Some(then)) = (now, minutes(s))
            {
                let age = now - then;
                if (10..60).contains(&age) && age % 10 == 0 {
                    bad.push(format!("{file}: since {s:?} shows a round {age}m"));
                }
            }
        }
        toml::Value::Integer(n) if round_checked && ["used_pct", "ahead", "behind"].contains(&key) => {
            if *n >= 10 && n % 10 == 0 {
                bad.push(format!("{file}: {key} = {n} is a multiple of 10"));
            }
        }
        toml::Value::Array(items) => items
            .iter()
            .for_each(|v| walk_fixture(v, key, file, now, round_checked, bad)),
        toml::Value::Table(t) => t
            .iter()
            .for_each(|(k, v)| walk_fixture(v, k, file, now, round_checked, bad)),
        _ => {}
    }
}

#[test]
fn ac_copy_07_fixture_strings_are_realistic() {
    case(
        "ac_copy_07_fixture_strings_are_realistic",
        Some("AC-COPY-07"),
        "c3-main",
        "unit",
        || {
            let dir = ui_dir().join("fixtures");
            let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
                .expect("fixtures")
                .chain(std::fs::read_dir(dir.join("scenarios")).expect("scenarios"))
                .filter_map(|e| Some(e.ok()?.path()))
                .filter(|p| p.extension().is_some_and(|e| e == "toml"))
                .collect();
            files.sort();
            assert!(files.len() > 3, "no fixture files under {}", dir.display());
            let mut bad = Vec::new();
            for path in files {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
                let table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
                let now = table
                    .get("clock")
                    .and_then(|c| c.get("now"))
                    .and_then(|n| n.as_str())
                    .and_then(minutes)
                    .or_else(|| minutes("2026-12-13T14:32:00+00:00"));
                // `s-usage-thresholds` sits on the 80 % / 90 % boundaries by design.
                let round_checked = name != "s-usage-thresholds.toml";
                walk_fixture(&toml::Value::Table(table), "", &name, now, round_checked, &mut bad);
            }
            assert!(bad.is_empty(), "fixture realism (AC-COPY-07): {bad:#?}");
        },
    );
}

/// Imperative verbs an action title or button label may start with (AC-COPY-03): the statement's examples and
/// the other verbs the app's actions use. A new verb is added here; a noun never is.
const VERBS: [&str; 30] = [
    "Close", "Open", "New", "Create", "Edit", "Rename", "Move", "Remove", "Next", "Previous", "Add", "Go to", "Reload",
    "Restart", "Resume", "Start", "Quit", "Save", "Cancel", "Choose", "Hide", "Show", "Reset", "Install", "Update",
    "Manage", "Filter", "Focus", "Toggle", "Zoom",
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

#[test]
fn ac_copy_03_action_titles_and_buttons_start_with_a_verb() {
    case(
        "ac_copy_03_action_titles_and_buttons_start_with_a_verb",
        Some("AC-COPY-03"),
        "s-palette-empty",
        "text",
        || {
            let mut bad = Vec::new();
            // Command palette rows: the Actions group, up to the next heading.
            for scenario in ["s-palette-empty", "f3-palette"] {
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
            }
            // Buttons of the Edit modal and the confirmation dialog.
            for (scenario, prefix) in [
                ("c3-edit-project", "modal.btn:"),
                ("s-confirm-shell-child", "dialog.btn:"),
            ] {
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
            }
            assert!(bad.is_empty(), "not verb-first (AC-COPY-03): {bad:#?}");
        },
    );
}

#[test]
fn ac_copy_08_placeholders_are_the_copy_strings() {
    case(
        "ac_copy_08_placeholders_are_the_copy_strings",
        Some("AC-COPY-08"),
        "c3-main",
        "text",
        || {
            let max = Spec::get().raw["limits"]["placeholder_max_chars"]
                .as_integer()
                .expect("limits.placeholder_max_chars") as usize;
            // The branch field's placeholder shows before anything is typed: f3-new-worktree up to its first step.
            let mut empty = Scenario::new("f3-new-worktree");
            empty.fixture.step.truncate(1);
            let cases = [
                (Scenario::new("c3-main").render(), copy("panel_filter_placeholder")),
                (empty.step("query empty", |_| {}).render(), copy("branch_placeholder")),
            ];
            for (shot, placeholder) in &cases {
                assert!(
                    placeholder.chars().count() <= max,
                    "{placeholder:?} is longer than {max} characters"
                );
                let flow = shot.text().flow();
                assert!(
                    flow.contains(placeholder),
                    "{}: {placeholder:?} not painted in {flow:?}",
                    shot.scenario
                );
                // No chord in any field: the scenarios paint no key legend at all.
                let chords: Vec<&String> = flow.iter().filter(|l| l.split_whitespace().any(chord)).collect();
                assert!(chords.is_empty(), "{}: chords {chords:?}", shot.scenario);
            }
            let f3 = Scenario::new("f3-new-worktree").render();
            assert!(
                !f3.text().has(&copy("branch_placeholder")),
                "the placeholder stays once a branch name is typed"
            );
        },
    );
}

#[test]
fn ac_copy_12_normal_state_is_unmarked() {
    case(
        "ac_copy_12_normal_state_is_unmarked",
        Some("AC-COPY-12"),
        "c3-main",
        "text",
        || {
            let shot = Scenario::new("c3-main").render();
            let base = std::fs::read_to_string(ui_dir().join("fixtures/base-c3.toml")).expect("base-c3");
            let base: toml::Table = toml::from_str(&base).expect("base-c3 toml");
            let rows = |key: &str| base[key].as_array().cloned().unwrap_or_default();
            let mut bad = Vec::new();
            // Clean worktrees: no git counters, no "clean".
            let mut clean = 0;
            for w in rows("worktree") {
                let git = w.get("git");
                let n = |k: &str| git.and_then(|g| g.get(k)).and_then(|v| v.as_integer()).unwrap_or(0);
                let dirty = git
                    .and_then(|g| g.get("dirty"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let id = w["id"].as_str().unwrap_or_default();
                // Worktrees of other environments are not in this core.
                let Some(real) = try_real_id("base-c3", id) else {
                    continue;
                };
                let shown = shot.has_id(&format!("panel.tree.row:{real}"));
                if dirty || n("ahead") != 0 || n("behind") != 0 || !shown {
                    continue;
                }
                clean += 1;
                let git_id = format!("panel.tree.row.git:{real}");
                if shot.has_id(&git_id) {
                    bad.push(format!("clean worktree {id} paints {git_id}"));
                }
            }
            assert!(clean > 0, "c3-main shows no clean worktree");
            // Groups: only their lead, chevron, icon and name.
            for g in rows("group") {
                let Some(key) = try_real_id("base-c3", g["id"].as_str().unwrap_or_default()) else {
                    continue;
                };
                for b in shot
                    .ids
                    .iter()
                    .filter(|b| b.visible && b.id.ends_with(&format!(":{key}")))
                {
                    let part = b.id.split(':').next().unwrap_or_default();
                    if ![
                        "panel.tree.row",
                        "panel.tree.row.lead",
                        "panel.tree.row.chevron",
                        "panel.tree.row.icon",
                        "panel.tree.row.name",
                    ]
                    .contains(&part)
                    {
                        bad.push(format!("group {key} paints {}", b.id));
                    }
                }
            }
            // Idle shell tabs: their title only, no status glyph.
            for t in rows("tab") {
                let id = t["id"].as_str().unwrap_or_default();
                let idle_shell = t.get("kind").and_then(|k| k.as_str()) == Some("shell") && t.get("status").is_none();
                let Some(real) = try_real_id("base-c3", id) else {
                    continue;
                };
                if idle_shell && shot.has_id(&format!("tabs.tab.glyph:{real}")) {
                    bad.push(format!("idle shell tab {id} paints a status glyph"));
                }
            }
            // And no status word anywhere.
            for line in shot.text().flow() {
                for word in ["clean", "idle", "ok", "OK", "normal", "synced", "up to date"] {
                    if has_phrase(&line, word) {
                        bad.push(format!("{line:?} writes out {word:?}"));
                    }
                }
            }
            assert!(bad.is_empty(), "marked normal state (AC-COPY-12): {bad:#?}");
        },
    );
}

/// A painted word that is a relative time (`2m`, `1d`, `1w`).
fn is_age(word: &str) -> bool {
    word.strip_suffix(['m', 'h', 'd', 'w', 'y'])
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// The relative times painted in a frame, in paint order.
fn ages(dump: &crate::harness::text::TextDump) -> Vec<String> {
    dump.flow()
        .into_iter()
        .flat_map(|line| line.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        .filter(|word| is_age(word))
        .collect()
}

/// The sessions (`vm::agents::Session`) of data base `base` (`base-c3`, `base-f3`), every environment, from its
/// projects, worktrees and tabs with the fixture's own `since`; and the base's fixed clock in Unix ms.
fn fixture_sessions(base: &str) -> (Vec<Session>, u64) {
    let text = std::fs::read_to_string(ui_dir().join("fixtures").join(format!("{base}.toml"))).expect("base file");
    let table: toml::Table = toml::from_str(&text).expect("base toml");
    let rows = |key: &str| table[key].as_array().cloned().unwrap_or_default();
    let field = |row: &toml::Value, key: &str| row.get(key).and_then(toml::Value::as_str).map(str::to_owned);
    let stamp = |s: &str| minutes(s).expect("an RFC 3339 stamp") as u64 * 60_000;
    let now = stamp(table["clock"]["now"].as_str().expect("[clock] now"));
    let (projects, worktrees) = (rows("project"), rows("worktree"));
    let sessions = rows("tab")
        .iter()
        .map(|tab| {
            let id = |key: &str| field(tab, key).expect("a tab field");
            let worktree = worktrees
                .iter()
                .find(|w| field(w, "id") == Some(id("worktree")))
                .expect("the tab's worktree");
            let project = projects
                .iter()
                .find(|p| field(p, "id") == field(worktree, "project"))
                .expect("the worktree's project");
            let env = field(project, "env").expect("project env");
            let status = field(tab, "status").map(|word| match word.as_str() {
                "working" => TabStatus::Working,
                "blocked" => TabStatus::Blocked,
                "done" => TabStatus::Done,
                "idle" => TabStatus::Idle,
                "error" => TabStatus::Error,
                other => panic!("{base}: unknown status {other}"),
            });
            Session {
                env_label: match env.strip_prefix("wsl:") {
                    Some(distro) => format!("WSL · {distro}"),
                    None => "Windows".to_owned(),
                },
                env,
                stale: false,
                project: field(project, "id"),
                project_name: field(project, "name"),
                worktree: field(worktree, "id"),
                worktree_name: field(worktree, "name").expect("worktree name"),
                label: field(worktree, "name").expect("worktree name"),
                tab: id("id"),
                title: id("title"),
                harness: Harness::from_id(&id("harness")).expect("a harness"),
                agent: id("kind") == "agent",
                status,
                msg: field(tab, "msg"),
                since_ms: field(tab, "since")
                    .or_else(|| field(tab, "last_active"))
                    .map(|since| stamp(&since)),
            }
        })
        .collect();
    (sessions, now)
}

/// Sets the app clock (`ui::clock::WallClock`, the injected clock the lists read) to `at_ms` and returns what it
/// reads.
fn fixed_now(cx: &gpui::App, at_ms: u64) -> u64 {
    assert!(
        WallClock::set_test_now(cx, UNIX_EPOCH + Duration::from_millis(at_ms)),
        "the harness runs on the test dispatcher"
    );
    WallClock::of(cx).unix_ms()
}

/// The text dump of a window painting `build`'s view alone, as the harness paints a list of the app.
fn dump_of<V: gpui::Render + 'static>(
    scenario: &str,
    build: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> gpui::Entity<V>,
) -> crate::harness::text::TextDump {
    const WINDOW: (f32, f32) = (1280.0, 800.0);
    let backend = Backend::NoGpu;
    let (mut cx, missing) = new_context(backend);
    let notifies = std::rc::Rc::new(std::cell::Cell::new(0));
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), build);
    let fixture = Fixture {
        id: scenario.into(),
        available: "M3".into(),
        base: None,
        scene: "lists".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![1.0],
        clock: String::new(),
        step: Vec::new(),
    };
    let mut driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, notifies);
    driver.capture();
    driver.text_dump()
}

/// AC-COPY-09: relative times read the fixed clock (`2026-12-13T14:32`). The Agents list of `c3-main` shows its
/// agents' times `2m`, `11m`, `4m`, `38m`, `2h` against their fixture `since`; the Go to session rows of
/// `f3-go-to-session` (query `plan`) `2m`, `6m`, `25m` and, for the shell `nvim docs/PLAN.md`, `1d` (its
/// `last_active`); `f3-reuse` paints `5d` and `1w` from the branches' commit dates. The `2d` the criterion lists
/// for `f3-reuse` is the row `origin/hotfix/login-fix` of `f3-new-worktree` (`f3-reuse`'s query does not match it).
///
/// The two lists are fed the fixture's sessions at the fixed clock: FakeCore's real core stamps a status when the
/// program reports it, so through the root every agent reads `0m`. The branch ages are the root's.
#[test]
fn ac_copy_09_a_agent_and_session_times_from_the_fixed_clock() {
    case(
        "ac_copy_09_a_agent_and_session_times_from_the_fixed_clock",
        Some("AC-COPY-09"),
        "c3-main",
        "text",
        || {
            // c3-main: the Agents list of the selected environment, in the list's stable order.
            let (sessions, now) = fixture_sessions("base-c3");
            let ubuntu: Vec<Session> = sessions.into_iter().filter(|s| s.env == "wsl:Ubuntu").collect();
            let dump = dump_of("c3-main", |_, cx| {
                let now = fixed_now(cx, now);
                let model = cx.new(|_| PanelAgents::default());
                model.update(cx, |m, cx| {
                    m.set(ubuntu.clone(), "wsl:Ubuntu", now, cx);
                    m.compute(ZoomStep::DEFAULT, 700.0, 700.0, Caps::default());
                });
                cx.new(|cx| AgentsView::new(model, cx))
            });
            let age_of = |tab: &str| {
                match tab {
                    "t_update_ui_plan" => "2m",
                    "t_login_codex" => "11m",
                    "t_herdr_omp" => "4m",
                    "t_zk_codex" => "38m",
                    "t_dot_pi" => "2h",
                    other => panic!("c3-main: no expected time for {other}"),
                }
                .to_owned()
            };
            let listed: Vec<String> = agents(&ubuntu).iter().map(|s| age_of(&s.tab)).collect();
            assert_eq!(ages(&dump), listed, "c3-main Agents list: {:?}", dump.flow());
            let mut set = listed.clone();
            set.sort();
            assert_eq!(set, ["11m", "2h", "2m", "38m", "4m"]);

            // f3-go-to-session: the rows the query `plan` leaves, most recent first.
            let (sessions, now) = fixture_sessions("base-f3");
            let go_to = |now: u64| -> Vec<PaletteItem> {
                let items: Vec<PaletteItem> = by_recency(&sessions).iter().map(|s| session_item(s, now)).collect();
                rank("plan", &items).iter().map(|r| items[r.index].clone()).collect()
            };
            let titles: Vec<String> = go_to(now).iter().map(|i| i.title.to_string()).collect();
            assert_eq!(
                titles,
                [
                    "Update PLAN.md",
                    "Plan split-pane layout",
                    "Upgrade to 1.21.4",
                    "nvim docs/PLAN.md"
                ],
                "the rows of f3-go-to-session"
            );
            let dump = dump_of("f3-go-to-session", |_, cx| {
                let rows = go_to(fixed_now(cx, now));
                cx.new(|cx| PaletteView::new(Palette::open(Mode::GoToSession, rows), cx))
            });
            assert_eq!(
                ages(&dump),
                ["2m", "6m", "25m", "1d"],
                "f3-go-to-session: {:?}",
                dump.flow()
            );
        },
    );
}

/// The relative times of `scenario`'s rows through the root, minus `0m`: its Agents list behind the palette reads
/// `0m`, as the real core stamped those statuses when they were seeded.
fn branch_ages(scenario: &str) -> Vec<String> {
    let shot = Scenario::new(scenario).render();
    let mut ages = ages(shot.text());
    ages.retain(|age| age != "0m");
    ages
}

/// AC-COPY-09 through the root: the branch rows of `f3-reuse` read `5d` and `1w`, from the branches' commit dates
/// against the fixed clock.
#[test]
fn ac_copy_09_b_f3_reuse_branch_ages() {
    case(
        "ac_copy_09_b_f3_reuse_branch_ages",
        Some("AC-COPY-09"),
        "f3-reuse",
        "text",
        || {
            assert_eq!(branch_ages("f3-reuse"), ["5d", "1w"]);
        },
    );
}

/// AC-COPY-09 through the root: `origin/hotfix/login-fix` of `f3-new-worktree` reads `2d` (the criterion lists it
/// under `f3-reuse`, whose query does not match that branch).
#[test]
fn ac_copy_09_c_f3_new_worktree_branch_age() {
    case(
        "ac_copy_09_c_f3_new_worktree_branch_age",
        Some("AC-COPY-09"),
        "f3-new-worktree",
        "text",
        || {
            assert!(branch_ages("f3-new-worktree").contains(&"2d".to_owned()));
        },
    );
}

/// AC-COPY-11: one state per full-size frame, no specification or demo content, and the frame against its
/// approved baseline (advisory until approved).
pub(crate) fn one_state_per_frame(name: &str, scenario: &str) {
    case(name, Some("AC-COPY-11"), scenario, "golden", || {
        let shot = Scenario::new(scenario).render();
        let fixture = crate::harness::scenario::Fixture::load(scenario);
        let window = Spec::get().raw["metrics"]["window"].clone();
        let default = (
            window["width"].as_integer().unwrap_or(0) as f32,
            window["height"].as_integer().unwrap_or(0) as f32,
        );
        let want = fixture.size.map_or(default, |[w, h]| (w, h));
        assert_eq!(shot.logical, want, "{scenario}: not one full window frame");
        assert_eq!(
            shot.window_rect(),
            shot.bounds_of("window.root"),
            "{scenario}: the root fills the frame"
        );
        for demo in [
            "Working indicator frames",
            "frame",
            "caption",
            "Caption",
            "mockup",
            "Mockup",
        ] {
            let hits: Vec<String> = shot.text().flow().into_iter().filter(|l| has_phrase(l, demo)).collect();
            assert!(hits.is_empty(), "{scenario}: demo content {hits:?}");
        }
        shot.golden();
    });
}

#[test]
fn ac_copy_01_02_05_06_07_10_c3_main() {
    copy_audit("ac_copy_01_02_05_06_07_10_c3_main", "c3-main");
}

#[test]
fn ac_copy_01_02_05_06_07_10_c3_filter() {
    copy_audit("ac_copy_01_02_05_06_07_10_c3_filter", "c3-filter");
}

#[test]
fn ac_copy_01_02_05_06_07_10_c3_collapsed() {
    copy_audit("ac_copy_01_02_05_06_07_10_c3_collapsed", "c3-collapsed");
}

#[test]
fn ac_copy_01_02_05_06_07_10_c3_keyboard() {
    copy_audit("ac_copy_01_02_05_06_07_10_c3_keyboard", "c3-keyboard");
}

#[test]
fn ac_copy_01_02_05_06_07_10_c3_rename() {
    copy_audit("ac_copy_01_02_05_06_07_10_c3_rename", "c3-rename");
}

#[test]
fn ac_copy_01_02_05_06_07_10_c3_edit_project() {
    copy_audit("ac_copy_01_02_05_06_07_10_c3_edit_project", "c3-edit-project");
}

#[test]
fn ac_copy_01_02_05_06_07_10_c3_edit_worktree() {
    copy_audit("ac_copy_01_02_05_06_07_10_c3_edit_worktree", "c3-edit-worktree");
}

#[test]
fn ac_copy_01_02_05_06_07_10_c3_edit_custom_icon() {
    copy_audit("ac_copy_01_02_05_06_07_10_c3_edit_custom_icon", "c3-edit-custom-icon");
}

#[test]
fn ac_copy_01_02_05_06_07_10_c3_edit_custom_color() {
    copy_audit("ac_copy_01_02_05_06_07_10_c3_edit_custom_color", "c3-edit-custom-color");
}

#[test]
fn ac_copy_01_02_05_06_07_10_f3_palette() {
    copy_audit("ac_copy_01_02_05_06_07_10_f3_palette", "f3-palette");
}

#[test]
fn ac_copy_01_02_05_06_07_10_f3_new_worktree() {
    copy_audit("ac_copy_01_02_05_06_07_10_f3_new_worktree", "f3-new-worktree");
}

#[test]
fn ac_copy_01_02_05_06_07_10_f3_reuse() {
    copy_audit("ac_copy_01_02_05_06_07_10_f3_reuse", "f3-reuse");
}

#[test]
fn ac_copy_01_02_05_06_07_10_f3_empty() {
    copy_audit("ac_copy_01_02_05_06_07_10_f3_empty", "f3-empty");
}

#[test]
fn ac_copy_01_02_05_06_07_10_f3_go_to_session() {
    copy_audit("ac_copy_01_02_05_06_07_10_f3_go_to_session", "f3-go-to-session");
}

#[test]
fn ac_copy_11_c3_main() {
    one_state_per_frame("ac_copy_11_c3_main", "c3-main");
}

#[test]
fn ac_copy_11_c3_filter() {
    one_state_per_frame("ac_copy_11_c3_filter", "c3-filter");
}

#[test]
fn ac_copy_11_c3_collapsed() {
    one_state_per_frame("ac_copy_11_c3_collapsed", "c3-collapsed");
}

#[test]
fn ac_copy_11_c3_keyboard() {
    one_state_per_frame("ac_copy_11_c3_keyboard", "c3-keyboard");
}

#[test]
fn ac_copy_11_c3_rename() {
    one_state_per_frame("ac_copy_11_c3_rename", "c3-rename");
}

#[test]
fn ac_copy_11_c3_edit_project() {
    one_state_per_frame("ac_copy_11_c3_edit_project", "c3-edit-project");
}

#[test]
fn ac_copy_11_c3_edit_worktree() {
    one_state_per_frame("ac_copy_11_c3_edit_worktree", "c3-edit-worktree");
}

#[test]
fn ac_copy_11_c3_edit_custom_icon() {
    one_state_per_frame("ac_copy_11_c3_edit_custom_icon", "c3-edit-custom-icon");
}

#[test]
fn ac_copy_11_c3_edit_custom_color() {
    one_state_per_frame("ac_copy_11_c3_edit_custom_color", "c3-edit-custom-color");
}

#[test]
fn ac_copy_11_f3_palette() {
    one_state_per_frame("ac_copy_11_f3_palette", "f3-palette");
}

#[test]
fn ac_copy_11_f3_new_worktree() {
    one_state_per_frame("ac_copy_11_f3_new_worktree", "f3-new-worktree");
}

#[test]
fn ac_copy_11_f3_reuse() {
    one_state_per_frame("ac_copy_11_f3_reuse", "f3-reuse");
}

#[test]
fn ac_copy_11_f3_empty() {
    one_state_per_frame("ac_copy_11_f3_empty", "f3-empty");
}

#[test]
fn ac_copy_01_02_05_06_07_10_f3_confirm() {
    copy_audit("ac_copy_01_02_05_06_07_10_f3_confirm", "f3-confirm");
}

#[test]
fn ac_copy_11_f3_confirm() {
    one_state_per_frame("ac_copy_11_f3_confirm", "f3-confirm");
}

#[test]
fn ac_copy_11_f3_go_to_session() {
    one_state_per_frame("ac_copy_11_f3_go_to_session", "f3-go-to-session");
}
