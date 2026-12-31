//! The full set of glyphs: the bundled table of their names, and the search over it (AC-MODAL-14, AC-MODAL-15).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

use crate::vm::filter::find;

/// Hits kept per search.
const MAX_HITS: usize = 200;

/// One full-set search hit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub name: String,
    pub glyph: char,
    /// The matched characters of `name` (R4).
    pub matched: Option<Range<usize>>,
}

/// The Symbols Nerd Font glyph-name table (`ci/glyph-table.py`): raw DEFLATE of `name<TAB>hex<LF>` lines, inflated on
/// first use and kept for the session (AC-MODAL-15).
pub struct GlyphTable {
    packed: &'static [u8],
    names: OnceLock<String>,
}

impl GlyphTable {
    pub const fn new(packed: &'static [u8]) -> GlyphTable {
        GlyphTable {
            packed,
            names: OnceLock::new(),
        }
    }

    /// Whether the table was inflated.
    pub fn is_loaded(&self) -> bool {
        self.names.get().is_some()
    }

    /// The compressed size in bytes.
    pub fn packed_len(&self) -> usize {
        self.packed.len()
    }

    /// The lines, inflating them on the first call; a corrupt table reads as empty.
    pub fn lines(&self) -> &str {
        self.names.get_or_init(|| {
            miniz_oxide::inflate::decompress_to_vec(self.packed)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .unwrap_or_default()
        })
    }
}

/// The bundled table (Symbols Nerd Font 3.5.1).
pub static GLYPHS: GlyphTable = GlyphTable::new(include_bytes!("../../../assets/glyphnames.deflate"));

/// The bundled glyph called exactly `name`, such as `md-rocket_launch`. Indexed once: an icon is asked for at every frame.
pub fn glyph(name: &str) -> Option<char> {
    static BY_NAME: OnceLock<HashMap<&str, char>> = OnceLock::new();
    let by_name = BY_NAME.get_or_init(|| GLYPHS.lines().lines().filter_map(entry).collect());
    by_name.get(name).copied()
}

/// `name<TAB>hex` → (name, glyph).
pub(super) fn entry(line: &str) -> Option<(&str, char)> {
    let (name, hex) = line.split_once('\t')?;
    Some((name, char::from_u32(u32::from_str_radix(hex, 16).ok()?)?))
}

/// The codepoint a query names: `U+F1617`, `u+f1617` or `f1617` (4–6 hex digits).
pub(super) fn codepoint(query: &str) -> Option<char> {
    let hex = query
        .strip_prefix("U+")
        .or_else(|| query.strip_prefix("u+"))
        .unwrap_or(query);
    let digits = (4..=6).contains(&hex.len()) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    digits
        .then(|| char::from_u32(u32::from_str_radix(hex, 16).ok()?))
        .flatten()
}

/// Full-set glyph search (AC-MODAL-14): a pasted codepoint first lists the glyphs at it; then names containing the
/// query, those whose part after the prefix is the query first, then those where it starts a word (after `-` or
/// `_`), then the rest, each tier in name order. At most [`MAX_HITS`].
pub fn search(lines: &str, query: &str) -> Vec<Hit> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let at = codepoint(query);
    let mut hits: Vec<(u8, Hit)> = Vec::new();
    for (name, glyph) in lines.lines().filter_map(entry) {
        if Some(glyph) == at {
            hits.push((
                0,
                Hit {
                    name: name.to_owned(),
                    glyph,
                    matched: None,
                },
            ));
            continue;
        }
        let Some(matched) = find(name, query) else { continue };
        let rest = name.split_once('-').map_or(name, |(_, rest)| rest);
        let tier = if rest.eq_ignore_ascii_case(query) {
            1
        } else if matched.start == 0 || matches!(name.as_bytes()[matched.start - 1], b'-' | b'_') {
            2
        } else {
            3
        };
        hits.push((
            tier,
            Hit {
                name: name.to_owned(),
                glyph,
                matched: Some(matched),
            },
        ));
    }
    hits.sort_by_key(|(tier, _)| *tier);
    hits.into_iter().take(MAX_HITS).map(|(_, hit)| hit).collect()
}
