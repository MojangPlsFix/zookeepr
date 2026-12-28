//! Draws the pages of a PDF that anybody may have written. It runs in a process of its own ([`crate::pdf_sys`]), which bears
//! what a broken or hostile one does to it. Nothing in a PDF is run or followed: no script, no link, no other file.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use hayro::hayro_interpret::font::{FallbackFontQuery, FontData, FontQuery};
use hayro::hayro_interpret::hayro_cmap::CidFamily;
use hayro::hayro_interpret::{InterpreterSettings, TransformExt as _};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};
use resvg::usvg::fontdb::{Database, Language, Source};

/// More pages are no document to read.
const PAGES_MAX: usize = 20_000;
/// A page is that much higher than wide at most: what is below is cut off.
const HIGH_MAX: f32 = 50.0;
/// What is drawn of a page at most, in device pixels.
const PIXELS_MAX: f32 = 12_000_000.0;
const SIDE_MAX: f32 = 8_192.0;

/// A page as it is drawn, in device pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    pub width: u32,
    pub height: u32,
    /// Blue, green, red and 255 of each, as GPUI has them.
    pub pixels: Vec<u8>,
}

pub fn read(data: Vec<u8>) -> Result<Pdf, String> {
    let why = |err| match err {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => "it has a password",
        LoadPdfError::Decryption(_) => "its encryption is not known here",
        LoadPdfError::Invalid => "it is broken or no PDF",
    };
    Pdf::new(data).map_err(|err| why(err).to_owned())
}

/// The width and height of a page in points, whatever it says.
fn size(page: &Page<'_>) -> (f32, f32) {
    let (width, height) = page.render_dimensions();
    let sound = |side: f32| if side.is_finite() { side.clamp(1.0, 1e6) } else { 1.0 };
    let width = sound(width);
    (width, sound(height).min(width * HIGH_MAX))
}

/// The size of every page.
pub fn sizes(pdf: &Pdf) -> Result<Vec<(f32, f32)>, String> {
    match pdf.pages().len() {
        0 => Err("it has no pages".to_owned()),
        1..=PAGES_MAX => Ok(pdf.pages().iter().map(size).collect()),
        _ => Err("it has too many pages".to_owned()),
    }
}

/// Draws `page`, `width` device pixels wide, or less where that would be too many.
pub fn draw<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>, settings: &InterpreterSettings, width: u32) -> Drawn {
    let (wide, high) = size(page);
    let scale = (width.max(1) as f32 / wide)
        .min((PIXELS_MAX / (wide * high)).sqrt())
        .min(SIDE_MAX / wide.max(high));
    let side = |of: f32| (of * scale).round().clamp(1.0, SIDE_MAX) as u16;
    let mut canvas = RenderContext::new(side(wide), side(high));
    let scale = Affine::scale(f64::from(scale));
    let at = scale * page.initial_transform(true).to_kurbo();
    render_into(page, cache, settings, &RenderSettings::default(), &mut canvas, at);
    canvas.flush();
    let mut pixels = Pixmap::new(canvas.width(), canvas.height());
    canvas.render_with(
        &mut pixels,
        &mut Resources::default(),
        RasterizerSettings {
            target_init: TargetInit::Clear(WHITE),
            ..RasterizerSettings::default()
        },
    );
    let (width, height) = (u32::from(pixels.width()), u32::from(pixels.height()));
    let bgra = |pixel: &hayro::vello_cpu::color::PremulRgba8| [pixel.b, pixel.g, pixel.r, 255];
    Drawn {
        width,
        height,
        pixels: pixels.data().iter().flat_map(bgra).collect(),
    }
}

/// How the pages are read: with the fonts that come along, and for a font that is not in the file one of this system.
pub fn settings() -> InterpreterSettings {
    let own = InterpreterSettings::default();
    let standard = Arc::clone(&own.font_resolver);
    InterpreterSettings {
        font_resolver: Arc::new(move |query| {
            let named = match query {
                FontQuery::Standard(_) => None,
                FontQuery::Fallback(query) => of_system(query),
            };
            named.or_else(|| standard(query))
        }),
        ..own
    }
}

/// The fonts of this system; read, which takes a while, once a file names one that it does not bring.
fn system() -> &'static Database {
    static FONTS: OnceLock<Database> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut fonts = Database::new();
        fonts.load_system_fonts();
        fonts
    })
}

fn of_system(query: &FallbackFontQuery) -> Option<(FontData, u32)> {
    let fonts = system();
    let (source, index) = fonts.face_source(choose(fonts, query)?)?;
    let data: FontData = match source {
        Source::Binary(data) | Source::SharedFile(_, data) => Arc::new(Shared(data)),
        Source::File(path) => Arc::new(read_font(&path)?),
    };
    Some((data, index))
}

struct Shared(Arc<dyn AsRef<[u8]> + Send + Sync>);

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        (*self.0).as_ref()
    }
}

fn read_font(path: &Path) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

/// The font that `query` names, else for Chinese, Japanese and Korean one that has their characters.
fn choose(fonts: &Database, query: &FallbackFontQuery) -> Option<resvg::usvg::fontdb::ID> {
    let names = [&query.post_script_name, &query.font_name];
    let named = |name: &String| fonts.faces().find(|face| face.post_script_name == *name);
    if let Some(face) = names.into_iter().flatten().find_map(named) {
        return Some(face.id);
    }
    let (families, language): (&[&str], _) = match query.character_collection.as_ref()?.family {
        CidFamily::AdobeJapan1 => (
            &[
                "Noto Sans CJK JP",
                "Noto Sans JP",
                "Yu Gothic",
                "Meiryo",
                "MS Gothic",
                "IPAGothic",
            ],
            Language::Japanese_Japan,
        ),
        CidFamily::AdobeGB1 => (
            &[
                "Noto Sans CJK SC",
                "Noto Sans SC",
                "Microsoft YaHei",
                "SimSun",
                "WenQuanYi Micro Hei",
            ],
            Language::Chinese_PeoplesRepublicOfChina,
        ),
        CidFamily::AdobeCNS1 => (
            &["Noto Sans CJK TC", "Noto Sans TC", "Microsoft JhengHei", "MingLiU"],
            Language::Chinese_Taiwan,
        ),
        CidFamily::AdobeKorea1 => (
            &[
                "Noto Sans CJK KR",
                "Noto Sans KR",
                "Malgun Gothic",
                "Gulim",
                "NanumGothic",
            ],
            Language::Korean_Korea,
        ),
        _ => return None,
    };
    let weight = |id: &resvg::usvg::fontdb::ID| {
        let wants = if query.is_bold { 700 } else { 400 };
        fonts.face(*id).map_or(0, |face| face.weight.0.abs_diff(wants))
    };
    let of = |is: &dyn Fn(&(String, Language)) -> bool| {
        let faces = fonts.faces().filter(|face| face.families.iter().any(is));
        faces.map(|face| face.id).min_by_key(weight)
    };
    families
        .iter()
        .find_map(|family| of(&|(name, _)| name == family))
        // One that has a name in that language.
        .or_else(|| of(&|(_, of)| *of == language))
}

#[cfg(test)]
mod tests {
    use hayro::hayro_interpret::font::FontStretch;
    use hayro::hayro_interpret::hayro_cmap::CharacterCollection;
    use resvg::usvg::fontdb::{FaceInfo, ID, Style, Weight};

    use super::*;

    /// A system with these fonts, by family, the language of its name, PostScript name and weight.
    fn system(fonts: &[(&str, Language, &str, u16)]) -> Database {
        let mut all = Database::new();
        for (family, language, name, weight) in fonts {
            all.push_face_info(FaceInfo {
                id: ID::dummy(),
                source: Source::Binary(Arc::new([])),
                index: 0,
                families: vec![((*family).to_owned(), *language)],
                post_script_name: (*name).to_owned(),
                style: Style::Normal,
                weight: Weight(*weight),
                stretch: resvg::usvg::fontdb::Stretch::Normal,
                monospaced: false,
            });
        }
        all
    }

    fn query(name: &str, family: Option<CidFamily>, is_bold: bool) -> FallbackFontQuery {
        FallbackFontQuery {
            post_script_name: Some(name.to_owned()),
            font_name: None,
            font_family: None,
            font_stretch: FontStretch::Normal,
            font_weight: 400,
            is_fixed_pitch: false,
            is_serif: false,
            is_italic: false,
            is_bold,
            is_small_cap: false,
            character_collection: family.map(|family| CharacterCollection { family, supplement: 0 }),
        }
    }

    #[test]
    fn a_font_that_is_not_in_the_file_is_one_that_has_its_characters() {
        let english = Language::English_UnitedStates;
        let fonts = system(&[
            ("Calibri", english, "Calibri", 400),
            ("Yu Gothic", english, "YuGothic-Bold", 700),
            ("Yu Gothic", english, "YuGothic-Regular", 400),
            ("明朝", Language::Japanese_Japan, "Own-Mincho", 400),
            ("바탕", Language::Korean_Korea, "Batang", 400),
        ]);
        let of = |name: &str, family, bold| {
            let id = choose(&fonts, &query(name, family, bold))?;
            Some(fonts.face(id)?.post_script_name.clone())
        };
        let japan = Some(CidFamily::AdobeJapan1);
        assert_eq!(of("Calibri", None, false).as_deref(), Some("Calibri"));
        assert_eq!(
            of("Own-Mincho", japan.clone(), false).as_deref(),
            Some("Own-Mincho"),
            "the one it names"
        );
        assert_eq!(
            of("KozMinPr6N-Regular", japan.clone(), false).as_deref(),
            Some("YuGothic-Regular")
        );
        assert_eq!(of("KozGoPr6N-Bold", japan, true).as_deref(), Some("YuGothic-Bold"));
        assert_eq!(
            of("HYSMyeongJo", Some(CidFamily::AdobeKorea1), false).as_deref(),
            Some("Batang")
        );
        assert_eq!(of("STSong", Some(CidFamily::AdobeGB1), false), None);
        assert_eq!(
            of("Garamond", None, false),
            None,
            "the ones that come along are near enough"
        );
    }
}
