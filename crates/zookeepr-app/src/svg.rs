//! Draws an SVG that anybody may have written. It runs in a process of its own ([`crate::svg_sys`]), which ends with it: a
//! filter that would take hours, a stack that is too deep or memory without end is the end of that process alone.
//!
//! Nothing but the text itself is read: a picture in it is one that is embedded (`data:`). `usvg` would open any path it
//! names, on Windows also one on a stranger's server, which is told the user's name and the proof of his password then.

use std::sync::Arc;

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::fontdb::{Database, Family, Query, Source, Weight};
use resvg::usvg::{self, FontFamily, FontResolver, ImageHrefResolver, Options, Tree, roxmltree};

use crate::font_files::{FontFile, MONO_FAMILY, UI_FAMILY};

/// The text, and its elements, attributes and texts.
pub const TEXT_MAX: usize = 4 << 20;
const NODES_MAX: u32 = 200_000;
/// The longest side of one that has no size of its own.
const SIDE: f32 = 320.0;
/// What is drawn at most, in device pixels.
const PIXELS_MAX: f32 = 16_000_000.0;
/// Each way: a graphics card takes no larger picture.
const SIDE_MAX: f32 = 16_384.0;
/// A colour with less contrast than that is lost on the page (WCAG asks 3 of a graphic).
const CONTRAST: f32 = 2.2;

/// What the text to be drawn is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Art {
    Svg,
    /// Mermaid's ([`crate::diagram`]).
    Diagram,
}

/// How large it is to be drawn: device pixels for one of its own, and the most of them each way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub scale: f32,
    /// It is made no smaller than this part of its size to be as narrow as `width`.
    pub least: f32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    /// Its own size.
    pub size: (f32, f32),
    /// Its lines would be lost on a black page.
    pub ground: bool,
    /// In device pixels.
    pub width: u32,
    pub height: u32,
    /// Blue, green, red and alpha of each, as GPUI has them.
    pub pixels: Vec<u8>,
}

/// Resolves nothing but what is embedded.
fn embedded() -> ImageHrefResolver<'static> {
    let read = ImageHrefResolver::default_data_resolver();
    ImageHrefResolver {
        resolve_data: Box::new(move |mime, data, options| {
            // Of a packed one nobody knows how large it becomes.
            let packed = data.starts_with(&[0x1f, 0x8b]);
            (!packed).then(|| read(mime, data, options))?
        }),
        resolve_string: Box::new(|_, _| None),
    }
}

/// The fonts of the app; those of the system once one is asked for.
fn fonts() -> Arc<Database> {
    let mut fonts = Database::new();
    for file in FontFile::ALL {
        fonts.load_font_source(Source::Binary(Arc::new(file.bytes())));
    }
    name_families(&mut fonts);
    Arc::new(fonts)
}

fn name_families(fonts: &mut Database) {
    fonts.set_sans_serif_family(UI_FAMILY);
    fonts.set_serif_family(UI_FAMILY);
    fonts.set_cursive_family(UI_FAMILY);
    fonts.set_fantasy_family(UI_FAMILY);
    fonts.set_monospace_family(MONO_FAMILY);
}

/// Reads the fonts of the system, which takes a while, unless they are there.
fn with_system(fonts: &mut Arc<Database>) {
    if fonts.len() == FontFile::ALL.len() {
        let all = Arc::make_mut(fonts);
        all.load_system_fonts();
        name_families(all);
    }
}

/// Whatever font a diagram names, it is drawn in the one its boxes were measured with.
fn own_only() -> FontResolver<'static> {
    let all = resolver();
    FontResolver {
        select_font: Box::new(|font, fonts| {
            let is_mono = font.families().iter().any(|family| match family {
                FontFamily::Named(name) => crate::diagram::is_mono(name),
                family => matches!(family, FontFamily::Monospace),
            });
            fonts.query(&Query {
                families: &[Family::Name(if is_mono { MONO_FAMILY } else { UI_FAMILY })],
                weight: Weight(font.weight()),
                ..Query::default()
            })
        }),
        ..all
    }
}

fn resolver() -> FontResolver<'static> {
    let (select, fall_back) = (
        FontResolver::default_font_selector(),
        FontResolver::default_fallback_selector(),
    );
    FontResolver {
        select_font: Box::new(move |font, fonts| {
            let own = |family: &FontFamily| match family {
                FontFamily::Named(name) => name == UI_FAMILY || name == MONO_FAMILY,
                _ => true,
            };
            if !font.families().first().is_none_or(own) {
                with_system(fonts);
            }
            select(font, fonts)
        }),
        select_fallback: Box::new(move |c, used, fonts| {
            fall_back(c, used, fonts).or_else(|| {
                with_system(fonts);
                fall_back(c, used, fonts)
            })
        }),
    }
}

/// Draws `text` to `fit`, or says in a line why not.
pub fn draw(art: Art, text: &str, fit: &Fit) -> Result<Drawing, String> {
    match art {
        Art::Svg => draw_with(art, text, fit, embedded()),
        Art::Diagram => draw_with(art, &crate::diagram::svg(text)?, fit, embedded()),
    }
}

fn options(art: Art, images: ImageHrefResolver<'_>) -> Options<'_> {
    Options {
        image_href_resolver: images,
        font_resolver: match art {
            Art::Svg => resolver(),
            Art::Diagram => own_only(),
        },
        font_family: UI_FAMILY.to_owned(),
        fontdb: fonts(),
        ..Options::default()
    }
}

fn draw_with(art: Art, text: &str, fit: &Fit, images: ImageHrefResolver<'_>) -> Result<Drawing, String> {
    if text.len() > TEXT_MAX {
        return Err("it is too large to be drawn".to_owned());
    }
    let parsing = roxmltree::ParsingOptions {
        allow_dtd: true,
        nodes_limit: NODES_MAX,
        ..Default::default()
    };
    let broken = |err: roxmltree::Error| match err {
        roxmltree::Error::NodesLimitReached => "it has too many parts to be drawn".to_owned(),
        err => format!("it is no valid SVG, {err}"),
    };
    let document = roxmltree::Document::parse_with_options(text, parsing).map_err(broken)?;
    let options = options(art, images);
    let tree = Tree::from_xmltree(&document, &options).map_err(|err| match err {
        usvg::Error::InvalidSize => "it has no size".to_owned(),
        usvg::Error::ElementsLimitReached => "it has too many parts to be drawn".to_owned(),
        err => format!("it is no valid SVG, {err}"),
    })?;
    let drawn = tree.size();
    let size = match art {
        Art::Svg => own_size(&document, (drawn.width(), drawn.height())),
        Art::Diagram => (drawn.width(), drawn.height()),
    };
    let (width, height) = pixels(size, fit);
    let mut pixmap = Pixmap::new(width, height).ok_or("it is too large to be drawn")?;
    let transform = Transform::from_scale(width as f32 / drawn.width(), height as f32 / drawn.height());
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    // A diagram is made for a black page.
    let ground = art == Art::Svg && lost(pixmap.data());
    let mut pixels = pixmap.take();
    pixels.as_chunks_mut::<4>().0.iter_mut().for_each(straight);
    Ok(Drawing {
        size,
        ground,
        width,
        height,
        pixels,
    })
}

/// How large the SVG `document`, drawn in `size`, is by itself: a sensible size where it names none but a shape.
fn own_size(document: &roxmltree::Document<'_>, (width, height): (f32, f32)) -> (f32, f32) {
    let root = document.root_element();
    let named = |name: &str| {
        root.attribute(name)
            .is_some_and(|length| !length.trim_end().ends_with('%'))
    };
    if named("width") || named("height") {
        return (width, height);
    }
    let scale = SIDE / width.max(height);
    if scale > 1.0 {
        (width * scale, height * scale)
    } else {
        (width, height)
    }
}

/// The device pixels one of `size` is drawn in.
fn pixels((width, height): (f32, f32), fit: &Fit) -> (u32, u32) {
    let scale = fit
        .scale
        .min((fit.width as f32 / width).max(fit.scale * fit.least))
        .min(fit.height as f32 / height)
        .min((PIXELS_MAX / (width * height)).sqrt())
        .min(SIDE_MAX / width.max(height));
    let side = |length: f32| (length * scale).round().max(1.0) as u32;
    (side(width), side(height))
}

/// Red, green, blue and alpha, which the colours are multiplied with, to blue, green, red as they are.
fn straight(pixel: &mut [u8; 4]) {
    let alpha = u32::from(pixel[3]);
    if let Some(half) = alpha.checked_div(2)
        && alpha > 0
    {
        for channel in &mut pixel[..3] {
            *channel = ((u32::from(*channel) * 255 + half) / alpha).min(255) as u8;
        }
    }
    pixel.swap(0, 2);
}

/// Whether a part of the picture that counts is too dark for a black page, and less would be lost on a light one. `pixels`
/// are multiplied with their alpha, as they stand on black.
pub fn lost(pixels: &[u8]) -> bool {
    let (mut dark, mut light, mut clear) = (0u64, 0u64, 0u64);
    for pixel in pixels.as_chunks::<4>().0 {
        let alpha = u64::from(pixel[3]);
        if alpha < 250 {
            clear += 1;
        }
        // Edges are of any shade.
        if alpha < 128 {
            continue;
        }
        let of = |channel: u8| (u32::from(channel) * 255 / u32::from(pixel[3])).min(255) as f32 / 255.0;
        // Near enough to the eye's, without the power of each pixel.
        let bright = 0.2126 * of(pixel[0]).powi(2) + 0.7152 * of(pixel[1]).powi(2) + 0.0722 * of(pixel[2]).powi(2);
        if (bright + 0.05) / 0.05 < CONTRAST {
            dark += 1;
        } else if bright > 0.55 {
            light += 1;
        }
    }
    let all = pixels.len() as u64 / 4;
    // One that fills its own ground has the one its author chose.
    clear * 20 > all && dark * 20 > (all - clear) && dark > light
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::base64;

    use super::*;

    fn draw(text: &str, fit: &Fit) -> Result<Drawing, String> {
        super::draw(Art::Svg, text, fit)
    }

    const FIT: Fit = Fit {
        scale: 1.0,
        least: 0.0,
        width: 2_000,
        height: 2_000,
    };

    fn svg(attributes: &str, inside: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" {attributes}>{inside}</svg>"#
        )
    }

    fn png(color: [u8; 4]) -> Vec<u8> {
        let mut file = std::io::Cursor::new(Vec::new());
        let pixels = image::RgbaImage::from_pixel(4, 4, image::Rgba(color));
        pixels.write_to(&mut file, image::ImageFormat::Png).expect("png");
        file.into_inner()
    }

    /// The pixel in the middle, as blue, green, red and alpha.
    fn middle(drawing: &Drawing) -> [u8; 4] {
        let at = (drawing.height / 2 * drawing.width + drawing.width / 2) as usize * 4;
        drawing.pixels[at..at + 4].try_into().expect("a pixel")
    }

    /// The default of `usvg` reads any file the SVG names: that is shown first, or this test would prove nothing.
    #[test]
    fn a_file_the_svg_names_is_never_read() {
        let dir = std::env::temp_dir().join(format!("zk-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let secret = dir.join("secret.png");
        std::fs::write(&secret, png([255, 0, 0, 255])).expect("a file");
        let path = secret.to_str().expect("UTF-8");
        let image = |href: &str| format!(r#"<image width="10" height="10" xlink:href="{href}"/>"#);
        let filter = format!(
            r#"<filter id="f" x="0" y="0" width="1" height="1"><feImage xlink:href="{path}"/></filter><rect width="10" height="10" filter="url(#f)"/>"#
        );
        let size = r#"width="10" height="10""#;
        let nested = base64::encode(svg(size, &image(path)).as_bytes());
        for (name, inside) in [
            ("image", image(path)),
            ("address", image(&format!("file://{path}"))),
            ("filter", filter),
            ("nested", image(&format!("data:image/svg+xml;base64,{nested}"))),
        ] {
            let text = svg(size, &inside);
            assert_eq!(middle(&draw(&text, &FIT).expect("drawn"))[3], 0, "{name}");
            let leaks = draw_with(Art::Svg, &text, &FIT, ImageHrefResolver::default()).expect("drawn");
            // `usvg` itself refuses the last two and knows no addresses.
            assert_eq!(
                middle(&leaks) == [0, 0, 255, 255],
                matches!(name, "image" | "filter"),
                "{name} by default"
            );
        }
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    #[test]
    fn what_is_embedded_is_drawn_but_nothing_packed() {
        let size = r#"width="10" height="10""#;
        let image = |mime: &str, data: &[u8]| {
            let data = base64::encode(data);
            svg(
                size,
                &format!(r#"<image width="10" height="10" xlink:href="data:{mime};base64,{data}"/>"#),
            )
        };
        let color = |text: &str| middle(&draw(text, &FIT).expect("drawn"));
        assert_eq!(color(&image("image/png", &png([10, 20, 30, 255]))), [30, 20, 10, 255]);
        let green = svg(size, r##"<rect width="10" height="10" fill="#00ff00"/>"##);
        assert_eq!(color(&image("image/svg+xml", green.as_bytes())), [0, 255, 0, 255]);
        // The same, packed: `gzip -n`.
        let packed = |bytes: &[u8]| {
            let mut file = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
            file.extend(miniz_oxide::deflate::compress_to_vec(bytes, 6));
            file.extend([0; 8]);
            file
        };
        assert_eq!(color(&image("image/svg+xml", &packed(green.as_bytes())))[3], 0);
        assert!(draw(&String::from_utf8_lossy(&packed(green.as_bytes())), &FIT).is_err());
    }

    #[test]
    fn it_is_as_large_as_it_says_and_sharp_at_every_scale() {
        let rect = r#"<rect width="100" height="100"/>"#;
        for (attributes, size) in [
            (r#"width="40" height="20""#, (40.0, 20.0)),
            (r#"width="40" viewBox="0 0 10 20""#, (40.0, 80.0)),
            (r#"viewBox="0 0 24 12""#, (320.0, 160.0)),
            (r#"width="100%" height="100%" viewBox="0 0 24 24""#, (320.0, 320.0)),
            (r#"viewBox="0 0 900 600""#, (900.0, 600.0)),
        ] {
            let drawing = draw(&svg(attributes, rect), &FIT).expect("drawn");
            assert_eq!(drawing.size, size, "{attributes}");
            assert_eq!((drawing.width as f32, drawing.height as f32), size);
        }
        let of = |fit: Fit| {
            let drawing = draw(&svg(r#"width="40" height="20""#, rect), &fit).expect("drawn");
            assert_eq!(drawing.pixels.len(), (drawing.width * drawing.height * 4) as usize);
            (drawing.size, drawing.width, drawing.height)
        };
        let size = (40.0, 20.0);
        assert_eq!(of(Fit { scale: 1.5, ..FIT }), (size, 60, 30));
        let narrow = Fit { width: 30, ..FIT };
        assert_eq!(of(Fit { scale: 2.0, ..narrow }), (size, 30, 15));
        let least = Fit { least: 0.9, ..narrow };
        assert_eq!(of(least), (size, 36, 18), "no smaller than that");
        // The largest there is, and one nobody could draw whole.
        let huge = draw(
            &svg(r#"width="1e6" height="1e6""#, rect),
            &Fit {
                width: u32::MAX,
                height: u32::MAX,
                ..FIT
            },
        );
        assert_eq!(huge.expect("drawn").width, 4_000);
        // A graphics card takes no picture of more on one side, and shows nothing of it.
        let endless = Fit {
            width: u32::MAX,
            height: u32::MAX,
            ..FIT
        };
        for (attributes, size) in [
            (r#"width="100" height="32768""#, (50, 16_384)),
            (r#"width="32768" height="100""#, (16_384, 50)),
        ] {
            let drawing = draw(&svg(attributes, rect), &endless).expect("drawn");
            assert_eq!((drawing.width, drawing.height), size);
        }
    }

    /// Black lines on nothing need a ground; what brings its own, or is bright enough, does not.
    #[test]
    fn dark_lines_on_nothing_get_a_ground() {
        let size = r#"width="100" height="100""#;
        for (inside, ground) in [
            (r#"<path d="M10 10L90 90" stroke="black" stroke-width="4"/>"#, true),
            (r##"<path d="M10 10L90 90" stroke="#24292f" stroke-width="4"/>"##, true),
            (r#"<path d="M10 10L90 90" stroke="white" stroke-width="4"/>"#, false),
            (r##"<circle cx="50" cy="50" r="40" fill="#e34c26"/>"##, false),
            (r##"<circle cx="50" cy="50" r="40" fill="#3178c6"/>"##, false),
            (
                r#"<rect width="100" height="100" fill="white"/><path d="M10 10L90 90" stroke="black"/>"#,
                false,
            ),
            (r##"<rect width="100" height="100" fill="#101010"/>"##, false),
            // A coloured sign beside a black word.
            (
                r##"<circle cx="20" cy="50" r="15" fill="#e34c26"/><rect x="50" y="40" width="40" height="15"/>"##,
                true,
            ),
            ("", false),
        ] {
            assert_eq!(
                draw(&svg(size, inside), &FIT).expect("drawn").ground,
                ground,
                "{inside}"
            );
        }
    }

    #[test]
    fn letters_are_drawn_in_the_fonts_of_the_app() {
        let text = r#"<text x="5" y="40" font-size="40" font-family="sans-serif">M</text>"#;
        let drawing = draw(&svg(r#"width="50" height="50""#, text), &FIT).expect("drawn");
        assert!(
            drawing
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[3] > 200)
                .count()
                > 100
        );
    }

    /// Every text of a diagram with the smallest box around its middle.
    fn labels(diagram: &str) -> Vec<(String, usvg::Rect, Option<usvg::Rect>)> {
        fn walk(group: &usvg::Group, texts: &mut Vec<(String, usvg::Rect)>, boxes: &mut Vec<usvg::Rect>) {
            for node in group.children() {
                let bounds = node.abs_bounding_box();
                match node {
                    usvg::Node::Group(group) => walk(group, texts, boxes),
                    usvg::Node::Text(text) => {
                        let words = text.chunks().iter().map(|chunk| chunk.text()).collect();
                        texts.push((words, bounds));
                    }
                    // Not the page itself, and no line.
                    usvg::Node::Path(path) if path.fill().is_some() && bounds.height() > 8.0 => boxes.push(bounds),
                    _ => {}
                }
            }
        }
        let text = crate::diagram::svg(diagram).expect("a diagram");
        let tree = Tree::from_str(&text, &options(Art::Diagram, embedded())).expect("an SVG");
        let (mut texts, mut boxes) = (Vec::new(), Vec::new());
        walk(tree.root(), &mut texts, &mut boxes);
        let around = |text: usvg::Rect| {
            let (x, y) = (text.x() + text.width() / 2.0, text.y() + text.height() / 2.0);
            let inside = |of: &&usvg::Rect| of.left() < x && x < of.right() && of.top() < y && y < of.bottom();
            let size = |of: &usvg::Rect| of.width() * of.height();
            let found = boxes.iter().filter(inside).min_by(|a, b| size(a).total_cmp(&size(b)));
            found.copied()
        };
        texts
            .into_iter()
            .map(|(words, bounds)| (words, bounds, around(bounds)))
            .collect()
    }

    /// AC-FILES-78: the engine's own guess of a width is too small for Geist, and the note stood out of its box.
    #[test]
    fn the_labels_of_a_diagram_are_in_their_boxes() {
        let long = "WWW live window 1 MiB. More than 4 MiB behind: the backlog is dropped, MMM";
        for (diagram, label) in [
            (format!("sequenceDiagram\n  A->>B: x\n  Note over A,B: {long}\n"), long),
            (
                "flowchart LR\n  A[WWWWWWWWWWMMMMM] --> B[b]\n".to_owned(),
                "WWWWWWWWWWMMMMM",
            ),
            (
                "flowchart LR\n  A[WWWWWW] --> B[b]\n  style A font-family:Impact,font-weight:bold\n".to_owned(),
                "WWWWWW",
            ),
            (
                "stateDiagram-v2\n  WWWWWWWWWWMMMMM --> B\n".to_owned(),
                "WWWWWWWWWWMMMMM",
            ),
            (
                "classDiagram\n  class Animal {\n    +String WWWWWWWWWWWWWWWW\n  }\n".to_owned(),
                "+String WWWWWWWWWWWWWWWW",
            ),
            (
                "erDiagram\n  CUSTOMER {\n    string WWWWWWWWWWWWWWWW\n  }\n".to_owned(),
                "WWWWWWWWWWWWWWWW",
            ),
        ] {
            let all = labels(&diagram);
            let (_, text, around) = all
                .iter()
                .find(|(words, ..)| words.contains(label))
                .unwrap_or_else(|| panic!("{label} is not in one piece: {all:?}"));
            let around = around.expect("a box");
            assert!(
                around.left() <= text.left() && text.right() <= around.right(),
                "{diagram}: {text:?} in {around:?}"
            );
        }
    }

    /// AC-FILES-80: what a diagram says of its colours, fonts and limits is not asked, what it gives a part of its own is.
    #[test]
    fn a_diagram_is_in_our_colours_but_for_its_own_parts() {
        let fit = Fit { scale: 1.0, ..FIT };
        let plain = "flowchart LR\n  A[one two] --> B[three]\n";
        let ours = super::draw(Art::Diagram, plain, &fit).expect("drawn");
        assert!(!ours.ground, "it is made for a black page");
        for init in [
            r##"%%{init: {"theme":"default"}}%%"##,
            r##"%%{init: {"theme":"base","themeVariables":{"primaryColor":"#ff0000","fontFamily":"Impact"}}}%%"##,
            r##"%%{init: {"themeCSS":"* { font-family: Impact; fill: red } @import url(http://127.0.0.1/x.css);"}}%%"##,
            r##"%%{init: {"securityLevel":"loose","maxTextSize":99999999,"maxEdges":99999999}}%%"##,
        ] {
            let drawn = super::draw(Art::Diagram, &format!("{init}\n{plain}"), &fit).expect(init);
            assert!(drawn == ours, "{init} changed it");
        }
        let clicks = format!("{plain}  click A href \"https://a.example\" \"tip\"\n  click B call run()\n");
        assert!(super::draw(Art::Diagram, &clicks, &fit).expect("drawn") == ours);
        let green = |drawing: &Drawing| drawing.pixels.as_chunks::<4>().0.contains(&[0, 255, 0, 255]);
        let own = super::draw(Art::Diagram, &format!("{plain}  style A fill:#00ff00\n"), &fit).expect("drawn");
        assert!(green(&own) && !green(&ours));
    }

    #[test]
    fn what_is_no_svg_says_why() {
        for text in ["", "<svg", "<html/>", "text", &svg(r#"width="0" height="0""#, "")] {
            assert!(draw(text, &FIT).is_err(), "{text}");
        }
        let many = svg(r#"width="9" height="9""#, &"<g/>".repeat(NODES_MAX as usize));
        assert_eq!(draw(&many, &FIT), Err("it has too many parts to be drawn".to_owned()));
        // Each stands for ten of the one before.
        let mut entities = String::from("<!DOCTYPE svg [<!ENTITY a0 \"aaaaaaaaaa\">");
        for at in 1..12 {
            entities += &format!("<!ENTITY a{at} \"{}\">", format!("&a{};", at - 1).repeat(10));
        }
        let laughs = format!("{entities}]>{}", svg(r#"width="9" height="9""#, "<text>&a11;</text>"));
        assert!(draw(&laughs, &FIT).is_err());
    }
}
