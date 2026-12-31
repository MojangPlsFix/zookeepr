//! M1.U25 resizable panel through the harness: the drag on `panel.resize`, the double-click and palette resets, the
//! hit area, the `ui.json` round trip across a restart, and collapse/restore keeping the width (`s-panel-resize`).
//! AC-PANEL-32, AC-PANEL-33; AC-PANEL-29 (width part), AC-PANEL-01 (default width).

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, PlatformInput, Point, Render, Styled as _, Window, div, px,
};
use zookeepr_app::{
    ui::{
        actions::{self, command_items},
        panel,
        root::{RootEvent, RootView},
        window::StdUiFs,
    },
    vm::{
        keymap::{Keymap, PaletteKey},
        palette::{Mode, Outcome, Palette},
        ui_state::{SAVE_DEBOUNCE_MS, Source, UiStore},
    },
};

use crate::harness::{
    Backend, Spec, case,
    ids::Rect,
    render::{Driver, new_context},
    scenario::Fixture,
};
use crate::layout::metric;

const WINDOW: (f32, f32) = (1280.0, 800.0);

/// A per-test state dir under the cargo tmp dir, emptied first.
pub fn state_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ui-homes")
        .join(format!("{name}-{}", std::process::id()))
        .join("state");
    // A leftover of an earlier run of the same pid is replaced.
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The app root over a persisted `ui.json` with its driver, and the events it emitted.
pub struct App {
    pub driver: Driver,
    pub root: Entity<RootView>,
    pub source: Source,
    pub events: Rc<RefCell<Vec<RootEvent>>>,
}

/// Opens the root after its first snapshot, the way `ui/window.rs` does, with `ui.json` in `dir`.
pub fn open_root(backend: Backend, dir: &Path) -> App {
    let (mut cx, missing) = new_context(backend);
    let mut store = UiStore::new(Box::new(StdUiFs), dir, std::process::id());
    let loaded = store.load(0);
    let source = loaded.source;
    let notifies = Rc::new(Cell::new(0));
    let entity = Rc::new(RefCell::new(None));
    let slot = entity.clone();
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), move |window, cx| {
        let root = cx.new(|cx| {
            let mut root = RootView::new(loaded.state, Some(store), window, cx);
            root.show_layout(cx);
            root
        });
        *slot.borrow_mut() = Some(root.clone());
        root
    });
    let root = entity.borrow_mut().take().expect("root view built");
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    cx.update(|cx| {
        cx.subscribe(&root, move |_, event: &RootEvent, _| {
            sink.borrow_mut().push(event.clone())
        })
        .detach();
    });
    let fixture = Fixture::load("s-panel-resize");
    let driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, notifies);
    App {
        driver,
        root,
        source,
        events,
    }
}

pub fn saved(dir: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(dir.join("ui.json")).expect("ui.json written");
    serde_json::from_str(&text).expect("ui.json is JSON")
}

fn dispatch(driver: &mut Driver, event: PlatformInput) {
    driver
        .cx
        .update_window(driver.window, |_, window, cx| window.dispatch_event(event, cx))
        .unwrap_or_else(|e| panic!("dispatch mouse event: {e:#}"));
    driver.cx.run_until_parked();
}

fn at(x: f32, y: f32) -> Point<gpui::Pixels> {
    Point { x: px(x), y: px(y) }
}

/// A pointer move to (x, y), with the left button down or not.
fn move_to(driver: &mut Driver, x: f32, y: f32, down: bool) {
    dispatch(
        driver,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: at(x, y),
            pressed_button: down.then_some(MouseButton::Left),
            ..Default::default()
        }),
    );
}

fn press(driver: &mut Driver, x: f32, y: f32, click_count: usize) {
    move_to(driver, x, y, false);
    dispatch(
        driver,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at(x, y),
            click_count,
            ..Default::default()
        }),
    );
}

fn release(driver: &mut Driver, x: f32, y: f32, click_count: usize) {
    dispatch(
        driver,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at(x, y),
            click_count,
            ..Default::default()
        }),
    );
}

/// `drag panel.resize dx = <dx>` (FIXTURES §7): press the handle's centre, move in four steps, release.
fn drag(driver: &mut Driver, dx: f32) {
    let (x, y) = driver.bounds_now("panel.resize").center();
    press(driver, x, y, 1);
    for step in 1..=4 {
        move_to(driver, x + dx * step as f32 / 4.0, y, true);
    }
    release(driver, x + dx, y, 1);
}

/// Moves keyboard focus to the next tab stop, as the chrome's Tab cycle does (the terminal is not in it).
pub fn focus_next(driver: &mut Driver) {
    driver
        .cx
        .update_window(driver.window, |_, window, cx| window.focus_next(cx))
        .expect("window open");
    driver.cx.run_until_parked();
}

fn double_click(driver: &mut Driver) {
    let (x, y) = driver.bounds_now("panel.resize").center();
    press(driver, x, y, 1);
    release(driver, x, y, 1);
    press(driver, x, y, 2);
    release(driver, x, y, 2);
}

/// Runs the root's action `id`, as the palette's `Outcome::Run` does; returns whether the root owns it.
fn run_action(app: &mut App, id: &str) -> bool {
    let root = app.root.clone();
    app.driver
        .cx
        .update_window(app.driver.window, |_, window, cx| {
            root.update(cx, |root, cx| root.hand(cx).run_action(id, window, cx))
        })
        .expect("window open")
}

fn width_of(app: &App) -> u32 {
    app.root
        .read_with(&app.driver.cx, |root, _| root.ui_state().panel.width)
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

/// The panel at `width` px: the rail and its hairline, then the panel with its right hairline, then the work column
/// with no gap or overlap.
fn assert_layout(driver: &mut Driver, width: f32) {
    let shot = driver.capture();
    let (rail, strip) = (metric("rail", "width"), metric("strip", "height"));
    let left = rail + 1.0 + width;
    assert_eq!(
        shot.bounds_of("panel"),
        rect(rail + 1.0, 0.0, width, WINDOW.1),
        "panel at {width}"
    );
    assert_eq!(
        shot.bounds_of("tabs"),
        rect(left, 0.0, WINDOW.0 - left, strip),
        "tabs at {width}"
    );
    assert_eq!(
        shot.bounds_of("term"),
        rect(left, strip, WINDOW.0 - left, WINDOW.1 - strip),
        "term at {width}"
    );
    let hit = metric("panel", "resize_hit");
    assert_eq!(
        shot.bounds_of("panel.resize"),
        rect(left - 1.0 - hit, 0.0, 2.0 * hit + 1.0, WINDOW.1),
        "the handle straddles the right hairline at {width}"
    );
}

#[test]
fn ac_panel_32_drag_resizes_clamps_and_survives_restart() {
    case(
        "ac_panel_32_drag_resizes_clamps_and_survives_restart",
        Some("AC-PANEL-32"),
        "s-panel-resize",
        "interact, layout",
        || {
            let dir = state_dir("ac-panel-32");
            let mut app = open_root(Backend::NoGpu, &dir);
            assert_eq!(app.source, Source::Empty);
            assert_layout(&mut app.driver, metric("panel", "width"));

            // Step 1: +240 from 220 stops at 400 (clamped from 460).
            drag(&mut app.driver, 240.0);
            assert_layout(&mut app.driver, metric("panel", "width_max"));
            // Written once on drag end, debounced.
            app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(saved(&dir)["panel"]["width"], 400);

            // Step 2: -300 from 400 stops at 180 (clamped from 100).
            drag(&mut app.driver, -300.0);
            assert_layout(&mut app.driver, metric("panel", "width_min"));
            app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(saved(&dir)["panel"]["width"], 180);
            drop(app);

            // Step 3: restart reads 180 from ui.json.
            let mut app = open_root(Backend::NoGpu, &dir);
            assert_eq!(app.source, Source::Primary);
            assert_eq!(width_of(&app), 180);
            assert_layout(&mut app.driver, 180.0);
        },
    );
}

#[test]
fn ac_panel_32_width_follows_the_pointer_and_is_written_only_on_drag_end() {
    case(
        "ac_panel_32_width_follows_the_pointer_and_is_written_only_on_drag_end",
        Some("AC-PANEL-32"),
        "s-panel-resize",
        "interact, layout",
        || {
            let dir = state_dir("ac-panel-32-follow");
            let mut app = open_root(Backend::NoGpu, &dir);
            let (x, y) = app.driver.bounds_now("panel.resize").center();
            press(&mut app.driver, x, y, 1);
            for (dx, width) in [
                (10.0, 230.0),
                (60.0, 280.0),
                (-30.0, 190.0),
                (-60.0, 180.0),
                (500.0, 400.0),
            ] {
                move_to(&mut app.driver, x + dx, y, true);
                assert_layout(&mut app.driver, width);
            }
            move_to(&mut app.driver, x + 80.0, y, true);
            assert_layout(&mut app.driver, 300.0);
            // Mid-drag: the layout moved, the stored width and the file did not.
            assert_eq!(width_of(&app), 220);
            app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS * 2));
            if dir.join("ui.json").exists() {
                assert_eq!(
                    saved(&dir)["panel"]["width"],
                    220,
                    "the width is not written while dragging"
                );
            }
            release(&mut app.driver, x + 80.0, y, 1);
            assert_eq!(width_of(&app), 300);
            app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(saved(&dir)["panel"]["width"], 300);
            // The released pointer no longer resizes.
            move_to(&mut app.driver, x + 200.0, y, false);
            assert_layout(&mut app.driver, 300.0);
        },
    );
}

#[test]
fn ac_panel_32_a_release_outside_any_event_ends_the_drag_on_the_next_move() {
    case(
        "ac_panel_32_a_release_outside_any_event_ends_the_drag_on_the_next_move",
        Some("AC-PANEL-32"),
        "s-panel-resize",
        "interact",
        || {
            let dir = state_dir("ac-panel-32-lost-up");
            let mut app = open_root(Backend::NoGpu, &dir);
            let (x, y) = app.driver.bounds_now("panel.resize").center();
            press(&mut app.driver, x, y, 1);
            move_to(&mut app.driver, x + 40.0, y, true);
            // The button came up where the window saw nothing; the next move reports no button.
            move_to(&mut app.driver, x + 90.0, y, false);
            assert_eq!(width_of(&app), 260, "the width of the last pressed move is stored");
            move_to(&mut app.driver, x + 150.0, y, false);
            assert_layout(&mut app.driver, 260.0);
        },
    );
}

#[test]
fn ac_panel_32_hit_area_is_the_hairline_plus_resize_hit_each_side() {
    case(
        "ac_panel_32_hit_area_is_the_hairline_plus_resize_hit_each_side",
        Some("AC-PANEL-32"),
        "s-panel-resize",
        "interact, layout",
        || {
            let dir = state_dir("ac-panel-32-hit");
            let mut app = open_root(Backend::NoGpu, &dir);
            let hit = metric("panel", "resize_hit");
            assert_eq!(hit, 4.0);
            let handle = app.driver.bounds_now("panel.resize");
            assert!(handle.w >= 6.0, "hit area {} px is below the 6 px minimum", handle.w);
            let hairline = metric("rail", "width") + metric("panel", "width"); // the panel's last column
            assert_eq!((handle.x, handle.right()), (hairline - hit, hairline + 1.0 + hit));
            assert_eq!((handle.y, handle.h), (0.0, WINDOW.1));
            // A press on each of the nine columns starts a drag; one px outside either side does not.
            for column in (hairline - hit) as u32..=(hairline + hit) as u32 {
                press(&mut app.driver, column as f32 + 0.5, 400.0, 1);
                move_to(&mut app.driver, column as f32 + 40.5, 400.0, true);
                assert_layout(&mut app.driver, 260.0);
                release(&mut app.driver, column as f32 + 40.5, 400.0, 1);
                assert!(run_action(&mut app, "panel.reset_width"));
                assert_layout(&mut app.driver, 220.0);
            }
            for column in [hairline - hit - 1.0, hairline + hit + 1.0] {
                press(&mut app.driver, column + 0.5, 400.0, 1);
                move_to(&mut app.driver, column + 40.5, 400.0, true);
                assert_layout(&mut app.driver, 220.0);
                release(&mut app.driver, column + 40.5, 400.0, 1);
            }
        },
    );
}

#[test]
fn ac_panel_32_hairline_follows_the_width() {
    case(
        "ac_panel_32_hairline_follows_the_width",
        Some("AC-PANEL-32"),
        "s-panel-resize",
        "probe",
        || {
            let dir = state_dir("ac-panel-32-pixels");
            let mut app = open_root(Backend::selected(), &dir);
            let (line, bg) = (Spec::get().color("line"), Spec::get().color("bg"));
            drag(&mut app.driver, 100.0);
            let shot = app.driver.capture();
            let right = (metric("rail", "width") + 320.0) as u32; // 44 + the new width: the last column
            for y in [0, 31, 400, 799] {
                assert_eq!(shot.pixel(right, y), line, "hairline at x = {right}, y = {y}");
                assert_eq!(shot.pixel(right + 1, y), if y == 31 { line } else { bg });
            }
            // The old hairline column (x = 264) is plain panel background now.
            assert_eq!(shot.pixel(264, 400), bg);
        },
    );
}

#[test]
fn ac_panel_32_double_click_resets_to_220() {
    case(
        "ac_panel_32_double_click_resets_to_220",
        Some("AC-PANEL-32"),
        "s-panel-resize",
        "interact",
        || {
            let dir = state_dir("ac-panel-32-dbl");
            let mut app = open_root(Backend::NoGpu, &dir);
            drag(&mut app.driver, 120.0);
            app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(saved(&dir)["panel"]["width"], 340);
            assert_layout(&mut app.driver, 340.0);
            double_click(&mut app.driver);
            assert_layout(&mut app.driver, 220.0);
            app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(saved(&dir)["panel"]["width"], 220);
            // The double-click ran no drag: further moves do nothing.
            move_to(&mut app.driver, 500.0, 400.0, true);
            assert_layout(&mut app.driver, 220.0);
        },
    );
}

#[test]
fn ac_panel_33_palette_reset_restores_the_default_from_any_width_and_persists() {
    case(
        "ac_panel_33_palette_reset_restores_the_default_from_any_width_and_persists",
        Some("AC-PANEL-33"),
        "s-panel-resize",
        "interact",
        || {
            let dir = state_dir("ac-panel-33");
            let mut app = open_root(Backend::NoGpu, &dir);
            let keymap = Keymap::defaults();
            for dx in [-100.0, 300.0, 35.0] {
                drag(&mut app.driver, dx);
                assert_ne!(width_of(&app), 220);
                // The palette: typing the title ranks the action first and Enter runs it.
                let mut palette = Palette::open(Mode::Commands, command_items(&keymap, &|_| true));
                palette.set_query("reset panel width");
                assert_eq!(palette.selected().map(|i| i.title.as_ref()), Some("Reset panel width"));
                let Outcome::Run(id) = palette.handle(PaletteKey::Enter) else {
                    panic!("Enter on Reset panel width must run it");
                };
                assert_eq!(id, "panel.reset_width");
                assert!(run_action(&mut app, &id), "the root owns {id}");
                assert_layout(&mut app.driver, 220.0);
                app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
                assert_eq!(saved(&dir)["panel"]["width"], 220);
            }
            // The action is registered once, with the spec's title.
            assert_eq!(
                actions::ACTIONS.iter().filter(|a| a.id == "panel.reset_width").count(),
                1
            );
            assert_eq!(
                actions::find("panel.reset_width").map(|a| a.title),
                Some("Reset panel width")
            );
            // Reset at the default is a no-op, not an error.
            assert!(run_action(&mut app, "panel.reset_width"));
            assert_layout(&mut app.driver, 220.0);
            // Reset also works while the panel is collapsed: the stored width is what changes.
            drag(&mut app.driver, 100.0);
            app.driver.keys("ctrl-shift-b");
            assert!(run_action(&mut app, "panel.reset_width"));
            assert_eq!(width_of(&app), 220);
            assert!(!run_action(&mut app, "no.such_action"));
        },
    );
}

/// A host with a focus root and only the drag handle inside: Tab finds no stop.
struct HandleOnly {
    focus: FocusHandle,
}

impl Render for HandleOnly {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("host")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .child(panel::resize_handle(220.0, |_, _, _| {}))
    }
}

#[test]
fn ac_panel_33_the_drag_handle_is_not_a_focus_stop() {
    case(
        "ac_panel_33_the_drag_handle_is_not_a_focus_stop",
        Some("AC-PANEL-33"),
        "s-panel-resize",
        "interact",
        || {
            let (mut cx, missing) = new_context(Backend::NoGpu);
            let notifies = Rc::new(Cell::new(0));
            let host = Rc::new(RefCell::new(None::<FocusHandle>));
            let slot = host.clone();
            let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), move |window, cx| {
                cx.new(|cx| {
                    let focus = cx.focus_handle().tab_stop(true);
                    window.focus(&focus, cx);
                    *slot.borrow_mut() = Some(focus.clone());
                    HandleOnly { focus }
                })
            });
            let fixture = Fixture::load("s-panel-resize");
            let mut driver = Driver::from_parts(cx, window, Backend::NoGpu, &fixture, 1.0, WINDOW, missing, notifies);
            let root = host.borrow().clone().expect("host focus");
            let focused = |driver: &mut Driver| {
                driver
                    .cx
                    .update_window(driver.window, |_, window, cx| window.focused(cx))
                    .expect("window open")
            };
            assert_eq!(focused(&mut driver), Some(root.clone()));
            for step in 0..3 {
                focus_next(&mut driver);
                assert_eq!(
                    focused(&mut driver),
                    Some(root.clone()),
                    "Tab step {step} must not move focus onto the handle"
                );
            }
            assert!(driver.capture().has_id("panel.resize"));
        },
    );
}

#[test]
fn ac_panel_29_collapse_and_restore_keep_the_stored_width() {
    case(
        "ac_panel_29_collapse_and_restore_keep_the_stored_width",
        Some("AC-PANEL-29"),
        "s-panel-resize",
        "interact",
        || {
            let dir = state_dir("ac-panel-29-width");
            let mut app = open_root(Backend::NoGpu, &dir);
            drag(&mut app.driver, 80.0);
            app.driver.keys("ctrl-shift-b");
            let shot = app.driver.capture();
            shot.assert_absent("panel");
            shot.assert_absent("panel.resize");
            app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            let json = saved(&dir);
            assert_eq!(
                (json["panel"]["visible"].as_bool(), json["panel"]["width"].as_u64()),
                (Some(false), Some(300))
            );
            app.driver.keys("ctrl-shift-b");
            assert_layout(&mut app.driver, 300.0);
            // Collapse again and quit: the next start opens collapsed, and restoring shows 300.
            app.driver.keys("ctrl-shift-b");
            app.driver.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            drop(app);
            let mut app = open_root(Backend::NoGpu, &dir);
            app.driver.capture().assert_absent("panel");
            app.driver.keys("ctrl-shift-b");
            assert_layout(&mut app.driver, 300.0);
        },
    );
}

#[test]
fn ac_panel_29_collapsing_during_a_drag_drops_the_drag() {
    case(
        "ac_panel_29_collapsing_during_a_drag_drops_the_drag",
        Some("AC-PANEL-29"),
        "s-panel-resize",
        "interact",
        || {
            let dir = state_dir("ac-panel-29-mid-drag");
            let mut app = open_root(Backend::NoGpu, &dir);
            let (x, y) = app.driver.bounds_now("panel.resize").center();
            press(&mut app.driver, x, y, 1);
            move_to(&mut app.driver, x + 100.0, y, true);
            app.driver.keys("ctrl-shift-b");
            release(&mut app.driver, x + 100.0, y, 1);
            app.driver.keys("ctrl-shift-b");
            assert_eq!(width_of(&app), 220);
            assert_layout(&mut app.driver, 220.0);
        },
    );
}

#[test]
fn ac_panel_32_restore_clamps_a_hand_edited_width() {
    case(
        "ac_panel_32_restore_clamps_a_hand_edited_width",
        Some("AC-PANEL-32"),
        "s-panel-resize",
        "interact",
        || {
            for (stored, shown) in [(9000, 400.0), (50, 180.0), (0, 180.0), (300, 300.0)] {
                let dir = state_dir(&format!("ac-panel-32-edited-{stored}"));
                std::fs::create_dir_all(&dir).expect("state dir");
                std::fs::write(
                    dir.join("ui.json"),
                    format!(r#"{{"version":1,"panel":{{"width":{stored},"visible":true}}}}"#),
                )
                .expect("write ui.json");
                let mut app = open_root(Backend::NoGpu, &dir);
                assert_eq!(app.source, Source::Primary);
                assert_layout(&mut app.driver, shown);
            }
        },
    );
}

/// AC-PANEL-30: the `c3-main` frame against its approved baseline; advisory until the baseline is approved.
#[test]
fn ac_panel_30_c3_main_golden() {
    case(
        "ac_panel_30_c3_main_golden",
        Some("AC-PANEL-30"),
        "c3-main",
        "golden",
        || {
            let shot = crate::harness::Scenario::new("c3-main").render();
            assert!(shot.has_id("panel"), "the panel is what the golden shows");
            shot.golden();
        },
    );
}

/// AC-PANEL-31: the `c3-filter` frame against its approved baseline; advisory until the baseline is approved.
#[test]
fn ac_panel_31_c3_filter_golden() {
    case(
        "ac_panel_31_c3_filter_golden",
        Some("AC-PANEL-31"),
        "c3-filter",
        "golden",
        || {
            let shot = crate::harness::Scenario::new("c3-filter").render();
            assert!(shot.has_id("panel"), "the panel is what the golden shows");
            shot.golden();
        },
    );
}
