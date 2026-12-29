//! Frames from the render state: colours, wide cells, cursor, dirty bits and row ids (M1.T2).

use std::sync::Arc;
use std::time::Instant;
use zookeepr_vt::render::{Attrs, CursorShape, Dirty, Frame, RenderState, Row, RowId, Underline};
use zookeepr_vt::{CellWidth, Colors, Hooks, Rgb, Terminal};

fn term(cols: u16, rows: u16) -> Terminal {
    Terminal::new(cols, rows, Hooks::new()).unwrap()
}

fn render(rs: &mut RenderState, t: &mut Terminal) -> Frame {
    rs.render(t, Instant::now()).unwrap()
}

/// A row's text, blank cells as spaces, trailing blanks trimmed.
fn text(row: &Row) -> String {
    let s: String = row
        .cells
        .iter()
        .map(|c| if c.text.is_empty() { " " } else { c.text.as_str() })
        .collect();
    s.trim_end().to_owned()
}

fn ids(f: &Frame) -> Vec<Option<RowId>> {
    f.rows.iter().map(|r| r.id).collect()
}

fn same_cells(a: &Row, b: &Row) -> bool {
    Arc::ptr_eq(&a.cells, &b.cells)
}

#[test]
fn frame_has_one_cell_per_column_and_row() {
    let mut t = term(17, 5);
    let mut rs = RenderState::new().unwrap();
    let f = render(&mut rs, &mut t);
    assert_eq!((f.cols, f.rows.len()), (17, 5));
    assert!(f.rows.iter().all(|r| r.cells.len() == 17));
    assert_eq!(f.dirty, Dirty::Full);
    assert!(f.rows.iter().all(|r| r.dirty && r.id.is_some()));
    assert!(!f.held);
}

#[test]
fn sgr_colours_resolve_through_the_palette() {
    let mut t = term(80, 24);
    let mut rs = RenderState::new().unwrap();
    t.write(b"\x1b[31mR\x1b[38;2;1;2;3;48;5;208mX\x1b[0mD\x1b[44mB");
    let f = render(&mut rs, &mut t);
    let ansi = Colors::ZOOKEEPR_OLED.ansi;
    let row = &f.rows[0].cells;

    assert_eq!((row[0].text.as_str(), row[0].fg, row[0].bg), ("R", ansi[1], None));
    assert_eq!(row[1].fg, Rgb { r: 1, g: 2, b: 3 });
    assert_eq!(row[1].bg, Some(Rgb { r: 255, g: 135, b: 0 }));
    // Reset: the default foreground and no background of its own.
    assert_eq!((row[2].fg, row[2].bg), (Colors::ZOOKEEPR_OLED.foreground, None));
    assert_eq!(row[3].bg, Some(ansi[4]));
    // An untouched cell is blank in the default colours.
    assert_eq!(
        (row[4].text.as_str(), row[4].bg, row[4].attrs),
        ("", None, Attrs::default())
    );

    assert_eq!(f.colors.foreground, Colors::ZOOKEEPR_OLED.foreground);
    assert_eq!(f.colors.background, Colors::ZOOKEEPR_OLED.background);
    assert_eq!(f.colors.palette[1], ansi[1]);
    assert_eq!(f.colors.palette[208], Rgb { r: 255, g: 135, b: 0 });
    assert_eq!(f.colors.palette[255], Rgb { r: 238, g: 238, b: 238 });
}

#[test]
fn attributes_underlines_and_reverse_video() {
    let mut t = term(80, 24);
    let mut rs = RenderState::new().unwrap();
    t.write(b"\x1b[1;3;9;53mA\x1b[0m\x1b[4:3;58;2;9;8;7mB\x1b[0m\x1b[4mC\x1b[0m\x1b[2;5mD\x1b[0m");
    t.write(b"\x1b[7mE\x1b[0m\x1b[41;7mF\x1b[0m\x1b[8mG\x1b[0m\x1b[4;58;5;2mH");
    let f = render(&mut rs, &mut t);
    let c = &f.rows[0].cells;
    let ansi = Colors::ZOOKEEPR_OLED.ansi;

    assert!(c[0].attrs.contains(Attrs::BOLD) && c[0].attrs.contains(Attrs::ITALIC));
    assert!(c[0].attrs.contains(Attrs::STRIKETHROUGH) && c[0].attrs.contains(Attrs::OVERLINE));
    assert_eq!((c[0].underline, c[0].underline_color), (Underline::None, None));

    assert_eq!(c[1].underline, Underline::Curly);
    assert_eq!(c[1].underline_color, Some(Rgb { r: 9, g: 8, b: 7 }));
    assert_eq!((c[2].underline, c[2].underline_color), (Underline::Single, None));
    assert!(c[3].attrs.contains(Attrs::FAINT) && c[3].attrs.contains(Attrs::BLINK));

    // Reverse video is applied: the default colours swap, and a set background becomes the text colour.
    assert_eq!((c[4].fg, c[4].bg), (f.colors.background, Some(f.colors.foreground)));
    assert!(c[4].attrs.contains(Attrs::INVERSE));
    assert_eq!((c[5].fg, c[5].bg), (ansi[1], Some(f.colors.foreground)));

    // Hidden text keeps its cell but has no glyph.
    assert_eq!(c[6].text, "");
    assert!(c[6].attrs.contains(Attrs::INVISIBLE));
    // A palette underline colour resolves through the palette.
    assert_eq!(c[7].underline_color, Some(ansi[2]));
}

#[test]
fn wide_characters_take_a_head_and_a_tail_cell() {
    let mut t = term(10, 3);
    let mut rs = RenderState::new().unwrap();
    t.write("界!".as_bytes());
    let f = render(&mut rs, &mut t);
    let c = &f.rows[0].cells;
    assert_eq!((c[0].text.as_str(), c[0].width), ("界", CellWidth::Wide));
    assert_eq!((c[1].text.as_str(), c[1].width), ("", CellWidth::SpacerTail));
    assert_eq!((c[2].text.as_str(), c[2].width), ("!", CellWidth::Narrow));
    assert_eq!(c[3].width, CellWidth::Narrow);
}

#[test]
fn a_wide_character_that_does_not_fit_leaves_a_spacer_head() {
    let mut t = term(4, 3);
    let mut rs = RenderState::new().unwrap();
    t.write("abc界".as_bytes());
    let f = render(&mut rs, &mut t);
    assert_eq!(f.rows[0].cells[3].width, CellWidth::SpacerHead);
    assert_eq!(f.rows[0].cells[3].text, "");
    assert_eq!(
        (f.rows[1].cells[0].text.as_str(), f.rows[1].cells[0].width),
        ("界", CellWidth::Wide)
    );
}

#[test]
fn grapheme_clusters_share_one_cell() {
    let mut t = term(10, 3);
    let mut rs = RenderState::new().unwrap();
    // e + combining acute, a long ZWJ family (more codepoints than the inline buffer), then a plain letter.
    t.write("e\u{301}\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}z".as_bytes());
    let f = render(&mut rs, &mut t);
    let c = &f.rows[0].cells;
    assert_eq!(c[0].text, "e\u{301}");
    assert_eq!(
        c[1].text,
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}"
    );
    assert_eq!(c[1].width, CellWidth::Wide);
    assert_eq!(c[3].text, "z");
}

#[test]
fn cursor_position_follows_writes_and_moves() {
    let mut t = term(20, 10);
    let mut rs = RenderState::new().unwrap();
    assert_eq!(render(&mut rs, &mut t).cursor.position, Some((0, 0)));

    t.write(b"ab");
    assert_eq!(render(&mut rs, &mut t).cursor.position, Some((2, 0)));
    t.write(b"\r\n");
    assert_eq!(render(&mut rs, &mut t).cursor.position, Some((0, 1)));
    t.write(b"\x1b[5;10H");
    let f = render(&mut rs, &mut t);
    assert_eq!(f.cursor.position, Some((9, 4)));
    assert_eq!(f.cursor.shown(), Some((9, 4)));
    assert_eq!(f.cursor.color, Colors::ZOOKEEPR_OLED.cursor);
}

#[test]
fn cursor_visibility_shape_and_blink() {
    let mut t = term(20, 10);
    let mut rs = RenderState::new().unwrap();
    let shape = |rs: &mut RenderState, t: &mut Terminal, seq: &[u8]| {
        t.write(seq);
        let c = render(rs, t).cursor;
        (c.shape, c.blinking)
    };
    assert_eq!(shape(&mut rs, &mut t, b"\x1b[2 q"), (CursorShape::Block, false));
    assert_eq!(shape(&mut rs, &mut t, b"\x1b[1 q"), (CursorShape::Block, true));
    assert_eq!(shape(&mut rs, &mut t, b"\x1b[4 q"), (CursorShape::Underline, false));
    assert_eq!(shape(&mut rs, &mut t, b"\x1b[6 q"), (CursorShape::Bar, false));
    assert_eq!(shape(&mut rs, &mut t, b"\x1b[5 q"), (CursorShape::Bar, true));

    t.write(b"\x1b[?25l");
    let f = render(&mut rs, &mut t);
    assert!(!f.cursor.visible);
    assert_eq!((f.cursor.position, f.cursor.shown()), (Some((0, 0)), None));
    t.write(b"\x1b[?25h");
    assert!(render(&mut rs, &mut t).cursor.visible);
}

#[test]
fn cursor_on_a_wide_tail_points_at_the_head() {
    let mut t = term(10, 3);
    let mut rs = RenderState::new().unwrap();
    t.write("x界".as_bytes());
    t.write(b"\x1b[1;3H");
    assert_eq!(t.cursor().unwrap(), (2, 0));
    let f = render(&mut rs, &mut t);
    assert_eq!(f.rows[0].cells[2].width, CellWidth::SpacerTail);
    assert_eq!(f.cursor.position, Some((1, 0)));
}

#[test]
fn cursor_colour_follows_osc_12() {
    let mut t = term(10, 3);
    let mut rs = RenderState::new().unwrap();
    t.write(b"\x1b]12;#102030\x1b\\");
    assert_eq!(render(&mut rs, &mut t).cursor.color, Rgb::hex(0x102030));
    t.write(b"\x1b]112\x1b\\");
    // Resetting returns to the configured cursor colour (set by `Terminal::new`).
    assert_eq!(render(&mut rs, &mut t).cursor.color, Colors::ZOOKEEPR_OLED.cursor);
}

#[test]
fn an_unchanged_screen_is_a_clean_frame_that_reuses_every_row() {
    let mut t = term(20, 6);
    let mut rs = RenderState::new().unwrap();
    t.write(b"hello");
    let first = render(&mut rs, &mut t);
    let second = render(&mut rs, &mut t);
    assert_eq!(second.dirty, Dirty::Clean);
    assert!(second.rows.iter().all(|r| !r.dirty));
    assert_eq!(ids(&first), ids(&second));
    assert!(first.rows.iter().zip(&second.rows).all(|(a, b)| same_cells(a, b)));
    assert_eq!(text(&second.rows[0]), "hello");
}

#[test]
fn only_the_row_that_was_written_is_dirty() {
    let mut t = term(20, 6);
    let mut rs = RenderState::new().unwrap();
    let first = render(&mut rs, &mut t);
    t.write(b"\x1b[4;1Hmid");
    let second = render(&mut rs, &mut t);
    assert_eq!(second.dirty, Dirty::Partial);
    let dirty: Vec<bool> = second.rows.iter().map(|r| r.dirty).collect();
    assert_eq!(dirty, [false, false, false, true, false, false]);
    for (i, (a, b)) in first.rows.iter().zip(&second.rows).enumerate() {
        assert_eq!(same_cells(a, b), i != 3, "row {i}");
        assert_eq!(a.id, b.id, "row {i}");
    }
    assert_eq!(text(&second.rows[3]), "mid");

    // Rewriting the same text is not a change the consumer has to repaint.
    t.write(b"\x1b[4;1Hmid");
    let third = render(&mut rs, &mut t);
    assert!(third.rows.iter().all(|r| !r.dirty));
    assert!(same_cells(&second.rows[3], &third.rows[3]));
}

#[test]
fn a_cursor_only_move_is_not_clean() {
    let mut t = term(20, 6);
    let mut rs = RenderState::new().unwrap();
    t.write(b"ab");
    let _ = render(&mut rs, &mut t);
    t.write(b"\x1b[3;5H");
    let f = render(&mut rs, &mut t);
    assert_eq!(f.cursor.position, Some((4, 2)));
    assert_eq!(f.dirty, Dirty::Partial);
    assert!(f.rows.iter().all(|r| !r.dirty));
}

#[test]
fn row_ids_follow_their_lines_when_the_screen_scrolls() {
    let mut t = term(10, 4);
    let mut rs = RenderState::new().unwrap();
    t.write(b"L0\r\nL1\r\nL2\r\nL3");
    let before = render(&mut rs, &mut t);
    let ids_before = ids(&before);
    assert!(ids_before.iter().all(Option::is_some));
    assert_eq!(
        ids_before.iter().collect::<std::collections::HashSet<_>>().len(),
        4,
        "ids are unique within a frame"
    );

    t.write(b"\r\nL4");
    let after = render(&mut rs, &mut t);
    let texts: Vec<String> = after.rows.iter().map(text).collect();
    assert_eq!(texts, ["L1", "L2", "L3", "L4"]);
    // Every surviving line keeps its id, one row higher, and does not need repainting; only the new line does.
    assert_eq!(ids(&after)[..3], ids_before[1..]);
    assert!(!ids_before.contains(&after.rows[3].id));
    let dirty: Vec<bool> = after.rows.iter().map(|r| r.dirty).collect();
    assert_eq!(dirty, [false, false, false, true]);
    for i in 0..3 {
        assert!(same_cells(&before.rows[i + 1], &after.rows[i]), "row {i}");
    }
}

#[test]
fn row_ids_survive_many_scrolls() {
    let mut t = term(10, 3);
    let mut rs = RenderState::new().unwrap();
    t.write(b"a\r\nb\r\nc");
    let mut prev = render(&mut rs, &mut t);
    for n in 0..40 {
        t.write(format!("\r\nrow{n}").as_bytes());
        let f = render(&mut rs, &mut t);
        assert_eq!(ids(&f)[..2], ids(&prev)[1..], "scroll {n}");
        assert_eq!(text(&f.rows[2]), format!("row{n}"));
        assert!(f.rows[2].dirty && !f.rows[0].dirty && !f.rows[1].dirty);
        prev = f;
    }
}

#[test]
fn resize_is_a_full_frame_with_the_new_size() {
    let mut t = term(20, 6);
    let mut rs = RenderState::new().unwrap();
    t.write(b"keep");
    let _ = render(&mut rs, &mut t);
    t.resize(30, 8, 8, 16).unwrap();
    let f = render(&mut rs, &mut t);
    assert_eq!((f.cols, f.rows.len(), f.dirty), (30, 8, Dirty::Full));
    assert!(f.rows.iter().all(|r| r.dirty && r.cells.len() == 30));
    assert_eq!(text(&f.rows[0]), "keep");
}

#[test]
fn new_colours_repaint_everything_and_resolve_again() {
    let mut t = term(20, 3);
    let mut rs = RenderState::new().unwrap();
    t.write(b"\x1b[31mr\x1b[0m.");
    let before = render(&mut rs, &mut t);
    assert_eq!(before.rows[0].cells[0].fg, Colors::ZOOKEEPR_OLED.ansi[1]);

    let mut colors = Colors::ZOOKEEPR_OLED;
    colors.ansi[1] = Rgb::hex(0x010203);
    colors.foreground = Rgb::hex(0x0a0b0c);
    t.set_colors(&colors).unwrap();
    let after = render(&mut rs, &mut t);
    assert_eq!(after.dirty, Dirty::Full);
    assert_eq!(after.rows[0].cells[0].fg, Rgb::hex(0x010203));
    assert_eq!(after.rows[0].cells[1].fg, Rgb::hex(0x0a0b0c));
    assert_eq!(after.colors.palette[1], Rgb::hex(0x010203));
    assert_eq!(after.colors.foreground, Rgb::hex(0x0a0b0c));
    assert!(after.rows.iter().all(|r| r.dirty));

    // The palette allocation is shared while it does not change.
    let again = render(&mut rs, &mut t);
    assert_eq!(again.dirty, Dirty::Clean);
    assert!(Arc::ptr_eq(&after.colors.palette, &again.colors.palette));
}

#[test]
fn invalidate_forces_one_full_frame() {
    let mut t = term(20, 3);
    let mut rs = RenderState::new().unwrap();
    let _ = render(&mut rs, &mut t);
    assert_eq!(render(&mut rs, &mut t).dirty, Dirty::Clean);
    rs.invalidate();
    let f = render(&mut rs, &mut t);
    assert_eq!(f.dirty, Dirty::Full);
    assert!(f.rows.iter().all(|r| r.dirty));
    assert_eq!(render(&mut rs, &mut t).dirty, Dirty::Clean);
}

#[test]
fn the_terminal_is_only_read_by_update() {
    let mut t = term(20, 3);
    let mut rs = RenderState::new().unwrap();
    let _ = render(&mut rs, &mut t);
    t.write(b"one");
    let update = rs.update(&mut t, Instant::now()).unwrap();
    // The screen moves on after the capture (the caller released its lock); the frame is the captured one.
    t.write(b"\x1b[2;1Htwo");
    let f = rs.frame(update).unwrap();
    assert_eq!((text(&f.rows[0]), text(&f.rows[1])), ("one".to_owned(), String::new()));
    let next = render(&mut rs, &mut t);
    assert_eq!(text(&next.rows[1]), "two");
    assert!(next.rows[1].dirty && !next.rows[0].dirty);
}

#[test]
fn two_updates_before_one_frame_lose_no_change() {
    let mut t = term(20, 4);
    let mut rs = RenderState::new().unwrap();
    let _ = render(&mut rs, &mut t);
    let now = Instant::now();
    t.write(b"first");
    let _ = rs.update(&mut t, now).unwrap();
    t.write(b"\x1b[3;1Hsecond");
    let update = rs.update(&mut t, now).unwrap();
    let f = rs.frame(update).unwrap();
    assert_eq!(
        (text(&f.rows[0]), text(&f.rows[2])),
        ("first".to_owned(), "second".to_owned())
    );
    assert!(f.rows[0].dirty && f.rows[2].dirty && !f.rows[1].dirty && !f.rows[3].dirty);
    assert_eq!(render(&mut rs, &mut t).dirty, Dirty::Clean);
}

#[test]
fn alternate_screen_switch_replaces_the_rows() {
    let mut t = term(10, 3);
    let mut rs = RenderState::new().unwrap();
    t.write(b"main");
    let main = render(&mut rs, &mut t);
    t.write(b"\x1b[?1049h\x1b[Halt");
    let alt = render(&mut rs, &mut t);
    assert_eq!(text(&alt.rows[0]), "alt");
    assert!(alt.rows[0].dirty);
    t.write(b"\x1b[?1049l");
    let back = render(&mut rs, &mut t);
    assert_eq!(text(&back.rows[0]), "main");
    assert_eq!(back.rows[0].cells, main.rows[0].cells);
}

/// AC-TERM-31: the row under the viewport is read as a frame would show it, and the frames after it miss nothing.
#[test]
fn the_row_below_the_viewport_leaves_the_frames_as_they_were() {
    use zookeepr_vt::text::Scroll;
    let mut t = term(12, 4);
    let mut rs = RenderState::new().unwrap();
    assert!(rs.row_below(&mut t, None).unwrap().is_none(), "before a frame");
    for line in 0..10 {
        t.write(format!("\x1b[3{}mline {line}\r\n", line % 7).as_bytes());
    }
    render(&mut rs, &mut t);
    assert!(
        rs.row_below(&mut t, None).unwrap().is_none(),
        "nothing is below the output"
    );
    t.scroll_viewport(Scroll::Row(2)).unwrap();
    let frame = render(&mut rs, &mut t);
    let below = rs.row_below(&mut t, None).unwrap().expect("a row");
    assert_eq!(
        (text(&frame.rows[3]).as_str(), text(&below).as_str()),
        ("line 5", "line 6")
    );
    assert_eq!(below.cells[0].fg, Colors::ZOOKEEPR_OLED.ansi[6]);
    assert_eq!(t.scrollbar().unwrap().offset, 2);
    let again = rs.row_below(&mut t, Some(&below)).unwrap().expect("a row");
    assert!(same_cells(&below, &again) && !again.dirty);
    // Nothing happened, and then a row in sight changes.
    assert_eq!(render(&mut rs, &mut t).dirty, Dirty::Clean);
    t.scroll_viewport(Scroll::Row(6)).unwrap();
    render(&mut rs, &mut t);
    rs.row_below(&mut t, None).unwrap().expect("a row");
    t.write(b"\x1b[1;1Hnew");
    let frame = render(&mut rs, &mut t);
    let changed: Vec<&str> = (frame.rows.iter().filter(|row| row.dirty))
        .map(|row| row.cells[0].text.as_str())
        .collect();
    assert_eq!(changed, ["n"], "line 7 is the first of the screen");
    // A row that is new there is another one.
    t.write(b"\x1b[4;1Hend");
    render(&mut rs, &mut t);
    let after = rs.row_below(&mut t, Some(&below)).unwrap().expect("a row");
    assert_eq!(text(&after), "end");
}
