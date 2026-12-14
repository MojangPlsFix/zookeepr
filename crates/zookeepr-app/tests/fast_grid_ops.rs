//! `vm/grid_ops.rs` (M1.U7): background and text runs, wide characters, sprites, decorations, the row cache, the
//! cursor box and the scroll thumb.

#![cfg(target_os = "linux")]

use std::{cell::Cell as Counter, sync::Arc};

use zookeepr_app::vm::grid_ops::{
    CursorBox, CursorStyle, Ink, RowOp, Scrollback, cursor_box, keep_rows, row_ops, scroll_thumb,
};
use zookeepr_vt::{
    CellWidth, Rgb,
    render::{Attrs, Cell, Cursor, CursorShape, Row, Underline},
};

const FG: Rgb = Rgb::hex(0xd0d0d0);
const RED: Rgb = Rgb::hex(0xe06c75);
const GREEN: Rgb = Rgb::hex(0x98c379);

fn cell(text: &str) -> Cell {
    Cell {
        text: text.into(),
        width: CellWidth::Narrow,
        fg: FG,
        bg: None,
        attrs: Attrs::default(),
        underline: Underline::None,
        underline_color: None,
    }
}

fn with(text: &str, f: impl FnOnce(&mut Cell)) -> Cell {
    let mut c = cell(text);
    f(&mut c);
    c
}

fn wide(text: &str) -> [Cell; 2] {
    [
        with(text, |c| c.width = CellWidth::Wide),
        with("", |c| c.width = CellWidth::SpacerTail),
    ]
}

/// One narrow cell per character; `.` is a blank cell.
fn line(text: &str) -> Vec<Cell> {
    text.chars()
        .map(|ch| if ch == '.' { cell("") } else { cell(&ch.to_string()) })
        .collect()
}

fn is_box(text: &str) -> bool {
    matches!(text, "─" | "│" | "█")
}

fn plain(rgb: Rgb) -> Ink {
    Ink { rgb, faint: false }
}

fn text(x: usize, s: &str) -> RowOp {
    RowOp::Text {
        x,
        text: s.into(),
        wide: false,
        color: plain(FG),
        italic: false,
    }
}

#[test]
fn backgrounds_merge_into_runs_of_one_colour() {
    let row = [
        cell("a"),
        with("", |c| c.bg = Some(RED)),
        with("b", |c| c.bg = Some(RED)),
        with("", |c| c.bg = Some(GREEN)),
        cell(""),
        with("", |c| c.bg = Some(GREEN)),
    ];
    let bgs: Vec<_> = row_ops(&row, is_box)
        .into_iter()
        .filter(|op| matches!(op, RowOp::Bg { .. }))
        .collect();
    assert_eq!(
        bgs,
        [
            RowOp::Bg {
                from: 1,
                to: 3,
                color: RED
            },
            RowOp::Bg {
                from: 3,
                to: 4,
                color: GREEN
            },
            RowOp::Bg {
                from: 5,
                to: 6,
                color: GREEN
            },
        ]
    );
}

#[test]
fn text_runs_join_cells_of_one_style_and_break_at_blanks() {
    assert_eq!(row_ops(&line("ab c.d"), is_box), [text(0, "ab c"), text(5, "d")]);
}

#[test]
fn a_run_of_spaces_paints_nothing_but_leading_spaces_stay_in_the_run() {
    assert_eq!(row_ops(&line("  .x"), is_box), [text(3, "x")]);
    assert_eq!(row_ops(&line(" x"), is_box), [text(0, " x")]);
}

#[test]
fn text_runs_break_where_the_style_changes() {
    let row = [
        cell("a"),
        with("b", |c| c.fg = RED),
        with("c", |c| c.attrs = Attrs::ITALIC),
        with("d", |c| c.attrs = Attrs::FAINT),
        with("e", |c| c.attrs = Attrs::BOLD),
    ];
    assert_eq!(
        row_ops(&row, is_box),
        [
            RowOp::Text {
                x: 0,
                text: "a".into(),
                wide: false,
                color: plain(FG),
                italic: false
            },
            RowOp::Text {
                x: 1,
                text: "b".into(),
                wide: false,
                color: plain(RED),
                italic: false
            },
            RowOp::Text {
                x: 2,
                text: "c".into(),
                wide: false,
                color: plain(FG),
                italic: true
            },
            RowOp::Text {
                x: 3,
                text: "d".into(),
                wide: false,
                color: Ink { rgb: FG, faint: true },
                italic: false
            },
            RowOp::Text {
                x: 4,
                text: "e".into(),
                wide: false,
                color: plain(FG),
                italic: false
            },
        ]
    );
}

/// Bold has no face of its own (D28: regular and italic only), so it joins plain text.
#[test]
fn bold_text_joins_a_plain_run() {
    let row = [cell("a"), with("b", |c| c.attrs = Attrs::BOLD)];
    assert_eq!(row_ops(&row, is_box), [text(0, "ab")]);
}

#[test]
fn a_wide_character_is_a_run_of_its_own_two_cells_wide() {
    let mut row = vec![cell("a")];
    row.extend(wide("中"));
    row.extend(wide("文"));
    row.push(cell("b"));
    assert_eq!(
        row_ops(&row, is_box),
        [
            text(0, "a"),
            RowOp::Text {
                x: 1,
                text: "中".into(),
                wide: true,
                color: plain(FG),
                italic: false
            },
            RowOp::Text {
                x: 3,
                text: "文".into(),
                wide: true,
                color: plain(FG),
                italic: false
            },
            text(5, "b"),
        ]
    );
}

#[test]
fn sprites_stand_alone_and_split_text_runs() {
    let row = [cell("a"), cell("─"), cell("│"), cell("b"), with("█", |c| c.fg = RED)];
    assert_eq!(
        row_ops(&row, is_box),
        [
            text(0, "a"),
            RowOp::Sprite {
                x: 1,
                text: "─".into(),
                color: plain(FG)
            },
            RowOp::Sprite {
                x: 2,
                text: "│".into(),
                color: plain(FG)
            },
            text(3, "b"),
            RowOp::Sprite {
                x: 4,
                text: "█".into(),
                color: plain(RED)
            },
        ]
    );
}

#[test]
fn ops_come_in_paint_order_backgrounds_text_decorations() {
    let row = [with("a", |c| {
        c.bg = Some(RED);
        c.underline = Underline::Single;
    })];
    let ops = row_ops(&row, is_box);
    assert!(matches!(ops[0], RowOp::Bg { .. }), "{ops:?}");
    assert!(matches!(ops[1], RowOp::Text { .. }), "{ops:?}");
    assert!(matches!(ops[2], RowOp::Decoration { .. }), "{ops:?}");
    assert_eq!(ops.len(), 3);
}

#[test]
fn decorations_merge_neighbours_that_look_the_same() {
    let under = |text: &str| with(text, |c| c.underline = Underline::Single);
    let row = [
        under("a"),
        under(""),
        with("c", |c| c.underline = Underline::Curly),
        with("d", |c| {
            c.underline = Underline::Curly;
            c.underline_color = Some(RED);
        }),
        cell("e"),
        with("f", |c| c.attrs = Attrs::STRIKETHROUGH),
        with("g", |c| {
            c.attrs = Attrs::STRIKETHROUGH;
            c.fg = GREEN;
        }),
    ];
    let decorations: Vec<_> = row_ops(&row, is_box)
        .into_iter()
        .filter(|op| matches!(op, RowOp::Decoration { .. }))
        .collect();
    assert_eq!(
        decorations,
        [
            RowOp::Decoration {
                from: 0,
                to: 2,
                underline: Some((Underline::Single, plain(FG))),
                strike: None
            },
            RowOp::Decoration {
                from: 2,
                to: 3,
                underline: Some((Underline::Curly, plain(FG))),
                strike: None
            },
            RowOp::Decoration {
                from: 3,
                to: 4,
                underline: Some((Underline::Curly, plain(RED))),
                strike: None
            },
            RowOp::Decoration {
                from: 5,
                to: 6,
                underline: None,
                strike: Some(plain(FG))
            },
            RowOp::Decoration {
                from: 6,
                to: 7,
                underline: None,
                strike: Some(plain(GREEN))
            },
        ]
    );
}

#[test]
fn an_underlined_blank_cell_gets_its_line_without_text() {
    let row = [with("", |c| c.underline = Underline::Double)];
    assert_eq!(
        row_ops(&row, is_box),
        [RowOp::Decoration {
            from: 0,
            to: 1,
            underline: Some((Underline::Double, plain(FG))),
            strike: None
        }]
    );
}

#[test]
fn faint_underlines_are_faint_in_their_own_colour() {
    let row = [with("a", |c| {
        c.attrs = Attrs::FAINT;
        c.underline = Underline::Dotted;
        c.underline_color = Some(RED);
    })];
    let ops = row_ops(&row, is_box);
    assert_eq!(
        ops.last(),
        Some(&RowOp::Decoration {
            from: 0,
            to: 1,
            underline: Some((Underline::Dotted, Ink { rgb: RED, faint: true })),
            strike: None,
        })
    );
}

#[test]
fn a_wide_decoration_covers_both_cells_and_joins_the_next() {
    let mut row: Vec<Cell> = wide("中").into();
    row[0].underline = Underline::Single;
    row.push(with("a", |c| c.underline = Underline::Single));
    let ops = row_ops(&row, is_box);
    assert_eq!(
        ops.last(),
        Some(&RowOp::Decoration {
            from: 0,
            to: 3,
            underline: Some((Underline::Single, plain(FG))),
            strike: None
        })
    );
}

fn row(cells: &Arc<[Cell]>, dirty: bool) -> Row {
    Row {
        id: None,
        dirty,
        cells: cells.clone(),
    }
}

fn first_text(cells: &[Cell]) -> String {
    cells.iter().map(|c| c.text.as_str()).collect()
}

#[test]
fn keep_rows_rebuilds_only_new_and_dirty_rows_and_follows_moved_ones() {
    let a: Arc<[Cell]> = line("aa").into();
    let b: Arc<[Cell]> = line("bb").into();
    let c: Arc<[Cell]> = line("cc").into();
    let builds = Counter::new(0);
    let build = |cells: &[Cell]| {
        builds.set(builds.get() + 1);
        format!("{}#{}", first_text(cells), builds.get())
    };
    let painted = keep_rows(Vec::new(), &[row(&a, true), row(&b, true)], build);
    assert_eq!(
        painted.iter().map(|p| p.ops.as_str()).collect::<Vec<_>>(),
        ["aa#1", "bb#2"]
    );

    // `a` scrolled up out of view, `b` moved to row 0, `c` is new: only `c` is built.
    let painted = keep_rows(painted, &[row(&b, false), row(&c, false)], build);
    assert_eq!(
        painted.iter().map(|p| p.ops.as_str()).collect::<Vec<_>>(),
        ["bb#2", "cc#3"]
    );

    // A dirty row is rebuilt even when it is the same allocation.
    let painted = keep_rows(painted, &[row(&b, true), row(&c, false)], build);
    assert_eq!(
        painted.iter().map(|p| p.ops.as_str()).collect::<Vec<_>>(),
        ["bb#4", "cc#3"]
    );

    // An equal row in a new allocation is new.
    let c2: Arc<[Cell]> = line("cc").into();
    let painted = keep_rows(painted, &[row(&b, false), row(&c2, false)], build);
    assert_eq!(
        painted.iter().map(|p| p.ops.as_str()).collect::<Vec<_>>(),
        ["bb#4", "cc#5"]
    );
}

#[test]
fn keep_rows_hands_one_drawing_to_one_row() {
    let a: Arc<[Cell]> = line("aa").into();
    let builds = Counter::new(0);
    let build = |_: &[Cell]| {
        builds.set(builds.get() + 1);
        builds.get()
    };
    let painted = keep_rows(Vec::new(), &[row(&a, false)], build);
    let painted = keep_rows(painted, &[row(&a, false), row(&a, false)], build);
    assert_eq!(painted.iter().map(|p| p.ops).collect::<Vec<_>>(), [1, 2]);
}

fn cursor(position: Option<(u16, u16)>, visible: bool, shape: CursorShape) -> Cursor {
    Cursor {
        position,
        visible,
        shape,
        blinking: true,
        color: FG,
    }
}

fn rows(lines: Vec<Vec<Cell>>) -> Vec<Row> {
    lines
        .into_iter()
        .map(|cells| Row {
            id: None,
            dirty: true,
            cells: cells.into(),
        })
        .collect()
}

#[test]
fn cursor_box_follows_shape_focus_and_visibility() {
    let grid = rows(vec![line("ab"), line("cd")]);
    let at = |style| {
        Some(CursorBox {
            x: 1,
            y: 1,
            cells: 1,
            style,
        })
    };
    let pos = Some((1, 1));
    assert_eq!(
        cursor_box(&cursor(pos, true, CursorShape::Block), &grid, true),
        at(CursorStyle::Block)
    );
    assert_eq!(
        cursor_box(&cursor(pos, true, CursorShape::Bar), &grid, true),
        at(CursorStyle::Bar)
    );
    assert_eq!(
        cursor_box(&cursor(pos, true, CursorShape::Underline), &grid, true),
        at(CursorStyle::Underline)
    );
    assert_eq!(
        cursor_box(&cursor(pos, true, CursorShape::BlockHollow), &grid, true),
        at(CursorStyle::Hollow)
    );
    for shape in [
        CursorShape::Block,
        CursorShape::Bar,
        CursorShape::Underline,
        CursorShape::BlockHollow,
    ] {
        assert_eq!(
            cursor_box(&cursor(pos, true, shape), &grid, false),
            at(CursorStyle::Hollow),
            "{shape:?}"
        );
    }
    assert_eq!(cursor_box(&cursor(pos, false, CursorShape::Block), &grid, true), None);
    assert_eq!(cursor_box(&cursor(None, true, CursorShape::Block), &grid, true), None);
}

#[test]
fn cursor_box_spans_a_wide_character() {
    let mut cells: Vec<Cell> = wide("中").into();
    cells.push(cell("a"));
    let grid = rows(vec![cells]);
    let block = |x| cursor_box(&cursor(Some((x, 0)), true, CursorShape::Block), &grid, true);
    assert_eq!(
        block(0),
        Some(CursorBox {
            x: 0,
            y: 0,
            cells: 2,
            style: CursorStyle::Block
        })
    );
    assert_eq!(
        block(2),
        Some(CursorBox {
            x: 2,
            y: 0,
            cells: 1,
            style: CursorStyle::Block
        })
    );
    // Past the row's cells (a frame narrower than the cursor): one cell.
    assert_eq!(
        block(9),
        Some(CursorBox {
            x: 9,
            y: 0,
            cells: 1,
            style: CursorStyle::Block
        })
    );
    let below = cursor_box(&cursor(Some((0, 3)), true, CursorShape::Block), &grid, true);
    assert_eq!(
        below,
        Some(CursorBox {
            x: 0,
            y: 3,
            cells: 1,
            style: CursorStyle::Block
        })
    );
}

fn sb(total: u64, offset: u64, len: u64) -> Scrollback {
    Scrollback { total, offset, len }
}

#[test]
fn the_scroll_thumb_shows_only_while_scrolled_back() {
    // At the bottom (the live screen), with nothing to scroll, an empty viewport or no track: nothing.
    assert_eq!(scroll_thumb(sb(100, 76, 24), 240.0, 10.0), None);
    assert_eq!(scroll_thumb(sb(24, 0, 24), 240.0, 10.0), None);
    assert_eq!(scroll_thumb(sb(10, 0, 24), 240.0, 10.0), None);
    assert_eq!(scroll_thumb(sb(100, 0, 0), 240.0, 10.0), None);
    assert_eq!(scroll_thumb(sb(100, 0, 24), 0.0, 10.0), None);
    assert_eq!(scroll_thumb(sb(100, 0, 24), -1.0, 10.0), None);
    assert_eq!(scroll_thumb(sb(100, u64::MAX, 24), 240.0, 10.0), None);
}

#[test]
fn the_scroll_thumb_is_proportional_and_travels_with_the_offset() {
    // 25 of 100 rows in a 200 px track: 50 px long, travelling 150 px over 75 rows.
    assert_eq!(scroll_thumb(sb(100, 0, 25), 200.0, 10.0), Some((0.0, 50.0)));
    assert_eq!(scroll_thumb(sb(100, 30, 25), 200.0, 10.0), Some((60.0, 50.0)));
    assert_eq!(scroll_thumb(sb(100, 74, 25), 200.0, 10.0), Some((148.0, 50.0)));
}

#[test]
fn the_scroll_thumb_keeps_its_minimum_length_within_the_track() {
    // 10 of 10 000 rows would be 0.2 px: the minimum holds, and the travel shrinks to fit it.
    assert_eq!(scroll_thumb(sb(10_000, 0, 10), 200.0, 20.0), Some((0.0, 20.0)));
    let (top, len) = scroll_thumb(sb(10_000, 4_995, 10), 200.0, 20.0).expect("thumb");
    assert_eq!(len, 20.0);
    assert!((top - 90.0).abs() < 0.01, "{top}");
    // A minimum longer than the track fills the track.
    assert_eq!(scroll_thumb(sb(100, 10, 25), 40.0, 60.0), Some((0.0, 40.0)));
}
