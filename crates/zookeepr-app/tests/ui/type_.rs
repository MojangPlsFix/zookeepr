//! TYPE area, M1.U1 (TEST-PLAN §11): the app's embedded fonts through `ui::fonts`: harness-glyph presence, the
//! missing-glyph hook and Geist weight selection. The unit ACs (AC-TYPE-08, AC-LIC-10) live in `src/font_files.rs`.

use std::{cell::Cell, rc::Rc};

use gpui::{AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div, px};
use zookeepr_app::{
    font_files::{FontFile, HARNESS_GLYPHS, UI_FAMILY},
    ui::{
        fonts,
        test_ids::ui_id,
        theme::{self, StatusGlyph},
    },
};

use crate::harness::{
    Backend, case, fonts as harness_fonts,
    probe::ink_mass,
    render::{Driver, Shot, new_context},
    scenario::Fixture,
    spec::Rgb,
};

mod aa;
mod fixture;
mod runs;
mod tabular;

const SIZE: (f32, f32) = (560.0, 200.0);
const GEIST_WEIGHTS: [u16; 3] = [400, 500, 600];
const WEIGHT_TEXT: &str = "Projects 3 · 42%";

fn rgb(color: theme::Color) -> Rgb {
    Rgb(color.rgb())
}

/// Harness and status icons through the terminal font's fallback, Geist at each weight, and an optional extra
/// mono run (for the missing-glyph hook).
struct GlyphScene {
    extra: &'static str,
}

impl Render for GlyphScene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let icons = HARNESS_GLYPHS
            .iter()
            .map(|(name, c)| (name.to_string(), *c))
            .chain(
                [theme::WORKING, theme::DONE, theme::IDLE, theme::ERROR, theme::RESUMING]
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| match s.glyph {
                        StatusGlyph::Icon(icon) => Some((format!("status{i}"), icon.source()?)),
                        StatusGlyph::Text(_) => None,
                    }),
            )
            .map(|(name, c)| ui_id(div().w(px(28.0)).child(c.to_string()), format!("type.icon:{name}")));
        let weights = GEIST_WEIGHTS.map(|w| {
            ui_id(
                div().font(fonts::ui_font(w)).text_size(px(15.0)).child(WEIGHT_TEXT),
                format!("type.weight:{w}"),
            )
        });
        div()
            .size_full()
            .bg(theme::BG)
            .text_color(theme::FG)
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .font(fonts::mono_font(false))
                    .text_size(px(14.0))
                    .children(icons),
            )
            .children(weights)
            .child(div().font(fonts::mono_font(true)).text_size(px(13.0)).child(self.extra))
    }
}

fn open(extra: &'static str, backend: Backend) -> Driver {
    let (mut cx, missing) = new_context(backend);
    let notifies = Rc::new(Cell::new(0));
    let window = Driver::open_view(&mut cx, SIZE, notifies.clone(), |_, cx| {
        cx.new(|_| GlyphScene { extra })
    });
    let fixture = Fixture {
        id: "type-fonts".into(),
        available: "M1".into(),
        base: None,
        scene: "type-fonts".into(),
        size: Some([SIZE.0, SIZE.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    Driver::from_parts(cx, window, backend, &fixture, 1.0, SIZE, missing, notifies)
}

fn ink(shot: &Shot, id: &str) -> f32 {
    ink_mass(shot.pixels(), shot.device_rect(shot.bounds_of(id)), rgb(theme::BG))
}

#[test]
fn type_harness_glyphs_render_without_missing_glyphs() {
    case(
        "type_harness_glyphs_render_without_missing_glyphs",
        None,
        "type-fonts",
        "text, probe",
        || {
            let shot = open("feat/login ↑2 ↓1", Backend::selected()).capture();
            assert!(
                shot.missing_glyphs.is_empty(),
                "missing glyphs: {:?}",
                shot.missing_glyphs
            );
            for (name, _) in HARNESS_GLYPHS {
                assert!(ink(&shot, &format!("type.icon:{name}")) > 4.0, "{name} drew no ink");
            }
        },
    );
}

#[test]
fn type_missing_glyph_hook_reports_a_glyph_no_embedded_font_has() {
    case(
        "type_missing_glyph_hook_reports_a_glyph_no_embedded_font_has",
        None,
        "type-fonts",
        "text",
        || {
            // No embedded font has braille (docs/spikes/fonts.md); the terminal draws it as a sprite (M1.U6).
            let shot = open("⣿", Backend::selected()).capture();
            assert_eq!(shot.missing_glyphs, ["⣿"]);
        },
    );
}

#[test]
fn type_geist_weights_select_three_static_files() {
    case(
        "type_geist_weights_select_three_static_files",
        None,
        "type-fonts",
        "text, probe",
        || {
            let mut driver = open("", Backend::selected());
            let files = [FontFile::GeistRegular, FontFile::GeistMedium, FontFile::GeistSemiBold];
            // A glyph whose advance differs in all three files tells them apart.
            let probe = WEIGHT_TEXT
                .chars()
                .find(|&c| {
                    let a = files.map(|f| f.advance(c));
                    a[0] != a[1] && a[1] != a[2] && a[0] != a[2]
                })
                .expect("a glyph whose advance differs by weight");
            let text = driver.cx.text_system().clone();
            let mut ids = Vec::new();
            for (weight, file) in GEIST_WEIGHTS.into_iter().zip(files) {
                let font = fonts::ui_font(weight);
                assert_eq!(font.family.as_ref(), UI_FAMILY);
                let id = text.resolve_font(&font);
                let upm = f32::from(file.metrics().expect("metrics").units_per_em);
                let advance = text.advance(id, px(upm), probe).expect("advance");
                let want = f32::from(file.advance(probe).expect("glyph"));
                assert!(
                    (f32::from(advance.width) - want).abs() < 0.5,
                    "weight {weight}: {probe:?} advance {} != {} of {}",
                    f32::from(advance.width),
                    want,
                    file.file_name()
                );
                ids.push(id);
            }
            ids.dedup();
            assert_eq!(ids.len(), 3, "400/500/600 resolve to three faces");
            assert_ne!(
                text.resolve_font(&fonts::mono_font(false)),
                text.resolve_font(&fonts::mono_font(true)),
                "JetBrains Mono italic is its own face"
            );
            let shot = driver.capture();
            let mass = GEIST_WEIGHTS.map(|w| ink(&shot, &format!("type.weight:{w}")));
            assert!(mass[0] < mass[1] && mass[1] < mass[2], "ink by weight: {mass:?}");
        },
    );
}

#[test]
fn type_harness_loads_the_app_font_set() {
    let app: Vec<&str> = FontFile::ALL.iter().map(|f| f.file_name()).collect();
    assert_eq!(harness_fonts::FILES.to_vec(), app);
    for (bytes, file) in harness_fonts::embedded().iter().zip(FontFile::ALL) {
        assert!(
            bytes.as_ref() == file.bytes(),
            "{} differs from the embedded copy",
            file.file_name()
        );
    }
}
