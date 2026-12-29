//! Mermaid's diagrams: their text in, an SVG out (DECISIONS "Diagrams in Markdown"). The engine is behind [`svg`] alone, so
//! that another can take its place. It runs in the process that draws SVGs ([`crate::svg_sys`]) and ends with it.
//!
//! The text may be anybody's. The colours, the letters and the limits are ours, whatever it says about them; what it gives a
//! part of its own (`style`, `classDef`) stays. A link or a script in it is nothing but text: nobody asks the SVG for them.

use merman::svg::{SvgPipeline, TextStyle};
use merman::theme::{Appearance, ThemeCompiler, ThemeSelection};
use merman::{OperationControl, RenderError, RenderOutput, RenderRequest, Renderer, SvgRequest, TerminalDiagnostic};

use crate::font_files::FontFile;

/// Colours of `ui-spec.toml` and the fonts of the app.
const THEME: &[u8] = include_bytes!("../../../assets/diagram-theme.json");
/// The bytes of a diagram: far more than anybody can read.
const TEXT_MAX: usize = 256 * 1024;
const WHY_MAX: usize = 160;
const TOO_LARGE: &str = "it is too large to be drawn";
const FAILED: &str = "it cannot be drawn";

/// The diagram `text` as an SVG, or in a line what is wrong with it and where.
pub fn svg(text: &str) -> Result<String, String> {
    if text.len() > TEXT_MAX {
        return Err(TOO_LARGE.to_owned());
    }
    let failed = |_| FAILED.to_owned();
    let theme = ThemeCompiler::new()
        .compile_json(THEME, Some(Appearance::Dark))
        .map_err(failed)?;
    let mut request = SvgRequest::default().with_native_theme(ThemeSelection::compiled(theme));
    request.options.diagram_id = Some("d".into());
    // No HTML in it, which `usvg` would leave out.
    request.pipeline = Some(SvgPipeline::resvg_safe());
    request.environment = request.environment.clone().with_line_width_measurer(width);
    match Renderer::new().render(RenderRequest::svg(text, OperationControl::new(), request)) {
        Ok(RenderOutput::Svg(Some(drawn))) => Ok(drawn.svg().to_owned()),
        Err(RenderError::Parse(wrong)) => Err(why(text, &wrong)),
        Err(RenderError::ResourceLimitExceeded(_)) => Err(TOO_LARGE.to_owned()),
        Ok(_) | Err(_) => Err(FAILED.to_owned()),
    }
}

/// How wide `text` is in the font that [`crate::svg`] draws it in. The engine knows none of ours, and its guess is too small.
fn width(text: &str, style: &TextStyle) -> Option<f64> {
    let family = style.font_family.as_deref().unwrap_or_default();
    let weight = match style.font_weight.as_deref() {
        Some("bold" | "bolder") => 700,
        Some(weight) => weight.parse().unwrap_or(400),
        None => 400,
    };
    let font = match (is_mono(family), weight) {
        (true, ..=500) => FontFile::MonoRegular,
        (true, _) => FontFile::MonoSemiBold,
        (false, ..500) => FontFile::GeistRegular,
        (false, 500) => FontFile::GeistMedium,
        (false, _) => FontFile::GeistSemiBold,
    };
    let em = f64::from(font.metrics()?.units_per_em);
    // One that comes from another font is as wide as an em at most, as nearly all are.
    let of = |c: char| font.advance(c).map_or(1.0, |advance| f64::from(advance) / em);
    Some(text.chars().map(of).sum::<f64>() * style.font_size)
}

/// Whether letters of `family` are to be of one width.
pub fn is_mono(family: &str) -> bool {
    let family = family.to_ascii_lowercase();
    ["mono", "courier", "consol", "menlo"]
        .iter()
        .any(|name| family.contains(name))
}

fn why(text: &str, wrong: &TerminalDiagnostic) -> String {
    if wrong.is_resource_limit() {
        return TOO_LARGE.to_owned();
    }
    let details = wrong.terminal_diagnostic_details();
    match (details.code.as_str(), details.diagram_type) {
        ("merman.parse.no_diagram_detected", _) => return "it does not begin with a kind of diagram".to_owned(),
        ("merman.parse.unsupported_diagram", Some(kind)) => {
            return format!("diagrams of the kind {kind} are not drawn");
        }
        _ => {}
    }
    let said = wrong.terminal_safe_message();
    // "… edge limit exceeded: this edge group would …"
    if said.contains("limit exceeded") {
        return TOO_LARGE.to_owned();
    }
    // "Diagram parse error (flowchart-v2): …"
    let said = said.split_once("): ").map_or(said.as_str(), |(_, said)| said);
    let mut letters = said.lines().next().unwrap_or_default().chars();
    let first = letters.next().map(|c| c.to_ascii_lowercase());
    let said: String = first.into_iter().chain(letters).take(WHY_MAX).collect();
    match details.span.and_then(|span| text.get(..span.start)) {
        Some(before) => format!("line {}: {said}", before.matches('\n').count() + 1),
        None => said,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_wrong_is_said_with_its_line() {
        for (text, said) in [
            (
                "flowchart TD\n  B --> C\n  A[unclosed --> B\n",
                "line 3: unterminated node label (missing `]`)",
            ),
            ("gitGraph\n  commit\n", "diagrams of the kind gitGraph are not drawn"),
            ("hello\n", "it does not begin with a kind of diagram"),
            ("", "it does not begin with a kind of diagram"),
            ("pie\n  \"Dogs\" : abc\n", "unexpected pie statement: \"Dogs\" : abc"),
        ] {
            assert_eq!(svg(text), Err(said.to_owned()), "{text}");
        }
        assert_eq!(svg(&" ".repeat(TEXT_MAX + 1)), Err(TOO_LARGE.to_owned()));
    }

    #[test]
    fn a_word_is_as_wide_as_its_font_says() {
        let of = |family: &str, weight: Option<&str>| {
            let style = TextStyle {
                font_family: Some(family.to_owned()),
                font_size: 10.0,
                font_weight: weight.map(str::to_owned),
                ..TextStyle::default()
            };
            width("MMMM", &style).expect("a width")
        };
        let (plain, bold, mono) = (
            of("Geist", None),
            of("Geist", Some("600")),
            of("JetBrains Mono, monospace", None),
        );
        assert!(bold > plain && plain > mono, "{bold} {plain} {mono}");
        assert_eq!(mono, 24.0);
        assert_eq!(of("Geist", Some("bold")), bold);
        assert_eq!(of("Courier New", None), mono);
    }
}
