//! M1.U22 minimal project list through the harness: the empty state, the rows fed by a [`ProjectsSource`], selection
//! and the add-project path prompt (click or Enter, submit, cancel, refusal). AC-STATE-01..03 (M1 parts),
//! AC-COPY-04 (the ellipsis only on the prompt-opening action).

use std::cell::RefCell;

use zookeepr_app::{
    ui::root::RootEvent,
    vm::projects::{ProjectRow, ProjectsSource},
};

use crate::harness::{Backend, Spec, case, ids::Rect};
use crate::layout::metric;
use crate::panel::{App, focus_next, open_root, state_dir};

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

/// `[metrics] row_height`.
fn row_height() -> f32 {
    Spec::get().raw["metrics"]["row_height"]
        .as_integer()
        .expect("metrics.row_height") as f32
}

fn row(id: &str, name: &str) -> ProjectRow {
    ProjectRow {
        id: id.into(),
        name: name.into(),
        root: format!("/home/nokafor/src/{name}"),
    }
}

/// A source whose rows the test edits between refreshes.
struct Fixed(RefCell<Vec<ProjectRow>>);

impl ProjectsSource for Fixed {
    fn projects(&self) -> Vec<ProjectRow> {
        self.0.borrow().clone()
    }
}

fn feed(app: &mut App, source: &Fixed) {
    let root = app.root.clone();
    app.driver
        .cx
        .update(|cx| root.update(cx, |root, cx| root.set_projects(source, cx)));
    app.driver.cx.run_until_parked();
}

fn three() -> Fixed {
    Fixed(RefCell::new(vec![
        row("p_zookeepr", "zookeepr"),
        row("p_herdr_app", "herdr-app"),
        row("p_dotfiles", "dotfiles"),
    ]))
}

fn events(app: &App) -> Vec<RootEvent> {
    app.events.borrow().clone()
}

/// Panel body geometry: the head (32 px), then `filter_margin_bottom` of space, then the `Projects` header.
fn body_top() -> f32 {
    metric("panel", "head_height") + metric("panel", "filter_margin_bottom")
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
            for later in ["panel.filter", "panel.attention", "panel.agents"] {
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

            // Escape closes it and sends nothing; Tab then Enter on the focused action opens it again.
            app.driver.keys("escape");
            app.driver.capture().assert_absent("palette");
            focus_next(&mut app.driver);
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

#[test]
fn ac_copy_04_only_the_prompt_opening_action_ends_in_an_ellipsis() {
    case(
        "ac_copy_04_only_the_prompt_opening_action_ends_in_an_ellipsis",
        Some("AC-COPY-04"),
        "f3-empty",
        "text",
        || {
            use zookeepr_app::ui::projects::{EMPTY_ACTION, EMPTY_LINE, HEADER_TITLE};
            // The painted strings are the spec's copy.
            let copy = &Spec::get().raw["copy"];
            let text = |key: &str| copy[key].as_str().unwrap_or_else(|| panic!("copy.{key}")).to_owned();
            assert_eq!(EMPTY_ACTION, text("empty_projects_action"));
            assert_eq!(EMPTY_LINE, text("empty_projects"));
            assert_eq!(HEADER_TITLE, text("section_projects"));
            // Only the action that opens another prompt ends in an ellipsis.
            assert!(EMPTY_ACTION.ends_with('…'));
            for plain in [EMPTY_LINE, HEADER_TITLE] {
                assert!(!plain.ends_with('…'), "{plain}");
            }
        },
    );
}

#[test]
fn m1_u22_rows_follow_the_source_order_with_a_count_and_the_first_selected() {
    case(
        "m1_u22_rows_follow_the_source_order_with_a_count_and_the_first_selected",
        None,
        "c3-main",
        "layout",
        || {
            let mut app = open_root(Backend::NoGpu, &state_dir("m1-u22-rows"));
            let source = three();
            feed(&mut app, &source);
            let shot = app.driver.capture();
            shot.assert_absent("panel.tree.empty");
            shot.assert_absent("panel.tree.add_project");
            assert!(shot.has_id("panel.tree.header.count"));
            shot.assert_inside("panel.tree.header.count", "panel.tree.header");
            let (x, inner) = (metric("rail", "width") + 1.0, metric("panel", "width") - 1.0);
            let first = body_top() + metric("panel", "section_header_height");
            for (i, id) in ["p_zookeepr", "p_herdr_app", "p_dotfiles"].iter().enumerate() {
                assert_eq!(
                    shot.bounds_of(&format!("panel.tree.row:{id}")),
                    rect(x, first + i as f32 * row_height(), inner, row_height()),
                    "{id}"
                );
                shot.assert_inside(&format!("panel.tree.row.icon:{id}"), &format!("panel.tree.row:{id}"));
                shot.assert_inside(&format!("panel.tree.row.name:{id}"), &format!("panel.tree.row:{id}"));
            }
            // The first project owns the strip from the start.
            assert_eq!(events(&app), [RootEvent::SelectProject("p_zookeepr".into())]);
        },
    );
}

#[test]
fn m1_u22_click_selects_a_project_and_moves_the_fill() {
    case(
        "m1_u22_click_selects_a_project_and_moves_the_fill",
        None,
        "c3-main",
        "interact, probe",
        || {
            let mut app = open_root(Backend::selected(), &state_dir("m1-u22-select"));
            feed(&mut app, &three());
            let (selected, bg) = (Spec::get().color("fill_selected"), Spec::get().color("bg"));
            // A point inside each row, right of the name.
            let fill_at = |app: &mut App, id: &str| {
                let shot = app.driver.capture();
                let r = shot.bounds_of(&format!("panel.tree.row:{id}"));
                shot.pixel((r.right() - 6.0) as u32, r.center().1 as u32)
            };
            assert_eq!(fill_at(&mut app, "p_zookeepr"), selected);
            assert_eq!(fill_at(&mut app, "p_herdr_app"), bg);

            app.driver.click("panel.tree.row:p_herdr_app");
            assert_eq!(fill_at(&mut app, "p_zookeepr"), bg);
            assert_eq!(fill_at(&mut app, "p_herdr_app"), selected);
            assert_eq!(fill_at(&mut app, "p_dotfiles"), bg);
            // Clicking the selected project again changes nothing and announces nothing.
            app.driver.click("panel.tree.row:p_herdr_app");
            assert_eq!(
                events(&app),
                [
                    RootEvent::SelectProject("p_zookeepr".into()),
                    RootEvent::SelectProject("p_herdr_app".into())
                ]
            );
        },
    );
}

#[test]
fn m1_u22_tabs_belong_to_the_selected_project_and_refresh_moves_the_selection() {
    case(
        "m1_u22_tabs_belong_to_the_selected_project_and_refresh_moves_the_selection",
        None,
        "c3-main",
        "interact",
        || {
            let mut app = open_root(Backend::NoGpu, &state_dir("m1-u22-tabs"));
            let source = three();
            feed(&mut app, &source);
            // (tab id, the worktree path it lives in)
            let tabs = [
                ("t_zsh", "/home/nokafor/src/zookeepr"),
                ("t_codex", "/home/nokafor/src/herdr-app"),
                ("t_omp", "/home/nokafor/src/zookeepr"),
            ];
            let owned = |app: &App| -> Vec<&'static str> {
                let projects = app.root.read_with(&app.driver.cx, |root, _| root.projects().clone());
                projects.read_with(&app.driver.cx, |view, _| {
                    view.list()
                        .tabs_of_selected(&tabs, |t| t.1)
                        .iter()
                        .map(|t| t.0)
                        .collect()
                })
            };
            assert_eq!(owned(&app), ["t_zsh", "t_omp"]);
            app.driver.click("panel.tree.row:p_herdr_app");
            assert_eq!(owned(&app), ["t_codex"]);

            // The selected project is removed: the first remaining project takes over and is announced.
            source.0.borrow_mut().retain(|r| r.id != "p_herdr_app");
            feed(&mut app, &source);
            assert_eq!(owned(&app), ["t_zsh", "t_omp"]);
            assert_eq!(
                events(&app).last(),
                Some(&RootEvent::SelectProject("p_zookeepr".into()))
            );
            let shot = app.driver.capture();
            shot.assert_absent("panel.tree.row:p_herdr_app");
            assert_eq!(shot.ids_matching("panel.tree.row:").len(), 2);

            // All projects removed: the empty state returns, and the count goes.
            source.0.borrow_mut().clear();
            feed(&mut app, &source);
            let shot = app.driver.capture();
            assert!(shot.has_id("panel.tree.empty") && shot.has_id("panel.tree.add_project"));
            shot.assert_absent("panel.tree.header.count");
            assert!(owned(&app).is_empty());
        },
    );
}
