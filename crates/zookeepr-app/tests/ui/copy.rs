//! COPY area (TEST-PLAN §3.8 `text`, §3.5 `golden`): sentence case (AC-COPY-01), no uppercase micro-labels
//! (AC-COPY-02), an ellipsis only where a prompt opens (AC-COPY-04), no `!` or `please` (AC-COPY-05), no forbidden phrase (AC-COPY-06), fixture realism (AC-COPY-07)
//! and every bound `[copy]` string verbatim (AC-COPY-10) on every available mockup scenario, one test each;
//! verbs first (AC-COPY-03), placeholders (AC-COPY-08), one state per full frame (AC-COPY-11) and an unmarked
//! normal state (AC-COPY-12).

use zookeepr_app::ui::actions;

use crate::harness::{Scenario, Spec, case, fixture_data::ScenarioData, mockups, render::Shot};

#[path = "copy/audit.rs"]
mod audit;
#[path = "copy/frames.rs"]
mod frames;
#[path = "copy/normal.rs"]
mod normal;
#[path = "copy/placeholders.rs"]
mod placeholders;
#[path = "copy/realism.rs"]
mod realism;
#[path = "copy/times.rs"]
mod times;
pub(crate) use times::fixture_sessions;
#[path = "copy/verbs.rs"]
mod verbs;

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
        || word == "F11"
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
    // The buttons of the Agents page name the setup they change; what the words are banned for is explaining one.
    let buttons = copy_list("skills_actions");
    for line in shot.text().flow() {
        if line.to_lowercase().contains("please") {
            bad.push(format!("AC-COPY-05: {line:?} says please"));
        }
        let said = buttons
            .iter()
            .fold(line.clone(), |line, button| line.replace(button.as_str(), " "));
        for phrase in phrases.iter().filter(|p| has_phrase(&said, p)) {
            bad.push(format!("AC-COPY-06: {line:?} contains {phrase:?}"));
        }
    }
    bad
}

/// AC-COPY-04: a painted line ends in `…` only as an action that opens another prompt (the registry's such titles,
/// `Custom…`, `Choose image…`, `Create branch … from…`) or as user data cut off.
fn ellipsis_only_opens_a_prompt(line: &str, data: &ScenarioData) -> Result<(), String> {
    let allowed = !line.ends_with('…')
        || data.is_data(line)
        || data.is_branch(line)
        || actions::ACTIONS.iter().any(|a| a.title == line)
        || ["modal_custom_icon", "modal_choose_image"].iter().any(|key| copy(key) == line)
        // Its pieces are shaped apart and a name already painted is not shaped again, so only the tail is sure to be
        // read with its ellipsis.
        || copy("create_branch_from_row")
            .split_once("{name}")
            .is_some_and(|(_, tail)| line.ends_with(tail));
    allowed
        .then_some(())
        .ok_or_else(|| format!("{line:?} ends in an ellipsis and opens no prompt"))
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
    let tree = || vec![copy("search_placeholder"), copy("section_projects")];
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
        // The query `log` replaces the filter's placeholder.
        "c3-filter" => tree(),
        "c3-collapsed" => vec![],
        "c3-usage" => {
            let mut v = tree();
            v.push(copy("usage_ago_fixture"));
            // Claude's windows; `Premium requests` is in Copilot's own popover (AC-USAGE-06).
            v.extend(copy_list("usage_rows").into_iter().take(3));
            v
        }
        "c3-rename" => {
            let mut v = modal(
                fill("modal_new_group", &[("project", "zookeepr")]),
                "modal_create_group",
            );
            v.push(fill("error_duplicate_group", &[("name", "Experiments")]));
            v
        }
        "c3-edit-project" => modal(copy("modal_edit_project"), "modal_save"),
        "c3-edit-worktree" => modal(copy("modal_edit_worktree"), "modal_save"),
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
        // The query `plan` replaces the palette placeholder; the panel behind keeps its search row and header.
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
        // The page's heading and intro.
        "s4-skills" | "s4-skills-installed" | "s-agent-updates" => ["skills_title", "skills_about"].map(copy).to_vec(),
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
            bad.extend(
                ellipsis_only_opens_a_prompt(line, &data)
                    .err()
                    .map(|e| format!("AC-COPY-04: {e}")),
            );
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

const COVERED: [&str; 18] = [
    "c3-main",
    "c3-filter",
    "c3-collapsed",
    "c3-usage",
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
fn ac_copy_01_02_04_05_06_07_10_11_cover_every_mockup_scenario() {
    mockups::assert_covers_every_mockup("AC-COPY-01/02/04/05/06/07/10/11", &COVERED);
    // The list is bound to the tests: each scenario has its audit and its full-frame case.
    let tests = [
        include_str!("copy/audit.rs"),
        include_str!("copy/frames.rs"),
        include_str!("skills/real.rs"),
    ]
    .concat();
    for scenario in COVERED {
        let slug = scenario.replace('-', "_");
        for name in [
            format!("fn ac_copy_01_02_04_05_06_07_10_{slug}()"),
            format!("fn ac_copy_11_{slug}()"),
        ] {
            assert!(tests.contains(&name), "{scenario}: no {name}");
        }
    }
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
