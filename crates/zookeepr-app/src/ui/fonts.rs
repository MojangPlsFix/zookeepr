//! The embedded fonts in GPUI (M1.U1, D28): registration and the [`Font`]s views request.
//!
//! The files, their metrics and the PUA lookup live in [`crate::font_files`] (no GPUI). Symbols Nerd Font Mono has
//! no `m`, so GPUI refuses it as a primary font: icons render through [`ui_font`]/[`mono_font`], which name it as
//! the only fallback.

use std::{borrow::Cow, sync::Arc};

use gpui::{Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, TextSystem, font};

use crate::font_files::{FontFile, HARNESS_GLYPHS, ICON_FAMILY, MONO_FAMILY, UI_FAMILY, pua_glyph};

/// The embedded files as GPUI font sources (borrowed, no copy).
pub fn embedded() -> Vec<Cow<'static, [u8]>> {
    FontFile::ALL.iter().map(|file| Cow::Borrowed(file.bytes())).collect()
}

/// Registers every embedded file with `text`. Each Geist weight is its own static file whose OS/2 weight class is
/// 400, 500 or 600; a view selects one with [`ui_font`] (family [`UI_FAMILY`] plus the weight), never by a
/// legacy per-weight family name. Debug builds first assert that the harness glyphs exist.
pub fn register(text: &TextSystem) -> gpui::Result<()> {
    for (name, c) in HARNESS_GLYPHS {
        debug_assert!(
            pua_glyph(c).is_some(),
            "{ICON_FAMILY} lacks {name} U+{:04X}; the bundled file must be >= 3.5.1",
            c as u32
        );
    }
    text.add_fonts(embedded())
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
