//! Hover states and the row menu (user test 2026-12-17; accepted defaults DECISIONS 2026-12-16): the `⋯` click
//! target spans the row's height and its end, so no click near it folds the row; a right-click on a row opens the
//! same menu; the keyboard cursor row shows its actions; rows, strip buttons and tabs answer the pointer
//! (`fill_hover` fills, brighter ink where a fill is not allowed).

use zookeepr_app::vm::{palette::Mode, tree::RowKey};

use crate::harness::{
    Backend, Scenario, Spec, case,
    fake_core::real_id,
    render::{Driver, Shot},
    spec::Rgb,
};
use crate::panel::App;
use crate::tree::{P_HERDR, W_FIX, W_HERDR_MAIN, W_UI, c3_app, row, row_keys};

fn more(key: &str) -> String {
    format!("panel.tree.row.actions.more:{key}")
}

fn more_hit(key: &str) -> String {
    format!("panel.tree.row.actions.more.hit:{key}")
}

fn add_hit(key: &str) -> String {
    format!("panel.tree.row.actions.add.hit:{key}")
}

/// The open palette's mode and row keys.
fn palette(app: &App) -> Option<(Mode, Vec<String>)> {
    app.root.read_with(&app.driver.cx, |root, cx| {
        root.palette().map(|p| {
            let p = p.read(cx).palette();
            (p.mode().clone(), p.items().iter().map(|i| i.id.to_string()).collect())
        })
    })
}

fn current(app: &App) -> Option<String> {
    app.root.read_with(&app.driver.cx, |root, cx| {
        root.projects().read(cx).tree().selected_id().map(str::to_owned)
    })
}

const PROJECT_ACTIONS: [&str; 4] = ["project.rename", "group.create", "project.move_up", "project.move_down"];
const WORKTREE_ACTIONS: [&str; 4] = [
    "worktree.rename",
    "worktree.move",
    "worktree.move_up",
    "worktree.move_down",
];

fn actions(list: [&str; 4]) -> Option<(Mode, Vec<String>)> {
    Some((Mode::Commands, list.map(String::from).to_vec()))
}

/// The `⋯` target is the row's height by at least 24 px and runs to the row's end; a click anywhere on it, or in
/// the margin between `+` and `⋯`, opens the row's menu and never folds the project.
#[test]
fn row_more_target_spans_the_rows_end_and_never_folds() {
    case(
        "row_more_target_spans_the_rows_end_and_never_folds",
        None,
        "s-hover-project",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "hover-more-target");
            let rows = row_keys(&mut app.driver);
            assert!(rows.contains(&W_HERDR_MAIN.to_owned()), "herdr-app starts open");
            app.driver.hover(&row(P_HERDR));
            let shot = app.driver.capture();
            let (r, hit, add) = (
                shot.bounds_of(&row(P_HERDR)),
                shot.bounds_of(&more_hit(P_HERDR)),
                shot.bounds_of(&add_hit(P_HERDR)),
            );
            let tol = shot.layout_tolerance();
            assert!(
                (hit.h - r.h).abs() <= tol && (hit.y - r.y).abs() <= tol,
                "row height: {hit:?} in {r:?}"
            );
            assert!(hit.w >= 24.0, "at least 24 px wide: {hit:?}");
            assert!(
                (hit.right() - r.right()).abs() <= tol,
                "to the row's end: {hit:?} in {r:?}"
            );
            assert!(
                (add.right() - hit.x).abs() <= tol,
                "+ and ⋯ targets meet: {add:?} {hit:?}"
            );
            shot.assert_inside(&more(P_HERDR), &more_hit(P_HERDR));
            // The panel's resize handle straddles the panel's right edge and wins there.
            let end = hit.right().min(shot.bounds_of("panel.resize").x) - 1.0;
            let points = [
                (hit.x + 1.0, hit.y + 1.0),
                (end, hit.bottom() - 1.0),
                (end, hit.y + 1.0),
                (hit.x + 0.5, hit.y + hit.h / 2.0),
            ];
            for at in points {
                app.driver.hover(&row(P_HERDR)).click_at(at);
                assert_eq!(palette(&app), actions(PROJECT_ACTIONS), "click at {at:?}");
                app.driver.keys("escape");
                assert_eq!(row_keys(&mut app.driver), rows, "click at {at:?} folded nothing");
            }
        },
    );
}

/// A right-click on a project or worktree row opens that row's menu; the project does not fold and the worktree
/// does not open.
#[test]
fn right_click_opens_the_rows_menu() {
    case(
        "right_click_opens_the_rows_menu",
        None,
        "s-hover-project",
        "interact",
        || {
            let mut app = c3_app(Backend::NoGpu, "hover-right-click");
            let rows = row_keys(&mut app.driver);
            app.driver.right_click(&row(P_HERDR));
            assert_eq!(palette(&app), actions(PROJECT_ACTIONS));
            app.driver.keys("escape");
            assert_eq!(row_keys(&mut app.driver), rows, "no fold");

            app.driver.right_click(&row(W_FIX));
            assert_eq!(palette(&app), actions(WORKTREE_ACTIONS));
            let cursor = app.root.read_with(&app.driver.cx, |root, cx| {
                root.projects().read(cx).tree().cursor().cloned()
            });
            assert_eq!(cursor, Some(RowKey::Worktree(W_FIX.into())), "the menu acts on the row");
            assert_eq!(current(&app).as_deref(), Some(W_UI), "the row was not opened");
        },
    );
}

/// c3-keyboard: the keyboard cursor row shows its actions as a hovered row does; no other row does.
#[test]
fn keyboard_cursor_row_shows_its_actions() {
    case(
        "keyboard_cursor_row_shows_its_actions",
        None,
        "c3-keyboard",
        "probe",
        || {
            let mut driver = Scenario::new("c3-keyboard").backend(Backend::NoGpu).open();
            let fix = real_id("base-c3", "w_fix_pty");
            let shot = driver.capture();
            let shown: Vec<&str> = shot
                .ids_matching("panel.tree.row.actions:")
                .into_iter()
                .map(|b| b.id.as_str())
                .collect();
            assert_eq!(shown, [format!("panel.tree.row.actions:{fix}")]);
            shot.assert_inside(&more_hit(&fix), &row(&fix));
        },
    );
}

/// The device pixel one px inside `id`'s top-left corner.
fn corner(shot: &Shot, id: &str) -> Rgb {
    let (x0, y0, _, _) = shot.device_rect(shot.bounds_of(id));
    shot.pixel(x0 + 1, y0 + 1)
}

/// The brightest channel of any device pixel of `id`: its ink.
fn peak(shot: &Shot, id: &str) -> u8 {
    let (x0, y0, x1, y1) = shot.device_rect(shot.bounds_of(id));
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| shot.pixel(x, y).0.into_iter().max().unwrap_or(0))
        .max()
        .unwrap_or(0)
}

fn top(name: &str) -> u8 {
    Spec::get().color(name).0.into_iter().max().unwrap_or(0)
}

/// `id` draws `bg` at its corner while the pointer is on the terminal and `fill_hover` while it is on `id`.
fn fills_under_the_pointer(name: &str, id: impl FnOnce(&mut Driver) -> String) {
    case(name, None, "c3-main", "probe", || {
        let mut driver = Scenario::new("c3-main").open();
        if !driver.capture().backend.has_pixels() {
            return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
        }
        let id = id(&mut driver);
        driver.hover("term");
        assert_eq!(corner(&driver.capture(), &id), Spec::get().color("bg"), "{id} at rest");
        driver.hover(&id);
        assert_eq!(
            corner(&driver.capture(), &id),
            Spec::get().color("fill_hover"),
            "{id} hovered"
        );
    });
}

#[test]
fn attention_row_fills_under_the_pointer() {
    fills_under_the_pointer("attention_row_fills_under_the_pointer", |_| {
        format!("panel.attention.row:{}", real_id("base-c3", "t_zk_codex"))
    });
}

#[test]
fn strip_add_fills_under_the_pointer() {
    fills_under_the_pointer("strip_add_fills_under_the_pointer", |_| "tabs.add".into());
}

#[test]
fn panel_toggle_fills_under_the_pointer() {
    fills_under_the_pointer("panel_toggle_fills_under_the_pointer", |_| "panel.head.hide".into());
}

/// A palette row other than the selected one fills `fill_hover` under the pointer; the selected row keeps
/// `fill_selected`.
#[test]
fn palette_row_fills_under_the_pointer() {
    fills_under_the_pointer("palette_row_fills_under_the_pointer", |driver| {
        driver.keys("ctrl-shift-p");
        let shot = driver.capture();
        let rows = shot.ids_matching("palette.row:");
        let selected = Spec::get().color("fill_selected");
        assert_eq!(corner(&shot, &rows[0].id), selected, "the selected row");
        rows.get(1).expect("a palette with two rows").id.clone()
    });
}

/// An inactive tab's title reads brighter than `muted` under the pointer, with no fill (AC-TABS-05).
#[test]
fn tab_title_brightens_under_the_pointer() {
    case(
        "tab_title_brightens_under_the_pointer",
        None,
        "s-hover-tab",
        "probe",
        || {
            let mut driver = Scenario::new("c3-main").open();
            if !driver.capture().backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            // A tab other than the active one (which reads `fg_strong`).
            let root = crate::tree::root_of(&mut driver);
            let active = driver.cx.update(|cx| root.read(cx).active_tab().map(str::to_owned));
            let zsh = ["t_zsh", "t_update_ui_plan"]
                .map(|t| real_id("base-c3", t))
                .into_iter()
                .find(|id| Some(id) != active.as_ref())
                .expect("an inactive tab");
            let title = format!("tabs.tab.title:{zsh}");
            let muted = top("muted");
            let rest = driver.capture();
            assert!(peak(&rest, &title) <= muted + 2, "muted at rest");
            driver.hover(&format!("tabs.tab:{zsh}"));
            let shot = driver.capture();
            assert!(peak(&shot, &title) > muted + 16, "brighter than muted when hovered");
            assert_eq!(
                corner(&shot, &format!("tabs.tab:{zsh}")),
                Spec::get().color("bg"),
                "no fill"
            );
        },
    );
}
