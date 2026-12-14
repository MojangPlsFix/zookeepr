//! Embedded fonts, metrics and PUA lookup (M1.U1, D28).
//!
//! Every file of `assets/fonts/` is embedded unmodified with `include_bytes!` and handed to GPUI's text system by
//! [`register`]. Geist ships as three static files because GPUI 0.3.0 ignores variable-font weights
//! (docs/spikes/b-gpui.md §9.5). Symbols Nerd Font Mono has no `m`, so GPUI refuses it as a primary font: icons
//! render through [`ui_font`]/[`mono_font`], which name it as the only fallback. Metrics and the icon cmap come
//! from `ttf-parser` over the same bytes, so layout code can ask without a text system.

use std::{borrow::Cow, sync::LazyLock};

use gpui::{Font, FontFallbacks, FontStyle, FontWeight, TextSystem, font};
use ttf_parser::{Face, GlyphId};

/// `type.ui`: chrome and tab text.
pub const UI_FAMILY: &str = "Geist";
/// `type.mono`: the terminal, branch names, paths and git counters.
pub const MONO_FAMILY: &str = "JetBrains Mono";
/// `type.icon`: the icon fallback of both text families.
pub const ICON_FAMILY: &str = "Symbols Nerd Font Mono";

/// The harness glyph ids debug builds assert (PLAN §Fonts): name and codepoint (`ui-spec [icons]` claude, codex).
pub const HARNESS_GLYPHS: [(&str, char); 2] = [("cod-claude", '\u{EC82}'), ("cod-openai", '\u{EC81}')];

/// One embedded font file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontFile {
    GeistRegular,
    GeistMedium,
    GeistSemiBold,
    MonoRegular,
    MonoItalic,
    Icons,
}

impl FontFile {
    /// Every embedded file, in registration order.
    pub const ALL: [FontFile; 6] = [
        FontFile::GeistRegular,
        FontFile::GeistMedium,
        FontFile::GeistSemiBold,
        FontFile::MonoRegular,
        FontFile::MonoItalic,
        FontFile::Icons,
    ];

    /// File name in `assets/fonts/`.
    pub const fn file_name(self) -> &'static str {
        match self {
            FontFile::GeistRegular => "Geist-Regular.ttf",
            FontFile::GeistMedium => "Geist-Medium.ttf",
            FontFile::GeistSemiBold => "Geist-SemiBold.ttf",
            FontFile::MonoRegular => "JetBrainsMono-Variable.ttf",
            FontFile::MonoItalic => "JetBrainsMono-Italic-Variable.ttf",
            FontFile::Icons => "SymbolsNerdFontMono-Regular.ttf",
        }
    }

    /// The embedded, unmodified bytes.
    pub const fn bytes(self) -> &'static [u8] {
        match self {
            FontFile::GeistRegular => include_bytes!("../../../../assets/fonts/Geist-Regular.ttf"),
            FontFile::GeistMedium => include_bytes!("../../../../assets/fonts/Geist-Medium.ttf"),
            FontFile::GeistSemiBold => include_bytes!("../../../../assets/fonts/Geist-SemiBold.ttf"),
            FontFile::MonoRegular => include_bytes!("../../../../assets/fonts/JetBrainsMono-Variable.ttf"),
            FontFile::MonoItalic => include_bytes!("../../../../assets/fonts/JetBrainsMono-Italic-Variable.ttf"),
            FontFile::Icons => include_bytes!("../../../../assets/fonts/SymbolsNerdFontMono-Regular.ttf"),
        }
    }

    /// The family a view requests to reach this file.
    pub const fn family(self) -> &'static str {
        match self {
            FontFile::GeistRegular | FontFile::GeistMedium | FontFile::GeistSemiBold => UI_FAMILY,
            FontFile::MonoRegular | FontFile::MonoItalic => MONO_FAMILY,
            FontFile::Icons => ICON_FAMILY,
        }
    }

    /// The weight a view requests to reach this file (the variable JetBrains Mono files register their default
    /// instance, 400).
    pub const fn weight(self) -> u16 {
        match self {
            FontFile::GeistMedium => 500,
            FontFile::GeistSemiBold => 600,
            _ => 400,
        }
    }

    pub const fn italic(self) -> bool {
        matches!(self, FontFile::MonoItalic)
    }

    const fn index(self) -> usize {
        self as usize
    }

    /// The parsed face, cached for the process. `None` only if an embedded file does not parse, which the unit
    /// tests rule out for the files this binary carries.
    pub fn face(self) -> Option<&'static Face<'static>> {
        static FACES: LazyLock<[Option<Face<'static>>; 6]> =
            LazyLock::new(|| FontFile::ALL.map(|file| Face::parse(file.bytes(), 0).ok()));
        FACES[self.index()].as_ref()
    }

    /// Vertical metrics in font units.
    pub fn metrics(self) -> Option<Metrics> {
        let face = self.face()?;
        Some(Metrics {
            units_per_em: face.units_per_em(),
            ascender: face.ascender(),
            descender: face.descender(),
            line_gap: face.line_gap(),
            cap_height: face.capital_height(),
            x_height: face.x_height(),
        })
    }

    /// Horizontal advance of `c` in font units; `None` when the file has no glyph for it.
    pub fn advance(self, c: char) -> Option<u16> {
        let face = self.face()?;
        face.glyph_hor_advance(face.glyph_index(c)?)
    }

    /// The glyph of `c` in this file's cmap.
    pub fn glyph(self, c: char) -> Option<GlyphId> {
        self.face()?.glyph_index(c)
    }
}

/// Font-unit metrics of one face (`hhea`/`OS/2` as `ttf-parser` reads them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    pub units_per_em: u16,
    pub ascender: i16,
    /// Negative: below the baseline.
    pub descender: i16,
    pub line_gap: i16,
    pub cap_height: Option<i16>,
    pub x_height: Option<i16>,
}

impl Metrics {
    /// `units` font units at `size_px`, in px.
    pub fn scale(&self, units: i32, size_px: f32) -> f32 {
        units as f32 * size_px / f32::from(self.units_per_em)
    }
}

/// True for the Unicode Private Use Areas (BMP, planes 15 and 16), where Nerd Font icons live.
pub fn is_pua(c: char) -> bool {
    matches!(c as u32, 0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x100000..=0x10FFFD)
}

/// The Symbols Nerd Font Mono glyph of a PUA codepoint; `None` outside the PUA or when the font lacks it.
pub fn pua_glyph(c: char) -> Option<GlyphId> {
    if is_pua(c) { FontFile::Icons.glyph(c) } else { None }
}

/// The licence texts of the embedded fonts, by path under `licenses/` (shipped next to the binary too).
pub const LICENSES: [(&str, &str); 20] = [
    (
        "Geist-OFL-1.1.txt",
        include_str!("../../../../licenses/Geist-OFL-1.1.txt"),
    ),
    (
        "Geist-LICENSE-2023-Vercel.txt",
        include_str!("../../../../licenses/Geist-LICENSE-2023-Vercel.txt"),
    ),
    (
        "JetBrainsMono-OFL-1.1.txt",
        include_str!("../../../../licenses/JetBrainsMono-OFL-1.1.txt"),
    ),
    (
        "symbols-nerd-font/NOTICE.md",
        include_str!("../../../../licenses/symbols-nerd-font/NOTICE.md"),
    ),
    (
        "symbols-nerd-font/NerdFonts-MIT.txt",
        include_str!("../../../../licenses/symbols-nerd-font/NerdFonts-MIT.txt"),
    ),
    (
        "symbols-nerd-font/Apache-2.0.txt",
        include_str!("../../../../licenses/symbols-nerd-font/Apache-2.0.txt"),
    ),
    (
        "symbols-nerd-font/MaterialDesign-Pictogrammers.txt",
        include_str!("../../../../licenses/symbols-nerd-font/MaterialDesign-Pictogrammers.txt"),
    ),
    (
        "symbols-nerd-font/Codicons-CC-BY-4.0.txt",
        include_str!("../../../../licenses/symbols-nerd-font/Codicons-CC-BY-4.0.txt"),
    ),
    (
        "symbols-nerd-font/FontAwesome-Free-CC-BY-4.0-and-OFL-1.1.txt",
        include_str!("../../../../licenses/symbols-nerd-font/FontAwesome-Free-CC-BY-4.0-and-OFL-1.1.txt"),
    ),
    (
        "symbols-nerd-font/FontAwesomeExtension-MIT.txt",
        include_str!("../../../../licenses/symbols-nerd-font/FontAwesomeExtension-MIT.txt"),
    ),
    (
        "symbols-nerd-font/Devicons-MIT.txt",
        include_str!("../../../../licenses/symbols-nerd-font/Devicons-MIT.txt"),
    ),
    (
        "symbols-nerd-font/Octicons-MIT.txt",
        include_str!("../../../../licenses/symbols-nerd-font/Octicons-MIT.txt"),
    ),
    (
        "symbols-nerd-font/SetiUI-MIT.txt",
        include_str!("../../../../licenses/symbols-nerd-font/SetiUI-MIT.txt"),
    ),
    (
        "symbols-nerd-font/FontLogos-Unlicense.txt",
        include_str!("../../../../licenses/symbols-nerd-font/FontLogos-Unlicense.txt"),
    ),
    (
        "symbols-nerd-font/WeatherIcons-OFL-1.1.txt",
        include_str!("../../../../licenses/symbols-nerd-font/WeatherIcons-OFL-1.1.txt"),
    ),
    (
        "symbols-nerd-font/Pomicons-OFL-1.1.txt",
        include_str!("../../../../licenses/symbols-nerd-font/Pomicons-OFL-1.1.txt"),
    ),
    (
        "symbols-nerd-font/PowerlineSymbols-MIT.txt",
        include_str!("../../../../licenses/symbols-nerd-font/PowerlineSymbols-MIT.txt"),
    ),
    (
        "symbols-nerd-font/PowerlineExtra-MIT.txt",
        include_str!("../../../../licenses/symbols-nerd-font/PowerlineExtra-MIT.txt"),
    ),
    (
        "symbols-nerd-font/PowerSymbolsIEC-MIT.txt",
        include_str!("../../../../licenses/symbols-nerd-font/PowerSymbolsIEC-MIT.txt"),
    ),
    (
        "symbols-nerd-font/Hack-MIT-and-Bitstream-Vera.md",
        include_str!("../../../../licenses/symbols-nerd-font/Hack-MIT-and-Bitstream-Vera.md"),
    ),
];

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

/// JetBrains Mono regular (or italic) with the icon fallback; the terminal and the mono chrome roles.
pub fn mono_font(italic: bool) -> Font {
    Font {
        style: if italic { FontStyle::Italic } else { FontStyle::Normal },
        fallbacks: Some(icon_fallback()),
        ..font(MONO_FAMILY)
    }
}

fn icon_fallback() -> FontFallbacks {
    FontFallbacks::from_fonts(vec![ICON_FAMILY.to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest as _, Sha256};
    use ttf_parser::name_id;

    fn repo(path: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path)
    }

    fn spec() -> toml::Table {
        let text = std::fs::read_to_string(repo("docs/ui/ui-spec.toml")).expect("read ui-spec.toml");
        toml::from_str(&text).expect("parse ui-spec.toml")
    }

    fn codepoint(hex: &str) -> char {
        char::from_u32(u32::from_str_radix(hex, 16).expect("hex codepoint")).expect("valid codepoint")
    }

    fn name(file: FontFile, id: u16) -> Vec<String> {
        let face = file.face().expect("face");
        face.names()
            .into_iter()
            .filter(|n| n.name_id == id && n.is_unicode())
            .filter_map(|n| n.to_string())
            .collect()
    }

    /// AC-LIC-10: every embedded font equals the hash recorded for its file.
    #[test]
    fn embedded_fonts_match_recorded_hashes() {
        let sums = std::fs::read_to_string(repo("assets/fonts/SHA256SUMS")).expect("read SHA256SUMS");
        let recorded: Vec<(&str, &str)> = sums
            .lines()
            .filter_map(|l| l.split_once("  "))
            .map(|(h, f)| (f, h))
            .collect();
        assert_eq!(
            recorded.len(),
            FontFile::ALL.len(),
            "one recorded hash per embedded file"
        );
        for file in FontFile::ALL {
            let want = recorded
                .iter()
                .find(|(f, _)| *f == file.file_name())
                .map(|(_, h)| *h)
                .unwrap_or_else(|| panic!("{} has no recorded hash", file.file_name()));
            let got: String = Sha256::digest(file.bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            assert_eq!(got, want, "{}", file.file_name());
        }
    }

    #[test]
    fn every_file_parses_with_its_registered_family_weight_and_style() {
        for file in FontFile::ALL {
            let face = file
                .face()
                .unwrap_or_else(|| panic!("{} does not parse", file.file_name()));
            assert_eq!(face.weight().to_number(), file.weight(), "{}", file.file_name());
            assert_eq!(face.is_italic(), file.italic(), "{}", file.file_name());
            // GPUI's font database (fontdb) matches the typographic family (name 16) when present, else name 1:
            // the Medium and SemiBold files carry legacy names "Geist Medium"/"Geist SemiBold" but typographic
            // family "Geist", so one family request plus a weight reaches each file.
            let family = name(file, name_id::TYPOGRAPHIC_FAMILY)
                .into_iter()
                .chain(name(file, name_id::FAMILY))
                .next()
                .unwrap_or_default();
            assert_eq!(family, file.family(), "{}", file.file_name());
        }
        let geist: Vec<FontFile> = FontFile::ALL.into_iter().filter(|f| f.family() == UI_FAMILY).collect();
        assert_eq!(geist.iter().map(|f| f.weight()).collect::<Vec<_>>(), [400, 500, 600]);
    }

    #[test]
    fn metrics_match_the_audit() {
        // docs/spikes/fonts.md: JetBrains Mono 1000 upm, advance 600 (cell = 0.6 em); Geist 1000 upm; Symbols NF
        // Mono 2048 upm with every glyph advancing 1.0 em.
        for file in [FontFile::MonoRegular, FontFile::MonoItalic] {
            let m = file.metrics().expect("metrics");
            assert_eq!(m.units_per_em, 1000);
            assert_eq!(file.advance('m'), Some(600));
            assert_eq!(file.advance('─'), Some(600));
            assert!(m.ascender > 0 && m.descender < 0, "{m:?}");
            assert!((m.scale(600, 13.0) - 7.8).abs() < 1e-4);
        }
        for file in [FontFile::GeistRegular, FontFile::GeistMedium, FontFile::GeistSemiBold] {
            assert_eq!(file.metrics().expect("metrics").units_per_em, 1000);
            assert!(file.advance('P').is_some());
        }
        let icons = FontFile::Icons.metrics().expect("metrics");
        assert_eq!(icons.units_per_em, 2048);
        for (_, c) in HARNESS_GLYPHS {
            assert_eq!(FontFile::Icons.advance(c), Some(2048));
        }
        assert_eq!(FontFile::Icons.advance('m'), None);
    }

    /// AC-TYPE-08: the icon cmap holds every `[icons]`, `icons.curated` and `status.*.glyph` codepoint and the
    /// font version is at least `type.icon_min_version`.
    #[test]
    fn ac_type_08_icon_cmap_has_every_spec_glyph_and_min_version() {
        let spec = spec();
        let icons = spec["icons"].as_table().expect("[icons]");
        let mut wanted: Vec<(String, char)> = icons
            .iter()
            .filter(|(k, _)| k.as_str() != "default_project_icon") // a curated name, not a codepoint
            .filter_map(|(k, v)| Some((k.clone(), codepoint(v.as_str()?))))
            .collect();
        for entry in icons["curated"].as_array().expect("icons.curated") {
            let entry = entry.as_table().expect("curated entry");
            wanted.push((
                entry["name"].as_str().expect("name").to_string(),
                codepoint(entry["cp"].as_str().expect("cp")),
            ));
        }
        for (state, value) in spec["status"].as_table().expect("[status]") {
            if let Some(glyph) = value.get("glyph").and_then(toml::Value::as_str) {
                wanted.push((format!("status.{state}"), codepoint(glyph)));
            }
        }
        assert!(wanted.len() > 80, "{} codepoints", wanted.len());
        let missing: Vec<&(String, char)> = wanted.iter().filter(|(_, c)| pua_glyph(*c).is_none()).collect();
        assert!(missing.is_empty(), "missing from {ICON_FAMILY}: {missing:?}");

        let min = spec["type"]["icon_min_version"]
            .as_str()
            .expect("type.icon_min_version");
        let parse = |s: &str| -> Vec<u32> { s.split('.').map(|p| p.parse().expect("version part")).collect() };
        // Name id 5 reads "Version 001.000;Nerd Fonts 3.5.1": the release is after "Nerd Fonts ".
        let version = name(FontFile::Icons, name_id::VERSION)
            .into_iter()
            .find_map(|v| {
                v.split_once("Nerd Fonts ")
                    .map(|(_, release)| release.trim().to_string())
            })
            .expect("name id 5 '…Nerd Fonts x.y.z'");
        assert!(parse(&version) >= parse(min), "{ICON_FAMILY} {version} < {min}");
    }

    #[test]
    fn pua_lookup_is_limited_to_the_private_use_areas() {
        for (name, c) in HARNESS_GLYPHS {
            assert!(pua_glyph(c).is_some(), "{name}");
        }
        assert!(pua_glyph('\u{F0400}').is_some(), "md-pi_box, plane 15");
        // Boundaries of the three areas.
        for c in [
            '\u{E000}',
            '\u{F8FF}',
            '\u{F0000}',
            '\u{FFFFD}',
            '\u{100000}',
            '\u{10FFFD}',
        ] {
            assert!(is_pua(c), "U+{:04X}", c as u32);
        }
        for c in ['\u{D7FF}', '\u{F900}', '\u{EFFFF}', '\u{FFFFE}', 'm'] {
            assert!(!is_pua(c), "U+{:04X}", c as u32);
        }
        // The icon font has U+2665 (octicons heart) but it is not PUA; box drawing and braille are sprites.
        assert!(FontFile::Icons.glyph('\u{2665}').is_some());
        assert_eq!(pua_glyph('\u{2665}'), None);
        for c in ['─', '█', '⣿'] {
            assert_eq!(FontFile::Icons.glyph(c), None, "{c} must be a sprite (D28)");
        }
        // An unassigned PUA codepoint.
        assert_eq!(pua_glyph('\u{F8FE}'), None);
    }

    #[test]
    fn every_font_licence_is_embedded() {
        let mut on_disk: Vec<String> = [
            "Geist-OFL-1.1.txt",
            "Geist-LICENSE-2023-Vercel.txt",
            "JetBrainsMono-OFL-1.1.txt",
        ]
        .map(String::from)
        .to_vec();
        let dir = repo("licenses/symbols-nerd-font");
        for entry in std::fs::read_dir(&dir).expect("read licenses/symbols-nerd-font") {
            let entry = entry.expect("dir entry");
            on_disk.push(format!("symbols-nerd-font/{}", entry.file_name().to_string_lossy()));
        }
        on_disk.sort();
        let mut embedded: Vec<String> = LICENSES.iter().map(|(path, _)| path.to_string()).collect();
        embedded.sort();
        assert_eq!(embedded, on_disk);
        for (path, text) in LICENSES {
            assert!(!text.trim().is_empty(), "{path}");
        }
    }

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
