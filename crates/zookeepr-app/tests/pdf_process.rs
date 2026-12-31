//! The process that draws the pages of a PDF (AC-FILES-74): whatever stands in the file, it answers or ends in time, takes
//! nothing with it, and the next file is drawn.
#![cfg(feature = "gui")]

use std::time::{Duration, Instant};

use proptest::prelude::*;
use zookeepr_app::apart::set_program;
use zookeepr_app::pdf_sys::{Failure, Reader};

const REPORT: &[u8] = include_bytes!("ui/fixtures/files/handbook/main/docs/report.pdf");
const LOCKED: &[u8] = include_bytes!("fixtures/pdf/locked.pdf");
const JAPAN: &[u8] = include_bytes!("fixtures/pdf/japan.pdf");

fn open(data: &[u8]) -> Result<(Reader, Vec<(f32, f32)>), String> {
    set_program(env!("CARGO_BIN_EXE_zookeepr-app").into());
    Reader::open(data, |_| {})
}

/// A PDF of one page that draws `content` with `more` in its resources and the objects `others` from number 5 on.
fn page(size: &str, content: &str, more: &str, others: &[String]) -> Vec<u8> {
    let mut file = format!(
        "%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
         3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [{size}] /Contents 4 0 R /Resources << {more} >> >>\nendobj\n\
         4 0 obj\n<< /Length {} >>\nstream\n{content}\nendstream\nendobj\n",
        content.len()
    );
    for (at, other) in others.iter().enumerate() {
        file += &format!("{} 0 obj\n{other}\nendobj\n", at + 5);
    }
    // Without a table of its objects, as one that was mended by hand: they are looked for.
    (file + "trailer\n<< /Root 1 0 R >>\n%%EOF\n").into_bytes()
}

fn dark(pixels: &[u8]) -> usize {
    pixels.as_chunks::<4>().0.iter().filter(|pixel| pixel[1] < 100).count()
}

#[test]
fn it_gives_the_pages_as_wide_as_they_are_asked_for() {
    let (mut reader, sizes) = open(REPORT).expect("opened");
    assert_eq!(sizes, [(595.0, 842.0), (595.0, 842.0), (842.0, 595.0)]);
    for (page, size) in [(2, (400, 283)), (0, (400, 566)), (0, (100, 142))] {
        let drawn = reader.draw(page, size.0).expect("drawn");
        assert_eq!((drawn.width, drawn.height), size);
        assert_eq!(drawn.pixels.len(), (size.0 * size.1 * 4) as usize);
        assert_eq!(&drawn.pixels[..4], [255; 4], "white where nothing is");
    }
    // Text in a font that is only named.
    let drawn = reader.draw(0, 595).expect("drawn");
    let title = 595 * 4 * 80..595 * 4 * 110;
    assert!(dark(&drawn.pixels[title]) > 300, "the title");
    let failure = reader.draw(3, 400).expect_err("no such page");
    assert!(!failure.gone);
    assert!(reader.draw(1, 400).is_ok(), "the others are drawn all the same");
}

#[test]
fn it_says_why_there_is_nothing() {
    let why = |data: &[u8]| open(data).map(|_| ()).expect_err("refused");
    assert_eq!(why(LOCKED), "it has a password");
    for data in [&b""[..], b"text", &REPORT[..300]] {
        assert_eq!(why(data), "it is broken or no PDF");
    }
    assert!(open(JAPAN).is_ok_and(|(mut reader, _)| reader.draw(0, 300).is_ok()));
}

/// Pages that would take hours, all of the memory or the whole stack.
#[test]
fn a_hostile_page_ends_in_time_and_takes_no_other_along() {
    let form = |inside: &str, forms: &str| {
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 600 800] /Resources << /XObject << {forms} >> >> /Length {} >>\nstream\n{inside}\nendstream",
            inside.len()
        )
    };
    // Each draws the next one twenty times.
    let forms: Vec<String> = (0..9)
        .map(|at| form(&"/A Do ".repeat(20), &format!("/A {} 0 R", at + 6)))
        .chain([form("0 0 m 600 800 l S", "")])
        .collect();
    let own = [form("/A Do /A Do", "/A 5 0 R")];
    let image = "<< /Type /XObject /Subtype /Image /Width 60000 /Height 60000 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length 1 >>\nstream\nx\nendstream".to_owned();
    let usual = "0 0 600 800";
    for (name, data) in [
        ("forms", page(usual, "/A Do", "/XObject << /A 5 0 R >>", &forms)),
        ("itself", page(usual, "/A Do", "/XObject << /A 5 0 R >>", &own)),
        (
            "image",
            page(usual, "600 0 0 800 0 0 cm /A Do", "/XObject << /A 5 0 R >>", &[image]),
        ),
        ("states", page(usual, &"q ".repeat(3_000_000), "", &[])),
        ("arrays", page(usual, &"[".repeat(3_000_000), "", &[])),
        ("size", page("0 0 1e38 1e38", "0 0 m 9 9 l S", "", &[])),
        ("thin", page("0 0 1 1000000", "0 0 m 9 9 l S", "", &[])),
        ("none", page("0 0 0 0", "0 0 m 9 9 l S", "", &[])),
    ] {
        let started = Instant::now();
        if let Ok((mut reader, sizes)) = open(&data) {
            assert!(
                sizes
                    .iter()
                    .all(|(wide, high)| *wide >= 1.0 && *high >= 1.0 && high / wide <= 50.0),
                "{name}: {sizes:?}"
            );
            let drawn = reader.draw_within(0, 3_000, Duration::from_millis(1_500));
            if let Ok(drawn) = &drawn {
                assert!(
                    drawn.pixels.len() <= 4 * 12_100_000 && drawn.width.max(drawn.height) <= 8_192,
                    "{name}"
                );
            }
            if name == "forms" {
                assert!(matches!(drawn, Err(Failure { gone: true, .. })), "it proves nothing");
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(12),
            "{name}: {:?}",
            started.elapsed()
        );
    }
    let (mut reader, _) = open(REPORT).expect("opened");
    assert!(reader.draw(0, 400).is_ok());
}

/// Ended while it draws, as when he leaves the page, it answers at once.
#[test]
fn it_ends_when_it_is_told_to() {
    set_program(env!("CARGO_BIN_EXE_zookeepr-app").into());
    let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 600 800] /Resources << /XObject << /A NEXT 0 R >> >> /Length 100 >>\nstream\n/A Do /A Do /A Do /A Do /A Do /A Do /A Do /A Do /A Do /A Do /A Do /A Do /A Do /A Do /A Do /A Do \nendstream";
    let forms: Vec<String> = (0..12).map(|at| form.replace("NEXT", &(at + 6).to_string())).collect();
    let mut ends = Vec::new();
    let data = page("0 0 600 800", "/A Do", "/XObject << /A 5 0 R >>", &forms);
    let (mut reader, _) = Reader::open(&data, |end| ends.push(end)).expect("opened");
    let end = ends.pop().expect("told how to end it");
    std::thread::scope(|scope| {
        let drawing = scope.spawn(move || reader.draw(0, 600));
        std::thread::sleep(Duration::from_millis(50));
        let started = Instant::now();
        end.now();
        let drawn = drawing.join().expect("no panic");
        assert!(drawn.is_err_and(|failure| failure.gone));
        assert!(started.elapsed() < Duration::from_secs(2));
    });
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, failure_persistence: None, ..ProptestConfig::default() })]

    /// Cut off anywhere, with bytes changed anywhere: an answer in time, whatever it is.
    #[test]
    fn a_broken_file_is_answered(cut in 0..REPORT.len(), changes in prop::collection::vec((0..REPORT.len(), any::<u8>()), 0..40), whole in any::<bool>()) {
        let mut data = REPORT.to_vec();
        for (at, byte) in changes {
            data[at] = byte;
        }
        if !whole {
            data.truncate(cut);
        }
        let started = Instant::now();
        if let Ok((mut reader, sizes)) = open(&data) {
            for page in 0..sizes.len().min(3) as u32 {
                if reader.draw(page, 200).is_err_and(|failure| failure.gone) {
                    break;
                }
            }
        }
        prop_assert!(started.elapsed() < Duration::from_secs(20));
    }
}
