//! A CSV or TSV file as a table (`ui-spec [metrics.table]`): the head stays at the top, only the cells in sight are shaped
//! and painted, and the pointer selects a rectangle of them. What is in sight and selected is [`crate::vm::table`]'s.

use gpui::{BorderStyle, Font, Hsla, ShapedLine, TextAlign, TextRun, fill, outline, point, size};

use super::*;
use crate::ui::fonts::mono_text_font;
use crate::ui::guard::masked;
use crate::vm::drawn::{Drawn, columns};
use crate::vm::table::shown;
use crate::vm::table::view::{Lengths, TableView};

/// Around the text of a cell, and what a row is higher than a line of code.
pub(super) const CELL_X: f32 = 12.0;
pub(super) const ROW_EXTRA: f32 = 6.0;
/// The key that selects everything, and the one that copies.
const ALL_KEY: &str = "a";
const COPY_KEY: &str = "c";

/// A cell or a line to paint, from the view's top left.
struct Text {
    at: Point<Pixels>,
    text: String,
    color: theme::Color,
    /// It ends at `at` and does not begin there.
    right: bool,
    /// It goes under the head.
    under: bool,
    /// What of the view it is seen through.
    mask: Bounds<Pixels>,
}

/// What a frame shows of the table.
#[derive(Default)]
struct Cells {
    fills: Vec<(Bounds<Pixels>, theme::Color)>,
    /// The cell the find line went to, and whether it goes under the head.
    gone: Option<(Bounds<Pixels>, bool)>,
    /// The bottoms of the rows below the head.
    lines: Vec<f32>,
    texts: Vec<Text>,
    /// The height of a row, and the size of the text.
    row: f32,
    font: f32,
}

/// `text` in at most `width` characters, with `…` where there is more.
fn fitted(text: &str, width: usize) -> String {
    // No more bytes than these can be in sight: a cell may hold a whole file.
    let mut end = text.len().min(4 * width + 4);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let drawn = Drawn::of(&shown(&text[..end])).text;
    if end == text.len() && columns(&drawn) as usize <= width {
        return drawn;
    }
    let mut taken = String::new();
    for c in drawn.chars() {
        taken.push(c);
        if columns(&taken) as usize >= width {
            taken.pop();
            break;
        }
    }
    taken.push('…');
    taken
}

/// What is in sight of `table`, in a view `width` px wide, with text `font` px high.
fn in_sight(table: &TableView, width: f32, font: f32) -> Cells {
    let lengths = table.lengths();
    let cells = table.table();
    let mut frame = Cells {
        row: lengths.row,
        font,
        ..Cells::default()
    };
    if cells.rows() == 0 {
        return frame;
    }
    let selected = table.selected();
    let row_at = |y: f32| Bounds::new(point(px(0.0), px(y)), size(px(width), px(lengths.row)));
    let note = cells.cut.map(|why| (cells.rows(), why));
    // The rows first, the head over them.
    for row in table.rows().chain([0]) {
        let y = table.y_of(row);
        if row == 0 {
            frame.fills.push((row_at(0.0), theme::FILL_HOVER));
        } else {
            frame.lines.push(y + lengths.row);
        }
        for column in table.columns() {
            let (x, wide) = table.x_of(column);
            let cell = Bounds::new(point(px(x), px(y)), size(px(wide), px(lengths.row)));
            let (found, gone) = table.found(row, column);
            if found {
                frame.fills.push((cell, theme::INPUT_SELECTION));
            }
            if gone {
                frame.gone = Some((cell, row > 0));
            }
            if selected
                .as_ref()
                .is_some_and(|(rows, columns)| rows.contains(&row) && columns.contains(&column))
            {
                frame.fills.push((cell, theme::INPUT_SELECTION));
            }
            let value = cells.cell(row, column);
            if value.is_empty() {
                continue;
            }
            let of = cells.columns[column];
            let at = if of.numeric {
                x + wide - lengths.pad
            } else {
                x + lengths.pad
            };
            frame.texts.push(Text {
                at: point(px(at), px(y)),
                text: fitted(value, usize::from(of.width)),
                color: if row == 0 { theme::FG_STRONG } else { theme::FG },
                right: of.numeric,
                under: row > 0,
                mask: cell,
            });
        }
    }
    if let Some((row, why)) = note {
        let y = table.y_of(row);
        frame.texts.push(Text {
            at: point(px(lengths.margin), px(y)),
            text: why.to_owned(),
            color: theme::MUTED,
            right: false,
            under: true,
            mask: row_at(y),
        });
    }
    frame
}

fn shape(text: &str, color: impl Into<Hsla>, font: &Font, size: f32, window: &Window) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(SharedString::from(text.to_owned()), px(size), &[run], None)
}

impl Cells {
    fn paint(&self, bounds: Bounds<Pixels>, hairline: Pixels, window: &mut Window, cx: &mut App) {
        let font = mono_text_font(false);
        let height = px(self.row);
        let at = |area: Bounds<Pixels>| Bounds::new(bounds.origin + area.origin, area.size);
        let below = |y: f32| {
            Bounds::new(
                point(px(0.0), px(y)) - point(px(0.0), hairline),
                size(bounds.size.width, hairline),
            )
        };
        for y in self.lines.iter().filter(|y| **y > self.row) {
            window.paint_quad(fill(at(below(*y)), theme::LINE));
        }
        for (area, color) in &self.fills {
            window.paint_quad(fill(at(*area), *color));
        }
        for text in &self.texts {
            let line = shape(&text.text, text.color, &font, self.font, window);
            let mut origin = bounds.origin + text.at;
            if text.right {
                origin.x -= line.width;
            }
            // What goes under the head is cut off there.
            let mut mask = at(text.mask);
            if text.under {
                let top = mask.origin.y.max(bounds.origin.y + height);
                mask = Bounds::from_corners(point(mask.origin.x, top), mask.bottom_right());
            }
            if mask.size.height <= px(0.0) {
                continue;
            }
            masked(mask, window, |window| {
                if let Err(err) = line.paint(origin, height, TextAlign::Left, None, window, cx) {
                    tracing::debug!("a cell was not painted: {err:#}");
                }
            });
        }
        if let Some((cell, under)) = self.gone {
            let mut mask = bounds;
            if under {
                mask.origin.y += height;
                mask.size.height -= height;
            }
            masked(mask, window, |window| {
                window.paint_quad(outline(at(cell), theme::FG_STRONG, BorderStyle::Solid));
            });
        }
        // The line below the head.
        let under = point(bounds.origin.x, bounds.origin.y + height - hairline);
        window.paint_quad(fill(
            Bounds::new(under, size(bounds.size.width, hairline)),
            theme::LINE_STRONG,
        ));
    }
}

impl FilesPage {
    fn cells(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut TableView)) {
        self.hub
            .update(cx, |hub, cx| hub.act(cx, |files, _| act(&mut files.shown.table)));
    }

    /// The table in a space of `width` × `height` px.
    pub(super) fn table(
        &mut self,
        (width, height): (f32, f32),
        m: &Measure,
        moved: Option<f32>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lengths = Lengths {
            row: m.line + ROW_EXTRA,
            advance: m.advance,
            pad: CELL_X,
            margin: look::PADDING,
        };
        let font = m.font;
        let (cells, most, offset) = held(&self.hub, cx, |hub, _| {
            hub.lay_out_table(|table| {
                table.set_size(lengths, width, height);
                if let Some(to) = moved {
                    table.scroll_to(f64::from(to));
                }
                let cells = in_sight(table, width, font);
                (cells, table.furthest() as f32, table.position() as f32)
            })
        });
        self.scroll.0.set(Scrolling {
            viewport: self.scroll.viewport(),
            max: most,
            offset,
            to: None,
        });
        let hairline = theme::hairline(window);
        let (scroll, page, hub) = (self.scroll.clone(), cx.entity(), self.hub.clone());
        let painted = canvas(
            move |bounds, _, _| {
                let now = scroll.0.get();
                scroll.0.set(Scrolling {
                    viewport: bounds,
                    ..now
                });
            },
            move |bounds, (), window, cx| {
                guarded(&hub, window, cx, |window, cx| cells.paint(bounds, hairline, window, cx));
                // Heard in the whole window: the pointer may leave the table with the button down.
                let (moved, up) = (page.clone(), page);
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |page, cx| page.drag_cells(event, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        up.update(cx, |page, _| page.selecting = false);
                    }
                });
            },
        )
        .size_full();
        let area = div()
            .id("page.table")
            .size_full()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_cells))
            .child(painted);
        ui_id(area, "page.table").into_any_element()
    }

    fn cell_under(&self, at: Point<Pixels>, cx: &App) -> Option<crate::vm::table::view::Cell> {
        let origin = self.scroll.viewport().origin;
        let table = &self.hub.read(cx).files().shown.table;
        table.cell_at(f32::from(at.x - origin.x), f32::from(at.y - origin.y))
    }

    fn press_cells(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let cell = self.cell_under(event.position, cx);
        self.selecting = cell.is_some();
        let shift = event.modifiers.shift;
        self.cells(cx, |table| match cell {
            Some(cell) if shift => table.extend(cell),
            Some(cell) => table.press(cell),
            None => table.deselect(),
        });
    }

    fn drag_cells(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.selecting || self.covered {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.selecting = false;
            return;
        }
        let bounds = self.scroll.viewport();
        let at = event.position;
        // Beyond an end the table comes after the pointer.
        let over = f32::from((at.y - bounds.bottom()).max(px(0.0)) + (at.y - bounds.top()).min(px(0.0)));
        let aside = f32::from((at.x - bounds.right()).max(px(0.0)) + (at.x - bounds.left()).min(px(0.0)));
        let inside = at.y.clamp(bounds.top(), (bounds.bottom() - px(1.0)).max(bounds.top()));
        if over != 0.0 || aside != 0.0 {
            self.cells(cx, |table| {
                table.scroll_by(f64::from(over));
                table.scroll_left(aside);
            });
        }
        if let Some(cell) = self.cell_under(Point::new(at.x, inside), cx) {
            self.cells(cx, |table| table.extend(cell));
        }
    }

    pub(super) fn scroll_table(&self, x: f32, y: f32, cx: &mut Context<Self>) {
        self.cells(cx, |table| {
            table.scroll_by(f64::from(-y));
            table.scroll_left(-x);
        });
    }

    /// Up or down by `pages` views.
    pub(super) fn page_table(&self, pages: f32, cx: &mut Context<Self>) {
        self.cells(cx, |table| {
            let row = table.lengths().row;
            let page = (table.height() - KEEP_LINES * row).max(row);
            table.scroll_by(f64::from(pages * page));
        });
    }

    pub(super) fn table_to_end(&self, end: bool, cx: &mut Context<Self>) {
        self.cells(cx, |table| table.scroll_to(if end { f64::MAX } else { 0.0 }));
    }

    pub(super) fn table_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let (row, advance) = {
            let lengths = self.hub.read(cx).files().shown.table.lengths();
            (lengths.row, lengths.advance)
        };
        let (down, across) = (STEP_LINES * row, STEP_COLUMNS * advance);
        if m.control && !m.alt && !m.shift {
            match key {
                ALL_KEY => self.cells(cx, TableView::select_all),
                COPY_KEY => {
                    self.copy(cx);
                }
                "home" => self.to_end(false, cx),
                "end" => self.to_end(true, cx),
                _ => return,
            }
        } else if m.control || m.alt || m.platform {
            return;
        } else {
            match key {
                "escape" => self.hub.update(cx, |_, cx| cx.emit(HubEvent::Back)),
                LOOK_KEY if !m.shift => self.turn_look(cx),
                "up" => self.cells(cx, |table| table.scroll_by(f64::from(-down))),
                "down" => self.cells(cx, |table| table.scroll_by(f64::from(down))),
                "left" => self.cells(cx, |table| table.scroll_left(-across)),
                "right" => self.cells(cx, |table| table.scroll_left(across)),
                "pageup" => self.page_by(-1.0, cx),
                "pagedown" => self.page_by(1.0, cx),
                "space" => self.page_by(if m.shift { -1.0 } else { 1.0 }, cx),
                "home" => self.to_end(false, cx),
                "end" => self.to_end(true, cx),
                // Its lines are commented on in the code.
                "c" | "n" => {
                    if !self.comment_key(event, window, cx) {
                        return;
                    }
                }
                _ => return,
            }
        }
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_is_cut_to_the_width_of_its_column() {
        assert_eq!(fitted("short", 40), "short");
        assert_eq!(fitted("abcdefgh", 5), "abcd…");
        assert_eq!(fitted("one\ntwo", 40), "one⏎two");
        assert_eq!(fitted(&"x".repeat(100_000), 3), "xx…");
    }

    #[test]
    fn the_lengths_are_those_of_the_spec() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table = std::fs::read_to_string(path).expect("ui-spec").parse().expect("TOML");
        let table = spec["metrics"]["table"].as_table().expect("a table");
        let lengths = [
            ("cell_x", CELL_X),
            ("row_extra", ROW_EXTRA),
            ("width_max", f32::from(crate::vm::table::WIDTH_MAX)),
        ];
        assert_eq!(table.len(), lengths.len());
        for (key, ours) in lengths {
            assert_eq!(table[key].as_integer(), Some(ours as i64), "{key}");
        }
    }
}
