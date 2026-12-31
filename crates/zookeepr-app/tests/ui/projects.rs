//! M1.U22 project list through the harness: the empty state and the add-project path prompt (click or Enter,
//! submit, cancel, refusal). AC-STATE-01..03 (M1 parts), AC-COPY-04 (the ellipsis only on the prompt-opening
//! action). The rows themselves are the PROJECTS tree's (`tree.rs`).

use zookeepr_app::ui::root::RootEvent;

use crate::harness::{Backend, Spec, case, ids::Rect};
use crate::layout::metric;
use crate::panel::{App, open_root, state_dir};

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

/// `[metrics] row_height`.
fn row_height() -> f32 {
    Spec::get().raw["metrics"]["row_height"]
        .as_integer()
        .expect("metrics.row_height") as f32
}

fn events(app: &App) -> Vec<RootEvent> {
    app.events.borrow().clone()
}

/// Panel body geometry: the head (32 px), then `search_margin_bottom` of space, then the `Projects` header.
fn body_top() -> f32 {
    metric("panel", "head_height") + metric("panel", "search_margin_bottom")
}

#[test]
fn ac_state_01_empty_list_shows_one_reason_and_one_action() {
    case(
        "ac_state_01_empty_list_shows_one_reason_and_one_action",
        Some("AC-STATE-01"),
        "f3-empty",
        "layout, probe",
        || {
            let mut app = open_root(Backend::NoGpu, &state_dir("ac-state-01"));
            let shot = app.driver.capture();
            let (x, inner) = (metric("rail", "width") + 1.0, metric("panel", "width") - 1.0);
            let (header, row_h) = (metric("panel", "section_header_height"), row_height());
            let top = body_top();
            // Header, one muted line, one text action, stacked at the row height.
            assert_eq!(shot.bounds_of("panel.tree.header"), rect(x, top, inner, header));
            assert_eq!(shot.bounds_of("panel.tree.empty"), rect(x, top + header, inner, row_h));
            assert_eq!(
                shot.bounds_of("panel.tree.add_project"),
                rect(x, top + header + row_h, inner, row_h)
            );
            // No count while empty, and none of the later sections.
            shot.assert_absent("panel.tree.header.count");
            for later in ["panel.search", "panel.filter", "panel.attention", "panel.agents"] {
                shot.assert_absent(later);
            }
            assert!(shot.ids_matching("panel.tree.row").is_empty());
            shot.assert_inside("panel.tree", "panel");
        },
    );
}

#[test]
fn ac_state_03_below_the_action_row_the_panel_is_plain_background() {
    case(
        "ac_state_03_below_the_action_row_the_panel_is_plain_background",
        Some("AC-STATE-03"),
        "f3-empty",
        "scan",
        || {
            let mut app = open_root(Backend::selected(), &state_dir("ac-state-03"));
            let shot = app.driver.capture();
            let action = shot.bounds_of("panel.tree.add_project");
            let below = rect(
                metric("rail", "width") + 1.0,
                action.bottom(),
                metric("panel", "width") - 1.0,
                800.0 - action.bottom(),
            );
            shot.probe_region(below, Spec::get().color("bg"));
        },
    );
}

#[test]
fn ac_state_02_add_project_opens_the_path_prompt_by_click_and_by_enter() {
    case(
        "ac_state_02_add_project_opens_the_path_prompt_by_click_and_by_enter",
        Some("AC-STATE-02"),
        "f3-empty",
        "interact",
        || {
            let mut app = open_root(Backend::NoGpu, &state_dir("ac-state-02"));
            app.driver.capture().assert_absent("palette");
            app.driver.click("panel.tree.add_project");
            let shot = app.driver.capture();
            assert!(shot.has_id("palette") && shot.has_id("palette.query.path") && shot.has_id("palette.query.input"));
            assert_eq!(
                shot.bounds_of("palette").w,
                metric("palette", "width"),
                "the prompt has the palette's geometry"
            );
            assert_eq!(shot.bounds_of("palette").y, metric("palette", "top"));
            assert!(events(&app).is_empty());

            // Escape closes it, sends nothing and returns focus to where it was: with the keyboard to the action, on which
            // Enter opens it again (AC-KEY-07).
            app.driver.keys("escape");
            app.driver.capture().assert_absent("palette");
            for _ in 0..20 {
                if app.driver.capture().focus() == Some("panel.tree.add_project") {
                    break;
                }
                app.driver.keys("tab");
            }
            app.driver.keys("enter");
            assert!(app.driver.capture().has_id("palette"));
            app.driver.keys("escape");
            let shot = app.driver.capture();
            shot.assert_absent("palette");
            assert_eq!(shot.focus(), Some("panel.tree.add_project"));
            app.driver.keys("enter");
            assert!(app.driver.capture().has_id("palette"));
            app.driver.keys("escape");
            assert!(events(&app).is_empty());
        },
    );
}

#[test]
fn ac_state_02_submitting_a_path_requests_project_add_and_closes_the_prompt() {
    case(
        "ac_state_02_submitting_a_path_requests_project_add_and_closes_the_prompt",
        Some("AC-STATE-02"),
        "f3-empty",
        "interact",
        || {
            let mut app = open_root(Backend::NoGpu, &state_dir("ac-state-02-submit"));
            app.driver.click("panel.tree.add_project");
            // An empty path keeps the prompt open and sends nothing.
            app.driver.keys("enter");
            assert!(app.driver.capture().has_id("palette"));
            assert!(events(&app).is_empty());
            app.driver.type_text("  code/zookeepr ");
            app.driver.keys("enter");
            app.driver.capture().assert_absent("palette");
            assert_eq!(events(&app), [RootEvent::AddProject("code/zookeepr".into())]);
            // Focus is back on the root: the shortcut chords work again.
            app.driver.keys("ctrl-shift-b");
            app.driver.capture().assert_absent("panel");
        },
    );
}

#[test]
fn ac_state_02_a_refused_path_reopens_the_prompt_with_the_refusal_until_it_is_edited() {
    case(
        "ac_state_02_a_refused_path_reopens_the_prompt_with_the_refusal_until_it_is_edited",
        Some("AC-STATE-02"),
        "f3-empty",
        "interact",
        || {
            let mut app = open_root(Backend::NoGpu, &state_dir("ac-state-02-refused"));
            let root = app.root.clone();
            app.driver
                .cx
                .update_window(app.driver.window, |_, window, cx| {
                    root.update(cx, |root, cx| {
                        root.add_project_failed("nope", "No such folder", window, cx)
                    });
                })
                .expect("window open");
            app.driver.cx.run_until_parked();
            let shot = app.driver.capture();
            assert!(shot.has_id("palette.error"));
            let (input, error) = (shot.bounds_of("palette.query"), shot.bounds_of("palette.error"));
            assert!(error.y >= input.bottom(), "the refusal sits under the query row");
            // Editing the text drops the stale refusal.
            app.driver.type_text("x");
            app.driver.capture().assert_absent("palette.error");
            // The prefilled path is what Enter submits.
            app.driver.keys("enter");
            assert_eq!(events(&app), [RootEvent::AddProject("nopex".into())]);
        },
    );
}

/// What git says has several lines: they stand below each other, under the field, in the narrowest window too.
#[test]
fn an_error_of_several_lines_is_not_drawn_over_the_field() {
    let mut app = open_root(Backend::NoGpu, &state_dir("long-error"));
    let root = app.root.clone();
    let git = "fatal: detected dubious ownership in repository at '//server/share/a-folder/shop'\n\
               To add an exception for this directory, call:\n\n\
               \tgit config --global --add safe.directory '%(prefix)///server/share/a-folder/shop'";
    let refuse = |window: &mut gpui::Window, cx: &mut gpui::App| {
        root.update(cx, |root, cx| {
            root.add_project_failed("//server/share", git, window, cx)
        });
    };
    let window = app.driver.window;
    app.driver
        .cx
        .update_window(window, |_, window, cx| refuse(window, cx))
        .expect("window open");
    let height = |app: &mut crate::panel::App| {
        let shot = app.driver.layout();
        let (input, error) = (shot.bounds_of("palette.query"), shot.bounds_of("palette.error"));
        assert!(error.y >= input.bottom());
        shot.assert_inside("palette.error", "palette");
        error.h
    };
    let wide = height(&mut app);
    assert!(wide >= 4.0 * 16.0, "{wide}");
    crate::narrow::resize_to(&mut app.driver, (360.0, 400.0));
    assert!(height(&mut app) > wide);
}
