//! M2.U3 new-worktree flow (D33a) over the f3 source in the palette host: mono branch names and paths with bright
//! matches (AC-WT-03), the `from…` ref step (AC-WT-07), reuse of a checked-out branch (AC-WT-08), a remote branch
//! (AC-WT-09), no explanatory copy (AC-WT-10), and the f3-new-worktree / f3-reuse goldens (AC-WT-11, AC-WT-13).

use zookeepr_app::{
    ui::fonts::mono_font,
    vm::{
        new_worktree::{Command, OPEN_WORKTREE},
        palette::{Outcome, Palette, Step},
    },
};

use super::{LOGIN, Opened, ZOOKEEPR, copy, f3_source, no_paths, open};
use crate::harness::{Scenario, Spec, case, spec::Rgb, text::TextDump};

fn new_worktree() -> Opened {
    open(Palette::text(Step::NewWorktree(f3_source()), ""), false, no_paths)
}

fn mono_family() -> String {
    mono_font(false).family.to_string()
}

/// The painted runs of a line, as `(text, family, weight)`.
fn runs_of(dump: &TextDump, line: &str) -> Vec<(String, String, u16)> {
    dump.text_runs()
        .filter(|r| r.line == line)
        .map(|r| (r.text.clone(), r.family.clone(), r.weight()))
        .collect()
}

/// `copy.forbidden_phrases` painted in any chrome line.
fn forbidden(dump: &TextDump) -> Vec<(String, String)> {
    let phrases: Vec<String> = Spec::get().raw["copy"]["forbidden_phrases"]
        .as_array()
        .expect("copy.forbidden_phrases")
        .iter()
        .filter_map(|p| p.as_str().map(str::to_owned))
        .collect();
    dump.strings()
        .into_iter()
        .flat_map(|s| {
            phrases
                .iter()
                .filter(|p| s.contains(p.as_str()))
                .map(|p| (s.clone(), p.clone()))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn ac_wt_03_branches_and_paths_are_mono_and_matches_are_bright() {
    case(
        "ac_wt_03_branches_and_paths_are_mono_and_matches_are_bright",
        Some("AC-WT-03"),
        "f3-new-worktree",
        "probe",
        || {
            let mono = mono_family();
            let mut t = new_worktree();
            t.driver.type_text("login");
            let dump = t.driver.text_dump();
            // A branch row's name: mono throughout, the matched `login` at the emphasis weight.
            let firefox = runs_of(&dump, "fix/login-firefox");
            assert!(!firefox.is_empty(), "{:?}", dump.strings());
            assert!(firefox.iter().all(|(_, family, _)| *family == mono), "{firefox:?}");
            // The match is its own run (the highlight style). The face's weight list cannot tell a run's own
            // weight; the painted weight is `ac_wt_03_mono_matches_are_painted_at_the_emphasis_weight`.
            let texts: Vec<&str> = firefox.iter().map(|(t, _, _)| t.as_str()).collect();
            assert_eq!(texts, ["fix/", "login", "-firefox"], "the match is one styled run");
            // Paths (second lines and the Create row's preview) are mono.
            for path in [
                "~/src/zookeepr.worktrees/login-firefox",
                "~/src/zookeepr.worktrees/login",
            ] {
                let runs = runs_of(&dump, path);
                assert!(!runs.is_empty(), "{path} is painted: {:?}", dump.strings());
                assert!(runs.iter().all(|(_, family, _)| *family == mono), "{path}: {runs:?}");
            }
            // f3-reuse: the reused branch and its path.
            let mut t = new_worktree();
            t.driver.type_text("feat/login");
            let dump = t.driver.text_dump();
            // The query field echoes `feat/login` in the UI face; the row's name is the mono line.
            let login = runs_of(&dump, "feat/login");
            let in_mono = login.iter().filter(|(_, family, _)| *family == mono).count();
            assert!(in_mono >= 1 && login.len() - in_mono <= 1, "{login:?}");
            let path = runs_of(&dump, "~/src/zookeepr-login");
            assert!(
                path.iter().all(|(_, family, _)| *family == mono) && !path.is_empty(),
                "{path:?}"
            );

            // The matched characters are painted `colors.fg_strong`: an unselected row's plain ink is `fg`, so its
            // brightest pixel is the match's.
            let mut t = new_worktree();
            t.driver.type_text("login");
            let shot = t.driver.capture();
            if shot.backend.has_pixels() {
                let spec = Spec::get();
                let (fg, strong, bg) = (spec.color("fg"), spec.color("fg_strong"), spec.color("bg"));
                let row = shot.bounds_of("palette.row:branch:fix/login-firefox");
                let name = crate::harness::ids::Rect {
                    w: row.w / 2.0,
                    h: row.h / 2.0,
                    ..row
                };
                let (x0, y0, x1, y1) = shot.device_rect(name);
                let peak = (y0..y1)
                    .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                    .map(|(x, y)| shot.pixel(x, y))
                    .max_by_key(|p: &Rgb| p.max_channel_delta(bg))
                    .expect("pixels");
                let tol = spec.limits.text_fit_residual;
                assert!(
                    peak.max_channel_delta(strong) <= tol && peak.max_channel_delta(fg) > tol,
                    "peak ink {peak} is not fg_strong {strong}"
                );
            }
        },
    );
}

#[test]
fn ac_wt_07_from_opens_the_ref_step_and_sends_the_chosen_ref() {
    case(
        "ac_wt_07_from_opens_the_ref_step_and_sends_the_chosen_ref",
        Some("AC-WT-07"),
        "s-new-worktree-from",
        "interact",
        || {
            let mut t = new_worktree();
            t.driver.type_text("login-fix");
            assert_eq!(
                t.palette()
                    .and_then(|p| p.selected().map(|i| i.id.to_string()))
                    .as_deref(),
                Some("create:login-fix")
            );
            t.driver.keys("down enter");
            let p = t.palette().expect("the ref step");
            assert_eq!(p.mode().path().as_deref(), Some("New worktree › login-fix › from ›"));
            let rows = t.rows();
            assert_eq!(
                rows,
                [
                    "ref:origin/main",
                    "ref:fix/login-firefox",
                    "ref:feat/login",
                    "ref:origin/hotfix/login-fix"
                ],
                "the base first, then the local and remote branches"
            );
            assert!(t.outcomes().is_empty());
            // A local branch, chosen with the arrows.
            t.driver.keys("down down enter");
            assert_eq!(
                t.outcomes(),
                [Outcome::Worktree(Command::Create {
                    project: ZOOKEEPR.into(),
                    branch: "login-fix".into(),
                    from: "feat/login".into()
                })]
            );
            assert!(t.palette().is_none());
            // The default: Enter at once sends the base.
            let mut t = new_worktree();
            t.driver.type_text("login-fix").keys("down enter enter");
            assert_eq!(
                t.outcomes(),
                [Outcome::Worktree(Command::Create {
                    project: ZOOKEEPR.into(),
                    branch: "login-fix".into(),
                    from: "origin/main".into()
                })]
            );
        },
    );
}

#[test]
fn ac_wt_08_a_checked_out_branch_opens_its_worktree() {
    case(
        "ac_wt_08_a_checked_out_branch_opens_its_worktree",
        Some("AC-WT-08"),
        "f3-reuse",
        "unit, interact",
        || {
            assert_eq!(OPEN_WORKTREE, copy("open_worktree_end"));
            let mut t = new_worktree();
            t.driver.type_text("feat/login");
            let rows = t.rows();
            assert!(
                !rows.iter().any(|r| r.starts_with("create")),
                "no Create rows: {rows:?}"
            );
            let p = t.palette().expect("open");
            let first = p.selected().expect("a selection");
            assert_eq!(
                (first.id.as_ref(), rows[0].as_str()),
                ("branch:feat/login", "branch:feat/login")
            );
            assert_eq!(
                first.second.as_ref().map(|s| s.text.as_ref()),
                Some("Login rework · ~/src/zookeepr-login")
            );
            assert_eq!(first.end.as_deref(), Some(OPEN_WORKTREE));
            let dump = t.driver.text_dump();
            assert!(dump.has(OPEN_WORKTREE), "{:?}", dump.strings());
            // The second line: the alias in the UI face, then the path in mono (two painted runs).
            let strings = dump.strings();
            assert!(
                strings
                    .windows(2)
                    .any(|w| w[0] == "Login rework ·" && w[1] == "~/src/zookeepr-login"),
                "the second line is painted: {strings:?}"
            );
            t.driver.keys("enter");
            assert_eq!(
                t.outcomes(),
                [Outcome::Worktree(Command::Open { worktree: LOGIN.into() })],
                "Enter opens the worktree; nothing is created"
            );
        },
    );
}

#[test]
fn ac_wt_09_a_remote_branch_is_created_as_its_tracking_branch() {
    case(
        "ac_wt_09_a_remote_branch_is_created_as_its_tracking_branch",
        Some("AC-WT-09"),
        "f3-new-worktree",
        "interact",
        || {
            let mut t = new_worktree();
            t.driver.type_text("login-fix");
            let at = t
                .rows()
                .iter()
                .position(|r| r == "branch:origin/hotfix/login-fix")
                .expect("the remote row");
            for _ in 0..at {
                t.driver.keys("down");
            }
            t.driver.keys("enter");
            assert_eq!(
                t.outcomes(),
                [Outcome::Worktree(Command::Existing {
                    project: ZOOKEEPR.into(),
                    branch: "origin/hotfix/login-fix".into()
                })]
            );
        },
    );
}

#[test]
fn ac_wt_10_the_flow_paints_no_explanations() {
    case(
        "ac_wt_10_the_flow_paints_no_explanations",
        Some("AC-WT-10"),
        "f3-new-worktree",
        "unit",
        || {
            let mut t = new_worktree();
            let mut seen = Vec::new();
            let mut check = |t: &mut Opened, what: &str| {
                let dump = t.driver.text_dump();
                assert!(!dump.strings().is_empty(), "{what}: nothing painted");
                let hits = forbidden(&dump);
                assert!(hits.is_empty(), "{what}: {hits:?}");
                seen.extend(dump.strings());
            };
            check(&mut t, "empty query");
            t.driver.type_text("login-fix");
            check(&mut t, "f3-new-worktree");
            t.driver.keys("down enter");
            check(&mut t, "s-new-worktree-from");
            let mut t = new_worktree();
            t.driver.type_text("feat/login");
            check(&mut t, "f3-reuse");
            assert!(seen.iter().any(|s| s == OPEN_WORKTREE), "{seen:?}");
        },
    );
}

#[test]
fn ac_wt_11_f3_new_worktree_golden() {
    case(
        "ac_wt_11_f3_new_worktree_golden",
        Some("AC-WT-11"),
        "f3-new-worktree",
        "golden",
        || {
            Scenario::new("f3-new-worktree").render().golden();
        },
    );
}

#[test]
fn ac_wt_13_f3_reuse_golden() {
    case(
        "ac_wt_13_f3_reuse_golden",
        Some("AC-WT-13"),
        "f3-reuse",
        "golden",
        || {
            Scenario::new("f3-reuse").render().golden();
        },
    );
}

/// AC-WT-03's weight part: a mono match is painted heavier than the rest of its branch name.
#[test]
fn ac_wt_03_mono_matches_are_painted_at_the_emphasis_weight() {
    case(
        "ac_wt_03_mono_matches_are_painted_at_the_emphasis_weight",
        Some("AC-WT-03"),
        "f3-new-worktree",
        "probe",
        || {
            let mut t = new_worktree();
            t.driver.type_text("login");
            let shot = t.driver.capture();
            let spec = Spec::get();
            let emphasis = spec.raw["type"]["weight_emphasis"]
                .as_integer()
                .expect("weight_emphasis") as u16;
            // The name is one mono run, so every character is as wide as the next.
            let name = "fix/login-firefox";
            let title = shot.bounds_of(&format!("palette.row.title:branch:{name}"));
            let advance = title.w / name.len() as f32;
            let matched = crate::harness::ids::Rect {
                x: title.x + advance * name.find("login").expect("match") as f32,
                w: advance * "login".len() as f32,
                ..title
            };
            if !shot.backend.has_pixels() {
                return;
            }
            // The row's own fill (it may be the selected one), left of the name.
            let row = shot.bounds_of(&format!("palette.row:branch:{name}"));
            let (x, y) = shot.device_point((row.x + 2.0, row.y + 2.0));
            let fill = shot.pixel(x, y);
            let size = 12.0;
            let calibration = |weight: u16| {
                let run = crate::harness::probe::TextRun {
                    text: "login".into(),
                    font: gpui::Font {
                        weight: gpui::FontWeight(f32::from(weight)),
                        ..mono_font(false)
                    },
                    size,
                    // The default line is centred on the row's 16 px one.
                    origin: (matched.x, matched.y - (size * 1.618 - matched.h) / 2.0),
                };
                crate::harness::probe::calibrate_text(&shot, &run, spec.color("fg_strong"), fill)
            };
            shot.probe_weight(matched, fill, &calibration(emphasis), &calibration(400));
        },
    );
}
