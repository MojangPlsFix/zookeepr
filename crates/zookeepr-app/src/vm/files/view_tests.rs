use zookeepr_proto::files::{Change, ChangeGroup, ChangeKind, Changes};

use super::super::block::{BINARY, CUT};
use super::super::changes::tests::{change, list};
use super::super::doc::tests::diff;
use super::*;

const M: Metrics = Metrics {
    line: 10.0,
    note: 14.0,
    header: 20.0,
};

pub(super) fn id(path: &str) -> ChangeId {
    ChangeId {
        group: ChangeGroup::Unstaged,
        path: path.to_owned(),
    }
}

/// `lines` lines of which every tenth, from the fifth on, is new.
fn text(lines: usize) -> String {
    let line = |at: usize| {
        if at % 10 == 5 {
            format!("+new {at}\n")
        } else {
            format!(" same {at}\n")
        }
    };
    format!("@@ 1 1\n{}", (0..lines).map(line).collect::<String>())
}

fn doc(path: &str, text: &str) -> (ChangeId, Arc<Doc>) {
    (id(path), Arc::new(Doc::compared(&diff(path, text), 3)))
}

/// The files `a`, `b` and `c` of so many changed lines, 100 px high, nothing of them here yet.
pub(super) fn three(lines: u32) -> CodeView {
    let files = ["a", "b", "c"].map(|path| change(ChangeGroup::Unstaged, path, ChangeKind::Modified, lines, 0));
    let mut view = CodeView::default();
    view.set_size(M, 100.0);
    view.show_changes(&list(files.to_vec()));
    view
}

pub(super) fn arrive(view: &mut CodeView, path: &str, text: &str) {
    view.asked(&[id(path)], 1);
    view.compared(&[id(path)], 1, vec![doc(path, text)], None);
}

/// The text of the first row below the header at the top.
fn top_line(view: &CodeView) -> String {
    let Some(Hit::Row(block, row)) = view.hit(M.header + 1.0) else {
        return "-".into();
    };
    view.text_of(block, row, Side::New).unwrap_or("note").to_owned()
}

/// A file jumped to before the diffs are here comes to the top once there is room below it, unless he scrolled since.
#[test]
fn a_jump_arrives_once_the_files_have_their_length() {
    for scrolled in [false, true] {
        let mut view = three(1);
        view.set_size(M, 500.0);
        assert!(view.jump(&Key::File(id("c")), None));
        assert_eq!(view.position(), 0.0, "all fit so far");
        if scrolled {
            view.scroll_by(0.0);
        }
        for path in ["a", "b", "c"] {
            arrive(&mut view, path, &text(30));
        }
        let top = view.sticky().map(|(at, _)| view.blocks[at].path().to_owned());
        assert_eq!(top.as_deref(), Some(if scrolled { "a" } else { "c" }));
    }
}

/// After a change was staged its lines are gone, and the next one is the next below it, not the first in sight.
#[test]
fn the_next_change_is_found_from_where_one_was() {
    let mut view = three(3);
    view.set_size(M, 1000.0);
    let line = |at: u32, new: bool| format!("{}line {at}\n", if new { "+" } else { " " });
    let of = |new: [bool; 3]| {
        let lines = (1..30).map(|at| line(at, [5, 15, 25].iter().zip(new).any(|(of, new)| *of == at && new)));
        format!("@@ 1 1\n{}", lines.collect::<String>())
    };
    arrive(&mut view, "a", &of([true, true, true]));
    view.step(true);
    view.step(true);
    assert_eq!(view.current(), Some((0, 14..15)));
    arrive(&mut view, "a", &of([true, false, true]));
    assert_eq!(view.current(), None);
    view.step(true);
    assert_eq!(view.current(), Some((0, 24..25)));
}

/// The last file is too short to reach the top; from the list one goes on with its change, not with the first in sight.
#[test]
fn the_next_change_after_a_jump_is_the_files_own() {
    let mut view = three(1);
    view.set_size(M, 1000.0);
    for path in ["a", "b", "c"] {
        arrive(&mut view, path, "@@ 1 1\n+first\n same\n");
    }
    view.jump(&Key::File(id("b")), None);
    assert_eq!(view.current(), None);
    view.step(true);
    assert_eq!(view.current(), Some((1, 0..1)));
    view.step(true);
    assert_eq!(view.current(), Some((2, 0..1)));
}

/// What arrives above the reader, and lines put in before the one he reads, leave him where he is.
#[test]
fn the_line_at_the_top_stays() {
    let mut view = three(60);
    arrive(&mut view, "b", &text(50));
    assert!(view.jump(&Key::File(id("b")), Some(21)));
    let read = top_line(&view);
    arrive(&mut view, "a", &text(500));
    assert_eq!(top_line(&view), read);
    let longer = format!("@@ 1 1\n+one\n+two\n{}", &text(50)[7..]);
    arrive(&mut view, "b", &longer);
    assert_eq!(top_line(&view), read);
    view.set_split(true);
    assert_eq!(top_line(&view), read);
    // The file itself goes: the next one stands there.
    let left = ["a", "c"].map(|path| change(ChangeGroup::Unstaged, path, ChangeKind::Modified, 60, 0));
    view.show_changes(&list(left.to_vec()));
    assert_eq!(view.blocks[view.sticky().expect("a header").0].path(), "c");
}

#[test]
fn rows_in_sight_fill_the_view_and_a_header_is_pushed_out() {
    let mut view = three(5);
    for path in ["a", "b", "c"] {
        arrive(&mut view, path, &text(8));
    }
    let height = view.tops[1];
    assert_eq!(height, 100.0);
    view.scroll_to(90.0);
    let seen = view.seen();
    assert_eq!(
        seen.iter()
            .map(|seen| (seen.block, seen.y, seen.rows.clone()))
            .collect::<Vec<_>>(),
        [(0, -90.0, 7..8), (1, 10.0, 0..7)]
    );
    assert_eq!(view.sticky(), Some((0, -10.0)));
    assert_eq!(view.hit(5.0), Some(Hit::Header(0)));
    assert_eq!(view.hit(15.0), Some(Hit::Header(1)));
    assert_eq!(view.hit(35.0), Some(Hit::Row(1, 0)));
    view.scroll_to(1e9);
    assert_eq!(view.position(), 300.0 - 40.0, "the last file can stand at the top");
    assert!(view.seen().iter().all(|seen| seen.rows.end <= 8));
}

/// Of a large comparison only what is near is asked for, first what is in sight; an answer that was overtaken is dropped.
#[test]
fn diffs_are_asked_for_as_they_come_near() {
    let mut view = three(4_000);
    assert_eq!(view.wanted(), Some((vec![id("a")], 3)));
    view.jump(&Key::File(id("b")), None);
    assert_eq!(view.wanted(), Some((vec![id("b"), id("a")], 3)));
    view.asked(&[id("b"), id("a")], 7);
    assert_eq!(view.wanted(), None);
    // The list changed meanwhile: what is on its way is heard and asked for once more.
    let files = ["a", "b", "c"].map(|path| change(ChangeGroup::Unstaged, path, ChangeKind::Modified, 4_000, 0));
    view.show_changes(&list(files.to_vec()));
    assert_eq!(view.wanted(), None);
    view.compared(&[id("b")], 7, vec![doc("b", &text(20))], None);
    assert!(view.blocks[1].doc.is_some());
    assert_eq!(view.wanted().map(|(ids, _)| ids), Some(vec![id("b"), id("c")]));
    // Opened further, the answer with less no longer counts.
    view.asked(&[id("b")], 8);
    assert!(view.widen(1));
    view.compared(&[id("b")], 8, vec![doc("b", &text(2))], None);
    assert_eq!(view.blocks[1].doc.as_ref().map(|doc| doc.lines.len()), Some(20));
    assert_eq!(view.wanted(), Some((vec![id("b")], 25)));

    let few = three(10);
    assert_eq!(
        few.wanted().map(|(ids, _)| ids.len()),
        Some(3),
        "moved lines are found among all"
    );
}

/// An answer holds so much: a file cut short beside others is asked for alone, and what it is then stays.
#[test]
fn a_file_cut_short_is_asked_for_alone() {
    let mut view = three(5);
    let ids = view.wanted().expect("all").0;
    view.asked(&ids, 1);
    let mut cut = diff("b", &text(8));
    cut.more = true;
    let cut = Arc::new(Doc::compared(&cut, 3));
    let docs = vec![doc("a", &text(8)), (id("b"), Arc::clone(&cut)), doc("c", &text(8))];
    view.compared(&ids, 1, docs, None);
    assert_eq!(view.wanted(), Some((vec![id("b")], 3)));
    view.asked(&[id("b")], 2);
    view.compared(&[id("b")], 2, vec![(id("b"), cut)], None);
    assert_eq!(
        (view.wanted(), view.blocks[1].notes.last().map(String::as_str)),
        (None, Some(CUT))
    );
}

#[test]
fn a_file_that_cannot_be_compared_says_why_and_keeps_what_was_read() {
    let mut view = three(5);
    view.asked(&[id("a")], 1);
    view.compared(&[id("a")], 1, vec![], Some("git failed"));
    assert_eq!(
        (view.blocks[0].notes.clone(), view.blocks[0].rows.len()),
        (vec!["git failed".to_owned()], 1)
    );
    arrive(&mut view, "a", &text(8));
    view.asked(&[id("a")], 2);
    view.compared(&[id("a")], 2, vec![], Some("git failed"));
    assert_eq!(view.blocks[0].rows.len(), 8);
}

/// Every change once, in both directions, over files whose diff is not here yet.
#[test]
fn the_next_change_is_the_next_one_down() {
    let mut view = three(5);
    for path in ["a", "b"] {
        arrive(&mut view, path, &text(30));
    }
    let mut seen = Vec::new();
    while view.step(true) {
        let at = view.current().map(|(block, rows)| (block, rows.start));
        seen.push(at);
        assert!(seen.len() < 20, "{seen:?}");
    }
    let rows = |block| [5, 15, 25].map(|row| Some((block, row)));
    assert_eq!(seen, [&rows(0)[..], &rows(1)[..], &[None]].concat());
    view.step(false);
    assert_eq!(view.current(), Some((1, 25..26)));
    // Scrolled away, it goes on from what is in sight.
    view.scroll_to(0.0);
    view.scroll_by(1.0);
    view.step(true);
    assert_eq!(view.current(), Some((0, 5..6)));
}

#[test]
fn a_selection_is_copied_without_numbers_and_signs_and_outlives_an_update() {
    let mut view = three(5);
    let change = "@@ 1 1\n let a = 1;\n-let b = 2;\n+let b = 3;\n let c;";
    arrive(&mut view, "a", change);
    arrive(&mut view, "b", "@@ 1 1\n+x\n+y");
    let pos = |view: &CodeView, block, row, side, byte| view.pos(block, row, side, byte).expect("a place");
    view.press(pos(&view, 0, 0, Side::New, 4));
    view.extend(pos(&view, 0, 3, Side::New, 3));
    assert_eq!(view.copy().as_deref(), Some("a = 1;\nlet b = 2;\nlet b = 3;\nlet"));
    // Backwards over two files, past their headers.
    view.press(pos(&view, 1, 0, Side::New, 1));
    view.extend(pos(&view, 0, 3, Side::New, 4));
    assert_eq!(view.copy().as_deref(), Some("c;\nx"));
    arrive(&mut view, "a", &format!("@@ 1 1\n+first\n{}", &change[7..]));
    assert_eq!(
        view.copy().as_deref(),
        Some("c;\nx"),
        "the same lines under other numbers"
    );
    view.select(&pos(&view, 0, 0, Side::New, 2), false);
    assert_eq!(view.copy().as_deref(), Some("first"));

    view.set_split(true);
    assert_eq!(view.copy(), None);
    arrive(&mut view, "a", change);
    view.press(pos(&view, 0, 0, Side::Old, 0));
    view.extend(pos(&view, 0, 2, Side::Old, 9));
    assert_eq!(
        view.copy().as_deref(),
        Some("let a = 1;\nlet b = 2;\nlet c;"),
        "one side alone"
    );
    assert!(view.deselect() && !view.deselect());
}

#[test]
fn a_file_alone_has_no_header_and_opens_at_a_line() {
    let mut view = CodeView::default();
    view.set_size(M, 100.0);
    view.show_file("src/a.rs");
    let file: String = (1..=80).map(|at| format!("line {at}\n")).collect();
    view.read(Ok(Arc::new(Doc::plain(&file, false))));
    assert_eq!((view.sticky(), view.total(), view.furthest()), (None, 800.0, 700.0));
    view.show_line(40);
    assert_eq!(view.current(), Some((0, 39..40)));
    let rows = view.seen()[0].rows.clone();
    assert!(rows.contains(&39), "{rows:?}");
    // Read again, it stays; another file begins at its top.
    let read = view.position();
    view.show_file("src/a.rs");
    view.read(Ok(Arc::new(Doc::plain(&file, false))));
    assert_eq!(view.position(), read);
    view.show_file("b");
    assert_eq!(view.position(), 0.0);
    view.read(Err(BINARY.to_owned()));
    assert_eq!(view.blocks[0].notes, [BINARY]);
}

/// Folded into one row, files with other line endings are one line here too.
/// Where the lines do not tell what changed, a line above them does.
#[test]
fn a_change_without_changed_lines_says_what_it_is() {
    use zookeepr_proto::files::Only;
    let of = |only, kind| Change {
        only,
        ..change(ChangeGroup::Unstaged, "a", kind, 0, 0)
    };
    for (change, said) in [
        (
            of(Some(Only::Mode), ChangeKind::Modified),
            "Only the permission to run the file changed",
        ),
        (
            of(Some(Only::Newline), ChangeKind::Modified),
            "Only the newline at the end of the file changed",
        ),
        (
            of(Some(Only::Unknown), ChangeKind::Modified),
            super::super::block::NO_LINES,
        ),
        (of(None, ChangeKind::Added), super::super::block::EMPTY),
        (of(None, ChangeKind::Conflicted), super::super::block::CONFLICT),
    ] {
        let mut view = CodeView::default();
        view.show_changes(&list(vec![change]));
        arrive(&mut view, "a", "");
        assert_eq!(view.blocks[0].notes, [said]);
    }
}

/// One line too long to show is no "No lines changed".
#[test]
fn a_cut_file_says_only_that() {
    let mut view = CodeView::default();
    view.show_changes(&list(vec![change(
        ChangeGroup::Unstaged,
        "a",
        ChangeKind::Modified,
        1,
        1,
    )]));
    let mut cut = diff("a", "");
    cut.more = true;
    view.asked(&[id("a")], 1);
    view.compared(&[id("a")], 1, vec![(id("a"), Arc::new(Doc::compared(&cut, 3)))], None);
    assert_eq!(view.blocks[0].notes, [CUT]);
}

#[test]
fn many_files_with_other_line_endings_are_one_block() {
    use zookeepr_proto::files::{EndingChange, LineEnding};
    let of = |path: &str| Change {
        endings: Some(EndingChange(LineEnding::Crlf, LineEnding::Lf)),
        ..change(ChangeGroup::Unstaged, path, ChangeKind::Modified, 0, 0)
    };
    let mut files = list(["a", "b", "c", "d"].map(of).to_vec());
    let mut view = CodeView::default();
    view.set_size(M, 100.0);
    view.show_changes(&files);
    assert_eq!((view.blocks.len(), view.wanted()), (1, None));
    view.set_split(true);
    assert_eq!(view.blocks[0].notes, ["4 files differ only in line endings"]);
    files.set(Changes {
        files: vec![of("a")],
        more: false,
    });
    view.show_changes(&files);
    arrive(&mut view, "a", "@@ 1 1");
    assert_eq!(view.blocks[0].notes, ["Only the line endings changed, from CRLF to LF"]);
}
