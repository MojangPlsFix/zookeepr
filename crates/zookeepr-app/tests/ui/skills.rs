//! M3.U12 Agents page (ACCEPTANCE §PANEL, AC-PANEL-34..41; `s4-skills`, `s4-skills-installed`).
//!
//! The page's data is the fixture's `[[setup]]` rows (FIXTURES §7.12: `native` and `wsl:Ubuntu` connected, `wsl:Arch`
//! stopped). Here the page is played by a [`host`] with a fake daemon per environment that answers from those rows;
//! [`real`] runs it on the real root, whose cores have the same harnesses in the same states. The harnesses' versions
//! and updates are [`versions`], those with open sessions [`sessions`]; the question, the bar and "Set up all" are `tests/ui/setup.rs`.

use zookeepr_app::vm::{
    rail::EnvState,
    skills::{ABOUT, status_label},
};
use zookeepr_proto::setup::SetupState;

mod host;
mod real;
mod restart;
mod sessions;
mod tray;
mod versions;

use crate::harness::{Spec, case, fake_core::setup_rows, ids::Rect, probe::Edge, scenario::Fixture};
use host::{States, install, open, read, remove};

/// `skills-page.html` `.modal.skills`: left 272, top 160, width 736.
const PAGE: Rect = Rect {
    x: 272.0,
    y: 160.0,
    w: 736.0,
    h: 0.0,
};

/// The fixture's `[[setup]]` rows.
fn fixture_states() -> States {
    let rows = setup_rows("s4-skills");
    assert_eq!(rows.len(), 4);
    rows.into_iter().map(|row| (row.env, row.harness, row.state)).collect()
}

/// The fixture's `expect.focus_ids`, in order.
fn skills_walk() -> Vec<String> {
    let raw = Fixture::raw("s4-skills");
    let ids = raw["expect"]["focus_ids"].as_array();
    let ids = ids.unwrap_or_else(|| panic!("s4-skills: no expect.focus_ids"));
    ids.iter().map(|v| v.as_str().unwrap_or_default().to_owned()).collect()
}

#[test]
fn ac_panel_34_opens_from_the_palette_and_escape_restores_focus() {
    case(
        "ac_panel_34_opens_from_the_palette_and_escape_restores_focus",
        Some("AC-PANEL-34"),
        "s4-skills",
        "interact",
        || {
            let mut t = open(fixture_states());
            assert!(t.page().is_none());
            assert!(t.terminal_focused());
            t.open_page();
            assert!(t.page().is_some(), "Enter on `Manage agents` opens the page");
            assert!(t.page_focused());
            // The modal of skills-page.html: 736 px wide, 160 px from the top, centred.
            let shot = t.driver.capture();
            let page = shot.bounds_of("skills.page");
            assert_eq!((page.x, page.y, page.w), (PAGE.x, PAGE.y, PAGE.w));
            assert!(shot.has_id("skills.scrim") && shot.has_id("skills.title") && shot.has_id("skills.close"));
            assert!(t.driver.text_dump().has("Agents"));
            // Escape closes it and focus returns to the invoker.
            t.driver.keys("escape");
            assert!(t.page().is_none());
            assert!(t.terminal_focused());
            assert!(!t.driver.capture().has_id("skills.page"));
            // The close button and the scrim close it too.
            t.open_page();
            t.driver.click("skills.close");
            assert!(t.page().is_none() && t.terminal_focused());
            t.open_page();
            t.driver.click_at((20.0, 20.0));
            assert!(t.page().is_none() && t.terminal_focused());
            assert_eq!(t.read(|h, _| h.closed), 3);
        },
    );
}

#[test]
fn ac_panel_35_one_row_per_harness_with_one_status_and_one_action() {
    case(
        "ac_panel_35_one_row_per_harness_with_one_status_and_one_action",
        Some("AC-PANEL-35"),
        "s4-skills",
        "unit, layout",
        || {
            let mut states = fixture_states();
            states.push(("wsl:Ubuntu".into(), "pi".into(), SetupState::Failed));
            let mut t = open(states);
            t.open_page();
            let shot = t.driver.capture();
            // A section per environment in rail order, and a row per harness found there: omp is nowhere, so it has none.
            shot.assert_vertical_order(&[
                "skills.env:native",
                "skills.row:native:claude",
                "skills.row:native:codex",
                "skills.env:wsl:Ubuntu",
                "skills.row:wsl:Ubuntu:claude",
                "skills.row:wsl:Ubuntu:codex",
                "skills.row:wsl:Ubuntu:pi",
                "skills.env:wsl:Arch",
                "skills.notice:wsl:Arch",
            ]);
            let rows = shot.ids_matching("skills.row:");
            assert_eq!(rows.len(), 5, "{rows:?}");
            for id in rows.iter().map(|row| row.id.as_str()) {
                shot.assert_inside(id, "skills.page");
                for part in ["skills.row.status", "skills.row.action"] {
                    let part = id.replacen("skills.row", part, 1);
                    assert!(shot.has_id(&part), "{part}");
                    shot.assert_inside(&part, id);
                }
            }
            let dump = t.driver.text_dump();
            for state in [
                SetupState::NotInstalled,
                SetupState::Installed,
                SetupState::UpdateAvailable,
                SetupState::Modified,
                SetupState::Failed,
            ] {
                assert!(dump.has(status_label(state)), "{}", status_label(state));
            }
            // One line says what the setup is for; a failure and an edit say why; the files are not on the page.
            for word in [
                "Set up",
                "Update setup",
                "Remove",
                "WSL · Ubuntu",
                "WSL · Arch",
                ABOUT,
                "hooks.json is not valid JSON.",
                "Your edited skill stays as it is.",
                "Start Arch to set up its agents",
            ] {
                assert!(dump.has(word), "{word}");
            }
            let files = dump.strings().into_iter().find(|line| line.contains("SKILL.md"));
            assert_eq!(files, None, "the files are in the row's tooltip");
        },
    );
}

#[test]
fn ac_panel_36_status_once_per_environment_and_one_request_per_action() {
    case(
        "ac_panel_36_status_once_per_environment_and_one_request_per_action",
        Some("AC-PANEL-36"),
        "s4-skills-installed",
        "interact",
        || {
            let mut t = open(fixture_states());
            t.open_page();
            // One read of each connected environment, none of the stopped one.
            assert_eq!(t.log(), [read("native"), read("wsl:Ubuntu")]);
            // `s4-skills-installed`: down, Enter (Set up on native/codex), down, Enter (Update setup on Ubuntu/claude).
            t.driver.keys("down enter");
            assert_eq!(t.state("native", "codex"), SetupState::Installed);
            t.driver.keys("down enter");
            assert_eq!(t.state("wsl:Ubuntu", "claude"), SetupState::Installed);
            assert_eq!(
                t.writes(),
                [install("native", "codex"), install("wsl:Ubuntu", "claude")],
                "exactly two writes, each to its own environment's daemon"
            );
            // The rows show the replies; the others are as they were.
            assert_eq!(t.state("native", "claude"), SetupState::Installed);
            assert_eq!(t.state("wsl:Ubuntu", "codex"), SetupState::Modified);
            // A click on Remove asks for that harness alone, once, and focuses it.
            t.driver.click("skills.row.action:native:claude");
            assert_eq!(t.focused_id().as_deref(), Some("skills.row.action:native:claude"));
            assert_eq!(t.writes()[2..], [remove("native", "claude")]);
            assert_eq!(t.state("native", "claude"), SetupState::NotInstalled);
            // No status read after the actions: the replies carry the new state; no request to `wsl:Arch`.
            assert_eq!(t.log().len(), 5);
            assert!(t.read(|h, _| h.started.is_empty()));
        },
    );
}

#[test]
fn ac_panel_37_only_the_button_writes() {
    case(
        "ac_panel_37_only_the_button_writes",
        Some("AC-PANEL-37"),
        "s4-skills",
        "interact",
        || {
            let mut t = open(fixture_states());
            t.open_page();
            // Only the button acts, not a click elsewhere on its row.
            t.driver.click("skills.row.status:wsl:Ubuntu:codex");
            assert!(t.writes().is_empty(), "{:?}", t.writes());
        },
    );
}

#[test]
fn ac_panel_38_a_stopped_environment_shows_only_its_start_line() {
    case(
        "ac_panel_38_a_stopped_environment_shows_only_its_start_line",
        Some("AC-PANEL-38"),
        "s4-skills",
        "interact, unit",
        || {
            let mut t = open(fixture_states());
            t.open_page();
            let shot = t.driver.capture();
            assert!(shot.has_id("skills.notice:wsl:Arch"));
            assert!(shot.ids_matching("skills.row:wsl:Arch").is_empty());
            assert!(shot.ids_matching("skills.row.action:wsl:Arch").is_empty());
            // Activating it opens the start confirmation; nothing reached Arch and nothing started.
            let silent = [read("native"), read("wsl:Ubuntu")];
            t.driver.click("skills.notice:wsl:Arch");
            let confirm = t.read(|h, cx| h.palette.as_ref().map(|p| p.read(cx).palette().clone()));
            assert!(confirm.is_some(), "the palette confirmation opens");
            assert_eq!(t.log(), silent);
            assert!(t.read(|h, _| h.started.is_empty()));
            assert!(t.driver.text_dump().has("Start Arch"));
            // Cancel: still nothing, and focus is back on the page.
            t.driver.keys("escape");
            assert!(t.read(|h, _| h.palette.is_none()));
            assert!(t.page().is_some() && t.page_focused());
            assert!(t.read(|h, _| h.started.is_empty()));
            // Keyboard: the clicked line is the focused stop; Enter asks again, the accept row starts the distro.
            t.driver.keys("enter");
            assert!(t.read(|h, _| h.palette.is_some()));
            t.driver.keys("enter");
            assert_eq!(t.read(|h, _| h.started.clone()), ["wsl:Arch"]);
            assert!(t.page_focused());
            // `Starting Arch` stands in for the line; no request was sent to it before it is connected.
            assert_eq!(t.log(), silent);
            let shot = t.driver.capture();
            assert!(shot.has_id("skills.starting:wsl:Arch") && !shot.has_id("skills.notice:wsl:Arch"));
            // Once its core welcomed, its status is read and its rows appear.
            let host = t.host.clone();
            t.driver.cx.update(|cx| {
                host.update(cx, |h, cx| {
                    for e in &mut h.rail {
                        if e.id == "wsl:Arch" {
                            e.state = EnvState::Connected;
                        }
                    }
                    h.states
                        .push(("wsl:Arch".into(), "pi".into(), SetupState::NotInstalled));
                    h.sync(cx);
                })
            });
            t.driver.cx.run_until_parked();
            assert_eq!(t.log().last(), Some(&read("wsl:Arch")));
            assert_eq!(t.rows("wsl:Arch").len(), 1);
        },
    );
}

#[test]
fn ac_panel_39_keyboard_walk() {
    case(
        "ac_panel_39_keyboard_walk",
        Some("AC-PANEL-39"),
        "s4-skills",
        "interact",
        || {
            let walk = skills_walk();
            assert_eq!(walk.len(), 6);
            let spec = Spec::get();
            let mut t = open(fixture_states());
            t.open_page();
            assert_eq!(
                t.focused_id().as_deref(),
                Some(walk[0].as_str()),
                "focus starts on the first row action"
            );
            // Down visits every stop in section order, then `Set up all`, then wraps; Tab does the same.
            for key in ["down", "tab"] {
                let mut visited = Vec::new();
                for _ in 0..walk.len() {
                    visited.push(t.focused_id().unwrap_or_default());
                    t.driver.keys(key);
                }
                assert_eq!(visited, walk, "{key}");
                assert_eq!(t.focused_id().as_deref(), Some(walk[0].as_str()), "{key} wraps");
            }
            t.driver.keys("shift-tab");
            assert_eq!(t.focused_id().as_deref(), Some(walk[5].as_str()));
            t.driver.keys("up");
            assert_eq!(t.focused_id().as_deref(), Some(walk[4].as_str()));
            // Every stop shows its ring: a button's border is `fg_strong`, the line's inset outline is `muted`, and
            // each is an element on the page.
            for (at, id) in walk.iter().enumerate() {
                while t.focused_id().as_deref() != Some(id.as_str()) {
                    t.driver.keys("down");
                }
                let shot = t.driver.capture();
                assert!(shot.has_id(id), "{id} is not on the page");
                if shot.backend.has_pixels() {
                    let (edge, token) = if id.starts_with("skills.notice:") {
                        (Edge::Top, "muted")
                    } else {
                        (Edge::Left, "fg_strong")
                    };
                    shot.probe_hairline(id, edge, spec.color(token));
                    // The ring is on this stop only: the first action's border is back to `line_strong`.
                    if at != 0 {
                        shot.probe_hairline(&walk[0], Edge::Left, spec.color("line_strong"));
                    }
                }
            }
            // Escape returns focus to the terminal.
            t.driver.keys("escape");
            assert!(t.terminal_focused());
        },
    );
}
