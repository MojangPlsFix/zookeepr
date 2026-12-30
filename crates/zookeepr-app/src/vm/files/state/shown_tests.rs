use serde_json::json;

use super::*;
use crate::vm::files::ask::Call;
use crate::vm::files::comments::Anchor;
use crate::vm::files::compare::Of;
use crate::vm::files::reply::{Content, Reply};
use crate::vm::files::state::{Showing, Status};

const SHOWN: Showing = Showing { list: None, page: true };

/// The files with `path` of `text` on the page.
fn reading(path: &str, text: &str) -> Files {
    let mut files = Files::new("w", []);
    files.set_status(
        Status {
            git: true,
            comments: true,
            ..Status::default()
        },
        0,
    );
    files.set_live(true, 0);
    files.open_file(path, None, 0);
    files.show(SHOWN, 0);
    answer(&mut files, text);
    files
}

fn answer(files: &mut Files, text: &str) {
    let doc = Arc::new(Doc::plain(text, false));
    files.refresh(0);
    let asks = files.take_asks();
    let read = asks
        .iter()
        .rev()
        .find(|ask| matches!(ask.call, Call::Read(_)))
        .expect("asked");
    files.answer(read, Ok(Reply::Read(Content::Text(doc))), 0);
}

/// Reads what is to be drawn, as the window does.
fn draw(files: &mut Files) -> bool {
    let Some((kind, doc)) = files.undrawn() else {
        return false;
    };
    let page = markdown::read(doc.whole(), &|| false).map(Arc::new);
    let drawn = page.map(|page| (kind == Kind::Markdown).then_some(page));
    files.drawn(&doc, drawn.map_err(str::to_owned));
    true
}

#[test]
fn a_file_is_of_a_kind_by_its_name() {
    let kind = |path: &str, text: &str| Kind::of(path, Some(&Doc::plain(text, false)));
    for path in ["a.md", "docs/A.MD", "x.markdown", "README.md"] {
        assert_eq!(kind(path, ""), Some(Kind::Markdown), "{path}");
    }
    assert_eq!(kind("a/b.SVG", ""), Some(Kind::Svg));
    for path in ["a.mmd", "b/a.Mermaid"] {
        assert_eq!(kind(path, ""), Some(Kind::Diagram), "{path}");
    }
    for path in ["md", "a.mdx", "a.rs", "svg", "a.md.bak", ".md.d/x"] {
        assert_eq!(kind(path, "# A"), None, "{path}");
    }
    for (text, is) in [
        ("# Name\n", true),
        ("see [x](y)\n", true),
        ("```\nx\n```\n", true),
        ("Name\n====\n", false),
        ("#!/bin/sh\n", false),
    ] {
        assert_eq!(kind("README", text).is_some(), is, "{text}");
    }
    assert_eq!(
        serde_json::to_value([Kind::Markdown, Kind::Svg]).expect("JSON"),
        json!(["markdown", "svg"])
    );
}

/// It is drawn once for each text of it, and only while it is looked at as more than its code.
#[test]
fn a_file_is_drawn_once_and_again_when_it_changes() {
    let mut files = reading("a.md", "# A\n");
    assert_eq!(files.look(), Look::Text);
    assert!(draw(&mut files) && !draw(&mut files));
    answer(&mut files, "# A\n");
    assert!(!draw(&mut files), "the same");
    answer(&mut files, "# B\n");
    assert!(draw(&mut files));
    assert_eq!(&*files.shown.text.page().blocks[0].text, "B");
    files.turn_look();
    assert_eq!((files.look(), files.as_code()), (Look::Code, &[Kind::Markdown][..]));
    answer(&mut files, "# C\n");
    assert!(!draw(&mut files), "nobody looks at it");
    files.turn_look();
    assert!(draw(&mut files));
    files.rest();
    answer(&mut files, "# D\n");
    assert!(!draw(&mut files), "not on the screen");
}

/// One that cannot be drawn stays code while it changes, without a flicker, until it can.
#[test]
fn what_cannot_be_drawn_is_code_until_it_can() {
    let mut files = reading("a.md", &">".repeat(1_000));
    draw(&mut files);
    let why = files.undrawable().expect("why").to_owned();
    assert!(why.starts_with("Shown as code: "), "{why}");
    assert_eq!(
        (files.look(), files.file.blocks[0].notes.clone()),
        (Look::Code, vec![why])
    );
    files.turn_look();
    assert!(files.as_code().is_empty() && files.look() == Look::Code);
    answer(&mut files, "# A\n");
    assert_eq!(files.look(), Look::Code, "nothing is known of the new one yet");
    assert!(draw(&mut files));
    assert_eq!((files.look(), files.file.blocks[0].notes.len()), (Look::Text, 0));
    // Another file begins anew.
    answer(&mut files, &">".repeat(1_000));
    draw(&mut files);
    files.open_file("b.md", None, 0);
    assert_eq!((files.look(), files.undrawable()), (Look::Text, None));
}

#[test]
fn a_line_that_is_named_shows_the_code_of_this_file_once() {
    let mut files = reading("a.md", "# A\n\nb\n");
    files.open_file("a.md", Some(3), 0);
    assert_eq!(files.look(), Look::Code);
    assert!(files.as_code().is_empty(), "he chose nothing");
    files.open_file("a.md", None, 0);
    assert_eq!(files.look(), Look::Text);
    // Turned away from the line, it is as he looks at all of them.
    files.open_file("a.md", Some(3), 0);
    files.turn_look();
    assert_eq!((files.look(), files.as_code().len()), (Look::Text, 0));

    // Where he writes on a line he sees it; closed, the code stays until he turns it.
    let anchor = Anchor {
        path: "a.md".into(),
        group: zookeepr_proto::files::ChangeGroup::Unstaged,
        side: crate::vm::files::doc::Side::New,
        first: 3,
        last: 3,
    };
    files.comment_on(anchor);
    assert_eq!(files.look(), Look::Code);
    files.close_writing();
    files.turn_look();
    assert_eq!(files.look(), Look::Text);
}

#[test]
fn a_heading_is_gone_to_once_the_text_is_there() {
    let text: String = (0..50).map(|n| format!("# H{n}\n\nx\n\n")).collect();
    let mut files = Files::new("w", []);
    files.set_live(true, 0);
    files.open_file("a.md", None, 0);
    files.go_to_heading("h7");
    files.show(SHOWN, 0);
    answer(&mut files, &text);
    assert!(draw(&mut files));
    struct Tens;
    impl markdown::view::Measure for Tens {
        fn measure(&mut self, _: usize) -> f32 {
            10.0
        }
        fn guess(&self, _: usize) -> f32 {
            10.0
        }
        fn place(&mut self, _: usize, _: std::ops::Range<usize>) -> (f32, f32) {
            (0.0, 10.0)
        }
    }
    let room = markdown::view::Room {
        width: 100.0,
        height: 100.0,
        text: 13.0,
    };
    assert_eq!(files.shown.text.lay_out(room, &mut Tens)[0], (14, 0.0));
    files.go_to_heading("nowhere");
    assert_eq!(files.shown.text.lay_out(room, &mut Tens)[0], (14, 0.0));
    files.go_to_heading("h2");
    assert_eq!(files.shown.text.lay_out(room, &mut Tens)[0], (4, 0.0));
}

/// A picture is asked for once while it is on its way, as one that a text names; without a core not at all.
#[test]
fn a_picture_is_asked_for_once() {
    let mut files = reading("a.md", "![x](x.png)\n");
    files.take_asks();
    let x = Of::Path("x.png".into());
    files.want_picture(&x);
    files.want_picture(&x);
    let asks = files.take_asks();
    assert_eq!(asks.len(), 1);
    assert_eq!(
        asks[0].params(),
        json!({ "worktree": "w", "path": "x.png", "own": true })
    );
    assert!(files.waits_for_picture(&x) && files.pictured(&x) && !files.pictured(&x));
    files.want_picture(&x);
    files.set_live(false, 0);
    assert!(!files.waits_for_picture(&x));
    files.want_picture(&x);
    assert!(files.take_asks().is_empty());
}

#[test]
fn an_svg_is_drawn_of_the_file_on_the_page_alone() {
    let mut files = reading("a.svg", "<svg/>");
    let (kind, doc) = files.undrawn().expect("to be drawn");
    assert_eq!((kind, files.look()), (Kind::Svg, Look::Drawing));
    files.svg_drawn("other.svg", &doc, Some("it is another".into()));
    assert_eq!(files.undrawable(), None);
    files.svg_drawn("a.svg", &doc, Some("it is broken".into()));
    assert_eq!(files.undrawable(), Some("Shown as code: it is broken"));
}

/// The same text may be read again while it is drawn, and another file may be opened: neither waits for ever.
#[test]
fn a_drawing_ends_for_the_file_that_waits_for_it() {
    let mut files = reading("a.svg", "<svg/>");
    files.undrawn().expect("to be drawn");
    files.svg_drawn("a.svg", &Arc::new(Doc::plain("<svg/>", false)), None);
    assert!(files.is_drawn() && files.undrawn().is_none(), "the same text");

    answer(&mut files, "<svg></svg>");
    let (_, old) = files.undrawn().expect("another text");
    files.open_file("b.md", None, 0);
    answer(&mut files, "# B\n");
    files.drawn(&old, Err("it is broken".into()));
    assert_eq!(files.undrawable(), None, "that was of the other file");
    assert!(draw(&mut files) && files.is_drawn());
}

/// A file with a terminal's colour codes is its lines without them; turned, it is what was written. A line that is named
/// shows in the colours, and a comment quotes the file.
#[test]
fn a_text_with_colour_codes_is_read_without_them() {
    let text = "plain\n\u{1b}[31mred\u{1b}[0m\nlast\n";
    let mut files = Files::new("w", []);
    files.set_status(
        Status {
            git: true,
            comments: true,
            ..Status::default()
        },
        0,
    );
    files.set_live(true, 0);
    files.open_file("build.log", None, 0);
    files.show(SHOWN, 0);
    let asks = files.take_asks();
    let read = asks
        .iter()
        .find(|ask| matches!(ask.call, Call::Read(_)))
        .expect("asked");
    let answer = json!({ "kind": "text", "text": text, "size": text.len() });
    let reply = Reply::of(read, Ok(answer));
    files.answer(read, reply, 0);

    let line = |files: &Files| {
        let doc = files.view().and_then(|view| view.blocks[0].doc.clone()).expect("read");
        doc.text(1).to_owned()
    };
    assert_eq!(
        (files.kind(), files.look(), line(&files).as_str()),
        (Some(Kind::Log), Look::Code, "red")
    );
    assert!(!files.shows_code() && files.turns() && files.undrawn().is_none());

    files.open_file("build.log", Some(2), 0);
    assert_eq!(line(&files), "red", "a line that is named is in the colours");

    assert!(files.comment_here());
    let on = files.comments.open().map(|open| open.anchor.first);
    assert_eq!((on, line(&files).as_str()), (Some(2), "red"));
    files.write("why");
    files.take_asks();
    assert!(files.save_writing());
    let quoted = files.take_asks().into_iter().find_map(|ask| match ask.call {
        Call::AddComment { quote, .. } => Some(quote.code),
        _ => None,
    });
    assert_eq!(
        quoted,
        Some(vec!["\u{1b}[31mred\u{1b}[0m".to_owned()]),
        "as the file has it"
    );

    files.turn_look();
    assert!(files.shows_code());
    assert_eq!(line(&files), "\u{1b}[31mred\u{1b}[0m");
    assert_eq!(files.as_code(), [Kind::Log]);
}

/// Of a file that has no text there is a line that says why, whatever it is called.
#[test]
fn a_file_without_text_says_so_whatever_its_kind() {
    for path in ["a.md", "a.csv", "a.svg", "a.mmd"] {
        let mut files = reading(path, "x");
        assert_ne!(files.look(), Look::Code, "{path}");
        read(&mut files, "");
        assert_eq!(files.look(), Look::Code, "{path}");
        assert_eq!(files.file.blocks[0].notes, ["Empty file"]);
        files.turn_look();
        assert!(
            !files.turns() && files.undrawn().is_none() && files.as_code().is_empty(),
            "{path}"
        );
        answer(&mut files, "y");
        assert_ne!(files.look(), Look::Code, "{path} has text again");
    }
}

/// The core gives `text` for the file on the page.
fn read(files: &mut Files, text: &str) {
    files.refresh(0);
    let asks = files.take_asks();
    let read = asks
        .iter()
        .find(|ask| matches!(ask.call, Call::Read(_)))
        .expect("asked");
    let answer = json!({ "kind": "text", "text": text, "size": text.len() });
    files.answer(read, Reply::of(read, Ok(answer)), 0);
}

#[test]
fn a_log_whose_colours_alone_change_has_the_new_ones() {
    let mut files = reading("build.log", "x");
    let colour = |files: &Files| {
        let block = &files.view().expect("a file").blocks[0];
        block.dress.as_ref().expect("colours").styles(0)[0].1.fg
    };
    read(&mut files, "\u{1b}[31mdone\u{1b}[0m\n");
    let red = colour(&files);
    read(&mut files, "\u{1b}[32mdone\u{1b}[0m\n");
    assert_ne!(colour(&files), red);
}

/// What could not be laid out is something simpler until the file is another: its code, its plain lines, at last a line.
#[test]
fn what_could_not_be_laid_out_is_something_simpler() {
    let notes = |files: &Files| files.view().expect("a file").blocks[0].notes.clone();
    let why = "Shown as code: it cannot be laid out";
    let mut files = reading("a.md", "# A\n");
    draw(&mut files);
    files.broke();
    assert_eq!((files.look(), notes(&files)), (Look::Code, vec![why.to_owned()]));
    answer(&mut files, "# A\n");
    assert!(!draw(&mut files) && files.look() == Look::Code, "the same again");
    files.broke();
    answer(&mut files, "# A\n");
    assert_eq!(notes(&files), ["It cannot be laid out"]);
    answer(&mut files, "# B\n");
    assert!(draw(&mut files) && files.look() == Look::Text, "another one");

    let mut files = reading("build.log", "x");
    let text = "\u{1b}[31mdone\u{1b}[0m\n";
    read(&mut files, text);
    files.broke();
    for _ in 0..2 {
        assert_eq!((files.kind(), notes(&files)), (None, vec![why.to_owned()]));
        read(&mut files, text);
    }
    read(&mut files, "\u{1b}[31mdone\n");
    assert_eq!((files.kind(), notes(&files)), (Some(Kind::Log), Vec::new()));
}
