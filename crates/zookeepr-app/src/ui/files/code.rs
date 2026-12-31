//! Paints the lines of code of a [`CodeView`] that are in sight, with their numbers. Shaped anew each frame, which GPUI
//! answers from the last one for every line that stayed.

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, BorderStyle, Bounds, Font, Hsla, Pixels, Point, ShapedLine, SharedString, TextAlign, TextRun, Window, fill,
    outline, point, px, size,
};
use zookeepr_proto::files::LineKind;

use super::{ansi, look};
use crate::ui::fonts::{mono_text_font, ui_font};
use crate::ui::guard::masked;
use crate::ui::markdown::Places;
use crate::ui::theme;
use crate::vm::drawn::{BYTES_MAX, Drawn};
use crate::vm::files::code::Dress;
use crate::vm::files::doc::{Doc, Found, Row, Side};
use crate::vm::files::view::CodeView;
use crate::vm::metrics::CellMetrics;

/// Behind the last line of a file that ends without a line ending.
const NO_NEWLINE: &str = "no line ending";

/// The lengths of a column of code, in logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measure {
    pub font: f32,
    /// A character and a line.
    pub advance: f32,
    pub line: f32,
    /// The numbers with their padding.
    numbers: f32,
    /// Where the code begins.
    pub code: f32,
    /// The width of a column: the whole view, or half of it.
    pub column: f32,
    pub split: bool,
}

impl Measure {
    /// How wide the numbers are.
    pub fn numbers(&self) -> f32 {
        self.numbers
    }

    /// For a view `width` px wide of `digits` figures; `signs` when it compares.
    pub fn new(cell: &CellMetrics, width: f32, digits: usize, split: bool, signs: bool) -> Measure {
        let advance = cell.cell_width();
        let leading = (look::LEADING * cell.size_px / crate::vm::metrics::TERMINAL_FONT_PX * cell.scale).round();
        let numbers = digits as f32 * advance + 2.0 * look::NUMBER_PADDING;
        let sign = if signs { advance } else { 0.0 };
        Measure {
            font: cell.size_px,
            advance,
            line: (cell.height as f32 + leading) / cell.scale,
            numbers,
            code: numbers + sign + look::CODE_PADDING,
            column: if split { (width / 2.0).floor() } else { width },
            split,
        }
    }

    /// The width of all columns.
    pub fn whole(&self) -> f32 {
        if self.split { 2.0 * self.column } else { self.column }
    }

    /// Where the column of `side` begins.
    fn left(&self, side: Side) -> f32 {
        if self.split && side == Side::New {
            self.column
        } else {
            0.0
        }
    }

    /// The columns of code in sight.
    pub fn room(&self) -> f32 {
        ((self.column - self.code) / self.advance).max(1.0)
    }

    /// The side at `x`.
    pub fn side(&self, x: f32) -> Side {
        if self.split && x < self.column {
            Side::Old
        } else {
            Side::New
        }
    }
}

/// One line of code to paint.
pub struct Piece {
    /// From the view's top.
    pub y: f32,
    pub side: Side,
    pub doc: Arc<Doc>,
    pub dress: Option<Arc<Dress>>,
    pub line: u32,
    /// The bytes that are selected.
    pub selected: Option<Range<usize>>,
    /// The bytes that read as what the find line looks for, and the ones he went to.
    pub found: Vec<Range<usize>>,
    pub gone: Option<Range<usize>>,
    /// Of the change the user went to.
    pub current: bool,
    /// A comment is being written on it.
    pub marked: bool,
}

/// The lines of `view` in sight; `marked` says which of a side of a row are being commented on.
pub fn pieces(view: &CodeView, marked: impl Fn(usize, usize, Side) -> bool) -> Vec<Piece> {
    let (selected, current) = (view.selected(), view.current());
    let mut pieces = Vec::new();
    for seen in view.seen() {
        let block = &view.blocks[seen.block];
        let Some(doc) = &block.doc else { continue };
        for row in seen.rows {
            let y = seen.y + block.top(row, view.metrics());
            let mut push = |line: u32, side: Side| {
                let (hits, gone) = view.hits(seen.block, line);
                let bytes = |hit: &Found| hit.from as usize..hit.to as usize;
                pieces.push(Piece {
                    // One of megabytes may be found at every byte, and only its beginning is drawn.
                    found: hits
                        .iter()
                        .take_while(|hit| (hit.from as usize) < BYTES_MAX)
                        .map(bytes)
                        .collect(),
                    gone: gone.map(|hit| bytes(&hits[hit])),
                    y,
                    side,
                    doc: Arc::clone(doc),
                    dress: block.dress.clone(),
                    line,
                    selected: selected.and_then(|selected| view.covers(&selected, seen.block, row, side)),
                    current: current
                        .as_ref()
                        .is_some_and(|(at, rows)| *at == seen.block && rows.contains(&row)),
                    marked: marked(seen.block, row, side),
                });
            };
            match block.rows[row] {
                Row::Line(line) => push(line, Side::New),
                Row::Both(old, new) => {
                    old.into_iter().for_each(|line| push(line, Side::Old));
                    new.into_iter().for_each(|line| push(line, Side::New));
                }
                Row::Gap(_) | Row::Note(_) | Row::Remark(_) | Row::Pictures => {}
            }
        }
    }
    pieces
}

fn run(len: usize, font: &Font, color: impl Into<Hsla>) -> TextRun {
    TextRun {
        len,
        font: font.clone(),
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn shape(text: String, runs: &[TextRun], size: f32, window: &Window) -> ShapedLine {
    window
        .text_system()
        .shape_line(SharedString::from(text), px(size), runs, None)
}

fn shape_plain(text: impl Into<String>, color: impl Into<Hsla>, m: &Measure, window: &Window) -> ShapedLine {
    let text = text.into();
    let runs = [run(text.len(), &mono_text_font(false), color)];
    shape(text, &runs, m.font, window)
}

/// The runs of `drawn` in the colours of `piece`.
fn runs(piece: &Piece, drawn: &Drawn) -> Vec<TextRun> {
    let styles = piece.dress.as_deref().map_or(&[][..], |dress| dress.styles(piece.line));
    if !styles.is_empty() {
        return ansi::runs(styles, drawn);
    }
    let font = mono_text_font(false);
    let mut runs = Vec::new();
    let mut at = 0;
    let inks = piece.dress.as_deref().map_or(&[][..], |dress| dress.inks(piece.line));
    for (range, ink) in inks {
        let (from, to) = (drawn.place(range.start as usize), drawn.place(range.end as usize));
        // No more of it is drawn.
        if from >= drawn.text.len() {
            break;
        }
        if from < at || to <= from {
            continue;
        }
        if from > at {
            runs.push(run(from - at, &font, theme::FG));
        }
        runs.push(run(to - from, &font, look::ink(*ink)));
        at = to;
    }
    if at < drawn.text.len() {
        runs.push(run(drawn.text.len() - at, &font, theme::FG));
    }
    runs
}

/// The byte of line `line` of `doc` at `x` px into its code.
pub fn byte_at(doc: &Doc, line: u32, x: f32, m: &Measure, window: &Window) -> usize {
    let drawn = Drawn::of(doc.text(line));
    let shaped = shape_plain(drawn.text.clone(), theme::FG, m, window);
    drawn.byte(shaped.closest_index_for_x(px(x)))
}

/// What stands behind a line, for what covers a part of it.
pub fn behind(line: &crate::vm::files::doc::Line) -> theme::Color {
    match (line.kind, line.moved) {
        (LineKind::Same, _) => theme::BG,
        (_, true) => look::MOVED,
        (LineKind::Added, false) => look::ADDED,
        (LineKind::Removed, false) => look::REMOVED,
    }
}

/// Paints `pieces` in `bounds`, the code scrolled `left` columns to the right.
pub fn paint(pieces: &[Piece], bounds: Bounds<Pixels>, left: f32, m: &Measure, window: &mut Window, cx: &mut App) {
    let height = px(m.line);
    for piece in pieces {
        let line = &piece.doc.lines[piece.line as usize];
        let origin = bounds.origin + point(px(m.left(piece.side)), px(piece.y));
        let whole = Bounds::new(origin, size(px(m.column), height));
        let (back, word, number, sign) = match (line.kind, line.moved) {
            (LineKind::Same, _) => (None, theme::BG, theme::FAINT, ""),
            (LineKind::Added, false) => (Some(look::ADDED), look::ADDED_WORD, look::PLUS, "+"),
            (LineKind::Removed, false) => (Some(look::REMOVED), look::REMOVED_WORD, look::MINUS, "−"),
            (LineKind::Added, true) => (Some(look::MOVED), look::MOVED, look::MOVED_NUMBER, "+"),
            (LineKind::Removed, true) => (Some(look::MOVED), look::MOVED, look::MOVED_NUMBER, "−"),
        };
        if let Some(back) = back {
            window.paint_quad(fill(whole, back));
        }
        if piece.marked {
            let numbers = Bounds::new(origin, size(px(m.code - look::CODE_PADDING), height));
            window.paint_quad(fill(numbers, theme::LINE_STRONG));
        }
        let figure = match piece.side {
            Side::Old => line.old,
            Side::New if line.new > 0 => line.new,
            Side::New => line.old,
        };
        let number = if piece.current || piece.marked {
            theme::FG_STRONG
        } else {
            number
        };
        let figure = shape_plain(figure.to_string(), number, m, window);
        let end = origin.x + px(m.numbers - look::NUMBER_PADDING);
        draw(&figure, point(end - figure.width, origin.y), height, window, cx);
        if !sign.is_empty() {
            let sign = shape_plain(sign, number, m, window);
            draw(&sign, point(origin.x + px(m.numbers), origin.y), height, window, cx);
        }

        let drawn = Drawn::of(piece.doc.text(piece.line));
        let runs = runs(piece, &drawn);
        let code = shape(drawn.text.clone(), &runs, m.font, window);
        let start = point(origin.x + px(m.code - left * m.advance), origin.y);
        let mask = Bounds::from_corners(point(origin.x + px(m.code), origin.y), whole.bottom_right());
        masked(mask, window, |window| {
            if runs.iter().any(|run| run.background_color.is_some())
                && let Err(err) = code.paint_background(start, height, TextAlign::Left, None, window, cx)
            {
                tracing::debug!("a line's background was not painted: {err:#}");
            }
            let places = Places::of(&code);
            let x = |byte: usize| start.x + px(places.x(drawn.place(byte)));
            let stretch = |range: Range<usize>| {
                Bounds::from_corners(point(x(range.start), origin.y), point(x(range.end), origin.y + height))
            };
            for words in piece.dress.iter().flat_map(|dress| dress.words(piece.line)) {
                window.paint_quad(fill(stretch(words.start as usize..words.end as usize), word));
            }
            let first = piece.found.partition_point(|found| x(found.end) <= mask.left());
            let found = piece.found[first..].iter();
            for found in found.take_while(|found| x(found.start) < mask.right()) {
                #[cfg(feature = "ui-test")]
                crate::ui::guard::work::add(1);
                window.paint_quad(fill(stretch(found.clone()), theme::INPUT_SELECTION));
            }
            if let Some(selected) = piece.selected.clone() {
                let mut quad = stretch(selected.clone());
                // An empty line in the middle of a selection shows that it is in it.
                if selected.is_empty() && code.text.is_empty() {
                    quad.size.width = px(m.advance);
                }
                window.paint_quad(fill(quad, theme::INPUT_SELECTION));
            }
            draw(&code, start, height, window, cx);
            if let Some(gone) = piece.gone.clone() {
                window.paint_quad(outline(stretch(gone), theme::FG_STRONG, BorderStyle::Solid));
            }
            if line.no_newline && line.kind != LineKind::Same {
                let runs = [run(NO_NEWLINE.len(), &ui_font(400), theme::MUTED)];
                let told = shape(NO_NEWLINE.to_owned(), &runs, look::SMALL_TEXT, window);
                draw(
                    &told,
                    point(start.x + code.width + px(m.advance), origin.y),
                    height,
                    window,
                    cx,
                );
            }
        });
    }
}

fn draw(line: &ShapedLine, at: Point<Pixels>, height: Pixels, window: &mut Window, cx: &mut App) {
    if let Err(err) = line.paint(at, height, TextAlign::Left, None, window, cx) {
        tracing::debug!("a line of code was not painted: {err:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::needle::Needle;

    /// A minified file is found at every byte of a line, of which the first thousands are drawn.
    #[test]
    fn a_line_of_megabytes_brings_no_more_than_is_drawn_of_it() {
        let mut view = CodeView::default();
        view.show_file("a.js");
        view.read(Ok(Arc::new(Doc::plain(&"e".repeat(1 << 20), false))));
        view.set_size(view.metrics(), 100.0);
        view.look_for(Needle::new("e").as_ref());
        let pieces = pieces(&view, |_, _, _| false);
        assert_eq!((view.tally().total, pieces[0].found.len()), (1 << 20, BYTES_MAX));
        assert_eq!(pieces[0].gone, Some(0..1));
    }
}
