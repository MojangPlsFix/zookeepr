//! `just ui-frames` (M5.U2): frame times on a software renderer, llvmpipe (lavapipe) on Linux and WARP on Windows,
//! for the terminal, the panel and the tab strip, printed as the `docs/perf.md` table. A release `bench`, not a test:
//! it measures wall time, which no suite test does (TEST-PLAN §3.7).
//!
//! A frame is what GPUI does for a change: the app's update and the window's draw (layout, prepaint, paint; GPUI
//! draws the whole window for any change), then the renderer's raster of the scene, read back to the CPU (a present
//! does not read back). The terminal row also parses one screen of output per frame.

use std::time::{Duration, Instant};

use gpui::{MouseMoveEvent, PlatformInput, Point, ScrollDelta, ScrollEvent, px};
use zookeepr_app::vm::keymap::Keymap;

use crate::conn::App;
use crate::harness::{
    Backend, Scenario, logger,
    render::{self, Driver},
};
use crate::term_view::Term;

/// Frames drawn before the timed ones (the atlas and the shaping caches fill).
const WARMUP: usize = 10;
/// Timed frames per row.
const FRAMES: usize = 120;

/// One timed frame: the update with the app's draw, then the raster and readback.
#[derive(Clone, Copy)]
struct Frame {
    update: Duration,
    render: Duration,
}

/// Runs `step` (a change the app draws) `WARMUP + FRAMES` times on `subject`, reading each frame of its window
/// (`driver`) back.
fn time_frames<S>(
    subject: &mut S,
    driver: fn(&mut S) -> &mut Driver,
    mut step: impl FnMut(&mut S, usize),
) -> Vec<Frame> {
    (0..WARMUP + FRAMES)
        .map(|i| {
            let started = Instant::now();
            step(subject, i);
            let drawn = Instant::now();
            let driver = driver(subject);
            driver
                .cx
                .update_window(driver.window, |_, window, _| window.render_to_image())
                .expect("window open")
                .unwrap_or_else(|e| panic!("render_to_image: {e:#}"));
            Frame {
                update: drawn - started,
                render: drawn.elapsed(),
            }
        })
        .skip(WARMUP)
        .collect()
}

fn itself(driver: &mut Driver) -> &mut Driver {
    driver
}

fn term_driver(term: &mut Term) -> &mut Driver {
    &mut term.driver
}

/// The pointer moves to `at` (window coordinates); the app redraws what its hover changed.
fn move_to(driver: &mut Driver, (x, y): (f32, f32)) {
    let event = PlatformInput::MouseMove(MouseMoveEvent {
        position: Point { x: px(x), y: px(y) },
        ..Default::default()
    });
    driver
        .cx
        .update_window(driver.window, |_, window, cx| window.dispatch_event(event, cx))
        .expect("window open");
    driver.cx.run_until_parked();
}

/// c3-main with the pointer moving between the two first ids of `prefix` every frame: each move changes a hover.
fn hover_row(prefix: &str) -> (Vec<Frame>, usize) {
    let mut driver = Scenario::new("c3-main").open();
    let shot = driver.capture();
    let targets: Vec<(f32, f32)> = shot
        .ids_matching(prefix)
        .iter()
        .filter(|b| b.visible && !b.id[prefix.len()..].contains(':'))
        .take(2)
        .map(|b| b.bounds.center())
        .collect();
    assert_eq!(targets.len(), 2, "c3-main: two {prefix} ids to hover");
    driver.app_draws();
    let frames = time_frames(&mut driver, itself, |d, i| {
        move_to(d, targets[i % 2]);
        assert_eq!(d.app_draws(), 1, "frame {i}: the hover change draws one frame");
    });
    (frames, driver.glyph_sprites().len())
}

/// The open settings page: the focus moves to the next control and back every frame.
fn settings_row() -> (Vec<Frame>, usize) {
    let mut driver = Scenario::new("s-settings").open();
    // From the categories to the rows.
    driver.keys("tab");
    driver.capture();
    let frames = time_frames(&mut driver, itself, |d, i| {
        d.keys(if i % 2 == 0 { "down" } else { "up" });
    });
    (frames, driver.glyph_sprites().len())
}

/// One screen of 256-colour text, `cols` × `rows`, different in every frame `i` (every row reshaped).
fn screen(i: usize, (cols, rows): (u16, u16)) -> String {
    const GLYPHS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_=+/.,:;()[]{}<>";
    let mut out = String::from("\x1b[H");
    for row in 0..rows as usize {
        for col in 0..cols as usize {
            if col % 8 == 0 {
                out.push_str(&format!("\x1b[38;5;{}m", (row * 7 + col + i) % 256));
            }
            out.push(GLYPHS[(row * 31 + col + i) % GLYPHS.len()] as char);
        }
        if row + 1 < rows as usize {
            out.push_str("\r\n");
        }
    }
    out.push_str("\x1b[0m");
    out
}

/// A terminal as large as c3-main's terminal area, one new screen per frame.
fn terminal(area: (f32, f32)) -> (Vec<Frame>, usize, (u16, u16)) {
    let mut t = Term::open(1.0, area, Keymap::defaults(), false);
    let view = t.view.clone();
    let grid = t.driver.cx.update(|cx| view.read(cx).grid());
    let frames = time_frames(&mut t, term_driver, |t, i| {
        let painted = t.driver.cx.update(|cx| view.read(cx).paints());
        t.feed(&screen(i, grid));
        let now = t.driver.cx.update(|cx| view.read(cx).paints());
        assert_eq!(now, painted + 1, "frame {i}: one grid paint");
    });
    let sprites = t.driver.glyph_sprites().len();
    (frames, sprites, grid)
}

/// The same terminal scrolled through 2,000 lines of that text: by whole rows, three every frame, as with reduced motion,
/// or by 7 px, where nearly every frame stands between two rows.
fn history(area: (f32, f32), smooth: bool) -> (Vec<Frame>, usize) {
    let mut t = Term::open(1.0, area, Keymap::defaults(), false);
    t.driver
        .cx
        .update(|cx| zookeepr_app::ui::motion::set_test_slides(cx, smooth));
    let grid = t.driver.cx.update(|cx| t.view.read(cx).grid());
    for i in 0..2000 / usize::from(grid.1) {
        t.feed(&screen(i, grid).replace("\x1b[H", "\r\n"));
    }
    let (x, y) = (area.0 / 2.0, area.1 / 2.0);
    let delta = if smooth {
        ScrollDelta::Pixels(Point { x: px(0.0), y: px(7.0) })
    } else {
        ScrollDelta::Lines(Point { x: 0.0, y: 3.0 })
    };
    let frames = time_frames(&mut t, term_driver, |t, i| {
        let painted = t.driver.cx.update(|cx| t.view.read(cx).paints());
        t.dispatch(PlatformInput::Scroll(ScrollEvent {
            position: Point { x: px(x), y: px(y) },
            delta,
            ..Default::default()
        }));
        let now = t.driver.cx.update(|cx| t.view.read(cx).paints());
        assert_eq!(now, painted + 1, "frame {i}: one grid paint");
    });
    (frames, t.driver.glyph_sprites().len())
}

/// The changes of 100 files, 79,000 lines, in one scroll: the wheel moves it by three lines every frame, or by a whole
/// view (`page`), where every line is new. The diffs and colours arrive meanwhile, as they do for the user.
fn changes_row(page: bool) -> (Vec<Frame>, usize) {
    let (mut app, _home) = crate::files::live::large(100, 395, Backend::selected());
    let area = app.driver.layout().bounds_of("page.code");
    let (x, y) = area.center();
    let dy = if page { -area.h } else { -60.0 };
    move_to(&mut app.driver, (x, y));
    let at = |app: &mut App| {
        app.read(|r, cx| {
            let files = r.files_hub().read(cx).files();
            files.view().expect("the changes").position()
        })
    };
    let frames = time_frames(
        &mut app,
        |app| &mut app.driver,
        |app, i| {
            let event = PlatformInput::Scroll(ScrollEvent {
                position: Point { x: px(x), y: px(y) },
                delta: ScrollDelta::Pixels(Point { x: px(0.0), y: px(dy) }),
                ..Default::default()
            });
            let driver = &mut app.driver;
            driver
                .cx
                .update_window(driver.window, |_, window, cx| window.dispatch_event(event, cx))
                .expect("window open");
            driver.cx.run_until_parked();
            if i == WARMUP + FRAMES - 1 {
                let (shown, want) = (at(app), f64::from(-dy) * (i + 1) as f64);
                assert!((shown - want).abs() < 1.0, "it scrolled to {shown}, not {want}");
            }
        },
    );
    let total = app.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        files.view().expect("the changes").total()
    });
    println!("{total} px of changes");
    (frames, app.driver.glyph_sprites().len())
}

/// The same changes, all of them read for the find line: a letter more or less of what every line has, in every frame.
fn find_row() -> (Vec<Frame>, usize) {
    let (mut app, _home) = crate::files::live::large(100, 395, Backend::selected());
    let started = Instant::now();
    app.driver.keys("ctrl-f").type_text("expor");
    let tally = |app: &mut App| app.read(|r, cx| r.files_hub().read(cx).files().tally());
    app.wait("every file", |a| !tally(a).reading);
    println!(
        "{} matches, all files read in {:.0} ms",
        tally(&mut app).total,
        ms(started.elapsed())
    );
    let frames = time_frames(
        &mut app,
        |app| &mut app.driver,
        |app, i| {
            let key = if i % 2 == 0 { "t" } else { "backspace" };
            app.driver.keys(key);
        },
    );
    (frames, app.driver.glyph_sprites().len())
}

/// What stands on the page at `id`, scrolled by the wheel or by a whole view (`page`) in every frame.
fn scrolled(app: &mut App, id: &str, page: bool) -> Vec<Frame> {
    let area = app.driver.layout().bounds_of(id);
    let (x, y) = area.center();
    let dy = if page { -area.h } else { -60.0 };
    move_to(&mut app.driver, (x, y));
    time_frames(
        app,
        |app| &mut app.driver,
        |app, _| {
            let event = PlatformInput::Scroll(ScrollEvent {
                position: Point { x: px(x), y: px(y) },
                delta: ScrollDelta::Pixels(Point { x: px(0.0), y: px(dy) }),
                ..Default::default()
            });
            let driver = &mut app.driver;
            driver
                .cx
                .update_window(driver.window, |_, window, cx| window.dispatch_event(event, cx))
                .expect("window open");
            driver.cx.run_until_parked();
        },
    )
}

/// A PDF of 500 pages, whose pages are drawn meanwhile.
fn pdf_row(page: bool) -> (Vec<Frame>, usize) {
    let file = crate::files::papers::long(500);
    let (mut app, _home) = crate::files::live::reading("long.pdf", &file, Backend::selected());
    let frames = scrolled(&mut app, "page.sheets", page);
    (frames, app.driver.glyph_sprites().len())
}

/// `docs/DECISIONS.md`, the largest Markdown file at hand, as [`changes_row`] scrolls the changes.
fn markdown_row(page: bool) -> (Vec<Frame>, usize) {
    let path = crate::harness::repo_root().join("docs/DECISIONS.md");
    let text = std::fs::read_to_string(path).expect("the file");
    let started = Instant::now();
    let read = zookeepr_app::vm::markdown::read(&text, &|| false).expect("read");
    let (took, colours) = (started.elapsed(), Instant::now());
    read.inks();
    println!(
        "{} KB of Markdown: read in {:.1} ms, {} blocks; the colours of its code in {:.1} ms",
        text.len() / 1024,
        ms(took),
        read.blocks.len(),
        ms(colours.elapsed())
    );
    let (mut app, _home) = crate::files::live::reading("DECISIONS.md", &text, Backend::selected());
    let first = |app: &mut App| {
        app.read(|r, cx| {
            let text = &r.files_hub().read(cx).files().shown.text;
            (text.line(), text.furthest())
        })
    };
    let frames = scrolled(&mut app, "page.text", page);
    let (line, whole) = first(&mut app);
    assert!(line > 50, "it scrolled to line {line}");
    println!("{whole} px of text, scrolled to line {line}");
    (frames, app.driver.glyph_sprites().len())
}

/// The M0.S3 gate scene: a static 200 × 60 grid, redrawn whole every frame (AC-PERF-10's scene).
fn gate_grid() -> (Vec<Frame>, usize) {
    let mut driver = Scenario::new("s-gate-grid").open();
    driver.capture();
    let frames = time_frames(&mut driver, itself, |d, _| {
        d.cx.update_window(d.window, |_, window, _| window.refresh())
            .expect("window open");
        d.cx.run_until_parked();
    });
    (frames, driver.glyph_sprites().len())
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// The `q` quantile (nearest rank) of `values`, in ms.
fn quantile(values: &mut [Duration], q: f64) -> f64 {
    values.sort();
    let rank = ((q * values.len() as f64).ceil() as usize).clamp(1, values.len());
    ms(values[rank - 1])
}

fn row(name: &str, frames: &[Frame], sprites: usize) -> String {
    let mut update: Vec<Duration> = frames.iter().map(|f| f.update).collect();
    let mut render: Vec<Duration> = frames.iter().map(|f| f.render).collect();
    let mut total: Vec<Duration> = frames.iter().map(|f| f.update + f.render).collect();
    let (p50, p95, max) = (
        quantile(&mut total, 0.5),
        quantile(&mut total, 0.95),
        quantile(&mut total, 1.0),
    );
    format!(
        "| {name} | {p50:.1} / {p95:.1} / {max:.1} | {:.1} / {:.1} | {:.1} / {:.1} | {:.0} | {sprites} |",
        quantile(&mut update, 0.5),
        quantile(&mut update, 0.95),
        quantile(&mut render, 0.5),
        quantile(&mut render, 0.95),
        1000.0 / p95,
    )
}

#[test]
#[ignore = "recipe entry point: just ui-frames"]
fn ui_frames() {
    render::allow_device_choice();
    let backend = Backend::selected();
    assert!(backend.has_pixels(), "ui-frames needs a renderer: run `just ui-frames`");
    let (strip, strip_sprites) = hover_row("tabs.tab:");
    let (panel, panel_sprites) = hover_row("panel.tree.row:");
    let (settings, settings_sprites) = settings_row();
    let area = Scenario::new("c3-main")
        .backend(Backend::NoGpu)
        .render()
        .bounds_of("term");
    let (term, term_sprites, grid) = terminal((area.w, area.h));
    let (rows, rows_sprites) = history((area.w, area.h), false);
    let (between, between_sprites) = history((area.w, area.h), true);
    let (gate, gate_sprites) = gate_grid();
    let (changes, changes_sprites) = changes_row(false);
    let (pages, pages_sprites) = changes_row(true);
    let (find, find_sprites) = find_row();
    let (text, text_sprites) = markdown_row(false);
    let (text_pages, text_pages_sprites) = markdown_row(true);
    let (paper, paper_sprites) = pdf_row(false);
    let (paper_pages, paper_pages_sprites) = pdf_row(true);
    let adapter = logger::adapter().unwrap_or_default();
    println!(
        "Adapter: {adapter}; {} backend; {FRAMES} frames per row after {WARMUP}",
        backend.name()
    );
    println!();
    println!(
        "| Frame | total p50 / p95 / max (ms) | update + draw p50 / p95 (ms) | raster + readback p50 / p95 (ms) | fps at p95 | glyph sprites |"
    );
    println!("|---|---|---|---|---|---|");
    println!(
        "{}",
        row(
            "Tab strip: the hover moves to the next tab (c3-main, 1280 × 800)",
            &strip,
            strip_sprites
        )
    );
    println!(
        "{}",
        row(
            "Panel: the hover moves to the next tree row (c3-main, 1280 × 800)",
            &panel,
            panel_sprites
        )
    );
    println!(
        "{}",
        row(
            "Settings page: the focus moves to the next control (s-settings, 1280 × 800)",
            &settings,
            settings_sprites
        )
    );
    println!(
        "{}",
        row(
            &format!(
                "Terminal: a new {} × {} screen of 256-colour text, parsed and painted ({} × {} px)",
                grid.0, grid.1, area.w, area.h
            ),
            &term,
            term_sprites
        )
    );
    println!(
        "{}",
        row(
            "Terminal: that text scrolled back by whole rows, three every frame",
            &rows,
            rows_sprites
        )
    );
    println!(
        "{}",
        row(
            "Terminal: the same by 7 px every frame, between two rows",
            &between,
            between_sprites
        )
    );
    println!(
        "{}",
        row(
            "Gate grid: the static 200 × 60 grid redrawn (s-gate-grid)",
            &gate,
            gate_sprites
        )
    );
    println!(
        "{}",
        row(
            "Changes: 79,000 lines of 100 files, scrolled by the wheel (1280 × 800)",
            &changes,
            changes_sprites
        )
    );
    println!(
        "{}",
        row(
            "Changes: the same, a whole view further every frame",
            &pages,
            pages_sprites
        )
    );
    println!(
        "{}",
        row(
            "Changes: the same, a key in the find line that every line has a match for",
            &find,
            find_sprites
        )
    );
    println!(
        "{}",
        row(
            "Markdown: docs/DECISIONS.md, scrolled by the wheel (1280 × 800)",
            &text,
            text_sprites
        )
    );
    println!(
        "{}",
        row(
            "Markdown: the same, a whole view further every frame",
            &text_pages,
            text_pages_sprites
        )
    );
    println!(
        "{}",
        row(
            "PDF: 500 pages, scrolled by the wheel (1280 × 800)",
            &paper,
            paper_sprites
        )
    );
    println!(
        "{}",
        row(
            "PDF: the same, a whole view further every frame",
            &paper_pages,
            paper_pages_sprites
        )
    );
}
