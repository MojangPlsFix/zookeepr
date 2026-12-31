//! A block of code that is a diagram: its drawing in the place of its lines, or these with what is wrong with them.

use gpui::{Hsla, SharedString, TextRun, px};

use super::block::{Base, Place, Shaper, rect};
use super::line::{Line, shift};
use super::scene::{Laid, Named, Placed};
use super::{Shown, look};
use crate::ui::fonts::ui_font;
use crate::ui::theme;
use crate::vm::markdown::diagrams::Diagram;
use crate::vm::markdown::view::Pos;
use crate::vm::markdown::{Align, Block};

impl Shaper<'_> {
    /// Lays out block `at` of `diagram`, which is its `first` or its `last` one or both: the drawing stands in the first.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn diagram(
        &mut self,
        laid: &mut Laid,
        at: usize,
        block: &Block,
        diagram: &Diagram,
        (first, last): (bool, bool),
        base: &Base,
        place: Place,
    ) -> f32 {
        let (shown, wrong) = (self.look.diagram)(diagram.number);
        let name = Named::Diagram(diagram.number);
        let mut height = match &shown {
            Shown::Ready { image, size, .. } => {
                let whole = self.px(size.0);
                let part = (place.width / whole).clamp(look::DIAGRAM, 1.0);
                // In whole device pixels, as it was made: between them its words would be blurred.
                let device = self.window.scale_factor();
                let snap = |length: f32| (length * device).round() / device;
                let (wide, high) = (snap(whole * part), snap(self.px(size.1) * part));
                let x = snap(place.x + shift(place.align, wide.min(place.width), place.width));
                self.want_diagram(name, Some(wide));
                if first {
                    self.ready += 1;
                    laid.pictures.push(Placed {
                        bounds: rect(x, place.y, wide, high),
                        image: image.clone(),
                        moving: None,
                        ground: None,
                        link: None,
                        text: self.ends(diagram),
                        #[cfg(feature = "ui-test")]
                        alt: format!("diagram:{}", diagram.number).into(),
                    });
                    self.widen(laid, at, place.x, place.width, wide);
                    high
                } else {
                    0.0
                }
            }
            Shown::Waiting => {
                self.want_diagram(name, None);
                if first { base.line } else { 0.0 }
            }
            Shown::Missing => {
                self.want_diagram(name, None);
                self.code(laid, at, block, place)
            }
        };
        if let Some(wrong) = wrong.filter(|_| last) {
            height += self.px(look::GAP_TIGHT);
            let y = place.y + height;
            let high = self.quiet(laid, format!("Not drawn: {wrong}"), base, Place { y, ..place });
            #[cfg(feature = "ui-test")]
            {
                laid.wrong = Some((wrong, rect(place.x, y, place.width, high)));
            }
            height += high;
        }
        height
    }

    /// Once for all the blocks it has.
    fn want_diagram(&mut self, name: Named, width: Option<f32>) {
        if self.wanted.last().is_none_or(|(last, _)| *last != name) {
            self.wanted.push((name, width));
        }
    }

    /// The ends of the text of `diagram`.
    fn ends(&self, diagram: &Diagram) -> Option<(Pos, Pos)> {
        let blocks = &self.page.codes.get(diagram.code as usize)?.blocks;
        let last = (blocks.end as usize).checked_sub(1)?;
        let first = Pos {
            block: blocks.start as usize,
            byte: 0,
        };
        let byte = self.page.blocks.get(last)?.text.len();
        Some((first, Pos { block: last, byte }))
    }

    /// A line of the app's own at `place`, and how high it is.
    fn quiet(&self, laid: &mut Laid, text: String, base: &Base, place: Place) -> f32 {
        let run = TextRun {
            len: text.len(),
            font: ui_font(400),
            color: Hsla::from(theme::MUTED),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let system = self.window.text_system();
        let shaped = system.shape_text(
            SharedString::from(text),
            px(base.size),
            &[run],
            Some(px(place.width)),
            None,
        );
        let mut y = place.y;
        for shaped in shaped.unwrap_or_default() {
            let line = Line::beside(shaped, (place.x, y), place.width, base.line, Align::Left);
            y += line.height();
            laid.marks.push(line);
        }
        y - place.y
    }
}
