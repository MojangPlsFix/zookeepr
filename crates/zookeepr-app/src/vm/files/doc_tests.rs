use zookeepr_proto::files::{ChangeGroup, ChangeId, DiffLine, Hunk};

use super::*;

/// `text` for [`diff`] of a file whose lines can be staged alone.
pub(crate) fn stamped(text: &str) -> String {
    format!("!s\n{text}")
}

/// A diff from lines as git prints them; `@@ 5 7` starts a hunk, `>` is an added line that was moved here.
pub(crate) fn diff(path: &str, text: &str) -> FileDiff {
    let mut hunks: Vec<Hunk> = Vec::new();
    let (stamp, text) = match text.strip_prefix("!s\n") {
        Some(text) => (Some("s".to_owned()), text),
        None => (None, text),
    };
    for line in text.lines() {
        if let Some(starts) = line.strip_prefix("@@ ") {
            let (old, new) = starts.split_once(' ').expect("two numbers");
            hunks.push(Hunk {
                old_start: old.parse().expect("a number"),
                new_start: new.parse().expect("a number"),
                title: String::new(),
                lines: Vec::new(),
            });
            continue;
        }
        let kind = match &line[..1] {
            "+" | ">" => LineKind::Added,
            "-" => LineKind::Removed,
            _ => LineKind::Same,
        };
        hunks.last_mut().expect("a hunk").lines.push(DiffLine {
            kind,
            text: line[1..].to_owned(),
            moved: line.starts_with('>'),
            no_newline: false,
        });
    }
    FileDiff {
        id: ChangeId {
            group: ChangeGroup::Unstaged,
            path: path.to_owned(),
        },
        hunks,
        binary: false,
        more: false,
        ended: false,
        stamp,
    }
}

fn shown(doc: &Doc, split: bool) -> Vec<String> {
    let line = |line: u32| doc.text(line).to_owned();
    let rows = doc.rows(split).into_iter().map(|row| match row {
        Row::Line(at) => {
            let of = &doc.lines[at as usize];
            format!("{} {} {}", of.old, of.new, line(at))
        }
        Row::Both(old, new) => format!("{} | {}", old.map_or("~".into(), line), new.map_or("~".into(), line)),
        Row::Gap(gap) => format!("... {:?}", doc.gaps[gap as usize].lines),
        Row::Note(_) | Row::Remark(_) => panic!("no line of the file: {row:?}"),
    });
    rows.collect()
}

/// Numbers count on both sides, what is left out is counted, and the end of a file is known where the context runs out.
#[test]
fn lines_have_their_numbers_and_gaps_their_size() {
    let text = "@@ 3 3\n a\n-old\n+new\n+more\n b\n@@ 20 21\n c\n+d";
    let doc = Doc::compared(&diff("f", text), 1);
    assert_eq!(
        shown(&doc, false),
        [
            "... Some(2)",
            "3 3 a",
            "4 0 old",
            "0 4 new",
            "0 5 more",
            "5 6 b",
            "... Some(14)",
            "20 21 c",
            "0 22 d"
        ]
    );
    let open = Doc::compared(&diff("f", "@@ 1 1\n-a\n+b\n c\n"), 1);
    assert_eq!(
        shown(&open, false).last().map(String::as_str),
        Some("... None"),
        "the file may go on"
    );
    let whole = Doc::compared(&diff("f", "@@ 1 1\n-a\n+b\n c\n"), 3);
    assert_eq!(shown(&whole, false).len(), 3);
    let new = Doc::compared(&diff("f", "@@ 0 1\n+a\n+b"), 3);
    assert_eq!(shown(&new, true), ["~ | a", "~ | b"]);
    assert_eq!((doc.digits(), new.digits()), (2, 1));
}

/// A line stands beside the one it became, also when lines were put before it.
#[test]
fn a_line_stands_beside_what_it_became() {
    let text = "@@ 1 1\n-export async function getJson(path) {\n+const MAX_RETRIES = 2;\n+\n+export async function getJson(path, attempt = 0) {\n same";
    let doc = Doc::compared(&diff("f", text), 3);
    assert_eq!(
        shown(&doc, true),
        [
            "~ | const MAX_RETRIES = 2;",
            "~ | ",
            "export async function getJson(path) { | export async function getJson(path, attempt = 0) {",
            "same | same"
        ]
    );
    // Lines with nothing in common are no pair, yet stand beside each other.
    let doc = Doc::compared(&diff("f", "@@ 1 1\n-alpha\n-beta\n+123"), 3);
    assert_eq!(doc.lines[0].pair, None);
    assert_eq!(shown(&doc, true), ["alpha | 123", "beta | ~"]);
}

#[test]
fn every_line_is_in_the_rows_once_whatever_the_change_looks_like() {
    let long: String = (0..60).map(|i| format!("-a{i} x\n+a{i} y\n")).collect::<String>();
    let block: String = (0..40)
        .map(|i| format!("-a{i} x\n"))
        .chain((0..41).map(|i| format!("+a{i} y\n")))
        .collect();
    for text in [long, block, "-x\n-y\n+x1\n a\n+b\n-c".into()] {
        let doc = Doc::compared(&diff("f", &format!("@@ 1 1\n{text}")), 9);
        for side in [Side::Old, Side::New] {
            let kinds = |line: &u32| match doc.lines[*line as usize].kind {
                LineKind::Same => true,
                LineKind::Removed => side == Side::Old,
                LineKind::Added => side == Side::New,
            };
            let all: Vec<u32> = (0..doc.lines.len() as u32).filter(kinds).collect();
            let rows = doc.rows(true);
            let shown: Vec<u32> = rows.iter().filter_map(|row| Doc::line_of(*row, side)).collect();
            assert_eq!(shown, all, "{side:?} of {text}");
        }
    }
}

#[test]
fn a_file_is_all_lines() {
    let doc = Doc::plain("a\r\n\nb", false);
    assert_eq!(shown(&doc, false), ["1 1 a", "2 2 ", "3 3 b"]);
    assert!(doc.lines[2].no_newline);
    assert_eq!(
        (doc.at(Side::New, 2), doc.at(Side::New, 9), doc.at(Side::New, 0)),
        (Some(1), Some(2), None)
    );
    assert!(Doc::plain("", false).lines.is_empty());
}

/// What would hide or turn code around is seen, and a place on the screen leads to the byte it shows.
#[test]
fn a_drawn_line_hides_nothing_and_keeps_its_places() {
    let line = "\ta\u{202e}b\x07é\t.";
    let drawn = Drawn::of(line);
    assert_eq!(drawn.text, "    a\u{fffd}b␇é   .");
    for (byte, _) in line.char_indices().chain([(line.len(), ' ')]) {
        assert_eq!(drawn.byte(drawn.place(byte)), byte, "{byte}");
    }
    assert_eq!(
        (drawn.byte(1), drawn.byte(3)),
        (0, 1),
        "a tab is left or right of the pointer"
    );
    let plain = Drawn::of("let x = 1;");
    assert_eq!(
        (plain.place(4), plain.byte(4), plain.text.as_str()),
        (4, 4, "let x = 1;")
    );
    let long = Drawn::of(&"x".repeat(1 << 20));
    assert_eq!(long.text.chars().count(), COLUMNS_MAX + 1);
}
