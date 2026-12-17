//! M2.U5 Edit modal, the remaining criteria over the c3 tree fed directly: focus on open (AC-MODAL-02), labels
//! (05), the icon grid (06), the current-choice outline (07), the colour row (08), the buttons (12), a chosen image
//! (16), the flat picker (19), rename never inline (25), and the c3-edit-* / c3-rename goldens (32 – 36).

use serde_json::json;
use zookeepr_app::{
    icons::Icon,
    ui::fonts::ui_font,
    vm::{edit::IconPick, edit::Stop, tree::RowKey},
};

use super::{edit, focus, open, requests, with_root, zk};
use crate::harness::{
    Backend, Scenario, case,
    ids::Rect,
    probe::{Edge, TextRun, calibrate_text},
    render::Shot,
    spec::{Rgb, Spec},
};
use crate::layout::metric;
use crate::tree::{GROUP, P_ZK, W_LOGIN, c3_app, row};

fn color(name: &str) -> Rgb {
    Spec::get().color(name)
}

fn copy(key: &str) -> String {
    Spec::get().raw["copy"][key].as_str().unwrap_or_default().to_owned()
}

fn role(role: &str, key: &str) -> f32 {
    let v = &Spec::get().raw["type"]["roles"][role][key];
    v.as_float()
        .or_else(|| v.as_integer().map(|i| i as f64))
        .unwrap_or_else(|| panic!("type.roles.{role}.{key}")) as f32
}

fn near(shot: &Shot, got: f32, want: f32, what: &str) {
    assert!((got - want).abs() <= shot.layout_tolerance(), "{what}: {got} != {want}");
}

/// The brightest pixel of `rect` against `bg`.
fn peak(shot: &Shot, rect: Rect, bg: Rgb) -> Rgb {
    let (x0, y0, x1, y1) = shot.device_rect(rect);
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| shot.pixel(x, y))
        .max_by_key(|p| p.max_channel_delta(bg))
        .unwrap_or(bg)
}

/// The text in `rect` is `ink`: its peak equals the peak of the same string painted alone in `ink`.
fn assert_text_ink(shot: &Shot, rect: Rect, text: &str, weight: u16, size: f32, ink: Rgb) {
    let bg = color("bg");
    let run = TextRun {
        text: text.into(),
        font: ui_font(weight),
        size,
        origin: (rect.x, rect.y),
    };
    let calibration = calibrate_text(shot, &run, ink, bg);
    let want = calibration
        .pixels()
        .map(Rgb::from_pixel)
        .max_by_key(|p| p.max_channel_delta(bg))
        .unwrap_or(bg);
    let got = peak(shot, rect, bg);
    let tol = Spec::get().limits.text_fit_residual;
    assert!(
        got.max_channel_delta(want) <= tol,
        "{text:?}: peak ink {got} != {want} ±{tol}"
    );
}

/// A painted chrome run `(size, weight)` whose text is `text`.
fn run_style(dump: &crate::harness::text::TextDump, text: &str) -> Option<(f32, u16)> {
    dump.text_runs().find(|r| r.text == text).map(|r| (r.size, r.weight()))
}

#[test]
fn ac_modal_02_opens_with_focus_in_the_name() {
    case(
        "ac_modal_02_opens_with_focus_in_the_name",
        Some("AC-MODAL-02"),
        "c3-edit-project",
        "interact, probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-modal-02");
            open(&mut app, "project.rename", zk());
            assert_eq!(focus(&app), Some(Stop::Name));
            let selects = edit(&app).map(|e| e.selects_name()).expect("open");
            let shot = app.driver.capture();
            if shot.backend.has_pixels() {
                shot.probe_hairline("modal.name", Edge::Bottom, color("fg"));
                // The caret: a 1 px `colors.caret` bar `caret_height_field` tall inside the field.
                let field = shot.bounds_of("modal.name");
                let caret = color("caret");
                let want = Spec::get().raw["metrics"]["caret_height_field"]
                    .as_integer()
                    .expect("caret") as u32;
                let (x0, y0, x1, y1) = shot.device_rect(field);
                let tol = Spec::get().limits.probe_channel_tolerance;
                let best = (x0..x1)
                    .map(|x| {
                        (y0..y1)
                            .filter(|&y| shot.pixel(x, y).max_channel_delta(caret) <= tol)
                            .count() as u32
                    })
                    .max()
                    .unwrap_or(0);
                assert!(
                    best + 1 >= (want as f32 * shot.scale) as u32,
                    "no caret: tallest caret-coloured column {best} px"
                );
            }
            // Typing edits the name (replacing it when it opened selected).
            app.driver.type_text("zk").keys("enter");
            let name = if selects {
                "zk".to_owned()
            } else {
                "zookeeprzk".to_owned()
            };
            let sent = requests(&app);
            assert_eq!(sent.len(), 1, "{sent:?}");
            assert_eq!(sent[0].0, "project.rename");
            assert_eq!(sent[0].1["name"], json!(name));
        },
    );
}

#[test]
fn ac_modal_05_icon_and_colour_labels() {
    case(
        "ac_modal_05_icon_and_colour_labels",
        Some("AC-MODAL-05"),
        "c3-edit-project",
        "probe, layout",
        || {
            let mut app = c3_app(Backend::selected(), "ac-modal-05");
            open(&mut app, "project.rename", zk());
            let shot = app.driver.capture();
            let dump = app.driver.text_dump();
            let (icon_label, colour_label) = (copy("modal_icon_label"), copy("modal_colour_label"));
            for label in [&icon_label, &colour_label] {
                assert!(dump.has(label), "{label:?} painted: {:?}", dump.strings());
                assert_eq!(
                    run_style(&dump, label),
                    Some((role("modal_label", "size"), role("modal_label", "weight") as u16)),
                    "{label} at type.roles.modal_label"
                );
            }
            let gap = metric("modal", "label_margin_top");
            let (info, icon, icons, colour, colours) = (
                shot.bounds_of("modal.info"),
                shot.bounds_of("modal.label:icon"),
                shot.bounds_of("modal.icons"),
                shot.bounds_of("modal.label:colour"),
                shot.bounds_of("modal.colors"),
            );
            near(&shot, icon.y - info.bottom(), gap, "Icon label below the info row");
            near(
                &shot,
                colour.y - icons.bottom(),
                gap,
                "Colour label below the icon grid",
            );
            shot.assert_height("modal.label:icon", metric("modal", "label_height"));
            shot.assert_height("modal.label:colour", metric("modal", "label_height"));
            // Separate rows: each label alone on its line, above its block.
            shot.assert_vertical_order(&["modal.label:icon", "modal.icons", "modal.label:colour", "modal.colors"]);
            assert!(icon.bottom() <= icons.y && colour.bottom() <= colours.y);
            if shot.backend.has_pixels() {
                let (size, weight) = (role("modal_label", "size"), role("modal_label", "weight") as u16);
                assert_text_ink(&shot, icon, &icon_label, weight, size, color("muted"));
                assert_text_ink(&shot, colour, &colour_label, weight, size, color("muted"));
            }
        },
    );
}

#[test]
fn ac_modal_06_icon_grid_columns_gaps_order_and_custom() {
    case(
        "ac_modal_06_icon_grid_columns_gaps_order_and_custom",
        Some("AC-MODAL-06"),
        "c3-edit-project",
        "layout, unit",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-modal-06");
            open(&mut app, "project.rename", zk());
            let shot = app.driver.capture();
            let spec = Spec::get();
            let curated: Vec<String> = spec.raw["icons"]["curated"]
                .as_array()
                .expect("icons.curated")
                .iter()
                .map(|i| i["name"].as_str().expect("name").to_owned())
                .collect();
            let animals = spec.raw["icons"]["curated_animal_count"].as_integer().expect("animals") as usize;
            assert_eq!(curated[..3], ["owl", "horse", "cat"], "animals first");
            assert_eq!(curated[animals], "folder", "then the objects");
            let cells: Vec<Rect> = curated
                .iter()
                .map(|n| shot.bounds_of(&format!("modal.icon:{n}")))
                .collect();
            assert_eq!(shot.ids_matching("modal.icon:").len(), curated.len());
            let columns = metric("modal", "icon_columns") as usize;
            let (gap, height) = (metric("modal", "icon_grid_gap"), metric("modal", "icon_cell_height"));
            for (at, cell) in cells.iter().enumerate() {
                let (r, c) = (at / columns, at % columns);
                let first = cells[r * columns];
                let top = cells[c];
                near(&shot, cell.y, first.y, &format!("{} on row {r}", curated[at]));
                near(&shot, cell.x, top.x, &format!("{} in column {c}", curated[at]));
                near(&shot, cell.h, height, "icon_cell_height");
                if c > 0 {
                    near(&shot, cell.x - cells[at - 1].right(), gap, "icon_grid_gap across");
                }
                if r > 0 {
                    near(&shot, cell.y - cells[at - columns].bottom(), gap, "icon_grid_gap down");
                }
            }
            // `Custom…` follows the last icon and spans `custom_cell_span` columns.
            let n = curated.len();
            let custom = shot.bounds_of("modal.icon.custom");
            let span = metric("modal", "custom_cell_span") as usize;
            let (r, c) = (n / columns, n % columns);
            near(&shot, custom.y, cells[r * columns].y, "Custom… on the last row");
            near(&shot, custom.x, cells[c].x, "Custom… after the last icon");
            let w = cells[0].w;
            near(
                &shot,
                custom.w,
                span as f32 * w + (span - 1) as f32 * gap,
                "Custom… span",
            );
            let dump = app.driver.text_dump();
            assert!(dump.has(&copy("modal_custom_icon")), "{:?}", dump.strings());
        },
    );
}

#[test]
fn ac_modal_07_current_choices_are_outlined_not_filled() {
    case(
        "ac_modal_07_current_choices_are_outlined_not_filled",
        Some("AC-MODAL-07"),
        "c3-edit-project",
        "probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-modal-07");
            open(&mut app, "project.rename", zk());
            let e = edit(&app).expect("open");
            assert_eq!(
                (e.current_cell(), e.current_swatch()),
                (0, 1),
                "owl and clay are current"
            );
            let shot = app.driver.capture();
            shot.pixels();
            let (strong, bg) = (color("fg_strong"), color("bg"));
            for id in ["modal.icon:owl", "modal.color:clay"] {
                for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                    shot.probe_hairline(id, edge, strong);
                }
                // Inside the outline, away from the glyph or dot: bg.
                let r = shot.bounds_of(id);
                shot.probe_px((r.x + 4.0, r.center().1), bg);
                shot.probe_px((r.center().0, r.y + 4.0), bg);
            }
            // Other cells have no outline.
            for id in ["modal.icon:horse", "modal.color:sand"] {
                shot.probe_no_hairline(id, Edge::Top, strong);
            }
        },
    );
}

#[test]
fn ac_modal_08_colour_row_none_swatches_custom() {
    case(
        "ac_modal_08_colour_row_none_swatches_custom",
        Some("AC-MODAL-08"),
        "c3-edit-project",
        "layout, probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-modal-08");
            open(&mut app, "project.rename", zk());
            let shot = app.driver.capture();
            let spec = Spec::get();
            let order: Vec<String> = spec.raw["swatches"]["order"]
                .as_array()
                .expect("swatches.order")
                .iter()
                .map(|s| s.as_str().expect("swatch").to_owned())
                .collect();
            assert_eq!(order.len(), 8);
            let mut ids = vec!["modal.color:none".to_owned()];
            ids.extend(order.iter().map(|s| format!("modal.color:{s}")));
            ids.push("modal.color:custom".into());
            let mut row = shot.ids_matching("modal.color:");
            row.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
            assert_eq!(row.iter().map(|b| b.id.clone()).collect::<Vec<_>>(), ids);
            let (cell, gap) = (metric("modal", "swatch_cell"), metric("modal", "swatch_gap"));
            for pair in row.windows(2) {
                near(&shot, pair[1].bounds.x - pair[0].bounds.right(), gap, "swatch_gap");
                near(&shot, pair[1].bounds.y, pair[0].bounds.y, "one row");
            }
            for b in &row[..row.len() - 1] {
                near(&shot, b.bounds.w, cell, &format!("{} swatch_cell", b.id));
                near(&shot, b.bounds.h, cell, &format!("{} swatch_cell", b.id));
            }
            let dump = app.driver.text_dump();
            // `swatches.none_glyph` is the `icons.none` asset's codepoint.
            assert_eq!(
                spec.raw["swatches"]["none_glyph"].as_str(),
                spec.raw["icons"]["none"].as_str(),
                "swatches.none_glyph"
            );
            assert_eq!(
                shot.icons_in(Icon::NoneColor.path(), shot.bounds_of("modal.color:none"))
                    .len(),
                1,
                "the None glyph is painted"
            );
            assert!(dump.has(&copy("modal_custom_colour")), "{:?}", dump.strings());
            if shot.backend.has_pixels() {
                let dot = metric("modal", "swatch_dot");
                let tol = spec.limits.probe_channel_tolerance;
                for name in &order {
                    let swatch = Rgb::parse(spec.raw["swatches"][name.as_str()].as_str().expect("hex")).expect("hex");
                    let r = shot.bounds_of(&format!("modal.color:{name}"));
                    shot.probe_px(r.center(), swatch);
                    // The dot's width across its centre row, in logical px.
                    let (x0, _, x1, _) = shot.device_rect(r);
                    let y = (r.center().1 * shot.scale) as u32;
                    let solid = (x0..x1)
                        .filter(|&x| shot.pixel(x, y).max_channel_delta(swatch) <= tol)
                        .count() as f32;
                    assert!(
                        (solid / shot.scale - dot).abs() <= 2.0,
                        "{name}: dot {} px wide, swatch_dot {dot}",
                        solid / shot.scale
                    );
                }
            }
        },
    );
}

#[test]
fn ac_modal_12_buttons_right_aligned_with_borders() {
    case(
        "ac_modal_12_buttons_right_aligned_with_borders",
        Some("AC-MODAL-12"),
        "c3-edit-project",
        "layout, probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-modal-12");
            open(&mut app, "project.rename", zk());
            let shot = app.driver.capture();
            let (modal, colours) = (shot.bounds_of("modal"), shot.bounds_of("modal.colors"));
            let (cancel, save) = (shot.bounds_of("modal.btn:cancel"), shot.bounds_of("modal.btn:primary"));
            near(
                &shot,
                save.right(),
                modal.right() - 1.0 - metric("modal", "padding"),
                "right-aligned",
            );
            near(
                &shot,
                save.x - cancel.right(),
                metric("modal", "buttons_gap"),
                "buttons_gap",
            );
            near(&shot, cancel.y, save.y, "one row");
            near(
                &shot,
                cancel.y - colours.bottom(),
                metric("modal", "buttons_margin_top"),
                "buttons_margin_top",
            );
            shot.assert_height("modal.btn:cancel", metric("modal", "button_height"));
            shot.assert_height("modal.btn:primary", metric("modal", "button_height"));
            let dump = app.driver.text_dump();
            let (cancel_text, save_text) = (copy("modal_cancel"), copy("modal_save"));
            assert_eq!(
                run_style(&dump, &cancel_text),
                Some((role("button", "size"), role("button", "weight") as u16))
            );
            assert_eq!(
                run_style(&dump, &save_text),
                Some((role("button_primary", "size"), role("button_primary", "weight") as u16))
            );
            if shot.backend.has_pixels() {
                let line = color("line_strong");
                for id in ["modal.btn:cancel", "modal.btn:primary"] {
                    shot.probe_hairline(id, Edge::Top, line);
                    shot.probe_hairline(id, Edge::Bottom, line);
                }
                assert_text_ink(
                    &shot,
                    cancel.inset(2.0),
                    &cancel_text,
                    role("button", "weight") as u16,
                    role("button", "size"),
                    color("muted"),
                );
                assert_text_ink(
                    &shot,
                    save.inset(2.0),
                    &save_text,
                    role("button_primary", "weight") as u16,
                    role("button_primary", "size"),
                    color("fg_strong"),
                );
            }
        },
    );
}

/// The `split-16.png` fixture: top 8 rows `#e06c75`, bottom 8 rows `#61afef`.
fn split_16() -> String {
    crate::harness::ui_dir()
        .join("fixtures/icons/split-16.png")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn ac_modal_16_a_chosen_image_is_the_untinted_icon_and_saves() {
    case(
        "ac_modal_16_a_chosen_image_is_the_untinted_icon_and_saves",
        Some("AC-MODAL-16"),
        "s-choose-image",
        "interact",
        || {
            let mut app = c3_app(Backend::selected(), "ac-modal-16");
            open(&mut app, "project.rename", zk());
            app.driver.click("modal.icon.custom");
            app.driver.type_text("rust");
            assert!(app.driver.capture().has_id("modal.glyph.image"));
            // `Choose image…` asks the platform chooser; its answer (the fake chooser's file) comes back to the modal.
            app.driver.click("modal.glyph.image");
            assert!(edit(&app).is_some(), "the modal stays open while the chooser is up");
            let path = split_16();
            let modal = app
                .root
                .read_with(&app.driver.cx, |r, _| r.edit_modal().cloned())
                .expect("open");
            app.driver
                .cx
                .update_window(app.driver.window, |_, window, cx| {
                    modal.update(cx, |m, cx| m.chosen(&path, window, cx))
                })
                .expect("window open");
            app.driver.cx.run_until_parked();
            let e = edit(&app).expect("open");
            assert_eq!(e.icon(), &IconPick::Image(path.clone()));
            app.driver.frame();
            let shot = app.driver.capture();
            let px16 = Spec::get().raw["limits"]["custom_icon_px"]
                .as_integer()
                .expect("custom_icon_px") as f32;
            let icon = shot.bounds_of("modal.name.icon");
            if shot.backend.has_pixels() {
                let (top, bottom) = (Rgb::parse("#e06c75").expect("hex"), Rgb::parse("#61afef").expect("hex"));
                let tol = Spec::get().limits.probe_channel_tolerance;
                let cy = icon.center().1;
                let count = |rgb: Rgb, dy: f32| {
                    let y = ((cy + dy) * shot.scale) as u32;
                    let (x0, _, x1, _) = shot.device_rect(icon.inset(-4.0));
                    (x0..x1)
                        .filter(|&x| shot.pixel(x, y).max_channel_delta(rgb) <= tol)
                        .count() as f32
                        / shot.scale
                };
                assert!(
                    (count(top, -4.0) - px16).abs() <= 1.0,
                    "top half {} px of #e06c75",
                    count(top, -4.0)
                );
                assert!(
                    (count(bottom, 4.0) - px16).abs() <= 1.0,
                    "bottom half {} px of #61afef",
                    count(bottom, 4.0)
                );
            }
            app.driver.click("modal.btn:primary");
            assert!(edit(&app).is_none());
            let sent = requests(&app);
            assert_eq!(sent.len(), 1, "{sent:?}");
            assert_eq!(sent[0].0, "project.rename");
            assert_eq!(
                (sent[0].1["id"].clone(), sent[0].1["icon"].clone()),
                (json!(P_ZK), json!(path))
            );
        },
    );
}

#[test]
fn ac_modal_19_the_picker_is_flat_with_outline_handles() {
    case(
        "ac_modal_19_the_picker_is_flat_with_outline_handles",
        Some("AC-MODAL-19"),
        "c3-edit-custom-color",
        "probe",
        || {
            let mut app = c3_app(Backend::selected(), "ac-modal-19");
            open(&mut app, "project.rename", zk());
            app.driver.click("modal.color:custom");
            app.driver.keys("ctrl-a").type_text("#7fb4ca");
            let shot = app.driver.capture();
            shot.pixels();
            let (sv, hue) = (shot.bounds_of("modal.picker.sv"), shot.bounds_of("modal.picker.hue"));
            let (bg, handle) = (color("bg"), color("picker_handle"));
            let tol = Spec::get().limits.probe_channel_tolerance;
            let at = |x: f32, y: f32| shot.pixel((x * shot.scale) as u32, (y * shot.scale) as u32);
            // Square corners: the top corners show the gradient (white, the pure hue), the strip's ends its red.
            let d = 0.5;
            for (x, y) in [
                (sv.x + d, sv.y + d),
                (sv.right() - d, sv.y + d),
                (hue.x + d, hue.center().1),
            ] {
                assert!(at(x, y).max_channel_delta(bg) > 40, "corner ({x}, {y}) is bg: rounded");
            }
            let corner = at(hue.right() - d, hue.y + d);
            assert!(
                corner.max_channel_delta(bg) > 40,
                "hue strip corner {corner} at {hue:?} is bg: rounded or short"
            );
            // No shadow: just outside the square and the strip, the surface equals the surface farther out.
            for (x, y, far) in [
                (sv.x - 2.0, sv.center().1, (sv.x - 8.0, sv.center().1)),
                (sv.right() + 2.0, sv.center().1, (sv.right() + 8.0, sv.center().1)),
                (sv.center().0, sv.y - 2.0, (sv.center().0, sv.y - 8.0)),
                (hue.x - 2.0, hue.center().1, (hue.x - 8.0, hue.center().1)),
                (
                    hue.center().0 - 40.0,
                    hue.bottom() + 2.0,
                    (hue.center().0 - 40.0, hue.bottom() + 6.0),
                ),
            ] {
                assert!(
                    at(x, y).max_channel_delta(at(far.0, far.1)) <= tol,
                    "({x}, {y}) {} != surface {}: a shadow",
                    at(x, y),
                    at(far.0, far.1)
                );
            }
            // The ring: a 1 px `picker_handle` circle round the colour, not a filled disc.
            let e = edit(&app).expect("open");
            let (rx, ry) = e.picker().expect("picker").ring();
            let (cx_, cy) = (sv.x + rx, sv.y + ry);
            assert!(at(cx_, cy).max_channel_delta(handle) > tol, "the ring is hollow");
            let rim = (0..32)
                .map(|k| {
                    let a = k as f32 * std::f32::consts::TAU / 32.0;
                    (cx_ + 4.5 * a.cos(), cy + 4.5 * a.sin())
                })
                .filter(|&(x, y)| at(x, y).max_channel_delta(handle) <= 40)
                .count();
            assert!(rim >= 16, "only {rim}/32 rim samples are picker_handle");
            // The bar: its 1 px border pokes out above the 8 px strip, its inside shows the strip.
            let bx = hue.x + e.picker().expect("picker").bar();
            assert!(
                at(bx, hue.y - 1.5).max_channel_delta(handle) <= 40,
                "the bar's top border"
            );
            assert!(
                at(bx, hue.center().1).max_channel_delta(handle) > tol,
                "the bar is hollow"
            );
        },
    );
}

#[test]
fn ac_modal_25_rename_is_never_inline() {
    case(
        "ac_modal_25_rename_is_never_inline",
        Some("AC-MODAL-25"),
        "c3-edit-worktree",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-modal-25");
            let before: Vec<String> = app
                .driver
                .capture()
                .ids_matching("panel.tree")
                .iter()
                .map(|b| b.id.clone())
                .collect();
            let no_field = |shot: &Shot| {
                let fields: Vec<&str> = shot
                    .ids_matching("panel.tree")
                    .into_iter()
                    .map(|b| b.id.as_str())
                    .filter(|id| id.contains("input") || id.contains("field") || id.contains("rename"))
                    .collect();
                assert!(fields.is_empty(), "an editable field in the tree: {fields:?}");
            };
            // Each rename runs from the palette action on its row and opens the modal.
            let (project, name) = GROUP.split_once('/').expect("group");
            let cases = [
                ("worktree.rename", RowKey::Worktree(W_LOGIN.into()), "Rename worktree"),
                ("project.rename", zk(), "Edit project"),
                ("group.create", zk(), "New group in zookeepr"),
                (
                    "group.rename",
                    RowKey::Group {
                        project: project.into(),
                        name: name.into(),
                    },
                    "Edit group",
                ),
            ];
            for (id, key, title) in cases {
                open(&mut app, id, key);
                assert_eq!(edit(&app).map(|e| e.title().to_owned()).as_deref(), Some(title), "{id}");
                let shot = app.driver.capture();
                assert!(shot.has_id("modal.name"), "{id}: the modal's name field");
                no_field(&shot);
                app.driver.keys("escape");
                assert!(edit(&app).is_none());
            }
            // From the tree: a double-click opens the worktree, F2 does nothing editable, and the rows are unchanged.
            app.driver.click(&row(W_LOGIN));
            app.driver.click(&row(W_LOGIN));
            assert!(edit(&app).is_none());
            app.driver.keys("ctrl-shift-e f2");
            assert!(edit(&app).is_none());
            let shot = app.driver.capture();
            no_field(&shot);
            // The keyboard cursor row shows its actions (DECISIONS 2026-12-16 hover states); they are no field.
            let after: Vec<String> = shot
                .ids_matching("panel.tree")
                .iter()
                .map(|b| b.id.clone())
                .filter(|id| !id.starts_with("panel.tree.row.actions"))
                .collect();
            assert_eq!(before.len(), after.len(), "the tree's elements are unchanged");
            // The palette's Rename worktree… runs the same modal on the current worktree.
            assert!(with_root(&mut app, |r, w, cx| r.run_action("worktree.rename", w, cx)));
            assert_eq!(
                edit(&app).map(|e| e.title().to_owned()).as_deref(),
                Some("Rename worktree")
            );
            assert!(requests(&app).is_empty(), "nothing sent");
        },
    );
}

fn golden(name: &str, ac: &str, scenario: &str) {
    case(name, Some(ac), scenario, "golden", || {
        Scenario::new(scenario).render().golden();
    });
}

#[test]
fn ac_modal_32_c3_edit_project_golden() {
    golden("ac_modal_32_c3_edit_project_golden", "AC-MODAL-32", "c3-edit-project");
}

#[test]
fn ac_modal_33_c3_edit_custom_icon_golden() {
    golden(
        "ac_modal_33_c3_edit_custom_icon_golden",
        "AC-MODAL-33",
        "c3-edit-custom-icon",
    );
}

#[test]
fn ac_modal_34_c3_edit_custom_color_golden() {
    golden(
        "ac_modal_34_c3_edit_custom_color_golden",
        "AC-MODAL-34",
        "c3-edit-custom-color",
    );
}

#[test]
fn ac_modal_35_c3_edit_worktree_golden() {
    golden("ac_modal_35_c3_edit_worktree_golden", "AC-MODAL-35", "c3-edit-worktree");
}

#[test]
fn ac_modal_36_c3_rename_golden() {
    golden("ac_modal_36_c3_rename_golden", "AC-MODAL-36", "c3-rename");
}
