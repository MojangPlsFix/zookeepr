//! The embedded fonts in GPUI (M1.U1, D28): registration and the [`Font`]s views request.
//!
//! The files, their metrics and the PUA lookup live in [`crate::font_files`] (no GPUI). Symbols Nerd Font Mono has
//! no `m`, so GPUI refuses it as a primary font: icons render through [`ui_font`]/[`mono_font`], which name it as
//! the only fallback.

use std::{borrow::Cow, sync::Arc};

use gpui::{App, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, TextRenderingMode, font};

use crate::font_files::{FontFile, HARNESS_GLYPHS, ICON_FAMILY, MONO_FAMILY, UI_FAMILY, pua_glyph};
use crate::vm::grid_ops::Style;

/// Glyph anti-aliasing for every window: grayscale, never subpixel (M5.U1, PLAN §Rendering pipeline 4). GPUI's
/// platform default is subpixel wherever the window supports it: on Windows whenever ClearType is on, on X11 and
/// Wayland with dual-source blending. Subpixel AA fringes light-on-black text with colour, and it assumes an RGB
/// stripe that OLED panels (RWBG, triangular QD-OLED) do not have.
pub const TEXT_RENDERING: TextRenderingMode = TextRenderingMode::Grayscale;

/// The embedded files as GPUI font sources (borrowed, no copy).
pub fn embedded() -> Vec<Cow<'static, [u8]>> {
    FontFile::ALL.iter().map(|file| Cow::Borrowed(file.bytes())).collect()
}

/// Sets [`TEXT_RENDERING`] and registers every embedded file with the app's text system. Each Geist weight is its
/// own static file whose OS/2 weight class is 400, 500 or 600; a view selects one with [`ui_font`] (family
/// [`UI_FAMILY`] plus the weight), never by a legacy per-weight family name. Debug builds first assert that the
/// harness glyphs exist.
pub fn register(cx: &mut App) -> gpui::Result<()> {
    cx.set_text_rendering_mode(TEXT_RENDERING);
    for (name, c) in HARNESS_GLYPHS {
        debug_assert!(
            pua_glyph(c).is_some(),
            "{ICON_FAMILY} lacks {name} U+{:04X}; the bundled file must be >= 3.5.1",
            c as u32
        );
    }
    cx.text_system().add_fonts(embedded())
}

/// Geist at `weight` (400, 500 or 600; `type.weights`, `type.weight_emphasis`) with the icon fallback.
pub fn ui_font(weight: u16) -> Font {
    Font {
        weight: FontWeight(f32::from(weight)),
        fallbacks: Some(icon_fallback()),
        ..font(UI_FAMILY)
    }
}

/// Geist at `weight` with tabular numbers (`type.tabular_numbers = "tnum"`): the rail's numbers, the Agents and
/// Attention times (AC-TYPE-05).
pub fn tabular_font(weight: u16) -> Font {
    Font {
        features: FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)])),
        ..ui_font(weight)
    }
}

/// JetBrains Mono regular (or italic) with the icon fallback; the terminal and the mono chrome roles. Its
/// contextual alternates and ligatures are off: one glyph per cell (D23, AC-TYPE-11).
pub fn mono_font(italic: bool) -> Font {
    Font {
        style: if italic { FontStyle::Italic } else { FontStyle::Normal },
        fallbacks: Some(icon_fallback()),
        features: FontFeatures(Arc::new(vec![("calt".to_owned(), 0), ("liga".to_owned(), 0)])),
        ..font(MONO_FAMILY)
    }
}

/// The terminal's font for text of `style`: bold has files of its own, in the same widths.
pub fn grid_font(style: Style) -> Font {
    Font {
        weight: grid_weight(style),
        ..mono_font(style.italic)
    }
}

/// [`grid_font`] with the symbols of [`mono_text_font`].
pub fn grid_text_font(style: Style) -> Font {
    Font {
        weight: grid_weight(style),
        ..mono_text_font(style.italic)
    }
}

fn grid_weight(style: Style) -> FontWeight {
    if style.bold {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    }
}

/// [`mono_font`] for a grapheme in text presentation that JetBrains Mono lacks ([`TEXT_SYMBOL_FAMILY`]).
pub fn mono_text_font(italic: bool) -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            ICON_FAMILY.to_string(),
            TEXT_SYMBOL_FAMILY.to_string(),
        ])),
        ..mono_font(italic)
    }
}

/// Windows' monochrome symbol font, asked for ahead of the system fallback, which serves dingbats such as U+2714 from
/// the colour Segoe UI Emoji (drawn in its own colours, not the cell's). Elsewhere the family is not installed and
/// the text system drops it.
const TEXT_SYMBOL_FAMILY: &str = "Segoe UI Symbol";

fn icon_fallback() -> FontFallbacks {
    FontFallbacks::from_fonts(vec![ICON_FAMILY.to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpui_fonts_name_the_registered_families() {
        for weight in [400, 500, 600] {
            let f = ui_font(weight);
            assert_eq!(
                (f.family.as_ref(), f.weight),
                (UI_FAMILY, FontWeight(f32::from(weight)))
            );
            assert_eq!(
                f.fallbacks.as_ref().map(|fb| fb.fallback_list().to_vec()),
                Some(vec![ICON_FAMILY.to_string()])
            );
        }
        assert_eq!(mono_font(false).style, FontStyle::Normal);
        assert_eq!(mono_font(true).style, FontStyle::Italic);
        assert_eq!(mono_font(true).family.as_ref(), MONO_FAMILY);
        assert_eq!(embedded().len(), FontFile::ALL.len());
    }
}
