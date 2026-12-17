//! PAL area through the real root on FakeCore (ACCEPTANCE §PAL): the query field, step paths, result rows, the
//! selected row, chords, the empty line, keys and focus, the palette as the only chooser, stacked choices, the
//! placeholder and the f3-palette golden. (Host-level palette tests: `palette.rs`, `palette_modes.rs`.)

use gpui::Focusable as _;
use zookeepr_app::ui::palette::COMMAND_PLACEHOLDER;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::palette::{Lead, Mode, Palette, Step};
use zookeepr_app::vm::tree::RowKey;

use crate::harness::{
    Scenario, Spec, case,
    fake_core::real_id,
    ids::Rect,
    probe::Edge,
    render::{Driver, Shot},
    spec::Rgb,
};
use crate::tree::{root_of, row};

pub(crate) fn metric(name: &str) -> f32 {
    let value = &Spec::get().raw["metrics"]["palette"][name];
    value
        .as_integer()
        .map(|i| i as f32)
        .or_else(|| value.as_float().map(|f| f as f32))
        .unwrap_or_else(|| panic!("ui-spec has no metrics.palette.{name}"))
}

pub(crate) fn palette(driver: &mut Driver) -> Option<Palette> {
    let root = root_of(driver);
    driver
        .cx
        .update(|cx| root.read(cx).palette().map(|p| p.read(cx).palette().clone()))
}

/// Whether `f` holds with the window's focus.
pub(crate) fn focus(driver: &mut Driver, f: impl FnOnce(&RootView, &gpui::Window, &gpui::App) -> bool) -> bool {
    let root = root_of(driver);
    driver
        .cx
        .update_window(driver.window, |_, window, cx| f(root.read(cx), window, cx))
        .expect("window open")
}

pub(crate) fn terminal_focused(driver: &mut Driver) -> bool {
    focus(driver, |r, window, cx| {
        r.active_tab()
            .and_then(|id| r.terminal_view(id))
            .is_some_and(|v| v.focus_handle(cx).is_focused(window))
    })
}

pub(crate) fn palette_focused(driver: &mut Driver) -> bool {
    focus(driver, |r, window, cx| {
        r.palette()
            .is_some_and(|p| p.focus_handle(cx).contains_focused(window, cx))
    })
}

pub(crate) fn modal_focused(driver: &mut Driver) -> bool {
    focus(driver, |r, window, cx| {
        r.edit_modal()
            .is_some_and(|m| m.focus_handle(cx).contains_focused(window, cx))
    })
}

pub(crate) fn tree_focused(driver: &mut Driver) -> bool {
    focus(driver, |r, window, cx| r.projects().read(cx).is_focused(window))
}

pub(crate) fn cursor(driver: &mut Driver) -> Option<RowKey> {
    let root = root_of(driver);
    driver
        .cx
        .update(|cx| root.read(cx).projects().read(cx).tree().cursor().cloned())
}

pub(crate) fn current(driver: &mut Driver) -> Option<String> {
    let root = root_of(driver);
    driver.cx.update(|cx| {
        root.read(cx)
            .projects()
            .read(cx)
            .tree()
            .selected_id()
            .map(str::to_owned)
    })
}

pub(crate) fn overlays(driver: &mut Driver) -> (bool, bool, bool) {
    let root = root_of(driver);
    driver.cx.update(|cx| {
        let r = root.read(cx);
        (r.palette().is_some(), r.edit_modal().is_some(), r.dialog(cx).is_some())
    })
}

/// The cursor outline of the tree (AC-TREE-13): `muted` on all four edges of row `key`.
pub(crate) fn assert_outline(shot: &Shot, key: &str) {
    if !shot.backend.has_pixels() {
        return;
    }
    let muted = Spec::get().color("muted");
    let r = shot.bounds_of(&row(key));
    for (x, y) in [
        (r.x + r.w / 2.0, r.y),
        (r.x + r.w / 2.0, r.bottom() - 1.0),
        (r.x, r.center().1),
        (r.right() - 1.0, r.center().1),
    ] {
        let (px, py) = shot.device_point((x, y));
        assert_eq!(shot.pixel(px, py), muted, "{key}: cursor outline at ({x}, {y})");
    }
}

/// Visible result row ids in order, with their items.
pub(crate) fn rows(shot: &Shot) -> Vec<String> {
    let mut rows: Vec<&crate::harness::ids::IdBox> = shot
        .ids_matching("palette.row:")
        .into_iter()
        .filter(|b| b.visible && b.bounds.bottom() <= shot.logical.1)
        .collect();
    rows.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
    rows.into_iter()
        .map(|b| b.id.trim_start_matches("palette.row:").to_owned())
        .collect()
}

fn has_ink(shot: &Shot, region: Rect, token: Rgb) -> bool {
    let (x0, y0, x1, y1) = shot.device_rect(region);
    (y0..y1).any(|y| (x0..x1).any(|x| shot.pixel(x, y).max_channel_delta(token) <= 8))
}

/// The brightest channel in `region`.
fn peak(shot: &Shot, region: Rect) -> u8 {
    let (x0, y0, x1, y1) = shot.device_rect(region);
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| shot.pixel(x, y).0.into_iter().max().unwrap_or(0))
        .max()
        .unwrap_or(0)
}

fn role(name: &str) -> (f32, u16) {
    let role = &Spec::get().raw["type"]["roles"][name];
    (
        role["size"].as_integer().unwrap_or(0) as f32,
        role["weight"].as_integer().unwrap_or(0) as u16,
    )
}

/// The longest vertical run of exact `token` pixels in any column of `region`, in logical px.
fn longest_column(shot: &Shot, region: Rect, token: Rgb) -> f32 {
    let (x0, y0, x1, y1) = shot.device_rect(region);
    let longest = (x0..x1)
        .map(|x| {
            let (mut best, mut run) = (0u32, 0u32);
            for y in y0..y1 {
                run = if shot.pixel(x, y) == token { run + 1 } else { 0 };
                best = best.max(run);
            }
            best
        })
        .max()
        .unwrap_or(0);
    longest as f32 / shot.scale
}

/// AC-PAL-25 (f3-go-to-session): session rows are `row_height_two_line` tall: the status glyph slot, then the
/// `colors.muted` harness icon and the title; a `type.roles.secondary` second line; a right-aligned
/// `type.roles.time` end text.
#[test]
fn ac_pal_25_two_line_session_rows() {
    case(
        "ac_pal_25_two_line_session_rows",
        Some("AC-PAL-25"),
        "f3-go-to-session",
        "layout",
        || {
            let mut driver = Scenario::new("f3-go-to-session").open();
            let p = palette(&mut driver).expect("palette open");
            let shot = driver.capture();
            let text = driver.text_dump();
            let ids = rows(&shot);
            assert!(ids.len() >= 3, "session rows {ids:?}");
            let tol = shot.layout_tolerance();
            let (pad, gap) = (metric("row_padding_x"), metric("row_gap"));
            let (secondary, time) = (role("secondary").0, role("time").0);
            let slot_w = Spec::get().raw["status"]["lead_slot"]
                .as_integer()
                .expect("status.lead_slot") as f32;
            let mut glyphs = 0;
            for key in &ids {
                let item = p.items().iter().find(|i| i.id == key.as_str()).expect("row item");
                let Lead::Agent { status, .. } = item.lead else {
                    panic!("{key}: not a session row: {:?}", item.lead)
                };
                let id = format!("palette.row:{key}");
                shot.assert_height(&id, metric("row_height_two_line"));
                let r = shot.bounds_of(&id);
                // The glyph slot leads the row, empty without a status.
                let slot = shot.bounds_of(&format!("palette.row.glyph:{key}"));
                assert!(
                    (slot.x - (r.x + pad)).abs() <= tol && (slot.w - slot_w).abs() <= tol,
                    "{key}: glyph slot {slot:?}"
                );
                glyphs += usize::from(status.is_some());
                if shot.backend.has_pixels() {
                    let icon = Rect {
                        x: slot.right() + gap,
                        y: r.y,
                        w: 14.0,
                        h: r.h / 2.0,
                    };
                    assert!(
                        has_ink(&shot, icon, Spec::get().color("muted")),
                        "{key}: muted harness icon"
                    );
                }
                let second = item.second.as_ref().unwrap_or_else(|| panic!("{key}: no second line"));
                let runs: Vec<_> = text
                    .text_runs()
                    .filter(|run| run.line == second.text.as_ref())
                    .collect();
                assert!(!runs.is_empty(), "{key}: second line {:?} not painted", second.text);
                for run in runs.iter().filter(|run| run.family != "JetBrains Mono") {
                    assert_eq!(run.size, secondary, "{key}: second line run {:?}", run.text);
                }
                // The time since the agent's status changed, or since a shell's last activity.
                let end_text = item
                    .end
                    .as_deref()
                    .unwrap_or_else(|| panic!("{key}: a row without its time"));
                let end = shot.bounds_of(&format!("palette.row.end:{key}"));
                assert!(
                    (r.right() - pad - end.right()).abs() <= tol + 0.5,
                    "{key}: end text right-aligned"
                );
                assert!(
                    text.text_runs().any(|run| run.line == end_text && run.size == time),
                    "{key}: end text {end_text:?} at type.roles.time"
                );
            }
            assert!(glyphs >= 2, "status glyphs in {ids:?}");
        },
    );
}

/// AC-PAL-17 (f3-go-to-session): the second line of every session row, the agent's message after its place, is
/// `colors.muted` with no hue; only the characters the query matched (`plan`) are brighter (`fg_strong`, R4). A row
/// without a match in its second line holds the row's background and `muted`, and nothing else.
#[test]
fn ac_pal_17_session_second_lines_are_muted_without_hue() {
    case(
        "ac_pal_17_session_second_lines_are_muted_without_hue",
        Some("AC-PAL-17"),
        "f3-go-to-session",
        "scan",
        || {
            let mut driver = Scenario::new("f3-go-to-session").open();
            let p = palette(&mut driver).expect("palette open");
            let shot = driver.capture();
            if !shot.backend.has_pixels() {
                return;
            }
            let spec = Spec::get();
            let (muted, strong) = (spec.color("muted"), spec.color("fg_strong"));
            let (pad, gap) = (metric("row_padding_x"), metric("row_gap"));
            let slot_w = spec.raw["status"]["lead_slot"].as_integer().expect("status.lead_slot") as f32;
            let icon_w = 14.0;
            let ids = rows(&shot);
            assert!(ids.len() >= 3, "session rows {ids:?}");
            let (mut matched, mut plain) = (0, 0);
            for key in &ids {
                let item = p.items().iter().find(|i| i.id == key.as_str()).expect("row item");
                let second = item.second.as_ref().unwrap_or_else(|| panic!("{key}: no second line"));
                let r = shot.bounds_of(&format!("palette.row:{key}"));
                let end_x = shot
                    .id(&format!("palette.row.end:{key}"))
                    .map_or(r.right() - pad, |end| end.bounds.x);
                let text_x = r.x + pad + slot_w + gap + icon_w + gap;
                // The lower half of the row, between the icon column and the end text.
                let region = Rect {
                    x: text_x,
                    y: r.y + r.h / 2.0,
                    w: end_x - gap - text_x,
                    h: r.h / 2.0 - 1.0,
                };
                let (px, py) = shot.device_point((r.x + 2.0, r.y + 2.0));
                let row_bg = shot.pixel(px, py);
                shot.no_hue(Some(region), &[]);
                assert!(
                    has_ink(&shot, region, muted),
                    "{key}: second line {:?} is painted in muted",
                    second.text
                );
                if second.text.to_lowercase().contains("plan") {
                    matched += 1;
                    shot.scan_region(Some(region), &[row_bg, muted, strong], &[]);
                } else {
                    plain += 1;
                    shot.scan_region(Some(region), &[row_bg, muted], &[]);
                }
            }
            assert!(matched >= 1 && plain >= 1, "matched {matched}, plain {plain}: {ids:?}");
        },
    );
}

/// AC-PAL-02: `palette.query` is `query_height` tall with `query_padding_x` padding, its text at
/// `type.roles.palette_query`, a `colors.fg` bottom hairline while focused, a `caret_height_palette` caret, no box.
#[test]
fn ac_pal_02_query_field() {
    case(
        "ac_pal_02_query_field",
        Some("AC-PAL-02"),
        "s-palette-empty, f3-palette",
        "probe",
        || {
            for (scenario, text) in [("s-palette-empty", COMMAND_PLACEHOLDER), ("f3-palette", "work")] {
                let shot = Scenario::new(scenario).render();
                shot.assert_height("palette.query", metric("query_height"));
                let (query, input) = (shot.bounds_of("palette.query"), shot.bounds_of("palette.query.input"));
                let tol = shot.layout_tolerance();
                assert!(
                    (input.x - query.x - metric("query_padding_x")).abs() <= tol
                        && (query.right() - input.right() - metric("query_padding_x")).abs() <= tol,
                    "{scenario}: padding {query:?} {input:?}"
                );
                let (size, weight) = role("palette_query");
                let run = shot
                    .text()
                    .text_runs()
                    .find(|r| r.line.trim() == text)
                    .unwrap_or_else(|| panic!("{scenario}: {text:?} not painted: {:?}", shot.text().strings()));
                assert_eq!(
                    (run.size, run.weight()),
                    (size, weight),
                    "{scenario}: {text} at palette_query"
                );
                assert_eq!(run.family, Spec::get().type_.ui, "{scenario}: palette_query family");
                if shot.backend.has_pixels() {
                    let spec = Spec::get();
                    shot.probe_hairline("palette.query", Edge::Bottom, spec.color("fg"));
                    // No box: the query's own first and last device rows and columns are `bg` (the palette's edge lies
                    // outside them), away from the text.
                    let bg = spec.color("bg");
                    let (x0, y0, x1, y1) = shot.device_rect(query);
                    let my = (y0 + y1) / 2;
                    let (_, _, tx1, _) = shot.device_rect(input);
                    for (x, y) in [
                        (x0, my),
                        (x0 + 1, my),
                        (x1 - 1, my),
                        (x1 - 2, my),
                        (tx1 + 2, y0),
                        (tx1 + 2, y0 + 1),
                    ] {
                        assert_eq!(shot.pixel(x, y), bg, "{scenario}: no box edge at ({x}, {y})");
                    }
                    let caret = longest_column(&shot, input, spec.color("caret"));
                    let want = spec.raw["metrics"]["caret_height_palette"].as_integer().unwrap_or(0) as f32;
                    assert!((caret - want).abs() <= 1.0, "{scenario}: caret {caret} px, want {want}");
                }
            }
        },
    );
}

/// The `from ›` step of f3-new-worktree (`s-new-worktree-from`): Enter on `Create branch login-fix from…`.
pub(crate) fn new_worktree_from() -> Driver {
    Scenario::new("f3-new-worktree")
        .step("from", |d| {
            let p = palette(d).expect("the new-worktree palette");
            let at = p
                .results()
                .iter()
                .position(|r| p.items()[r.index].title.ends_with("from…"))
                .expect("a `from…` row");
            for _ in 0..at {
                d.keys("down");
            }
            d.keys("enter");
        })
        .open()
}

/// AC-PAL-03 on `driver`'s open step: its path is `path`, `colors.muted`, left of the query; no step numbers, no
/// eyebrow.
fn assert_step_path(driver: &mut Driver, path: &str) {
    let p = palette(driver).expect("palette open");
    assert_eq!(p.mode().path().as_deref(), Some(path));
    assert!(!path.chars().any(|c| c.is_ascii_digit()), "no step numbers");
    let shot = driver.capture();
    let dump = driver.text_dump();
    assert!(
        dump.has(path) || dump.strings().iter().any(|s| s.starts_with(path)),
        "{path} painted: {:?}",
        dump.strings()
    );
    let (bar, query, input) = (
        shot.bounds_of("palette.query.path"),
        shot.bounds_of("palette.query"),
        shot.bounds_of("palette.query.input"),
    );
    shot.assert_inside("palette.query.path", "palette.query");
    let tol = shot.layout_tolerance() + 0.5;
    assert!(
        (input.x - bar.right() - metric("path_margin")).abs() <= tol,
        "path then `path_margin` then the query: {bar:?} {input:?}"
    );
    assert!((bar.x - query.x - metric("query_padding_x")).abs() <= tol, "{bar:?}");
    // No eyebrow: nothing between the palette's top edge and the query row.
    let pal = shot.bounds_of("palette");
    assert!(
        (query.y - pal.y).abs() <= 1.0 + tol,
        "the query is the palette's first row"
    );
    if shot.backend.has_pixels() {
        let muted = Spec::get().color("muted");
        assert!(has_ink(&shot, bar, muted), "muted ink");
        let top = muted.0.into_iter().max().unwrap_or(0);
        assert!(peak(&shot, bar) <= top.saturating_add(2), "never brighter than muted");
    }
}

/// AC-PAL-03: multi-step prompts show their path as `colors.muted` text left of the query (`New worktree ›`).
#[test]
fn ac_pal_03_a_new_worktree_path() {
    case(
        "ac_pal_03_a_new_worktree_path",
        Some("AC-PAL-03"),
        "f3-new-worktree",
        "probe, unit",
        || {
            assert_step_path(&mut Scenario::new("f3-new-worktree").open(), "New worktree ›");
        },
    );
}

/// AC-PAL-03: the `from ›` step's path (`New worktree › login-fix › from ›`).
#[test]
fn ac_pal_03_b_from_path() {
    case(
        "ac_pal_03_b_from_path",
        Some("AC-PAL-03"),
        "s-new-worktree-from",
        "probe, unit",
        || {
            assert_step_path(&mut new_worktree_from(), "New worktree › login-fix › from ›");
        },
    );
}

/// AC-PAL-04: one-line rows are `row_height` tall: lead slot · `muted` kind icon · title, and a right-aligned end
/// text (chord or time).
#[test]
fn ac_pal_04_one_line_rows() {
    case(
        "ac_pal_04_one_line_rows",
        Some("AC-PAL-04"),
        "s-palette-empty, f3-palette",
        "layout",
        || {
            for scenario in ["s-palette-empty", "f3-palette"] {
                let mut driver = Scenario::new(scenario).open();
                let p = palette(&mut driver).expect("palette open");
                let shot = driver.capture();
                let ids = rows(&shot);
                assert!(!ids.is_empty(), "{scenario}: rows");
                let pal = shot.bounds_of("palette");
                let tol = shot.layout_tolerance();
                let (pad, gap, icon) = (metric("row_padding_x"), metric("row_gap"), 14.0);
                let mut with_end = 0;
                for key in &ids {
                    let item = p.items().iter().find(|i| i.id == key.as_str()).expect("row item");
                    assert!(item.second.is_none(), "{key}: one-line row");
                    let id = format!("palette.row:{key}");
                    shot.assert_height(&id, metric("row_height"));
                    let r = shot.bounds_of(&id);
                    assert!((r.w - (pal.w - 2.0)).abs() <= tol, "{key}: palette width");
                    for end in [format!("palette.row.chord:{key}"), format!("palette.row.end:{key}")] {
                        if let Some(b) = shot.id(&end) {
                            with_end += 1;
                            let b = b.bounds;
                            assert!((r.right() - pad - b.right()).abs() <= tol + 0.5, "{end}: right-aligned");
                            assert!((b.center().1 - r.center().1).abs() <= 1.0 + tol, "{end}: centred");
                        }
                    }
                    if shot.backend.has_pixels()
                        && let Lead::Icon(_) = item.lead
                    {
                        let slot = Rect {
                            x: r.x + pad,
                            y: r.y,
                            w: icon,
                            h: r.h,
                        };
                        assert!(
                            has_ink(&shot, slot, Spec::get().color("muted")),
                            "{key}: muted kind icon"
                        );
                        let fg = Spec::get().color("fg");
                        let text = Rect {
                            x: slot.right() + gap,
                            w: 60.0,
                            ..slot
                        };
                        assert!(
                            has_ink(&shot, text, fg) || has_ink(&shot, text, Spec::get().color("fg_strong")),
                            "{key}: the title follows the icon"
                        );
                    }
                }
                assert!(with_end > 0, "{scenario}: rows with end text");
            }
        },
    );
}

/// AC-PAL-05: the selected row is filled `fill_selected` across the palette width (the leftmost 4 px equal the
/// fill, no bar) and its title is `fg_strong`.
#[test]
fn ac_pal_05_selected_row() {
    case(
        "ac_pal_05_selected_row",
        Some("AC-PAL-05"),
        "s-palette-empty, f3-palette",
        "probe",
        || {
            for scenario in ["s-palette-empty", "f3-palette"] {
                let mut driver = Scenario::new(scenario).open();
                let p = palette(&mut driver).expect("palette open");
                let selected = p.selected().expect("a selected row").id.to_string();
                let shot = driver.capture();
                assert_eq!(
                    rows(&shot).first(),
                    Some(&selected),
                    "{scenario}: the first row is selected"
                );
                if !shot.backend.has_pixels() {
                    continue;
                }
                let spec = Spec::get();
                let (fill, bg) = (spec.color("fill_selected"), spec.color("bg"));
                // The selected row and the rows under it near the top.
                for key in rows(&shot).into_iter().take(6) {
                    let r = shot.bounds_of(&format!("palette.row:{key}"));
                    let want = if key == selected { fill } else { bg };
                    for dx in [0.5, 1.5, 2.5, 3.5] {
                        let (x, y) = shot.device_point((r.x + dx, r.y + r.h / 2.0));
                        assert_eq!(shot.pixel(x, y), want, "{key}: leftmost 4 px at ({x}, {y})");
                    }
                    let (x, y) = shot.device_point((r.right() - 1.5, r.y + r.h / 2.0));
                    assert_eq!(shot.pixel(x, y), want, "{key}: across the palette width");
                    shot.no_accent_bar(&format!("palette.row:{key}"), want);
                    if key == selected {
                        let title = Rect {
                            x: r.x + metric("row_padding_x") + 14.0,
                            w: 120.0,
                            ..r
                        };
                        assert!(has_ink(&shot, title, spec.color("fg_strong")), "{key}: fg_strong title");
                    }
                }
            }
        },
    );
}

/// AC-PAL-06: action rows show their chord right-aligned as `type.roles.keyboard_hint` plain text; no
/// `line`/`line_strong` pixel or fill surrounds it.
#[test]
fn ac_pal_06_chords_are_plain_text() {
    case(
        "ac_pal_06_chords_are_plain_text",
        Some("AC-PAL-06"),
        "s-palette-empty, f3-palette",
        "probe",
        || {
            for (scenario, chords) in [
                (
                    "f3-palette",
                    &[
                        ("worktree.create", "Ctrl+Shift+N"),
                        ("worktree.next", "Ctrl+Shift+]"),
                        ("worktree.prev", "Ctrl+Shift+["),
                    ][..],
                ),
                ("s-palette-empty", &[("tab.new", "Ctrl+Shift+T")][..]),
            ] {
                let mut driver = Scenario::new(scenario).open();
                let p = palette(&mut driver).expect("palette open");
                let selected = p.selected().map(|i| i.id.to_string());
                let shot = driver.capture();
                let dump = driver.text_dump();
                let (size, weight) = role("keyboard_hint");
                for (key, chord) in chords {
                    let item = p.items().iter().find(|i| i.id == *key).expect("action row");
                    assert_eq!(item.chord.map(|c| c.to_string()).as_deref(), Some(*chord), "{key}");
                    let run = dump
                        .text_runs()
                        .find(|r| r.line.trim() == *chord)
                        .unwrap_or_else(|| panic!("{chord} not painted: {:?}", dump.strings()));
                    assert_eq!((run.size, run.weight()), (size, weight), "{chord}: keyboard_hint");
                    if !shot.backend.has_pixels() {
                        continue;
                    }
                    let spec = Spec::get();
                    let b = shot.bounds_of(&format!("palette.row.chord:{key}"));
                    let r = shot.bounds_of(&format!("palette.row:{key}"));
                    let row_bg = if selected.as_deref() == Some(*key) {
                        spec.color("fill_selected")
                    } else {
                        spec.color("bg")
                    };
                    assert!(has_ink(&shot, b, spec.color("muted")), "{chord}: muted");
                    // The ring around the chord inside its row: only the row's own background.
                    let ring = Rect {
                        x: b.x - 4.0,
                        y: r.y + 1.0,
                        w: b.w + 8.0,
                        h: r.h - 2.0,
                    };
                    let (x0, y0, x1, y1) = shot.device_rect(ring);
                    let (ix0, iy0, ix1, iy1) = shot.device_rect(b);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            if (ix0..ix1).contains(&x) && (iy0..iy1).contains(&y) {
                                continue;
                            }
                            assert_eq!(
                                shot.pixel(x, y),
                                row_bg,
                                "{chord}: no keycap edge or fill at ({x}, {y})"
                            );
                        }
                    }
                }
            }
        },
    );
}

/// AC-PAL-10: a query with no results shows exactly one `colors.muted` line `copy.no_matches`.
#[test]
fn ac_pal_10_no_matches_line() {
    case(
        "ac_pal_10_no_matches_line",
        Some("AC-PAL-10"),
        "s-palette-nomatch",
        "probe",
        || {
            let shot = Scenario::new("s-palette-nomatch").render();
            let want = Spec::get().raw["copy"]["no_matches"].as_str().expect("copy.no_matches");
            assert!(rows(&shot).is_empty(), "no result rows");
            assert!(shot.has_id("palette.empty"));
            shot.assert_inside("palette.empty", "palette");
            let strings = shot.text().strings();
            assert_eq!(strings.iter().filter(|s| s.as_str() == want).count(), 1, "{strings:?}");
            let pal = shot.bounds_of("palette");
            if shot.backend.has_pixels() {
                let muted = Spec::get().color("muted");
                let line = shot.bounds_of("palette.empty");
                assert!(has_ink(&shot, line, muted), "muted ink");
                assert!(
                    peak(&shot, line) <= muted.0.into_iter().max().unwrap_or(0) + 2,
                    "only muted"
                );
                // Below the line the palette is empty: nothing else is listed.
                // Inset past the rounded corners (`metrics.radius_max`).
                let below = Rect {
                    x: pal.x + 6.0,
                    y: line.bottom(),
                    w: pal.w - 12.0,
                    h: pal.bottom() - line.bottom() - 1.0,
                };
                if below.h > 0.0 {
                    shot.probe_region(below, Spec::get().color("bg"));
                }
            }
        },
    );
}

/// AC-PAL-11: ↑/↓ move the selection, Enter runs it; Escape restores the invoker (the terminal; the tree row in
/// `s-invoker-tree`); a navigation item focuses its destination's terminal; an action that opens another overlay
/// hands it focus, and cancelling that overlay returns focus to the original invoker.
#[test]
fn ac_pal_11_a_from_the_terminal() {
    case(
        "ac_pal_11_a_from_the_terminal",
        Some("AC-PAL-11"),
        "s-palette-empty",
        "interact",
        || {
            let mut d = Scenario::new("s-palette-empty").open();
            assert!(palette_focused(&mut d), "the query has focus");
            let ids = |d: &mut Driver| {
                let p = palette(d).expect("palette");
                p.results()
                    .iter()
                    .map(|r| p.items()[r.index].id.to_string())
                    .collect::<Vec<_>>()
            };
            let all = ids(&mut d);
            d.keys("down down up");
            assert_eq!(
                palette(&mut d).and_then(|p| p.selected().map(|i| i.id.to_string())),
                Some(all[1].clone())
            );
            d.keys("escape");
            assert_eq!(overlays(&mut d), (false, false, false));
            assert!(terminal_focused(&mut d), "Escape returns focus to the terminal");

            // A navigation item: away to fix-pty, then back to ui-mockups, whose terminal takes focus.
            let (fix, ui) = (real_id("base-c3", "w_fix_pty"), real_id("base-c3", "w_ui_mockups"));
            d.keys("ctrl-shift-p").type_text("fix-pty").keys("enter");
            assert_eq!(current(&mut d).as_deref(), Some(fix.as_str()));
            d.keys("ctrl-shift-p").type_text("ui-mockups").keys("enter");
            assert_eq!(current(&mut d).as_deref(), Some(ui.as_str()));
            assert!(terminal_focused(&mut d), "the destination's terminal has focus");

            // An action opening another overlay hands it focus; cancelling it returns to the terminal.
            d.keys("ctrl-shift-p").type_text("edit project").keys("enter");
            assert_eq!(
                overlays(&mut d),
                (false, true, false),
                "the Edit modal replaced the palette"
            );
            assert!(modal_focused(&mut d), "the modal has focus");
            d.keys("escape");
            assert_eq!(overlays(&mut d), (false, false, false));
            assert!(terminal_focused(&mut d), "back to the original invoker");
        },
    );
}

/// AC-PAL-11: Enter runs the selected row (f3-palette: `New worktree…` opens its step); Escape restores the
/// terminal.
#[test]
fn ac_pal_11_b_enter_runs_the_selection() {
    case(
        "ac_pal_11_b_enter_runs_the_selection",
        Some("AC-PAL-11"),
        "f3-palette",
        "interact",
        || {
            let mut f = Scenario::new("f3-palette").open();
            f.keys("enter");
            let p = palette(&mut f).expect("the new-worktree step");
            assert!(matches!(p.mode(), Mode::Text(Step::NewWorktree(_))), "{:?}", p.mode());
            f.keys("escape");
            assert!(terminal_focused(&mut f));
        },
    );
}

/// AC-PAL-11: opened from the focused tree row (`s-invoker-tree`), Escape returns focus to the row with its
/// cursor outline, also after an action handed focus to the Edit modal.
#[test]
fn ac_pal_11_c_from_the_tree() {
    case(
        "ac_pal_11_c_from_the_tree",
        Some("AC-PAL-11"),
        "s-invoker-tree",
        "interact",
        || {
            let fix = real_id("base-c3", "w_fix_pty");
            let mut t = Scenario::new("c3-keyboard").open();
            let fix_row = RowKey::Worktree(fix.clone());
            assert!(tree_focused(&mut t) && cursor(&mut t) == Some(fix_row.clone()));
            t.keys("ctrl-shift-p");
            assert!(palette_focused(&mut t));
            t.keys("escape");
            assert!(tree_focused(&mut t), "the tree row is the invoker");
            assert_eq!(cursor(&mut t), Some(fix_row.clone()));
            assert_outline(&t.capture(), &fix);
            t.keys("ctrl-shift-p").type_text("edit project").keys("enter");
            assert!(modal_focused(&mut t));
            t.keys("escape");
            assert!(tree_focused(&mut t), "cancelling the modal returns to the tree row");
            assert_eq!(cursor(&mut t), Some(fix_row));
            assert_outline(&t.capture(), &fix);
        },
    );
}
