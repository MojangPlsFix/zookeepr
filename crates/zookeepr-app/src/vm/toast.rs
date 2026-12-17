//! A toast's platform encodings (M3.U9; D28a): the Windows toast XML, the freedesktop body, the `file://` URI of
//! the Huddle image, and that image itself.
//!
//! The image is drawn from the hand-drawn 16 px Huddle grid (`metrics.logo.tray_16`) at 4× with nearest-neighbour
//! scaling, white on the app's `#000` with a two-cell margin: monochrome like the tray mark, and legible on light
//! and dark notification surfaces alike. The release zip's `icons\zookeepr-toast.png` (M5.B5) replaces it on
//! Windows when present.

use crate::vm::attention::{Route, Toast};
use crate::vm::tray::{Grid, ICON_SIZE};

/// Pixels per grid cell in the image.
const SCALE: usize = 4;
/// The plate around the mark, in grid cells.
const MARGIN: usize = 2;
/// The image's side in pixels.
pub const ICON_PX: usize = (MARGIN + ICON_SIZE + MARGIN) * SCALE;

/// `text` with the five XML specials escaped, for element text and attribute values alike.
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// The `ToastGeneric` XML of `toast`: title, body, attribution, and on the `appLogoOverride` route the image at
/// `logo` (a `file://` URI).
pub fn toast_xml(toast: &Toast, logo: &str) -> String {
    let mut xml = String::from(r#"<toast><visual><binding template="ToastGeneric">"#);
    for text in [&toast.title, &toast.body] {
        xml.push_str(&format!("<text>{}</text>", xml_escape(text)));
    }
    if let Some(attribution) = &toast.attribution {
        xml.push_str(&format!(
            r#"<text placement="attribution">{}</text>"#,
            xml_escape(attribution)
        ));
    }
    if toast.route == Route::AppLogoOverride {
        xml.push_str(&format!(
            r#"<image placement="appLogoOverride" src="{}"/>"#,
            xml_escape(logo)
        ));
    }
    xml.push_str("</binding></visual></toast>");
    xml
}

/// The freedesktop body: freedesktop notifications have no attribution line, so it follows the body on its own line.
pub fn fdo_body(toast: &Toast) -> String {
    match &toast.attribution {
        Some(attribution) => format!("{}\n{attribution}", toast.body),
        None => toast.body.clone(),
    }
}

/// The `file://` URI of an absolute `path` (`/home/a/x.png`, `C:\Users\a b\x.png`): forward slashes, and every
/// byte other than an unreserved character, `/` or `:` percent-encoded.
pub fn file_uri(path: &str) -> String {
    let path = path.replace('\\', "/");
    let mut uri = String::from(if path.starts_with('/') { "file://" } else { "file:///" });
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// The Huddle image as an 8-bit greyscale PNG of [`ICON_PX`]² pixels.
pub fn huddle_png(grid: &Grid) -> Vec<u8> {
    let side = u32::try_from(ICON_PX).unwrap_or(u32::MAX);
    let mut raw = Vec::with_capacity(ICON_PX * (ICON_PX + 1));
    for y in 0..ICON_PX {
        // Filter type 0 (none) for every scanline.
        raw.push(0);
        for x in 0..ICON_PX {
            let cell = |at: usize| (at / SCALE).checked_sub(MARGIN).filter(|&c| c < ICON_SIZE);
            let on = matches!((cell(x), cell(y)), (Some(cx), Some(cy)) if grid[cy][cx]);
            raw.push(if on { 0xff } else { 0x00 });
        }
    }
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&side.to_be_bytes());
    ihdr.extend_from_slice(&side.to_be_bytes());
    // Bit depth 8, colour type 0 (greyscale), deflate, adaptive filtering, no interlace.
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 9));
    chunk(&mut png, b"IEND", &[]);
    png
}

/// Appends one PNG chunk: length, type, data, CRC-32 of type and data.
fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
    png.extend_from_slice(&len.to_be_bytes());
    let start = png.len();
    png.extend_from_slice(kind);
    png.extend_from_slice(data);
    let crc = crc32(&png[start..]);
    png.extend_from_slice(&crc.to_be_bytes());
}

/// CRC-32 (ISO 3309, reflected polynomial `0xEDB88320`), as PNG chunks use it.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::attention::Kind;
    use crate::vm::tray::{TRAY_16_SVG, parse_grid};

    fn toast(route: Route, attribution: Option<&str>) -> Toast {
        Toast {
            id: 1,
            kind: Kind::Blocked,
            env: "wsl:Ubuntu".into(),
            terminal: Some("t1".into()),
            title: "ui-mockups needs input".into(),
            body: "Allow <edit> to \"docs/PLAN.md\" & 'more'?".into(),
            attribution: attribution.map(str::to_owned),
            route,
        }
    }

    #[test]
    fn toast_xml_escapes_and_follows_the_route() {
        let attribution = Some("Claude Code · zookeepr · WSL · Ubuntu");
        let logo = "file:///C:/zk/zookeepr-toast.png";
        assert_eq!(
            toast_xml(&toast(Route::AumidIconUri, attribution), logo),
            "<toast><visual><binding template=\"ToastGeneric\"><text>ui-mockups needs input</text>\
             <text>Allow &lt;edit&gt; to &quot;docs/PLAN.md&quot; &amp; &apos;more&apos;?</text>\
             <text placement=\"attribution\">Claude Code · zookeepr · WSL · Ubuntu</text></binding></visual></toast>"
        );
        let xml = toast_xml(&toast(Route::AppLogoOverride, None), "file:///a&b.png");
        assert!(!xml.contains("attribution"), "{xml}");
        assert!(
            xml.ends_with(
                "<image placement=\"appLogoOverride\" src=\"file:///a&amp;b.png\"/></binding></visual></toast>"
            ),
            "{xml}"
        );
        assert!(!toast_xml(&toast(Route::FdoAppIcon, None), logo).contains("image"));
    }

    #[test]
    fn fdo_body_puts_the_attribution_on_its_own_line() {
        let with = toast(Route::FdoAppIcon, Some("Codex · zookeepr · Linux"));
        assert_eq!(fdo_body(&with), format!("{}\nCodex · zookeepr · Linux", with.body));
        let without = toast(Route::FdoAppIcon, None);
        assert_eq!(fdo_body(&without), without.body);
    }

    #[test]
    fn file_uris_for_both_platforms() {
        assert_eq!(
            file_uri("/home/zk/.local/state/zookeepr-toast.png"),
            "file:///home/zk/.local/state/zookeepr-toast.png"
        );
        assert_eq!(
            file_uri(r"C:\Users\Ana María\AppData\Local\zookeepr\zookeepr-toast.png"),
            "file:///C:/Users/Ana%20Mar%C3%ADa/AppData/Local/zookeepr/zookeepr-toast.png"
        );
        assert_eq!(file_uri("/tmp/a#b%c?d~e_f-g"), "file:///tmp/a%23b%25c%3Fd~e_f-g");
    }

    #[test]
    fn crc32_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    /// The image is a valid PNG whose pixels are the 16 px Huddle grid at 4× inside a two-cell `#000` margin.
    #[test]
    fn huddle_png_is_the_grid_at_4x() {
        let grid = parse_grid(TRAY_16_SVG).expect("grid");
        let png = huddle_png(&grid);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let mut at = 8;
        let mut chunks = Vec::new();
        while at < png.len() {
            let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            let body = &png[at + 4..at + 8 + len];
            let crc = u32::from_be_bytes(png[at + 8 + len..at + 12 + len].try_into().unwrap());
            assert_eq!(crc, crc32(body), "chunk CRC");
            chunks.push((body[..4].to_vec(), body[4..].to_vec()));
            at += 12 + len;
        }
        let kinds: Vec<&[u8]> = chunks.iter().map(|(k, _)| k.as_slice()).collect();
        assert_eq!(kinds, [b"IHDR".as_slice(), b"IDAT", b"IEND"]);
        let side = (ICON_PX as u32).to_be_bytes();
        assert_eq!(chunks[0].1, [&side[..], &side[..], &[8, 0, 0, 0, 0]].concat());
        assert_eq!(ICON_PX, 80);
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&chunks[1].1).expect("zlib");
        assert_eq!(raw.len(), ICON_PX * (ICON_PX + 1));
        let mut lit = 0;
        for y in 0..ICON_PX {
            let row = &raw[y * (ICON_PX + 1)..(y + 1) * (ICON_PX + 1)];
            assert_eq!(row[0], 0, "filter byte");
            for x in 0..ICON_PX {
                let inside = (8..72).contains(&x) && (8..72).contains(&y);
                let want = inside && grid[(y - 8) / 4][(x - 8) / 4];
                assert_eq!(row[1 + x], if want { 0xff } else { 0 }, "pixel {x},{y}");
                lit += usize::from(want);
            }
        }
        let cells = grid.iter().flatten().filter(|&&c| c).count();
        assert_eq!(lit, cells * 16);
        assert!(cells > 0);
    }
}
