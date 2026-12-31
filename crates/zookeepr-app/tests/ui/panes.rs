//! The two side panes as they open and close (AC-PANEL-64): frame by frame, with what stands beside them.

use std::collections::BTreeMap;
use std::time::Duration;

use zookeepr_app::ui::root::RootView;
use zookeepr_app::ui::theme;

use crate::harness::{Backend, Scenario, Spec, case, fake_core::settle, render::Driver};
use crate::narrow::resize_to;
use crate::tree::root_of;

const PANEL: &str = "sidebar.toggle";
const FILES: &str = "files.toggle";
/// A frame of a 60 Hz display.
const FRAME: Duration = Duration::from_micros(16_667);
/// How far the rail's environments go down for the search button: its height and the space of the rail's groups.
const RAIL_STEP: f32 = 44.0;
/// No frame moves anything by more than this part of the pane's width: the first step of the ease-out.
const STEP: f32 = 0.17;

fn open(scenario: &str, size: (f32, f32), slides: bool) -> Driver {
    let mut d = Scenario::new(scenario)
        .size(size.0, size.1)
        .backend(Backend::NoGpu)
        .open();
    settle(&mut d);
    d.slides(slides);
    d
}

fn run(d: &mut Driver, action: &str) {
    let root = root_of(d);
    d.cx.update_window(d.window, |_, window, cx| {
        root.update(cx, |r: &mut RootView, cx| r.hand(cx).run_action(action, window, cx))
    })
    .expect("window open");
}

/// `action` without motion.
fn at_once(d: &mut Driver, action: &str) {
    d.slides(false);
    run(d, action);
    d.layout();
    d.slides(true);
}

/// What one frame shows: the panes' edges, and what stands beside them.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    /// The right edge of the panel, or of the hairline at the rail without it.
    panel: f32,
    /// The left edge of the sidebar, or the window's right one.
    files: f32,
    /// The terminal or the page in its place.
    work: (f32, f32),
    strip: f32,
    /// Where the first tab begins, and the button of the files ends, which a narrow strip has no room for.
    tabs: f32,
    button: Option<f32>,
    /// The top of the rail's first environment, under the search button that is there without the panel.
    envs: f32,
    grid: (u16, u16),
}

fn seen(d: &mut Driver) -> Seen {
    let root = root_of(d);
    let grid = d.cx.update(|cx| {
        let root = root.read(cx);
        let view = root.active_tab().and_then(|id| root.terminal_view(id));
        view.map_or((0, 0), |view| view.read(cx).grid())
    });
    let shot = d.layout_as_known();
    let edge = |id: &str| shot.id(id).map(|b| b.bounds);
    let (work, strip) = (shot.bounds_of("term"), shot.bounds_of("tabs"));
    Seen {
        panel: edge("panel").map_or(shot.bounds_of("rail").right() + theme::HAIRLINE, |b| b.right()),
        files: edge("files").map_or(strip.right(), |b| b.x),
        work: (work.x, work.right()),
        strip: strip.x,
        tabs: edge("tabs.viewport").map_or(strip.x, |b| b.x),
        button: edge("tabs.files").map(|b| b.right()),
        envs: shot.bounds_of("rail.envs").y,
        grid,
    }
}

/// The display's next frame, when one was asked for.
fn next(d: &mut Driver) -> Option<Seen> {
    d.advance(FRAME);
    (d.frame_requests() > 0).then(|| seen(d))
}

/// The one after the next.
fn after_next(d: &mut Driver) -> bool {
    d.advance(2 * FRAME);
    d.frame_requests() > 0
}

/// Every frame from the one drawn now until none is asked for.
fn way(d: &mut Driver) -> Vec<Seen> {
    let mut frames = vec![seen(d)];
    while let Some(frame) = next(d) {
        frames.push(frame);
        assert!(frames.len() < 100, "it never ends");
    }
    frames
}

/// Nothing jumps from one of `frames` to the next, the panes' edges and what stands beside them are one, and the terminal's
/// program gets `sizes` new sizes.
fn assert_smooth(frames: &[Seen], widths: (f32, f32), sizes: usize) {
    for (at, frame) in frames.iter().enumerate() {
        // The rail's hairline stands between it and the work column without a panel.
        let gap = |a: f32, b: f32| (a - b).abs();
        assert!(gap(frame.panel, frame.work.0) <= 1.01, "{at}: apart: {frame:?}");
        assert!(gap(frame.files, frame.work.1) <= 1.01, "{at}: apart: {frame:?}");
        assert_eq!(frame.strip, frame.work.0, "{at}");
        // The rail goes as far as the panel has.
        let gone = 1.0 - (frame.panel - 45.0).max(0.0) / widths.0;
        let down = frame.envs - 4.0;
        assert!(
            (down - gone * RAIL_STEP).abs() <= 1.01,
            "{at}: the rail is behind: {frame:?}"
        );
    }
    for (at, two) in frames.windows(2).enumerate() {
        let (a, b) = (&two[0], &two[1]);
        let steps = [
            ("the panel", a.panel, b.panel, widths.0),
            ("what stands beside it", a.work.0, b.work.0, widths.0),
            ("the tabs", a.tabs, b.tabs, widths.0),
            ("the rail", a.envs, b.envs, RAIL_STEP),
            ("the sidebar", a.files, b.files, widths.1),
            ("what stands left of it", a.work.1, b.work.1, widths.1),
            (
                "the button",
                a.button.or(b.button).unwrap_or(0.0),
                b.button.or(a.button).unwrap_or(0.0),
                widths.1,
            ),
        ];
        for (what, a, b, width) in steps {
            assert!(
                (a - b).abs() <= STEP * width + 1.5,
                "{at}: {what} jumps from {a} to {b}"
            );
        }
    }
    let changes = frames.windows(2).filter(|two| two[0].grid != two[1].grid).count();
    assert_eq!(
        changes,
        sizes,
        "{:?}",
        frames.iter().map(|f| f.grid).collect::<Vec<_>>()
    );
}

fn layout(d: &mut Driver) -> Vec<String> {
    let shot = d.layout();
    let ids = shot.ids_matching("");
    ids.iter()
        .map(|b| format!("{} {:?} {}", b.id, b.bounds, b.visible))
        .collect()
}

/// AC-PANEL-64: both panes close and open in at most 200 ms, one frame after the other, and end where they are without motion.
/// A terminal gets its new size with the first frame of a pane that closes and the last of one that opens.
/// One pane a test, `action` shutting it and then opening it: each stays within its time.
fn beside(action: &str) {
    let size = (1400.0, 800.0);
    let ways = [action, action];
    let mut instant = open("s-files", size, false);
    let ends: Vec<Vec<String>> = ways
        .iter()
        .map(|action| {
            run(&mut instant, action);
            let end = layout(&mut instant);
            assert_eq!(instant.frame_requests(), 0, "{action}: at once");
            end
        })
        .collect();
    drop(instant);

    let mut d = open("s-files", size, true);
    let shot = d.layout();
    let widths = (shot.bounds_of("panel").w, shot.bounds_of("files").w);
    let most = Spec::get().motion_value("panel_slide_ms");
    assert!(most <= 200.0, "{most}");
    for (at, (action, end)) in ways.iter().zip(ends).enumerate() {
        let before = seen(&mut d);
        run(&mut d, action);
        let mut frames = way(&mut d);
        let took = frames.len() as f32 * FRAME.as_secs_f32() * 1000.0;
        assert!(took > 0.9 * most && took <= most + 2.0 * 16.7, "{action}: {took} ms");
        let closes = at % 2 == 0;
        let first = &frames[0];
        assert_eq!(
            (first.panel, first.files),
            (before.panel, before.files),
            "it begins where it was"
        );
        let (as_first, as_last) = (first.grid, frames[frames.len() - 1].grid);
        for frame in &frames[1..frames.len() - 1] {
            assert_eq!(frame.grid, if closes { as_last } else { as_first });
        }
        frames.insert(0, before);
        assert_smooth(&frames, widths, 1);
        let other: Vec<_> = layout(&mut d).into_iter().zip(end).filter(|(a, b)| a != b).collect();
        assert!(other.is_empty(), "{action}: not as without motion: {other:?}");
        d.advance(Duration::from_secs(30));
        d.assert_idle_quiescent(1);
    }
}

#[test]
fn ac_panel_64_what_stands_beside_the_panel_moves_with_its_edge() {
    case(
        "ac_panel_64_what_stands_beside_the_panel_moves_with_its_edge",
        Some("AC-PANEL-64"),
        "s-files",
        "interact",
        || beside(PANEL),
    );
}

#[test]
fn ac_panel_64_what_stands_beside_the_files_moves_with_its_edge() {
    case(
        "ac_panel_64_what_stands_beside_the_files_moves_with_its_edge",
        Some("AC-PANEL-64"),
        "s-files",
        "interact",
        || beside(FILES),
    );
}

/// AC-PANEL-64: opened again on its way out a pane turns where it is, and the terminal is told nothing it would take back.
#[test]
fn ac_panel_64_a_pane_turns_round_on_its_way() {
    case(
        "ac_panel_64_a_pane_turns_round_on_its_way",
        Some("AC-PANEL-64"),
        "s-files",
        "interact",
        || {
            let mut d = open("s-files", (1400.0, 800.0), true);
            let shot = d.layout();
            let widths = (shot.bounds_of("panel").w, shot.bounds_of("files").w);
            for action in [PANEL, FILES] {
                // Out and back: one size for each. Then in and back out: none at all.
                for sizes in [2, 0] {
                    let mut frames = vec![seen(&mut d)];
                    run(&mut d, action);
                    frames.push(seen(&mut d));
                    for _ in 0..4 {
                        frames.push(next(&mut d).expect("on its way"));
                    }
                    run(&mut d, action);
                    frames.extend(way(&mut d));
                    assert_smooth(&frames, widths, sizes);
                    let (first, last) = (&frames[0], &frames[frames.len() - 1]);
                    assert_eq!(first, last, "{action}: back where it was");
                    // Closed for the second round, and open again for the next pane.
                    at_once(&mut d, action);
                }
            }
        },
    );
}

/// AC-PANEL-64: while the rail moves a click reaches the environment that is seen under it, and the search button where that
/// is seen, not where it will be.
#[test]
fn ac_panel_64_a_click_on_the_moving_rail_hits_what_is_seen() {
    case(
        "ac_panel_64_a_click_on_the_moving_rail_hits_what_is_seen",
        Some("AC-PANEL-64"),
        "s-files",
        "interact",
        || {
            for (id, frames) in [("rail.env:native", 3), ("rail.search", 6)] {
                let mut d = open("s-files", (1400.0, 800.0), true);
                run(&mut d, PANEL);
                seen(&mut d);
                for _ in 0..frames {
                    next(&mut d).expect("on its way");
                }
                let shot = d.layout_as_known();
                let at = shot.bounds_of(id);
                assert!(at.y != 4.0 && at.y != 4.0 + RAIL_STEP, "{id} is on its way: {at:?}");
                // The upper edge of the environment, where the search button will be, and the lower one of that.
                let y = if id == "rail.search" {
                    at.bottom() - 3.0
                } else {
                    at.y + 2.0
                };
                d.click_still((at.center().0, y));
                let root = root_of(&mut d);
                let (env, search) = d.cx.update(|cx| {
                    let root = root.read(cx);
                    (root.selected_env().map(str::to_owned), root.palette().is_some())
                });
                let hit = if id == "rail.search" {
                    search
                } else {
                    env.as_deref() == Some("native")
                };
                assert!(hit, "{id} at {at:?}: {env:?}, search {search}");
            }
        },
    );
}

/// AC-PANEL-64: a panel whose way in ends early leaves nothing behind of what stands there without it.
#[test]
fn ac_panel_64_a_way_in_that_ends_early_leaves_no_button_behind() {
    case(
        "ac_panel_64_a_way_in_that_ends_early_leaves_no_button_behind",
        Some("AC-PANEL-64"),
        "s-files",
        "interact",
        || {
            let mut d = open("s-files", (1400.0, 800.0), true);
            at_once(&mut d, PANEL);
            run(&mut d, PANEL);
            seen(&mut d);
            next(&mut d).expect("on its way");
            let shot = d.layout_as_known();
            assert!(shot.has_id("rail.search") && shot.has_id("tabs.worktree"));
            let at = shot.bounds_of("files.resize").center();
            d.hold_at(at);
            d.release(at);
            let shot = d.layout();
            assert!(!shot.has_id("rail.search") && !shot.has_id("tabs.worktree"));
        },
    );
}

/// The view that has the keyboard, once a frame is drawn: GPUI takes it from one that was not.
fn focused(d: &mut Driver) -> gpui::FocusHandle {
    d.layout();
    let focused = d.cx.update_window(d.window, |_, window, cx| window.focused(cx));
    focused.expect("window open").expect("something has the keyboard")
}

/// Every way to open a hidden pane with the keyboard: its action, and the pane.
const OPENERS: [(&str, &str); 5] = [
    ("files.toggle", FILES),
    ("files.find", FILES),
    ("sidebar.focus", PANEL),
    ("panel.search", PANEL),
    ("agents.focus", PANEL),
];

/// `s-files` with the keyboard in the terminal, and that.
fn in_the_terminal() -> (Driver, gpui::FocusHandle) {
    let mut d = open("s-files", (1400.0, 800.0), true);
    at_once(&mut d, FILES);
    assert!(crate::pal::terminal_focused(&mut d));
    let terminal = focused(&mut d);
    (d, terminal)
}

/// AC-PANEL-64, AC-PANEL-06, AC-TREE-15, AC-PANEL-27: what opens a hidden pane with the keyboard has the keyboard in it from
/// the first frame on, as without motion. A pane is 0 px wide then, and must be drawn all the same.
#[test]
fn ac_panel_64_a_pane_opened_with_the_keyboard_has_it_in_every_frame() {
    case(
        "ac_panel_64_a_pane_opened_with_the_keyboard_has_it_in_every_frame",
        Some("AC-PANEL-64"),
        "s-files",
        "interact",
        || {
            let (mut d, terminal) = in_the_terminal();
            // Both are closed.
            at_once(&mut d, PANEL);
            for (action, pane) in OPENERS {
                at_once(&mut d, action);
                let there = focused(&mut d);
                assert_ne!(there, terminal, "{action}");
                at_once(&mut d, pane);
                assert_eq!(focused(&mut d), terminal, "{action}: closed again");
                run(&mut d, action);
                let mut frames = 0;
                loop {
                    assert_eq!(focused(&mut d), there, "{action}, frame {frames}");
                    if !after_next(&mut d) {
                        break;
                    }
                    frames += 1;
                }
                assert!(frames > 3, "{action} moves");
                at_once(&mut d, pane);
            }
        },
    );
}

/// AC-PANEL-64: from the first frame of its way out nothing that is typed goes into a pane, but where the keyboard is seen
/// next; turned round, it is where the user put it.
#[test]
fn ac_panel_64_a_pane_that_goes_or_turns_round_leaves_the_keyboard_where_it_is_seen() {
    case(
        "ac_panel_64_a_pane_that_goes_or_turns_round_leaves_the_keyboard_where_it_is_seen",
        Some("AC-PANEL-64"),
        "s-files",
        "interact",
        || {
            let (mut d, terminal) = in_the_terminal();
            at_once(&mut d, PANEL);
            for (action, pane) in OPENERS {
                at_once(&mut d, action);
                let there = focused(&mut d);
                run(&mut d, pane);
                for frame in 0..2 {
                    assert_eq!(focused(&mut d), terminal, "{action}: closing, frame {frame}");
                    assert!(after_next(&mut d));
                }
                // Asked for again on its way out, and closed again on its way in.
                run(&mut d, action);
                for frame in 0..2 {
                    assert_eq!(focused(&mut d), there, "{action}: turned round, frame {frame}");
                    assert!(after_next(&mut d));
                }
                run(&mut d, pane);
                assert_eq!(focused(&mut d), terminal, "{action}: closed on its way in");
                d.deliver_frames();
                assert_eq!(focused(&mut d), terminal, "{action}: closed");
            }
        },
    );
}

/// AC-PANEL-64: both at once.
#[test]
fn ac_panel_64_both_panes_move_together() {
    case(
        "ac_panel_64_both_panes_move_together",
        Some("AC-PANEL-64"),
        "s-files",
        "interact",
        || {
            let mut d = open("s-files", (1400.0, 800.0), true);
            let shot = d.layout();
            let widths = (shot.bounds_of("panel").w, shot.bounds_of("files").w);
            for _ in 0..2 {
                let mut frames = vec![seen(&mut d)];
                run(&mut d, PANEL);
                frames.push(seen(&mut d));
                frames.extend(next(&mut d));
                frames.extend(next(&mut d));
                run(&mut d, FILES);
                frames.extend(way(&mut d));
                assert_smooth(&frames, widths, 2);
            }
        },
    );
}

/// AC-PANEL-64: the sidebar that goes because the panel takes its room.
#[test]
fn ac_panel_64_the_sidebar_that_goes_for_the_panel_moves_with_it() {
    case(
        "ac_panel_64_the_sidebar_that_goes_for_the_panel_moves_with_it",
        Some("AC-PANEL-64"),
        "s-files",
        "interact",
        || {
            let mut d = open("s-files", (1400.0, 800.0), true);
            let shot = d.layout();
            let widths = (shot.bounds_of("panel").w, shot.bounds_of("files").w);
            // Without the panel there is room for the sidebar, with it there is none.
            resize_to(&mut d, (800.0, 800.0));
            assert_eq!(way(&mut d).len(), 1, "a window that changes moves nothing");
            for there in [true, false, true] {
                let mut frames = vec![seen(&mut d)];
                run(&mut d, PANEL);
                frames.extend(way(&mut d));
                assert_smooth(&frames, widths, 1);
                assert_eq!(d.layout().has_id("files"), there);
            }
        },
    );
}

/// AC-PANEL-64: whatever else changes the window meanwhile ends the way, and the terminal is laid out for the end at once.
fn other_things_end_the_way(action: &str) {
    type Else = (&'static str, fn(&mut Driver));
    let others: [Else; 5] = [
        ("a resize", |d| resize_to(d, (1300.0, 760.0))),
        ("too narrow", |d| resize_to(d, (600.0, 760.0))),
        ("another worktree", |d| run(d, "worktree.next")),
        ("another tab", |d| run(d, "tab.next")),
        ("the edge is taken", |d| {
            // The other pane's, which stands.
            let shot = d.layout_as_known();
            let edge = if shot.bounds_of("panel").x < 45.0 {
                "files.resize"
            } else {
                "panel.resize"
            };
            let at = shot.bounds_of(edge).center();
            d.hold_at(at);
            d.release(at);
        }),
    ];
    let mut d = open("s-files", (1400.0, 800.0), true);
    for (what, happens) in others {
        run(&mut d, action);
        seen(&mut d);
        for _ in 0..3 {
            next(&mut d).expect("on its way");
        }
        happens(&mut d);
        d.layout();
        // What was asked for before it, and nothing after.
        next(&mut d);
        let end = seen(&mut d);
        assert_eq!(d.frame_requests(), 0, "{action}, {what}: it goes on");
        let shot = d.layout();
        for id in ["panel", "files"] {
            let Some(pane) = shot.id(id) else { continue };
            let whole = pane.bounds.x >= 44.0 && pane.bounds.right() <= shot.window_rect().right() + 0.5;
            assert!(whole, "{action}, {what}: {id} at {:?}", pane.bounds);
        }
        d.advance(Duration::from_secs(1));
        assert_eq!(seen(&mut d), end, "{action}, {what}");
        assert_ne!(shot.has_id("rail.search"), shot.has_id("panel"), "{action}, {what}");
        // As it was, for the next one.
        resize_to(&mut d, (1400.0, 800.0));
        if what == "another worktree" {
            run(&mut d, "worktree.prev");
        }
        at_once(&mut d, action);
    }
}

#[test]
fn ac_panel_64_what_else_happens_ends_the_way_of_the_panel() {
    case(
        "ac_panel_64_what_else_happens_ends_the_way_of_the_panel",
        Some("AC-PANEL-64"),
        "s-files",
        "interact",
        || other_things_end_the_way(PANEL),
    );
}

#[test]
fn ac_panel_64_what_else_happens_ends_the_way_of_the_sidebar() {
    case(
        "ac_panel_64_what_else_happens_ends_the_way_of_the_sidebar",
        Some("AC-PANEL-64"),
        "s-files",
        "interact",
        || other_things_end_the_way(FILES),
    );
}

/// Where each line of what stands beside the panes begins, by how far down it is: rounded px.
type Lines = BTreeMap<i32, f32>;

fn lines(d: &mut Driver) -> Lines {
    let work = d.layout_as_known().bounds_of("term");
    let scale = d.scale;
    let mut lines = Lines::new();
    for glyph in d.glyph_sprites() {
        let (x, y) = (glyph.bounds.origin.x.0 / scale, glyph.bounds.origin.y.0 / scale);
        let right = x + glyph.bounds.size.width.0 / scale;
        if x >= work.x && right <= work.right() && y >= work.y {
            let first = lines.entry(y.round() as i32).or_insert(x);
            *first = x.min(*first);
        }
    }
    lines
}

/// AC-PANEL-64: the lines of what `scenario` shows, after `first`, are wrapped at most once while a pane moves, and none jumps
/// to the side.
fn lines_are_wrapped_once(scenario: &str, first: Option<&str>) {
    let mut d = open(scenario, (1360.0, 800.0), true);
    if let Some(action) = first {
        run(&mut d, action);
        way(&mut d);
    }
    for (pane, action, width) in [("panel", PANEL, 220.0), ("files", FILES, 320.0)] {
        if !d.layout().has_id(pane) {
            run(&mut d, action);
            way(&mut d);
        }
        for way in ["closes", "opens"] {
            let mut frames = vec![lines(&mut d)];
            run(&mut d, action);
            frames.push(lines(&mut d));
            while after_next(&mut d) {
                frames.push(lines(&mut d));
            }
            assert!(frames[0].len() > 3, "it shows text");
            let mut wrapped = 0;
            for (at, two) in frames.windows(2).enumerate() {
                // A line that begins further right comes into sight as the room grows; one that is wrapped anew leaves
                // others behind.
                let goes = |a: &Lines, b: &Lines| a.keys().any(|y| !b.contains_key(y));
                if goes(&two[0], &two[1]) && goes(&two[1], &two[0]) {
                    wrapped += 1;
                    continue;
                }
                for (y, a) in &two[0] {
                    let Some(b) = two[1].get(y) else { continue };
                    // The first letter in sight of one that begins beyond the edge is another one.
                    let step = (a - b).abs();
                    assert!(
                        step <= 2.0 * STEP * width + 12.0,
                        "{pane} {way}, {at}: line at {y} from {a} to {b}"
                    );
                }
            }
            assert!(wrapped <= 1, "{pane} {way}: wrapped {wrapped} times");
        }
    }
}

fn wrapped_once(name: &str, scenario: &'static str, first: Option<&'static str>) {
    case(name, Some("AC-PANEL-64"), scenario, "interact", || {
        lines_are_wrapped_once(scenario, first)
    });
}

#[test]
fn ac_panel_64_a_terminal_is_wrapped_once() {
    wrapped_once("ac_panel_64_a_terminal_is_wrapped_once", "s-files", None);
}

/// AC-PANEL-64: nor does a bar above the terminal that wraps in the narrower place give its program a size in between.
#[test]
fn ac_panel_64_a_bar_that_wraps_gives_no_size_in_between() {
    case(
        "ac_panel_64_a_bar_that_wraps_gives_no_size_in_between",
        Some("AC-PANEL-64"),
        "s-config-problem",
        "interact",
        || {
            let mut d = open("s-config-problem", (820.0, 700.0), true);
            for way_of in ["out", "in"] {
                let mut grids = vec![seen(&mut d).grid];
                run(&mut d, PANEL);
                grids.push(seen(&mut d).grid);
                while after_next(&mut d) {
                    grids.push(seen(&mut d).grid);
                }
                grids.dedup();
                assert_eq!(grids.len(), 2, "{way_of}: {grids:?}");
                assert_ne!(grids[0].1, grids[1].1, "{way_of}: the bar wraps with the panel only");
            }
        },
    );
}

#[test]
fn ac_panel_64_the_settings_are_wrapped_once() {
    wrapped_once(
        "ac_panel_64_the_settings_are_wrapped_once",
        "s-files",
        Some("settings.open"),
    );
}

#[test]
fn ac_panel_64_markdown_is_wrapped_once() {
    wrapped_once("ac_panel_64_markdown_is_wrapped_once", "s-markdown", None);
}

#[test]
fn ac_panel_64_comments_are_wrapped_once() {
    wrapped_once("ac_panel_64_comments_are_wrapped_once", "s-comments", None);
}

#[test]
fn ac_panel_64_split_changes_stay_in_their_columns() {
    wrapped_once(
        "ac_panel_64_split_changes_stay_in_their_columns",
        "s-changes-split",
        None,
    );
}

/// AC-PANEL-64: the pages of a PDF get one new width, which is drawn once, and stay in the middle.
#[test]
fn ac_panel_64_the_pages_of_a_pdf_stay_in_the_middle() {
    case(
        "ac_panel_64_the_pages_of_a_pdf_stay_in_the_middle",
        Some("AC-PANEL-64"),
        "s-pdf",
        "interact",
        || {
            let mut d = open("s-pdf", (1360.0, 800.0), true);
            for action in [PANEL, FILES, FILES, PANEL] {
                let sheet = |d: &mut Driver| {
                    let shot = d.layout_as_known();
                    let (work, sheet) = (shot.bounds_of("term"), shot.bounds_of("page.sheet:1"));
                    let bar = shot.bounds_of("page.scrollbar.thumb").right();
                    assert!(
                        bar <= work.right() && bar > work.right() - 8.0,
                        "{action}: {bar} in {work:?}"
                    );
                    (work.center().0 - sheet.center().0, sheet.w)
                };
                let mut frames = vec![sheet(&mut d)];
                run(&mut d, action);
                frames.push(sheet(&mut d));
                while after_next(&mut d) {
                    frames.push(sheet(&mut d));
                }
                assert!(frames.iter().all(|(off, _)| off.abs() <= 1.0), "{action}: {frames:?}");
                let widths = frames.windows(2).filter(|two| two[0].1 != two[1].1).count();
                assert!(widths <= 1, "{action}: {frames:?}");
            }
        },
    );
}
