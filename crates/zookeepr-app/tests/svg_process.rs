//! The process that draws an SVG or a diagram (AC-FILES-49, 78, 80): it answers with the pixels, and whatever stands in the file, it ends in time
//! and takes nothing with it.
#![cfg(feature = "gui")]

use std::time::{Duration, Instant};

use zookeepr_app::apart::set_program;
use zookeepr_app::svg::{Art, Drawing, Fit};
use zookeepr_app::svg_sys::{drawn, drawn_within};

const FIT: Fit = Fit {
    scale: 1.0,
    least: 0.0,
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
        Art::Svg,
        &svg(r##"<rect width="900" height="900" fill="#102030"/>"##),
        &Fit { scale: 0.5, ..FIT },
    )
    .expect("drawn");
    assert_eq!((size, ground, width, height), ((900.0, 900.0), false, 450, 450));
    assert_eq!(
        (pixels.len(), &pixels[..4]),
        (450 * 450 * 4, &[0x30, 0x20, 0x10, 0xff][..])
    );
    let why = drawn(Art::Svg, "<svg", &FIT).expect_err("no SVG");
    assert!(why.starts_with("it is no valid SVG"), "{why}");
}

const KINDS: [(&str, &str); 7] = [
    (
        "flowchart",
        "flowchart LR\n  A[one] -->|yes| B{two}\n  subgraph S\n    B --> C((three))\n  end\n",
    ),
    (
        "sequence",
        "sequenceDiagram\n  A->>B: one\n  B-->>A: two\n  Note over A,B: three\n",
    ),
    (
        "state",
        "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Busy: go\n  Busy --> [*]\n",
    ),
    ("class", "classDiagram\n  Animal <|-- Zebra\n  Animal : +eat() void\n"),
    ("er", "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n"),
    (
        "gantt",
        "gantt\n  dateFormat YYYY-MM-DD\n  section A\n  One :a1, 2026-01-01, 3d\n  Two :after a1, 2d\n",
    ),
    ("pie", "pie title Pets\n  \"Dogs\" : 3\n  \"Cats\" : 1\n"),
];

/// AC-FILES-78: every kind, in the real process.
#[test]
fn the_seven_kinds_of_diagrams_are_drawn() {
    start();
    for (name, text) in KINDS {
        let drawing = drawn(Art::Diagram, text, &FIT).unwrap_or_else(|why| panic!("{name}: {why}"));
        let pixels = drawing.pixels.as_chunks::<4>().0;
        let bright = pixels.iter().filter(|pixel| pixel[3] > 128 && pixel[1] > 100).count();
        assert!(bright > 200, "{name}: {bright} pixels of {:?}", drawing.size);
        assert!(!drawing.ground, "{name}");
    }
    let why = drawn(Art::Diagram, "flowchart TD\n  A[one --> B\n", &FIT).expect_err("a mistake");
    assert_eq!(why, "line 2: unterminated node label (missing `]`)");
}

/// AC-FILES-80: whatever stands in a diagram, it is over in time, and the next one is drawn.
#[test]
fn a_hostile_diagram_ends_in_time() {
    start();
    let every = |count: usize| {
        let edges = (0..count).flat_map(|a| (0..count).map(move |b| format!("  n{a} --> n{b}\n")));
        format!("flowchart TD\n{}", edges.collect::<String>())
    };
    let deep = |count: usize| {
        let open: String = (0..count).map(|at| format!("subgraph s{at}\n")).collect();
        format!("flowchart TD\n{open}A --> B\n{}", "end\n".repeat(count))
    };
    let mut slow = 0;
    for (name, text) in [
        ("every node to every other", every(90)),
        ("subgraphs in subgraphs", deep(5_000)),
        (
            "a long sequence",
            format!("sequenceDiagram\n{}", "  A->>B: x\n".repeat(20_000)),
        ),
        (
            "states in states",
            format!(
                "stateDiagram-v2\n{}{}",
                "state a {\n".repeat(5_000),
                "}\n".repeat(5_000)
            ),
        ),
        ("brackets", format!("flowchart TD\n  A{}", "[".repeat(200_000))),
        ("a wide label", format!("flowchart TD\n  A[{}]\n", "W".repeat(200_000))),
        (
            "years of tasks",
            "gantt\n  dateFormat YYYY-MM-DD\n  a :a, 0001-01-01, 9999999d\n".to_owned(),
        ),
    ] {
        let started = Instant::now();
        let end = drawn_within(Art::Diagram, &text, &FIT, Duration::from_millis(800));
        let took = started.elapsed();
        assert!(took < Duration::from_secs(5), "{name}: {took:?}");
        eprintln!("{name}: {took:?} {:?}", end.map(|drawing| drawing.size));
        slow += usize::from(took >= Duration::from_millis(800));
    }
    assert!(slow > 0, "none was ended: the limit was not tried");
    assert!(drawn(Art::Diagram, KINDS[0].1, &FIT).is_ok());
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
        let end = drawn_within(Art::Svg, &text, &FIT, Duration::from_millis(800));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{name}: {:?}",
            started.elapsed()
        );
        if name != "nested" {
            assert!(end.is_err(), "{name} was drawn after all: it proves nothing");
        }
    }
    assert!(drawn(Art::Svg, &svg(""), &FIT).is_ok());
}

/// Whoever starts the app may ignore the end of its children (a window manager's autostart). The app then never learnt how a
/// program ended, and played a sound with every player there is. Seen in the drawing process: it needs no screen.
#[cfg(target_os = "linux")]
#[test]
fn the_app_hears_how_its_programs_end() {
    let mut app = std::process::Command::new("sh")
        .args([
            "-c",
            "trap '' CHLD; exec \"$0\" \"$1\"",
            env!("CARGO_BIN_EXE_zookeepr-app"),
        ])
        .arg(zookeepr_app::svg_sys::FLAG)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // The shell comes first, and does not ignore it from its first moment on.
    let ignores = || {
        let runs = std::fs::read_link(format!("/proc/{}/exe", app.id())).unwrap();
        if runs != std::path::Path::new(env!("CARGO_BIN_EXE_zookeepr-app")) {
            return true;
        }
        let status = std::fs::read_to_string(format!("/proc/{}/status", app.id())).unwrap();
        let mask = status.lines().find_map(|line| line.strip_prefix("SigIgn:")).unwrap();
        u64::from_str_radix(mask.trim(), 16).unwrap() & (1 << 16) != 0
    };
    let start = Instant::now();
    while ignores() && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let still = ignores();
    app.kill().unwrap();
    app.wait().unwrap();
    assert!(!still, "the app still ignores the end of its children");
}
