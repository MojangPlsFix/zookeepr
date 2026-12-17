//! Text-run audits over the painted text (TEST-PLAN §3.8, M1.U1, M2): families (AC-TYPE-01), sizes (AC-TYPE-02),
//! weights (AC-TYPE-03) on every available mockup scenario, one test each, and mono only for branches, paths,
//! counters and codepoints (AC-TYPE-04).

use crate::harness::{Scenario, Spec, case, fixture_data::ScenarioData, mockups, render::Shot, text::TextRun};

/// The role a mono line plays, if it is one of the four mono roles (`type.roles` `branch`, `git_counters`,
/// `path`, `glyph_codepoint`).
pub fn mono_role(line: &str, data: &ScenarioData) -> Option<&'static str> {
    let line = line.trim();
    let hex =
        |s: &str| (4..=6).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
    if !line.is_empty()
        && line
            .chars()
            .all(|c| matches!(c, '*' | '↑' | '↓' | ' ') || c.is_ascii_digit())
    {
        Some("git_counters")
    } else if line.starts_with("~/") || line.starts_with(r"~\") || line.starts_with('/') || drive_path(line) {
        Some("path")
    } else if hex(line) {
        Some("glyph_codepoint")
    } else if data.is_branch(line) {
        Some("branch")
    } else {
        None
    }
}

/// An absolute Windows path (`C:\…`): the native environment's paths outside the home on Windows.
fn drive_path(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}

/// A line that has a mono role by its shape alone (counters, paths, codepoints), so drawing it in `type.ui` is
/// wrong whatever it labels.
fn looks_mono(line: &str) -> bool {
    let line = line.trim();
    let counters = line.contains(['↑', '↓'])
        && line
            .chars()
            .all(|c| matches!(c, '*' | '↑' | '↓' | ' ') || c.is_ascii_digit());
    let codepoint = (4..=6).contains(&line.len())
        && line.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        && line.chars().any(|c| c.is_ascii_digit())
        && line.chars().any(|c| c.is_ascii_alphabetic());
    // `~\…`: a path of the native environment on Windows (FakeCore's core is the host's).
    counters || line.starts_with("~/") || line.starts_with(r"~\") || codepoint
}

/// AC-TYPE-01: chrome text runs are `type.ui` except the four mono roles (`type.mono`); icon glyph runs come from
/// `type.icon` (the recorder marks a run `icon` only when its glyphs come from the icon fallback).
fn families(shot: &Shot, data: &ScenarioData) {
    let t = &Spec::get().type_;
    let mut bad = Vec::new();
    for run in shot.text().text_runs() {
        let ok = if run.family == t.mono {
            mono_role(&run.line, data).is_some()
        } else {
            run.family == t.ui && !looks_mono(&run.line)
        };
        if !ok {
            bad.push(format!("{:?} in {:?} ({})", run.text, run.line, run.family));
        }
    }
    let icon_chars = shot
        .text()
        .text_runs()
        .filter(|r| {
            r.text
                .chars()
                .any(|c| ('\u{e000}'..='\u{f8ff}').contains(&c) || c >= '\u{f0000}')
        })
        .map(|r| format!("{:?} not drawn from {}", r.text, t.icon))
        .collect::<Vec<_>>();
    assert!(
        bad.is_empty(),
        "{}: runs in the wrong family (AC-TYPE-01): {bad:#?}",
        shot.scenario
    );
    assert!(
        icon_chars.is_empty(),
        "{}: icon glyphs (AC-TYPE-01): {icon_chars:#?}",
        shot.scenario
    );
}

/// AC-TYPE-02: chrome text sizes are in `type.sizes`, mono runs exactly `type.mono_size`; icon glyph runs and the
/// blocked status glyph (`type.size_exempt_roles`) are not text.
fn sizes(shot: &Shot) {
    let spec = Spec::get();
    let mono_size = spec.raw["type"]["mono_size"].as_integer().expect("type.mono_size") as f32;
    let blocked = spec.raw["status"]["blocked"]["size"].as_integer().map(|s| s as f32);
    let bad: Vec<String> = shot
        .text()
        .text_runs()
        .filter(|r| !(r.text == "!" && Some(r.size) == blocked))
        .filter(|r| {
            if r.family == spec.type_.mono {
                r.size != mono_size
            } else {
                !spec.type_.sizes.contains(&r.size)
            }
        })
        .map(|r| format!("{:?} {} px ({})", r.text, r.size, r.family))
        .collect();
    assert!(bad.is_empty(), "{}: sizes (AC-TYPE-02): {bad:#?}", shot.scenario);
}

/// Whether a `type.weight_emphasis` run is allowed: a matched piece of the scenario's query (R4), or a dialog or
/// modal title (`type.roles.dialog_title`, the 15 px title line).
fn emphasis_allowed(run: &TextRun, data: &ScenarioData) -> bool {
    let spec = Spec::get();
    let title = spec.raw["type"]["roles"]["dialog_title"]["size"]
        .as_integer()
        .unwrap_or(0) as f32;
    let matched = data
        .typed
        .iter()
        .any(|q| q.to_lowercase().contains(&run.text.to_lowercase()));
    matched || (run.size == title && run.text == run.line)
}

/// AC-TYPE-03: chrome text weights are in `type.weights`, or `type.weight_emphasis` on matched characters and
/// titles; nothing else is 600 or 700. The embedded JetBrains Mono has one upright face (D28), so a mono run is
/// painted at 400 whatever weight it asks for: the check reads the Geist runs, where each weight is its own face.
fn weights(shot: &Shot, data: &ScenarioData) {
    let spec = Spec::get();
    let allowed: Vec<u16> = spec.raw["type"]["weights"]
        .as_array()
        .expect("type.weights")
        .iter()
        .filter_map(|w| w.as_integer().map(|w| w as u16))
        .collect();
    let emphasis = spec.raw["type"]["weight_emphasis"]
        .as_integer()
        .expect("weight_emphasis") as u16;
    let bad: Vec<String> = shot
        .text()
        .text_runs()
        .filter(|r| r.family == spec.type_.ui)
        .filter(|r| {
            let w = r.weight();
            !(allowed.contains(&w) || (w == emphasis && emphasis_allowed(r, data)))
        })
        .map(|r| format!("{:?} in {:?} at {:?}", r.text, r.line, r.weights))
        .collect();
    assert!(bad.is_empty(), "{}: weights (AC-TYPE-03): {bad:#?}", shot.scenario);
}

fn run_audit(name: &str, scenario: &str) {
    case(name, Some("AC-TYPE-01"), scenario, "text", || {
        let shot = Scenario::new(scenario).render();
        let data = ScenarioData::of(scenario);
        assert!(shot.text().text_runs().next().is_some(), "{scenario}: no painted text");
        families(&shot, &data);
        sizes(&shot);
        weights(&shot, &data);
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
    "f3-new-worktree",
    "f3-reuse",
    "f3-empty",
    "f3-confirm",
    "f3-go-to-session",
    "s4-skills",
    "s4-skills-installed",
];

#[test]
fn ac_type_01_02_03_cover_every_mockup_scenario() {
    mockups::assert_covers_every_mockup("AC-TYPE-01/02/03", &COVERED);
}

#[test]
fn ac_type_04_mono_only_for_branches_paths_counters_and_codepoints() {
    case(
        "ac_type_04_mono_only_for_branches_paths_counters_and_codepoints",
        Some("AC-TYPE-04"),
        "c3-main",
        "text",
        || {
            let t = &Spec::get().type_;
            for scenario in ["c3-main", "f3-new-worktree"] {
                let shot = Scenario::new(scenario).render();
                let data = ScenarioData::of(scenario);
                let mut bad = Vec::new();
                let mut mono = 0;
                for run in shot.text().text_runs() {
                    let line = run.line.trim();
                    // Times, percentages, counts and badges are `type.ui`.
                    let numeric = !line.is_empty()
                        && line.chars().next().is_some_and(|c| c.is_ascii_digit())
                        && line
                            .trim_end_matches(['m', 'h', 'd', 'w', '%', ' '])
                            .chars()
                            .all(|c| c.is_ascii_digit());
                    if run.family == t.mono {
                        mono += 1;
                        if numeric || mono_role(line, &data).is_none() {
                            bad.push(format!("mono {line:?}"));
                        }
                    } else if looks_mono(line) {
                        bad.push(format!("{} {line:?}", run.family));
                    }
                }
                assert!(mono > 0, "{scenario}: no mono run to check");
                assert!(bad.is_empty(), "{scenario}: (AC-TYPE-04) {bad:#?}");
            }
        },
    );
}

#[test]
fn ac_type_01_02_03_c3_main() {
    run_audit("ac_type_01_02_03_c3_main", "c3-main");
}

#[test]
fn ac_type_01_02_03_c3_filter() {
    run_audit("ac_type_01_02_03_c3_filter", "c3-filter");
}

#[test]
fn ac_type_01_02_03_c3_collapsed() {
    run_audit("ac_type_01_02_03_c3_collapsed", "c3-collapsed");
}

#[test]
fn ac_type_01_02_03_c3_usage() {
    run_audit("ac_type_01_02_03_c3_usage", "c3-usage");
}

#[test]
fn ac_type_01_02_03_c3_keyboard() {
    run_audit("ac_type_01_02_03_c3_keyboard", "c3-keyboard");
}

#[test]
fn ac_type_01_02_03_c3_rename() {
    run_audit("ac_type_01_02_03_c3_rename", "c3-rename");
}

#[test]
fn ac_type_01_02_03_c3_edit_project() {
    run_audit("ac_type_01_02_03_c3_edit_project", "c3-edit-project");
}

#[test]
fn ac_type_01_02_03_c3_edit_worktree() {
    run_audit("ac_type_01_02_03_c3_edit_worktree", "c3-edit-worktree");
}

#[test]
fn ac_type_01_02_03_c3_edit_custom_icon() {
    run_audit("ac_type_01_02_03_c3_edit_custom_icon", "c3-edit-custom-icon");
}

#[test]
fn ac_type_01_02_03_c3_edit_custom_color() {
    run_audit("ac_type_01_02_03_c3_edit_custom_color", "c3-edit-custom-color");
}

#[test]
fn ac_type_01_02_03_f3_palette() {
    run_audit("ac_type_01_02_03_f3_palette", "f3-palette");
}

#[test]
fn ac_type_01_02_03_f3_new_worktree() {
    run_audit("ac_type_01_02_03_f3_new_worktree", "f3-new-worktree");
}

#[test]
fn ac_type_01_02_03_f3_reuse() {
    run_audit("ac_type_01_02_03_f3_reuse", "f3-reuse");
}

#[test]
fn ac_type_01_02_03_f3_confirm() {
    run_audit("ac_type_01_02_03_f3_confirm", "f3-confirm");
}

#[test]
fn ac_type_01_02_03_f3_empty() {
    run_audit("ac_type_01_02_03_f3_empty", "f3-empty");
}

#[test]
fn ac_type_01_02_03_s4_skills() {
    run_audit("ac_type_01_02_03_s4_skills", "s4-skills");
}

#[test]
fn ac_type_01_02_03_s4_skills_installed() {
    run_audit("ac_type_01_02_03_s4_skills_installed", "s4-skills-installed");
}

#[test]
fn ac_type_01_02_03_f3_go_to_session() {
    run_audit("ac_type_01_02_03_f3_go_to_session", "f3-go-to-session");
}
