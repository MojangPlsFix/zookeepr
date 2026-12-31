//! A [`TextInput`] with several lines: its text wraps at the field's width and keeps line breaks. The host gives it the
//! height [`measure`] says; `Enter` without Shift is the host's.

use gpui::{
    App, Bounds, Context, DispatchPhase, Div, Element, ElementId, ElementInputHandler, Entity, Font, GlobalElementId,
    Hsla, InspectorElementId, InteractiveElement as _, KeyDownEvent, LayoutId, MouseButton, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Pixels, Point, SharedString, Stateful, Style, Styled as _, TextAlign, TextRun,
    UnderlineStyle, Window, WrappedLine, fill, point, px, relative, size,
};

use super::{Motion, TextInput};
use crate::ui::theme;
use crate::vm::text_edit::TextEdit;

/// The lines a text makes in some width.
#[derive(Default)]
pub struct Wrapped {
    lines: Vec<WrappedLine>,
    height: Pixels,
}

fn run(len: usize, font: &Font, color: Hsla) -> TextRun {
    TextRun {
        len,
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

impl Wrapped {
    fn of(
        text: SharedString,
        runs: &[TextRun],
        size: Pixels,
        width: Pixels,
        height: Pixels,
        window: &Window,
    ) -> Wrapped {
        let lines = window.text_system().shape_text(text, size, runs, Some(width), None);
        let lines = lines.inspect_err(|err| tracing::debug!("a text was not shaped: {err:#}"));
        Wrapped {
            lines: lines.unwrap_or_default().into_vec(),
            height,
        }
    }

    /// The rows it takes, one at least.
    fn rows(&self) -> usize {
        let rows = |line: &WrappedLine| line.wrap_boundaries().len() + 1;
        self.lines.iter().map(rows).sum::<usize>().max(1)
    }

    /// Each line with its first byte and the distance of its top.
    fn placed(&self) -> impl Iterator<Item = (usize, Pixels, &WrappedLine)> {
        self.lines.iter().scan((0, px(0.0)), |(byte, top), line| {
            let at = (*byte, *top);
            *byte += line.len() + 1;
            *top += self.height * (line.wrap_boundaries().len() + 1) as f32;
            Some((at.0, at.1, line))
        })
    }

    fn point_of(&self, index: usize) -> Point<Pixels> {
        let line = self.placed().take_while(|(first, ..)| *first <= index).last();
        line.and_then(|(first, top, line)| {
            let at = line.position_for_index((index - first).min(line.len()), self.height)?;
            Some(at + point(px(0.0), top))
        })
        .unwrap_or_default()
    }

    pub(super) fn index_at(&self, at: Point<Pixels>) -> usize {
        let line = self.placed().take_while(|(_, top, _)| *top <= at.y.max(px(0.0))).last();
        line.map_or(0, |(first, top, line)| {
            let within = point(at.x.max(px(0.0)), (at.y - top).max(px(0.0)));
            // Below the last line is the end of the text.
            if within.y >= self.height * (line.wrap_boundaries().len() + 1) as f32 {
                return first + line.len();
            }
            let (Ok(index) | Err(index)) = line.closest_index_for_position(within, self.height);
            first + index.min(line.len())
        })
    }

    /// The caret before byte `index`, the text beginning at `origin`.
    pub(super) fn caret(&self, index: usize, origin: Point<Pixels>) -> Bounds<Pixels> {
        Bounds::new(origin + self.point_of(index), size(px(theme::CARET_WIDTH), self.height))
    }

    /// The rows from byte `from` to `to`.
    fn stretch(&self, from: usize, to: usize, width: Pixels) -> Vec<Bounds<Pixels>> {
        let (start, end) = (self.point_of(from), self.point_of(to));
        let row = |top: Pixels, left: Pixels, right: Pixels| {
            Bounds::from_corners(point(left, top), point(right, top + self.height))
        };
        if start.y == end.y {
            return vec![row(start.y, start.x, end.x)];
        }
        let mut rows = vec![row(start.y, start.x, width)];
        let mut top = start.y + self.height;
        while top < end.y {
            rows.push(row(top, px(0.0), width));
            top += self.height;
        }
        rows.push(row(end.y, px(0.0), end.x));
        rows
    }
}

/// The rows `text` takes in `font` of `size` px, `width` px wide.
pub fn measure(text: &str, font: &Font, size: f32, width: f32, window: &Window) -> usize {
    let text = SharedString::from(text.to_owned());
    let runs = [run(text.len(), font, theme::FG.into())];
    Wrapped::of(text, &runs, px(size), px(width.max(1.0)), px(1.0), window).rows()
}

impl TextInput {
    /// Makes it a field of several lines.
    pub fn with_lines(mut self) -> Self {
        self.wrapped = Some(Wrapped::default());
        self.edit = TextEdit::with_lines();
        self
    }

    /// To the beginning or the end of the row the caret is in.
    pub(super) fn line_end(&mut self, end: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wrapped) = &self.wrapped else {
            self.motion(if end { Motion::End } else { Motion::Home }, extend, window, cx);
            return;
        };
        let y = wrapped.point_of(self.edit.cursor()).y;
        let x = if end { px(f32::MAX / 2.0) } else { px(0.0) };
        let to = wrapped.index_at(point(x, y));
        self.go(to, extend, window, cx);
    }

    fn go(&mut self, to: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        if extend {
            self.edit.select_to(to);
        } else {
            self.edit.move_to(to);
        }
        self.after_edit(false, window, cx);
    }

    /// `Up`, `Down` and `Shift+Enter`, which only a field of several lines has.
    pub(super) fn with_lines_keys(&self, field: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        // As high as its place: a press below the text is one on it.
        field
            .size_full()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let m = event.keystroke.modifiers;
                if m.control || m.alt || m.platform {
                    return;
                }
                let Some(wrapped) = &this.wrapped else { return };
                let at = wrapped.point_of(this.edit.cursor());
                match event.keystroke.key.as_str() {
                    "up" if at.y <= px(0.0) => this.go(0, m.shift, window, cx),
                    "up" => {
                        let to = wrapped.index_at(point(at.x, at.y - wrapped.height));
                        this.go(to, m.shift, window, cx);
                    }
                    "down" if at.y + wrapped.height * 1.5 > wrapped.height * wrapped.rows() as f32 => {
                        this.go(this.edit.len(), m.shift, window, cx);
                    }
                    "down" => {
                        let to = wrapped.index_at(point(at.x, at.y + wrapped.height));
                        this.go(to, m.shift, window, cx);
                    }
                    "enter" if m.shift => {
                        let changed = this.edit.insert("\n");
                        this.after_edit(changed, window, cx);
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(LinesElement { input: cx.entity() })
    }
}

struct LinesElement {
    input: Entity<TextInput>,
}

impl Element for LinesElement {
    type RequestLayoutState = ();
    type PrepaintState = Wrapped;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(relative(1.).into(), relative(1.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Wrapped {
        let input = self.input.read(cx);
        let style = window.text_style();
        let font = style.font();
        let empty = input.edit.is_empty();
        let text = if empty {
            input.placeholder.clone()
        } else {
            input.display()
        };
        let color = if empty || input.covered().is_some() {
            input.style.placeholder
        } else {
            input.style.text
        };
        let mut runs = vec![run(text.len(), &font, color)];
        if let Some(marked) = input.edit.marked().filter(|_| !empty && input.covered().is_none()) {
            let underline = Some(UnderlineStyle {
                color: Some(color),
                thickness: px(1.0),
                wavy: false,
            });
            runs = vec![
                run(marked.start, &font, color),
                TextRun {
                    underline,
                    ..run(marked.end - marked.start, &font, color)
                },
                run(text.len() - marked.end, &font, color),
            ];
        }
        let size = style.font_size.to_pixels(window.rem_size());
        Wrapped::of(text, &runs, size, bounds.size.width, window.line_height(), window)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        wrapped: &mut Wrapped,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.input.clone()), cx);
        // Drags continue outside the field and end wherever the button is released.
        let input = self.input.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                input.update(cx, |input, cx| input.on_mouse_move(event, window, cx));
            }
        });
        let input = self.input.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                input.update(cx, |input, cx| input.on_mouse_up(event, window, cx));
            }
        });

        let input = self.input.read(cx);
        let (style, selection, cursor) = (input.style, input.edit.selection(), input.edit.cursor());
        let empty = input.edit.is_empty();
        let focused = focus.is_focused(window);
        if focused && !selection.is_empty() {
            for row in wrapped.stretch(selection.start, selection.end, bounds.size.width) {
                window.paint_quad(fill(row + bounds.origin, style.selection));
            }
        }
        for (_, top, line) in wrapped.placed() {
            let at = bounds.origin + point(px(0.0), top);
            // A glyph that fails to rasterize leaves a gap; there is nothing else to do with the error.
            line.paint(at, wrapped.height, TextAlign::Left, None, window, cx).ok();
        }
        if focused && selection.is_empty() {
            let mut caret = wrapped.caret(if empty { 0 } else { cursor }, bounds.origin);
            let height = style.caret_height.min(wrapped.height);
            caret.origin.y += (wrapped.height - height) / 2.0;
            caret.size.height = height;
            window.paint_quad(fill(caret, style.caret));
        }
        // The placeholder has no places in the text.
        let shaped = if empty {
            Wrapped {
                lines: Vec::new(),
                height: wrapped.height,
            }
        } else {
            std::mem::take(wrapped)
        };
        self.input.update(cx, |input, _| {
            input.wrapped = Some(shaped);
            input.last_bounds = Some(bounds);
        });
    }
}
