//! The colours of a terminal's codes in a line of code: those of the terminal's palette (`ui-spec [colors.ansi]`), on the
//! page's black.

use std::ops::Range;

use gpui::{FontWeight, Hsla, StrikethroughStyle, TextRun, UnderlineStyle, px};

use crate::ui::fonts::mono_text_font;
use crate::ui::theme::{self, Color, ZOOKEEPR_OLED};
use crate::vm::ansi::{Colour, Style};
use crate::vm::drawn::Drawn;

/// How much of its colour faint text keeps.
const DIM: f32 = 0.6;

/// xterm's 6×6×6 cube and grey ramp above the palette's own 16.
fn colour(colour: Colour) -> Color {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let rgb = |r: u8, g: u8, b: u8| Color::hex(u32::from_be_bytes([0, r, g, b]));
    match colour {
        Colour::Rgb(r, g, b) => rgb(r, g, b),
        Colour::Index(index) => match index {
            0..16 => ZOOKEEPR_OLED.ansi[usize::from(index)],
            16..232 => {
                let cube = usize::from(index - 16);
                rgb(LEVELS[cube / 36], LEVELS[cube / 6 % 6], LEVELS[cube % 6])
            }
            _ => {
                let grey = 8 + 10 * (index - 232);
                rgb(grey, grey, grey)
            }
        },
    }
}

/// The text of `len` bytes in `style`.
fn run(len: usize, style: Style) -> TextRun {
    let mut font = mono_text_font(style.italic);
    if style.bold {
        font.weight = FontWeight::SEMIBOLD;
    }
    let mut fg = style.fg.map(colour);
    let mut bg = style.bg.map(colour);
    if style.reverse {
        (fg, bg) = (Some(bg.unwrap_or(theme::BG)), Some(fg.unwrap_or(theme::FG)));
    }
    let fg = fg.unwrap_or(theme::FG);
    let ink: Hsla = if style.dim { fg.alpha(DIM) } else { fg.into() };
    TextRun {
        len,
        font,
        color: ink,
        background_color: bg.map(Hsla::from),
        underline: style.underline.then(|| UnderlineStyle {
            thickness: px(1.0),
            color: Some(ink),
            wavy: false,
        }),
        strikethrough: style.strike.then(|| StrikethroughStyle {
            thickness: px(1.0),
            color: Some(ink),
        }),
    }
}

/// The runs of `drawn`, a line whose stretches are `styles`.
pub fn runs(styles: &[(Range<u32>, Style)], drawn: &Drawn) -> Vec<TextRun> {
    let mut runs = Vec::new();
    let mut at = 0;
    for (range, style) in styles {
        let (from, to) = (drawn.place(range.start as usize), drawn.place(range.end as usize));
        // No more of it is drawn.
        if from >= drawn.text.len() {
            break;
        }
        if from < at || to <= from {
            continue;
        }
        if from > at {
            runs.push(run(from - at, Style::default()));
        }
        runs.push(run(to - from, *style));
        at = to;
    }
    if at < drawn.text.len() {
        runs.push(run(drawn.text.len() - at, Style::default()));
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_256_colours_are_those_of_the_terminal() {
        assert_eq!(colour(Colour::Index(1)), ZOOKEEPR_OLED.ansi[1]);
        assert_eq!(colour(Colour::Index(196)), Color::hex(0xff0000));
        assert_eq!(colour(Colour::Index(67)), Color::hex(0x5f87af));
        assert_eq!(colour(Colour::Index(244)), Color::hex(0x808080));
    }
}
