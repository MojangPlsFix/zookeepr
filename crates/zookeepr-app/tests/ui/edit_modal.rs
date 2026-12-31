//! M2.U5 Edit modal through the harness, over the c3 tree fed directly (no core: a save is emitted as
//! [`RootEvent::Request`]): layout, focus on open, the Tab walk, picking and saving, validation, the worktree,
//! group and new-group variants, the Custom icon search and the custom colour picker; then the c3-edit-* and
//! c3-rename scenarios against base-c3's FakeCore. AC-MODAL-01 – 14, 17, 18, 20 – 24, 29; AC-KEY-07, AC-KEY-08.

use serde_json::json;
use zookeepr_app::{
    ui::edit_modal::ModalEvent,
    ui::root::{Editable, RootEvent, RootView},
    vm::{
        edit::{ColorPick, Edit, IconPick, Info, Stop},
        tree::RowKey,
    },
};

use crate::harness::{Backend, Scenario, case};
use crate::layout::metric;
use crate::panel::App;
use crate::tree::{GROUP, P_ZK, W_LOGIN, c3_app, events, root_of};

mod u5;

fn with_root<T>(
    app: &mut App,
    f: impl FnOnce(&mut RootView, &mut gpui::Window, &mut gpui::Context<RootView>) -> T,
) -> T {
    let root = app.root.clone();
    let out = app
        .driver
        .cx
        .update_window(app.driver.window, |_, window, cx| {
            root.update(cx, |r, cx| f(r, window, cx))
        })
        .expect("window open");
    app.driver.cx.run_until_parked();
    out
}

fn edit(app: &App) -> Option<Edit> {
    app.root.read_with(&app.driver.cx, |root, cx| {
        root.edit_modal().map(|m| m.read(cx).edit().clone())
    })
}

fn focus(app: &App) -> Option<Stop> {
    edit(app).map(|e| e.focus())
}

fn requests(app: &App) -> Vec<(&'static str, serde_json::Value)> {
    events(app)
        .into_iter()
        .filter_map(|e| match e {
            RootEvent::Request { method, params } => Some((method, params)),
            _ => None,
        })
        .collect()
}

fn open(app: &mut App, id: &str, key: RowKey) {
    assert!(with_root(app, |r, w, cx| r.open_edit(id, &key, w, cx)), "{id} opens");
}

fn zk() -> RowKey {
    RowKey::Project(P_ZK.into())
}

#[test]
fn ac_modal_01_04_edit_project_layout_and_focus() {
    case(
        "ac_modal_01_04_edit_project_layout_and_focus",
        Some("AC-MODAL-01"),
        "c3-edit-project",
        "layout, interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-modal-01");
            // Without the keyboard in the tree the action is about the current project, not about dotfiles, folded last.
            assert!(with_root(&mut app, |r, w, cx| r.hand(cx).run_action(
                "project.rename",
                w,
                cx
            )));
            assert_eq!(
                edit(&app).map(|e| e.initial_name().to_owned()).as_deref(),
                Some("zookeepr")
            );
            app.driver.keys("escape");
            open(&mut app, "project.rename", zk());
            let e = edit(&app).expect("open");
            assert_eq!((e.title(), e.initial_name()), ("Edit project", "zookeepr"));
            assert_eq!(e.focus(), Stop::Name, "AC-MODAL-02");
            assert_eq!(e.icon(), &IconPick::Glyph('\u{f03d2}'));
            assert_eq!(e.color(), ColorPick::Swatch(0));
            let shot = app.driver.capture();
            let modal = shot.bounds_of("modal");
            let width = metric("modal", "width");
            assert_eq!(
                (modal.x, modal.y, modal.w),
                ((1280.0 - width) / 2.0, metric("modal", "top"), width)
            );
            shot.assert_vertical_order(&["modal.title", "modal.name", "modal.info", "modal.icons", "modal.colors"]);
            shot.assert_height("modal.name", metric("modal", "field_height"));
            shot.assert_absent("modal.error");
            let icons = shot.ids_matching("modal.icon:");
            assert_eq!(icons.len(), 48, "AC-MODAL-06: the curated set");
            assert!(shot.has_id("modal.icon.custom"));
            let owl = shot.bounds_of("modal.icon:owl");
            assert_eq!(owl.h, metric("modal", "icon_cell_height"));
            let horse = shot.bounds_of("modal.icon:horse");
            assert_eq!(horse.x - owl.right(), metric("modal", "icon_grid_gap"));
            for id in [
                "none", "clay", "sand", "olive", "sage", "teal", "slate", "iris", "rose", "custom",
            ] {
                assert!(shot.has_id(&format!("modal.color:{id}")), "AC-MODAL-08: {id}");
            }
            shot.assert_width("modal.color:clay", metric("modal", "swatch_cell"));
            let (cancel, save) = (shot.bounds_of("modal.btn:cancel"), shot.bounds_of("modal.btn:primary"));
            assert_eq!(save.x - cancel.right(), metric("button", "gap"));
            assert_eq!(save.right(), modal.right() - 1.0 - metric("modal", "padding"));
            assert_eq!(save.h, metric("button", "height"));
            // AC-MODAL-29: a click on the scrim (over the panel) cancels; nothing is sent.
            app.driver.click("panel.tree.header");
            assert!(edit(&app).is_none());
            assert!(requests(&app).is_empty());
        },
    );
}

#[test]
fn ac_modal_11_the_tab_walk_and_escape() {
    case(
        "ac_modal_11_the_tab_walk_and_escape",
        Some("AC-MODAL-11"),
        "s-walk-modal",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-modal-11");
            open(&mut app, "project.rename", zk());
            app.driver.keys("tab");
            assert_eq!(edit(&app).map(|e| (e.focus(), e.grid_cursor())), Some((Stop::Icons, 0)));
            app.driver.keys("right down");
            assert_eq!(edit(&app).map(|e| e.grid_cursor()), Some(11), "horse → duck");
            app.driver.keys("tab right");
            assert_eq!(
                edit(&app).map(|e| (e.focus(), e.swatch_cursor())),
                Some((Stop::Colors, 2))
            );
            app.driver.keys("tab");
            assert_eq!(focus(&app), Some(Stop::Cancel));
            app.driver.keys("tab");
            assert_eq!(focus(&app), Some(Stop::Primary));
            app.driver.keys("tab");
            assert_eq!(focus(&app), Some(Stop::Name), "wraps");
            assert_eq!(
                edit(&app).map(|e| e.color()),
                Some(ColorPick::Swatch(0)),
                "arrows only move focus"
            );
            app.driver.keys("escape");
            assert!(edit(&app).is_none());
            assert!(requests(&app).is_empty(), "AC-KEY-07: Escape sends nothing");
        },
    );
}

#[test]
fn ac_modal_09_10_picks_retint_the_name_icon_and_enter_saves() {
    case(
        "ac_modal_09_10_picks_retint_the_name_icon_and_enter_saves",
        Some("AC-MODAL-09"),
        "c3-edit-project",
        "interact",
        || {
            let mut app = c3_app(Backend::selected(), "ac-modal-09");
            open(&mut app, "project.rename", zk());
            app.driver.click("modal.icon:horse");
            app.driver.click("modal.color:sand");
            let e = edit(&app).expect("open");
            assert_eq!((e.icon(), e.tint()), (&IconPick::Glyph('\u{f15bf}'), Some(0xb69d7c)));
            let shot = app.driver.capture();
            if shot.backend.has_pixels() {
                let sand = crate::harness::spec::Rgb::parse("#b69d7c").expect("hex");
                assert!(
                    crate::tree::has_ink(&shot, shot.bounds_of("modal.name.icon"), sand),
                    "retinted at once"
                );
            }
            // Back in the name field, Enter saves (AC-KEY-08); no painted text mentions Enter or Esc.
            app.driver.click("modal.name").type_text(" app");
            app.driver.keys("enter");
            assert!(edit(&app).is_none());
            assert_eq!(
                requests(&app),
                [(
                    "project.rename",
                    json!({"id": P_ZK, "name": "zookeepr app", "icon": "U+F15BF", "color": "sand"})
                )]
            );
        },
    );
}

#[test]
fn ac_modal_22_23_24_validation_shows_one_line_and_sends_nothing() {
    case(
        "ac_modal_22_23_24_validation_shows_one_line_and_sends_nothing",
        Some("AC-MODAL-22"),
        "c3-rename",
        "interact, layout",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-modal-22");
            open(&mut app, "group.create", zk());
            let e = edit(&app).expect("open");
            assert_eq!((e.title(), e.primary()), ("New group in zookeepr", "Create group"));
            let before = app.driver.capture().bounds_of("modal");
            app.driver.type_text("Experiments").keys("enter");
            let shot = app.driver.capture();
            assert_eq!(
                edit(&app).and_then(|e| e.error().map(str::to_owned)).as_deref(),
                Some("Experiments already exists.")
            );
            shot.assert_vertical_order(&["modal.name", "modal.error"]);
            let grown = shot.bounds_of("modal").h - before.h;
            assert_eq!(
                grown,
                metric("modal", "error_line_height") + metric("modal", "error_padding_top"),
                "AC-MODAL-23"
            );
            assert!(requests(&app).is_empty());
            // AC-MODAL-24: an empty name.
            app.driver.keys("ctrl-a backspace enter");
            assert!(edit(&app).and_then(|e| e.error().map(str::to_owned)).is_some());
            assert!(requests(&app).is_empty());
            app.driver.type_text("Spikes").keys("enter");
            assert_eq!(
                requests(&app),
                [("group.create", json!({"project": P_ZK, "name": "Spikes"}))]
            );
        },
    );
}

#[test]
fn ac_modal_20_21_edit_worktree_and_edit_group() {
    case(
        "ac_modal_20_21_edit_worktree_and_edit_group",
        Some("AC-MODAL-20"),
        "c3-edit-worktree",
        "unit, probe",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-modal-20");
            open(&mut app, "worktree.rename", RowKey::Worktree(W_LOGIN.into()));
            let e = edit(&app).expect("open");
            assert_eq!((e.title(), e.initial_name()), ("Edit worktree", "Login rework"));
            let shot = app.driver.capture();
            assert!(shot.has_id("modal.info"));
            shot.assert_absent("modal.name.icon");
            assert!(shot.has_id("modal.icons") && shot.has_id("modal.colors"));
            // The alias is selected: typing replaces it.
            app.driver.type_text("Login").keys("enter");
            assert_eq!(
                requests(&app),
                [("worktree.rename", json!({"id": W_LOGIN, "name": "Login"}))]
            );

            let (project, name) = GROUP.split_once('/').expect("group key");
            open(
                &mut app,
                "group.rename",
                RowKey::Group {
                    project: project.into(),
                    name: name.into(),
                },
            );
            let e = edit(&app).expect("open");
            assert_eq!((e.title(), e.initial_name()), ("Edit group", "Experiments"));
            assert_eq!(e.color(), ColorPick::Swatch(4));
            assert!(app.driver.capture().has_id("modal.icons"));
            assert!(
                !with_root(&mut app, |r, w, cx| r.open_edit("group.rename", &zk(), w, cx)),
                "a project is no group"
            );
        },
    );
}

#[test]
fn ac_modal_13_14_17_custom_icon_search_and_custom_colour() {
    case(
        "ac_modal_13_14_17_custom_icon_search_and_custom_colour",
        Some("AC-MODAL-13"),
        "c3-edit-custom-icon",
        "interact, layout",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-modal-13");
            open(&mut app, "project.rename", zk());
            app.driver.click("modal.icon.custom");
            assert_eq!(focus(&app), Some(Stop::Glyphs));
            app.driver.type_text("rust");
            let shot = app.driver.capture();
            let rows: Vec<String> = shot.ids_matching("modal.glyph:").iter().map(|b| b.id.clone()).collect();
            assert_eq!(
                rows,
                [
                    "dev-rust",
                    "seti-rust",
                    "md-language_rust",
                    "cod-workspace_trusted",
                    "cod-workspace_untrusted"
                ]
                .map(|n| format!("modal.glyph:{n}"))
            );
            shot.assert_height("modal.glyph:dev-rust", metric("modal", "glyph_row_height"));
            shot.assert_vertical_order(&["modal.glyph_search", "modal.glyph:dev-rust", "modal.glyph.image"]);
            app.driver.keys("ctrl-a").type_text("U+F1617");
            assert_eq!(
                app.driver.capture().ids_matching("modal.glyph:").len(),
                1,
                "s-glyph-codepoint: a pasted codepoint"
            );
            app.driver.keys("enter");
            assert_eq!(edit(&app).map(|e| e.icon().clone()), Some(IconPick::Glyph('\u{f1617}')));

            // Custom colour.
            app.driver.click("modal.color:custom");
            assert_eq!(focus(&app), Some(Stop::Hex));
            app.driver.keys("ctrl-a").type_text("#7fb4ca");
            let e = edit(&app).expect("open");
            assert_eq!(e.color(), ColorPick::Custom(0x7fb4ca));
            let shot = app.driver.capture();
            let sv = shot.bounds_of("modal.picker.sv");
            assert_eq!(
                (sv.w, sv.h),
                (metric("picker", "sv_width"), metric("picker", "sv_height"))
            );
            let hue = shot.bounds_of("modal.picker.hue");
            assert_eq!(
                (hue.w, hue.h),
                (metric("picker", "sv_width"), metric("picker", "hue_height"))
            );
            // AC-MODAL-18: an invalid hex keeps the tint and says so on Enter.
            app.driver.keys("backspace enter");
            let e = edit(&app).expect("still open");
            assert_eq!((e.tint(), e.hex_error().is_some()), (Some(0x7fb4ca), true));
            assert!(app.driver.capture().has_id("modal.picker.error"));
            assert!(requests(&app).is_empty());
        },
    );
}

/// A c3-edit-* or c3-rename scenario against base-c3's FakeCore: its modal, opened by the fixture's steps.
fn scenario_modal(scenario: &str) -> Edit {
    let mut driver = Scenario::new(scenario).backend(Backend::NoGpu).open();
    let root = root_of(&mut driver);
    driver
        .cx
        .update(|cx| root.read(cx).edit_modal().map(|m| m.read(cx).edit().clone()))
        .unwrap_or_else(|| panic!("{scenario}: no modal"))
}

#[test]
fn ac_modal_04_c3_edit_project_scenario() {
    case(
        "ac_modal_04_c3_edit_project_scenario",
        Some("AC-MODAL-04"),
        "c3-edit-project",
        "unit",
        || {
            let e = scenario_modal("c3-edit-project");
            assert_eq!((e.title(), e.focus()), ("Edit project", Stop::Name));
            // The native environment's path, in its own separators (FakeCore's core is the host's).
            let path = format!("~{0}src{0}zookeepr", std::path::MAIN_SEPARATOR);
            assert_eq!(e.info(), Some(&Info::Path(path)));
            assert_eq!((e.current_cell(), e.current_swatch()), (0, 1), "owl and clay outlined");
        },
    );
}

#[test]
fn ac_modal_20_c3_edit_worktree_scenario() {
    case(
        "ac_modal_20_c3_edit_worktree_scenario",
        Some("AC-MODAL-20"),
        "c3-edit-worktree",
        "unit",
        || {
            let e = scenario_modal("c3-edit-worktree");
            assert_eq!((e.title(), e.initial_name()), ("Edit worktree", "Login rework"));
            assert_eq!(e.info(), Some(&Info::Branch("feat/login".into())));
        },
    );
}

#[test]
fn ac_modal_22_c3_rename_scenario_shows_the_error() {
    case(
        "ac_modal_22_c3_rename_scenario_shows_the_error",
        Some("AC-MODAL-22"),
        "c3-rename",
        "interact",
        || {
            let e = scenario_modal("c3-rename");
            assert_eq!(e.title(), "New group in zookeepr");
            assert_eq!(e.error(), Some("Experiments already exists."));
        },
    );
}

#[test]
fn ac_modal_13_c3_edit_custom_icon_scenario() {
    case(
        "ac_modal_13_c3_edit_custom_icon_scenario",
        Some("AC-MODAL-13"),
        "c3-edit-custom-icon",
        "unit",
        || {
            let e = scenario_modal("c3-edit-custom-icon");
            assert_eq!(e.focus(), Stop::Glyphs);
            assert_eq!(e.glyphs().map(|(h, at)| (h.len(), at)), Some((5, 0)));
        },
    );
}

#[test]
fn ac_modal_17_c3_edit_custom_color_scenario() {
    case(
        "ac_modal_17_c3_edit_custom_color_scenario",
        Some("AC-MODAL-17"),
        "c3-edit-custom-color",
        "interact",
        || {
            let e = scenario_modal("c3-edit-custom-color");
            assert_eq!(
                (e.focus(), e.color(), e.current_swatch()),
                (Stop::Hex, ColorPick::Custom(0x7fb4ca), 9)
            );
        },
    );
}

/// The open palette's row keys.
fn palette_rows(app: &App) -> Option<Vec<String>> {
    app.root.read_with(&app.driver.cx, |root, cx| {
        root.palette()
            .map(|p| p.read(cx).palette().items().iter().map(|i| i.id.to_string()).collect())
    })
}

/// I9 (E2E-31): in a short window (960×540) the gap above the modal gives way, so Cancel and Save stay inside the
/// window, and a click on Save still closes it.
#[test]
fn ac_modal_12_buttons_stay_inside_a_short_window() {
    case(
        "ac_modal_12_buttons_stay_inside_a_short_window",
        Some("AC-MODAL-12"),
        "c3-edit-project",
        "layout, interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-modal-12-short");
            let window = app.driver.window;
            app.driver
                .cx
                .update_window(window, |_, w, _| w.resize(gpui::size(gpui::px(960.0), gpui::px(540.0))))
                .expect("window open");
            // The test window reports a resize only through a scale change; the scale stays 1.
            app.driver.cx.simulate_window_scale_factor_change(window, 1.0);
            app.driver.logical = (960.0, 540.0);
            open(&mut app, "project.rename", zk());
            let shot = app.driver.capture();
            assert!(
                shot.bounds_of("modal").y < metric("modal", "top"),
                "the gap above gives way"
            );
            for id in ["modal.btn:cancel", "modal.btn:primary"] {
                let b = shot.bounds_of(id);
                assert!(
                    b.y >= 0.0 && b.y + b.h <= 540.0,
                    "{id} at {b:?} leaves the 960×540 window"
                );
            }
            app.driver.click("modal.btn:primary");
            assert!(edit(&app).is_none());
        },
    );
}

/// AC-TRAY-01, I8 (E2E-31): the window closing to the tray takes an open modal with it, unsaved, so the reopened
/// window shows none.
#[test]
fn ac_tray_01_a_window_close_drops_the_modal() {
    case(
        "ac_tray_01_a_window_close_drops_the_modal",
        Some("AC-TRAY-01"),
        "c3-edit-project",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-tray-01-modal");
            open(&mut app, "project.rename", zk());
            app.driver.click("modal.color:sand");
            let root = app.root.clone();
            app.driver.cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
            assert!(edit(&app).is_none(), "the modal outlived its window");
            assert!(requests(&app).is_empty());
        },
    );
}

/// D31, AC-PAL-13: `Move worktree to group…` is a palette step over the project's groups; Enter sends
/// `worktree.move`. A grouped worktree is offered `No group` instead of its own group.
#[test]
fn m2_u5_move_worktree_to_group_is_a_palette_step() {
    case(
        "m2_u5_move_worktree_to_group_is_a_palette_step",
        Some("AC-PAL-13"),
        "c3-main",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "m2-u5-move");
            let handles = |app: &mut App, id: &str| with_root(app, |r, _, cx| r.handles(id, cx));
            assert!(
                handles(&mut app, "worktree.move"),
                "the current worktree can move into Experiments"
            );
            open(&mut app, "worktree.move", RowKey::Worktree(crate::tree::W_FIX.into()));
            assert_eq!(palette_rows(&app), Some(vec!["group:Experiments".to_owned()]));
            let placeholder = app.root.read_with(&app.driver.cx, |root, cx| {
                root.palette()
                    .map(|p| p.read(cx).palette().mode().placeholder().into_owned())
            });
            assert_eq!(placeholder.as_deref(), Some("Move to group"));
            app.driver.keys("enter");
            assert!(palette_rows(&app).is_none());
            assert_eq!(
                requests(&app),
                [(
                    "worktree.move",
                    json!({"id": crate::tree::W_FIX, "group": "Experiments"})
                )]
            );
            open(&mut app, "worktree.move", RowKey::Worktree(crate::tree::W_SPIKE.into()));
            assert_eq!(palette_rows(&app), Some(vec!["nogroup".to_owned()]));
            app.driver.keys("enter");
            assert_eq!(
                requests(&app)[1],
                ("worktree.move", json!({"id": crate::tree::W_SPIKE, "group": "none"}))
            );
            // Escape leaves the step without a request; a later palette row is not taken for it.
            open(&mut app, "worktree.move", RowKey::Worktree(crate::tree::W_FIX.into()));
            app.driver.keys("escape");
            assert_eq!(requests(&app).len(), 2);
            assert!(
                !with_root(&mut app, |r, w, cx| r.open_edit("worktree.move", &zk(), w, cx)),
                "a project is no worktree"
            );
        },
    );
}

/// D31: `Remove group` removes the group at once (its members stay, so no dialog); it needs a group to act on.
#[test]
fn m2_u5_remove_group_sends_group_remove() {
    case(
        "m2_u5_remove_group_sends_group_remove",
        Some("AC-MODAL-30"),
        "c3-main",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "m2-u5-remove-group");
            assert!(
                !with_root(&mut app, |r, _, cx| r.handles("group.remove", cx)),
                "no group under the cursor or the current worktree"
            );
            let (project, name) = GROUP.split_once('/').expect("group key");
            open(
                &mut app,
                "group.remove",
                RowKey::Group {
                    project: project.into(),
                    name: name.into(),
                },
            );
            assert!(palette_rows(&app).is_none() && edit(&app).is_none(), "nothing opens");
            assert_eq!(
                requests(&app),
                [("group.remove", json!({"project": P_ZK, "group": "Experiments"}))]
            );
            // From the current worktree's group.
            with_root(&mut app, |r, w, cx| {
                r.hand(cx).open_worktree(crate::tree::W_REPLAY, w, cx)
            });
            assert!(with_root(&mut app, |r, _, cx| r.handles("group.remove", cx)));
        },
    );
}

/// The file chooser's answer to the modal (`Choose image…`).
fn answer(app: &mut App, path: &str) {
    let path = path.to_owned();
    with_root(app, move |r, w, cx| {
        let modal = r.edit_modal().cloned().expect("modal open");
        modal.update(cx, |m, cx| m.chosen(&path, w, cx));
    });
}

/// AC-MODAL-16: GPUI 0.3's chooser cannot filter, so a file that is no PNG or SVG is refused on the error line and
/// the modal stays; a PNG becomes the icon, untinted, and Save sends it.
#[test]
fn ac_modal_16_choose_image_refuses_other_files_and_sends_an_image() {
    case(
        "ac_modal_16_choose_image_refuses_other_files_and_sends_an_image",
        Some("AC-MODAL-16"),
        "s-choose-image",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-modal-16");
            open(&mut app, "project.rename", zk());
            app.driver.click("modal.icon.custom");
            app.driver.click("modal.glyph.image");
            assert!(edit(&app).is_some(), "the chooser leaves the modal open");
            answer(&mut app, "/home/n/notes.txt");
            let e = edit(&app).expect("still open");
            assert_eq!(e.error(), Some("Choose a PNG or SVG file"));
            assert_eq!(e.icon(), &IconPick::Glyph('\u{f03d2}'), "the icon is unchanged");
            assert!(app.driver.capture().has_id("modal.error"));
            answer(&mut app, "/home/n/split-16.png");
            let e = edit(&app).expect("still open");
            assert_eq!(
                (e.error(), e.icon()),
                (None, &IconPick::Image("/home/n/split-16.png".into()))
            );
            assert!(!app.driver.capture().has_id("modal.error"));
            app.driver.click("modal.btn:primary");
            assert_eq!(
                requests(&app),
                [("project.rename", json!({"id": P_ZK, "icon": "/home/n/split-16.png"}))]
            );
        },
    );
}

/// AC-MODAL-16: the chosen file goes to the window that asked for it, not to another one opened by then.
#[test]
fn ac_modal_16_a_chosen_image_goes_to_the_window_that_asked() {
    // The harness's context cannot answer a chooser.
    let mut cx = gpui::TestAppContext::single();
    cx.update(|cx| zookeepr_app::ui::text_input::bind_keys(cx).expect("the text keys"));
    let window = cx.add_window(|window, cx| RootView::new(Default::default(), None, window, cx));
    let (projects, worktrees) = crate::tree::c3();
    let open = |cx: &mut gpui::TestAppContext, key: RowKey| {
        let opened = window.update(cx, |root, window, cx| {
            root.set_tree(&projects, &worktrees, cx);
            root.edit_thing(&Editable::Row(key), window, cx)
        });
        assert!(opened.expect("the window"));
    };
    let ask = |cx: &mut gpui::TestAppContext| {
        let modal = window.read_with(cx, |root, _| root.edit_modal().cloned());
        let modal = modal.expect("the window").expect("open");
        modal.update(cx, |_, cx| cx.emit(ModalEvent::ChooseImage));
        cx.run_until_parked();
    };
    let icon = |cx: &mut gpui::TestAppContext| {
        let icon = window.read_with(cx, |root, cx| {
            root.edit_modal().map(|m| m.read(cx).edit().icon().clone())
        });
        icon.expect("the window").expect("open")
    };
    let answer = |cx: &mut gpui::TestAppContext| {
        cx.simulate_path_prompt_response(|_| Some(vec!["/home/n/split-16.png".into()]));
        cx.run_until_parked();
    };
    open(&mut cx, zk());
    ask(&mut cx);
    open(&mut cx, RowKey::Worktree(W_LOGIN.into()));
    let before = icon(&mut cx);
    answer(&mut cx);
    assert_eq!(icon(&mut cx), before, "it was asked for the project");
    ask(&mut cx);
    answer(&mut cx);
    assert!(matches!(icon(&mut cx), IconPick::Image(path) if path.ends_with("split-16.png")));
}
