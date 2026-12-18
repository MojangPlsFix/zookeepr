//! PAL area, the palette as the only chooser and prompt (AC-PAL-13), stacked choices (AC-PAL-14), the command
//! placeholder (AC-PAL-21) and the f3-palette golden (AC-PAL-22), through the real root.

use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use gpui::Entity;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::palette::{Mode, Step};

use crate::harness::{Scenario, Spec, case, render::Driver};
use crate::pal::{metric, new_worktree_from, overlays, palette, rows};
use crate::tree::root_of;

/// `config.toml` that never changes.
#[derive(Clone)]
struct Fixed;

impl zookeepr_app::vm::config::ConfigFs for Fixed {
    fn mtime(&self, _: &Path) -> io::Result<zookeepr_app::vm::config::Stamp> {
        Ok(Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1)))
    }
    fn read(&self, _: &Path) -> io::Result<Option<String>> {
        Ok(Some(String::new()))
    }
    fn create_new(&self, _: &Path, _: &str) -> io::Result<()> {
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

fn run(driver: &mut Driver, root: &Entity<RootView>, id: &str) {
    let ran = driver
        .cx
        .update_window(driver.window, |_, window, cx| {
            root.update(cx, |r, cx| r.run_action(id, window, cx))
        })
        .expect("window open");
    assert!(ran, "{id} ran");
    driver.cx.run_until_parked();
}

/// AC-PAL-13: add project, move to group, the ref picker, Go to project and starting a stopped distro all open
/// palette steps; no other surface opens for them.
#[test]
fn ac_pal_13_a_go_to_add_and_move_are_palette_steps() {
    case(
        "ac_pal_13_a_go_to_add_and_move_are_palette_steps",
        Some("AC-PAL-13"),
        "s-go-to-project",
        "interact",
        || {
            let mut d = Scenario::new("s-go-to-project").open();
            let root = root_of(&mut d);
            assert!(matches!(
                palette(&mut d).map(|p| p.mode().clone()),
                Some(Mode::GoToProject)
            ));
            assert_eq!(overlays(&mut d), (true, false, false), "Go to project");
            d.keys("escape");
            for (id, what) in [("project.add", "add project"), ("worktree.move", "move to group")] {
                run(&mut d, &root, id);
                let p = palette(&mut d).unwrap_or_else(|| panic!("{what}: a palette step"));
                assert!(
                    !matches!(p.mode(), Mode::Commands),
                    "{what}: a step, not the command list"
                );
                assert_eq!(overlays(&mut d), (true, false, false), "{what}: only the palette");
                d.keys("escape");
            }
        },
    );
}

/// AC-PAL-13: the ref picker (`from ›`) is a palette step.
#[test]
fn ac_pal_13_b_the_ref_picker_is_a_palette_step() {
    case(
        "ac_pal_13_b_the_ref_picker_is_a_palette_step",
        Some("AC-PAL-13"),
        "s-new-worktree-from",
        "interact",
        || {
            let mut from = new_worktree_from();
            let p = palette(&mut from).expect("the ref picker");
            assert!(matches!(p.mode(), Mode::Text(Step::From(..))), "{:?}", p.mode());
            assert_eq!(overlays(&mut from), (true, false, false), "the ref picker");
        },
    );
}

/// AC-PAL-13: starting a stopped distro asks in the palette.
#[test]
fn ac_pal_13_c_starting_a_distro_is_a_palette_step() {
    case(
        "ac_pal_13_c_starting_a_distro_is_a_palette_step",
        Some("AC-PAL-13"),
        "s-wsl-stopped",
        "interact",
        || {
            stopped_distro_asks_in_the_palette();
        },
    );
}

/// `s-wsl-stopped`: the stopped `wsl:Arch`'s `Start Arch` opens a palette confirmation.
fn stopped_distro_asks_in_the_palette() {
    use zookeepr_app::conn::env::EnvSpec;
    use zookeepr_app::ui::window::AppConfig;
    use zookeepr_app::vm::config::ConfigPaths;
    use zookeepr_app::vm::rail::{Distro, EnvState};

    let dir = crate::panel::state_dir("ac-pal-13-stopped");
    let config = AppConfig::new(
        Box::new(Fixed),
        ConfigPaths::new(&dir.join("cfg"), &dir.join("state")),
        vec![Distro {
            name: "Arch".into(),
            state: EnvState::Stopped,
            guid: None,
        }],
    );
    let mut app = crate::panel::open_root(crate::harness::Backend::NoGpu, &dir);
    app.driver.cx.update(|cx| cx.set_global(config));
    let arch = zookeepr_app::conn::Launch {
        label: "Arch".into(),
        program: dir.join("no-zookeepr-here"),
        args: Vec::new(),
        env: Vec::new(),
        clear_env: false,
        deploy: None,
        zookeepr: None,
    };
    let envs = vec![
        EnvSpec {
            id: "native".into(),
            name: "native".into(),
            launch: None,
        },
        EnvSpec {
            id: "wsl:Arch".into(),
            name: "Arch".into(),
            launch: Some(arch),
        },
    ];
    let root = app.root.clone();
    app.driver
        .cx
        .update_window(app.driver.window, |_, window, cx| {
            root.update(cx, |r, cx| r.connect(envs, Default::default(), window, cx))
        })
        .expect("connect");
    app.driver.frame();
    app.driver.click("rail.env:wsl:Arch");
    app.driver.click("panel.notice.action:stopped");
    let d = &mut app.driver;
    let p = palette(d).expect("the start confirmation");
    assert!(matches!(p.mode(), Mode::Confirm { .. }), "{:?}", p.mode());
    assert_eq!(
        overlays(d),
        (true, false, false),
        "starting a distro asks in the palette"
    );
}

/// AC-PAL-14: branch choices are `row_height` rows in one column; no two option elements side by side.
#[test]
fn ac_pal_14_choices_are_stacked_rows() {
    case(
        "ac_pal_14_choices_are_stacked_rows",
        Some("AC-PAL-14"),
        "f3-new-worktree",
        "layout",
        || {
            let mut d = Scenario::new("f3-new-worktree").open();
            let p = palette(&mut d).expect("palette");
            let shot = d.capture();
            let ids = rows(&shot);
            assert!(ids.len() >= 4, "{ids:?}");
            let tol = shot.layout_tolerance();
            let first = shot.bounds_of(&format!("palette.row:{}", ids[0]));
            let mut last_bottom = f32::MIN;
            for key in &ids {
                let r = shot.bounds_of(&format!("palette.row:{key}"));
                assert!(
                    (r.x - first.x).abs() <= tol && (r.w - first.w).abs() <= tol,
                    "{key}: one column"
                );
                assert!(r.y >= last_bottom - tol, "{key}: stacked below the previous row");
                last_bottom = r.bottom();
                let item = p.items().iter().find(|i| i.id == key.as_str()).expect("item");
                let want = if item.second.is_some() {
                    metric("row_height_two_line")
                } else {
                    metric("row_height")
                };
                assert!((r.h - want).abs() <= tol, "{key}: {} px, want {want}", r.h);
            }
            // No option element sits beside another: every row id spans the list width.
            let pal = shot.bounds_of("palette");
            assert!((first.w - (pal.w - 2.0)).abs() <= tol);
        },
    );
}

/// AC-PAL-21: the command-mode placeholder is exactly `copy.palette_command_placeholder`: at most
/// `limits.placeholder_max_chars`, sentence case, without ellipsis or chord.
#[test]
fn ac_pal_21_command_placeholder() {
    case(
        "ac_pal_21_command_placeholder",
        Some("AC-PAL-21"),
        "s-palette-empty",
        "text",
        || {
            let spec = Spec::get();
            let want = spec.raw["copy"]["palette_command_placeholder"].as_str().expect("copy");
            let max = spec.raw["limits"]["placeholder_max_chars"].as_integer().expect("limit") as usize;
            let shot = Scenario::new("s-palette-empty").render();
            let strings = shot.text().strings();
            assert!(strings.iter().any(|s| s == want), "{want:?} painted: {strings:?}");
            assert_eq!(Mode::Commands.placeholder(), want);
            assert!(want.chars().count() <= max, "{want}: at most {max} characters");
            let mut words = want.split_whitespace();
            let head = words.next().expect("a word");
            assert!(
                head.chars().next().is_some_and(char::is_uppercase),
                "{want}: sentence case"
            );
            assert!(
                words.all(|w| !w.chars().next().is_some_and(char::is_uppercase)),
                "{want}: sentence case"
            );
            assert!(!want.contains('…') && !want.contains("..."), "{want}: no ellipsis");
            assert!(!want.contains("Ctrl") && !want.contains('+'), "{want}: no chord");
        },
    );
}

#[test]
fn ac_pal_22_f3_palette_golden() {
    case(
        "ac_pal_22_f3_palette_golden",
        Some("AC-PAL-22"),
        "f3-palette",
        "golden",
        || {
            let shot = Scenario::new("f3-palette").render();
            assert!(
                shot.has_id("palette.row:worktree.create"),
                "the palette is what the golden shows"
            );
            shot.golden();
        },
    );
}

/// AC-PAL-23: the `f3-go-to-session` frame (the session rows for the query `plan`, the first selected) against its
/// approved baseline; advisory until the baseline is approved.
#[test]
fn ac_pal_23_f3_go_to_session_golden() {
    case(
        "ac_pal_23_f3_go_to_session_golden",
        Some("AC-PAL-23"),
        "f3-go-to-session",
        "golden",
        || {
            let shot = Scenario::new("f3-go-to-session").render();
            assert!(
                rows(&shot).iter().any(|row| row.starts_with("session:")),
                "session rows are what the golden shows: {:?}",
                rows(&shot)
            );
            shot.golden();
        },
    );
}
