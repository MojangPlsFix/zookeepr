//! The keyboard walk of `s-keyboard-walk` (FIXTURES §7.2.1): the chrome Tab cycle, the roving lists, the usage
//! popover, the palette, the Edit modal and the remove dialog. After every step the focused stop is the listed one
//! (AC-A11Y-04), it shows its one 1 px ring (AC-A11Y-04, AC-A11Y-05), and the walk covers `expect.focus_ids`.

use std::collections::BTreeSet;

use crate::harness::{Backend, Scenario, Spec, case, fake_core::try_real_id, render::Driver, render::Shot, spec::Rgb};

/// An element id with its fixture key (`w_fix_pty`, `t_zsh`) replaced by the id base-c3's FakeCore gave it.
fn real(id: &str) -> String {
    match id.split_once(':') {
        Some((path, key)) => match try_real_id("base-c3", key) {
            Some(real) => format!("{path}:{real}"),
            None => id.to_owned(),
        },
        None => id.to_owned(),
    }
}

/// One step: the keys (space-separated chords, or `type:<text>` with `~` for a space) and the focus after each key,
/// in order.
type Step = (&'static str, &'static [&'static str]);

/// FIXTURES §7.2.1 steps 1–25 (the tree segment without its reorders, which `tree.rs` walks with FakeCore).
const WALK: &[Step] = &[
    // 1 `action sidebar.focus`.
    ("ctrl-shift-e", &["panel.tree.row:w_ui_mockups"]),
    // 2–3 the agents list: first in stable order, then down.
    ("tab", &["panel.agents.row:t_zk_codex"]),
    ("down", &["panel.agents.row:t_update_ui_plan"]),
    // 4–5 the tab strip: the active tab, then right ×2.
    ("tab", &["tabs.tab:t_update_ui_plan"]),
    ("right right", &["tabs.tab:t_zsh", "tabs.tab:t_nvim"]),
    // 6 `+`, the button of the files and the caption buttons.
    (
        "tab tab tab tab tab",
        &[
            "tabs.add",
            "tabs.files",
            "tabs.ctl:min",
            "tabs.ctl:max",
            "tabs.ctl:close",
        ],
    ),
    // 7 round to the rail, the panel head and the search.
    (
        "tab tab tab tab tab tab tab tab tab tab tab",
        &[
            "rail.env:native",
            "rail.env:wsl:Ubuntu",
            "rail.env:wsl:Arch",
            "rail.add",
            "rail.usage:claude",
            "rail.usage:codex",
            "rail.usage:copilot",
            "rail.config",
            "panel.head.more",
            "panel.head.hide",
            "panel.search",
        ],
    ),
    // 8–10 Attention (one stop, ↓ inside), then the tree: the cycle is closed.
    ("tab", &["panel.attention.row:t_update_ui_plan"]),
    ("down", &["panel.attention.row:t_zk_codex"]),
    ("tab", &["panel.tree.row:w_ui_mockups"]),
    // 11 the filter line, while it is open one stop between Attention and the tree; left empty, it closes.
    (
        "ctrl-shift-s tab",
        &["panel.filter.input", "panel.tree.row:w_ui_mockups"],
    ),
    // 12 back to `rail.usage:claude`.
    (
        "shift-tab shift-tab shift-tab shift-tab shift-tab shift-tab shift-tab shift-tab",
        &[
            "panel.attention.row:t_zk_codex",
            "panel.search",
            "panel.head.hide",
            "panel.head.more",
            "rail.config",
            "rail.usage:copilot",
            "rail.usage:codex",
            "rail.usage:claude",
        ],
    ),
    // 13–14 the usage popover and back to its trigger.
    ("enter", &["usage.popover.refresh"]),
    ("escape", &["rail.usage:claude"]),
    // 15–17 the palette: the query keeps focus while the selection moves; Escape returns to the invoker.
    ("ctrl-shift-p", &["palette.query.input"]),
    ("down down", &["palette.query.input", "palette.query.input"]),
    ("escape", &["rail.usage:claude"]),
    // 18 Edit project through the palette.
    (
        "ctrl-shift-p type:edit~project enter",
        &["palette.query.input", "palette.query.input", "modal.name"],
    ),
    // 19 the modal walk (§7.2.3 steps 1–8).
    ("tab", &["modal.icon:owl"]),
    ("right down", &["modal.icon:horse", "modal.icon:duck"]),
    ("tab right", &["modal.color:clay", "modal.color:sand"]),
    ("tab tab tab", &["modal.btn:cancel", "modal.btn:primary", "modal.name"]),
    // 20 Escape returns to the invoker of the chain.
    ("escape", &["rail.usage:claude"]),
    // 21–24 the remove dialog from the tree.
    (
        "ctrl-shift-e down",
        &["panel.tree.row:w_ui_mockups", "panel.tree.row:w_fix_pty"],
    ),
    ("delete", &["dialog.btn:cancel"]),
    // FIXTURES lists two buttons; the remove dialog has three since DECISIONS "Worktree removal has two meanings"
    // (user, 2026-12-15; AC-MODAL-38): Cancel · Remove from list · Delete worktree, then its option row.
    (
        "tab tab tab tab",
        &[
            "dialog.btn:alternate",
            "dialog.btn:action",
            "dialog.option",
            "dialog.btn:cancel",
        ],
    ),
    ("escape", &["panel.tree.row:w_fix_pty"]),
    // 25 the tree walk (§7.2.2 steps 2, 5–8 without the reorders).
    (
        "up down down down",
        &[
            "panel.tree.row:w_ui_mockups",
            "panel.tree.row:w_fix_pty",
            "panel.tree.row:w_login",
            "panel.tree.row:g_experiments",
        ],
    ),
    (
        "left right down left",
        &[
            "panel.tree.row:g_experiments",
            "panel.tree.row:g_experiments",
            "panel.tree.row:w_pty_spike",
            "panel.tree.row:g_experiments",
        ],
    ),
    (
        "down down down",
        &[
            "panel.tree.row:w_pty_spike",
            "panel.tree.row:w_log_replay",
            "panel.tree.row:p_herdr_app",
        ],
    ),
];

/// FIXTURES §7.2.1 `expect.focus_ids`.
pub(super) const FOCUS_IDS: &[&str] = &[
    "rail.env:native",
    "rail.env:wsl:Ubuntu",
    "rail.env:wsl:Arch",
    "rail.add",
    "rail.usage:claude",
    "rail.usage:codex",
    "rail.usage:copilot",
    "rail.config",
    "panel.head.more",
    "panel.head.hide",
    "panel.search",
    "panel.filter.input",
    "panel.attention.row:t_update_ui_plan",
    "panel.attention.row:t_zk_codex",
    "panel.tree.row:w_ui_mockups",
    "panel.tree.row:w_fix_pty",
    "panel.tree.row:w_login",
    "panel.tree.row:g_experiments",
    "panel.tree.row:p_herdr_app",
    "panel.agents.row:t_zk_codex",
    "panel.agents.row:t_update_ui_plan",
    "tabs.tab:t_update_ui_plan",
    "tabs.tab:t_zsh",
    "tabs.tab:t_nvim",
    "tabs.add",
    "tabs.files",
    "tabs.ctl:min",
    "tabs.ctl:max",
    "tabs.ctl:close",
    "usage.popover.refresh",
    "palette.query.input",
    "modal.name",
    "modal.icon:owl",
    "modal.icon:horse",
    "modal.icon:duck",
    "modal.color:clay",
    "modal.color:sand",
    "modal.btn:cancel",
    "modal.btn:primary",
    "dialog.btn:cancel",
    "dialog.btn:action",
];

/// How a focused stop shows its ring (AC-A11Y-04): rows, cells and icon buttons an inset `muted` loop (one px in
/// from the `fg_strong` outline of a current choice; the strip's buttons end it above the strip hairline), inputs an
/// `fg` bottom hairline on their field, text buttons an `fg_strong` border.
enum Ring {
    Loop {
        color: &'static str,
        inset: f32,
        above: f32,
    },
    Hairline {
        field: &'static str,
    },
}

fn ring_of(id: &str) -> Ring {
    match id {
        "panel.search" => Ring::Hairline { field: "panel.search" },
        "panel.filter.input" => Ring::Hairline { field: "panel.filter" },
        "palette.query.input" => Ring::Hairline { field: "palette.query" },
        "modal.name" => Ring::Hairline { field: "modal.name" },
        // The option's ring is its check box turning `fg_strong`.
        _ if id.starts_with("modal.btn:") || id.starts_with("dialog.btn:") || id == "dialog.option" => Ring::Loop {
            color: "fg_strong",
            inset: 0.0,
            above: 0.0,
        },
        // The current choices of c3-edit-project (owl, clay) carry their `fg_strong` outline outside the ring.
        "modal.icon:owl" | "modal.color:clay" => Ring::Loop {
            color: "muted",
            inset: 1.0,
            above: 0.0,
        },
        _ if id == "tabs.add" || id == "tabs.files" || id.starts_with("tabs.ctl:") => Ring::Loop {
            color: "muted",
            inset: 0.0,
            above: 1.0,
        },
        _ => Ring::Loop {
            color: "muted",
            inset: 0.0,
            above: 0.0,
        },
    }
}

/// The device pixel at logical `p`, `None` outside the image.
fn at(shot: &Shot, (x, y): (f32, f32)) -> Option<Rgb> {
    let image = shot.pixels();
    let (dx, dy) = shot.device_point((x, y));
    (x >= 0.0 && y >= 0.0 && dx < image.width() && dy < image.height()).then(|| shot.pixel(dx, dy))
}

/// AC-A11Y-04/05: the focused stop's ring is drawn, and it is one 1 px loop: the pixels on both sides of it at the
/// middle of each edge are not the ring colour (no second outline, no offset ring).
fn assert_ring(shot: &Shot, id: &str) {
    let spec = Spec::get();
    match ring_of(id) {
        Ring::Hairline { field } => {
            let b = shot.bounds_of(field);
            let fg = spec.color("fg");
            let (x, y) = (b.center().0, b.bottom() - 0.5);
            assert_eq!(at(shot, (x, y)), Some(fg), "{id}: the focused field's hairline is fg");
            assert_ne!(at(shot, (x, y - 1.0)), Some(fg), "{id}: one hairline");
        }
        Ring::Loop { color, inset, above } => {
            let ink = spec.color(color);
            let target = if id == "dialog.option" {
                "dialog.option.box".to_owned()
            } else {
                real(id)
            };
            let mut b = shot.bounds_of(&target).inset(inset);
            b.h -= above;
            let (cx, cy) = b.center();
            // (on the ring, one px inside it, one px outside it) at the middle of each edge.
            let edges = [
                ((b.x + 0.5, cy), (b.x + 1.5, cy), (b.x - 0.5, cy)),
                ((b.right() - 0.5, cy), (b.right() - 1.5, cy), (b.right() + 0.5, cy)),
                ((cx, b.y + 0.5), (cx, b.y + 1.5), (cx, b.y - 0.5)),
                ((cx, b.bottom() - 0.5), (cx, b.bottom() - 1.5), (cx, b.bottom() + 0.5)),
            ];
            for (on, inside, outside) in edges {
                assert_eq!(at(shot, on), Some(ink), "{id}: ring pixel at {on:?} is {color}");
                assert_ne!(
                    at(shot, inside),
                    Some(ink),
                    "{id}: a second outline inside the ring at {inside:?}"
                );
                assert_ne!(
                    at(shot, outside),
                    Some(ink),
                    "{id}: an offset ring outside at {outside:?}"
                );
            }
        }
    }
}

/// Presses one chord or types `type:<text>`.
fn press(d: &mut Driver, key: &str) {
    match key.strip_prefix("type:") {
        Some(text) => {
            d.type_text(&text.replace('~', " "));
        }
        None => {
            d.keys(key);
        }
    }
}

/// Walks `s-keyboard-walk` through [`WALK`] and checks the steps `checked` (indices into it): after each of their
/// keys the focused stop is the listed one with its one ring. The steps before them are only replayed (one frame
/// per key, so each Tab moves through the stops of the last layout, no capture): one capture per checked key keeps
/// each segment of the walk within `limits.max_test_ms`.
fn walk(checked: std::ops::Range<usize>) {
    let mut d = Scenario::new("s-keyboard-walk").backend(Backend::selected()).open();
    let first = d.capture();
    if checked.start == 0 {
        assert_eq!(first.focus(), None, "the walk starts in the terminal");
    }
    // The caption buttons exist where the app draws its own caption (Windows, Linux CSD); with server
    // decorations (the test platform on Linux) the cycle goes from `+` back to the rail.
    let caption = first.has_id("tabs.ctl:min");
    let drawn = |id: &str| caption || !id.starts_with("tabs.ctl:");
    for (number, (keys, want)) in WALK.iter().enumerate().take(checked.end) {
        let keys: Vec<&str> = keys.split(' ').collect();
        assert_eq!(keys.len(), want.len(), "step {number}: one expected focus per key");
        for (key, want) in keys.iter().zip(want.iter()).filter(|(_, want)| drawn(want)) {
            press(&mut d, key);
            if !checked.contains(&number) {
                d.frame();
                continue;
            }
            let shot = d.capture();
            let focus = shot.focus().map(str::to_owned);
            assert_eq!(focus, Some(real(want)), "step {number}: after {key:?} ({want})");
            if shot.backend.has_pixels() {
                assert_ring(&shot, want);
            }
        }
    }
}

/// The walk's segments, by [`WALK`] index, one test each: the chrome cycle (steps 1–6, the rail of step 7, steps
/// 8–12), the overlays (usage popover and palette: steps 13–17; Edit modal: steps 18–20), the remove dialog (steps
/// 21–24) and the tree (step 25).
const SEGMENTS: [std::ops::Range<usize>; 7] = [0..6, 6..7, 7..12, 12..17, 17..23, 23..27, 27..WALK.len()];

/// The segments check every step once, and the steps list every stop of `expect.focus_ids` (each checked step
/// asserts its stop is focused, so together the segments visit them all).
#[test]
fn ac_a11y_04_05_the_walk_covers_every_stop() {
    case(
        "ac_a11y_04_05_the_walk_covers_every_stop",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "unit",
        || {
            let checked: Vec<usize> = SEGMENTS.iter().flat_map(Clone::clone).collect();
            assert_eq!(checked, (0..WALK.len()).collect::<Vec<_>>(), "each step in one segment");
            let listed: BTreeSet<&str> = WALK.iter().flat_map(|(_, want)| want.iter().copied()).collect();
            let missing: Vec<&&str> = FOCUS_IDS.iter().filter(|id| !listed.contains(**id)).collect();
            assert!(missing.is_empty(), "the walk never focuses {missing:?}");
        },
    );
}

#[test]
fn ac_a11y_04_05_a_walk_strip_and_lists() {
    case(
        "ac_a11y_04_05_a_walk_strip_and_lists",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact, probe, scan",
        || walk(SEGMENTS[0].clone()),
    );
}

#[test]
fn ac_a11y_04_05_b_walk_rail_cycle() {
    case(
        "ac_a11y_04_05_b_walk_rail_cycle",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact, probe, scan",
        || walk(SEGMENTS[1].clone()),
    );
}

#[test]
fn ac_a11y_04_05_c_walk_panel_cycle() {
    case(
        "ac_a11y_04_05_c_walk_panel_cycle",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact, probe, scan",
        || walk(SEGMENTS[2].clone()),
    );
}

#[test]
fn ac_a11y_04_05_d_walk_popover_and_palette() {
    case(
        "ac_a11y_04_05_d_walk_popover_and_palette",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact, probe, scan",
        || walk(SEGMENTS[3].clone()),
    );
}

#[test]
fn ac_a11y_04_05_e_walk_edit_modal() {
    case(
        "ac_a11y_04_05_e_walk_edit_modal",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact, probe, scan",
        || walk(SEGMENTS[4].clone()),
    );
}

#[test]
fn ac_a11y_04_05_f_walk_remove_dialog() {
    case(
        "ac_a11y_04_05_f_walk_remove_dialog",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact, probe, scan",
        || walk(SEGMENTS[5].clone()),
    );
}

#[test]
fn ac_a11y_04_05_g_walk_tree() {
    case(
        "ac_a11y_04_05_g_walk_tree",
        Some("AC-A11Y-04"),
        "s-keyboard-walk",
        "interact, probe, scan",
        || walk(SEGMENTS[6].clone()),
    );
}
