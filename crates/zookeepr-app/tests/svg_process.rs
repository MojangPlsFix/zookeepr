//! The process that draws an SVG (AC-FILES-49): it answers with the pixels, and whatever stands in the file, it ends in time
//! and takes nothing with it.
#![cfg(feature = "gui")]

use std::time::{Duration, Instant};

use zookeepr_app::apart::set_program;
use zookeepr_app::svg::{Drawing, Fit};
use zookeepr_app::svg_sys::{drawn, drawn_within};

const FIT: Fit = Fit {
    scale: 1.0,
    width: 1_000,
    height: 1_000,
};

fn svg(inside: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="900" height="900">{inside}</svg>"#
    )
}

fn start() {
    set_program(env!("CARGO_BIN_EXE_zookeepr-app").into());
}

#[test]
fn it_answers_with_the_pixels_or_with_the_reason() {
    start();
    let Drawing {
        size,
        ground,
        width,
        height,
        pixels,
    } = drawn(
        &svg(r##"<rect width="900" height="900" fill="#102030"/>"##),
        &Fit { scale: 0.5, ..FIT },
    )
    .expect("drawn");
    assert_eq!((size, ground, width, height), ((900.0, 900.0), false, 450, 450));
    assert_eq!(
        (pixels.len(), &pixels[..4]),
        (450 * 450 * 4, &[0x30, 0x20, 0x10, 0xff][..])
    );
    let why = drawn("<svg", &FIT).expect_err("no SVG");
    assert!(why.starts_with("it is no valid SVG"), "{why}");
}

/// Each would take minutes, hours or all of the memory: the process is ended, and the app that asked goes on.
#[test]
fn a_hostile_file_ends_in_time() {
    start();
    // Each uses the one before ten times.
    let mut uses = String::from(r#"<g id="a0"><path d="M0 0h9v9"/></g>"#);
    for at in 1..9 {
        let ten = format!(r##"<use xlink:href="#a{}"/>"##, at - 1).repeat(10);
        uses += &format!(r#"<g id="a{at}">{ten}</g>"#);
    }
    let blurs = r#"<feTurbulence baseFrequency="0.01" numOctaves="9"/><feMorphology operator="dilate" radius="400"/>"#
        .repeat(200);
    let filter = format!(r##"<filter id="f">{blurs}</filter><rect width="900" height="900" filter="url(#f)"/>"##);
    let markers = format!(
        r##"<marker id="m" markerWidth="9" markerHeight="9">{}</marker><path marker-mid="url(#m)" d="M0 0{}"/>"##,
        "<path d='M0 0h1v1'/>".repeat(3_000),
        "L1 1L2 2".repeat(20_000)
    );
    let nested = format!("{}{}", "<g opacity='.9'>".repeat(900), "</g>".repeat(900));
    for (name, inside) in [
        ("uses", uses),
        ("filter", filter),
        ("markers", markers),
        ("nested", nested),
    ] {
        let text = svg(&inside);
        let started = Instant::now();
        let end = drawn_within(&text, &FIT, Duration::from_millis(800));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{name}: {:?}",
            started.elapsed()
        );
        if name != "nested" {
            assert!(end.is_err(), "{name} was drawn after all: it proves nothing");
        }
    }
    assert!(drawn(&svg(""), &FIT).is_ok());
}
