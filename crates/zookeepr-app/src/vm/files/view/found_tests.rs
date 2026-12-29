use super::super::tests::{arrive, id, three};
use super::*;
use crate::vm::files::block::Key;
use crate::vm::files::view::Hit;

fn look(view: &mut CodeView, text: &str) {
    view.look_for(Needle::new(text).as_ref());
}

/// How many there are, which one he is at, and whether files are still to be read.
fn tally(view: &CodeView) -> (usize, Option<usize>, bool) {
    let tally = view.tally();
    (tally.total, tally.at, tally.reading)
}

/// The text of the line he went to, and whether it is in sight below the header and the find line.
fn gone(view: &CodeView) -> Option<(String, bool)> {
    let (at, hit) = view.gone_hit()?;
    let hit = view.blocks[at].hits[hit];
    let seen = |y: f32| {
        matches!(view.hit(y), Some(Hit::Row(block, row)) if block == at
            && Doc::line_of(view.blocks[block].rows[row], Side::New) == Some(hit.line))
    };
    let in_sight = (31..99).any(|y| seen(y as f32));
    Some((view.blocks[at].doc.as_ref()?.text(hit.line).to_owned(), in_sight))
}

const A: &str = "@@ 1 1\n one\n-total\n+Total 2\n end\n";

/// A screen of ten lines on three files of forty.
fn filled(needle_in: &[(&str, u32)]) -> CodeView {
    let mut view = three(1);
    for path in ["a", "b", "c"] {
        let line = |at: u32| match needle_in.contains(&(path, at)) {
            true => format!("+total {path}{at}\n"),
            false => format!("+line {at}\n"),
        };
        arrive(
            &mut view,
            path,
            &format!("@@ 1 1\n{}", (0..40).map(line).collect::<String>()),
        );
    }
    view
}

#[test]
fn it_goes_from_match_to_match_over_the_files_and_round() {
    let mut view = filled(&[("a", 2), ("b", 30), ("c", 5)]);
    look(&mut view, "TOTAL");
    assert_eq!(tally(&view), (3, Some(0), false));
    assert_eq!((gone(&view), view.position()), (Some(("total a2".into(), true)), 0.0));
    let steps = |view: &mut CodeView, forward| {
        (0..3)
            .map(|_| {
                view.step_hit(forward);
                let (text, in_sight) = gone(view).expect("a match");
                assert!(in_sight, "{text}");
                text
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(steps(&mut view, true), ["total b30", "total c5", "total a2"]);
    assert_eq!(steps(&mut view, false), ["total c5", "total b30", "total a2"]);
}

/// Typing on goes no further than it has to: from where he is, not from the match before.
#[test]
fn it_begins_where_he_reads() {
    let mut view = filled(&[("a", 2), ("b", 30), ("c", 5)]);
    let b = Key::File(id("b"));
    view.jump(&b, None);
    look(&mut view, "t");
    look(&mut view, "to");
    assert_eq!(gone(&view).expect("a match").0, "total b30");
    // Without a match he stays, and what fits then is found from there.
    look(&mut view, "tox");
    assert_eq!((tally(&view), gone(&view)), ((0, None, false), None));
    let at = view.position();
    look(&mut view, "total c");
    assert_eq!(gone(&view).expect("a match").0, "total c5");
    assert!(view.position() > at);
    // What is selected is where he is.
    look(&mut view, "");
    let pos = view.pos(0, 2, Side::New, 0).expect("a line");
    view.select(&pos, false);
    look(&mut view, "total");
    assert_eq!(
        (gone(&view).expect("a match").0, view.tally().at),
        ("total a2".into(), Some(0))
    );
}

/// Both sides of a change are looked through, and a line that both have counts once, side by side too.
#[test]
fn removed_lines_are_found_too() {
    let mut view = three(2);
    arrive(&mut view, "a", A);
    for path in ["b", "c"] {
        arrive(&mut view, path, "@@ 1 1\n nothing\n");
    }
    look(&mut view, "total");
    assert_eq!(view.tally().total, 2);
    view.set_split(true);
    look(&mut view, "one");
    let (hits, gone) = view.hits(0, 0);
    assert_eq!(
        (hits, gone),
        (
            &[Found {
                line: 0,
                from: 0,
                to: 3
            }][..],
            Some(0)
        )
    );
    assert_eq!(view.hits(0, 1), (&[][..], None));
    // Closing the line selects what he went to.
    view.select_hit();
    assert_eq!(view.copy().as_deref(), Some("one"));
}

/// The files that nobody read yet are read for it, and none on the way is passed over.
#[test]
fn it_waits_for_the_files_on_the_way() {
    let mut view = three(4_000);
    arrive(&mut view, "a", "@@ 1 1\n nothing\n");
    let asked = |view: &CodeView| {
        view.wanted()
            .map(|(ids, _)| ids.into_iter().map(|id| id.path).collect::<Vec<_>>())
    };
    assert_eq!(asked(&view), None, "far away and folded");
    look(&mut view, "total");
    assert_eq!(asked(&view), Some(vec!["b".to_owned(), "c".to_owned()]));
    assert_eq!(tally(&view), (0, None, true));
    arrive(&mut view, "c", "@@ 1 1\n total c\n");
    assert_eq!(tally(&view), (1, None, true), "there may be one before it");
    arrive(&mut view, "b", "@@ 1 1\n total b\n");
    assert_eq!(tally(&view), (2, Some(0), false));
    assert_eq!(gone(&view).expect("a match").0, "total b");
    // Its file was folded, for its size: it opened, and the others stay.
    let folded: Vec<bool> = view.blocks.iter().map(|block| block.folded.is_some()).collect();
    assert_eq!(folded, [true, false, true]);
}

/// Once he scrolls, a match that comes later does not take him away.
#[test]
fn scrolling_ends_the_wait() {
    let mut view = filled(&[]);
    view.outdate();
    let mut view = {
        let mut fresh = three(40);
        arrive(&mut fresh, "a", &format!("@@ 1 1\n{}", "+x\n".repeat(40)));
        std::mem::swap(&mut view, &mut fresh);
        view
    };
    look(&mut view, "total");
    view.scroll_to(100.0);
    for path in ["b", "c"] {
        arrive(&mut view, path, "@@ 1 1\n total\n");
    }
    assert_eq!((view.position(), tally(&view)), (100.0, (2, None, false)));
    view.step_hit(true);
    assert_eq!(view.tally().at, Some(0));
}

/// The place he is at goes along with its line while an agent writes the file.
#[test]
fn an_edit_above_keeps_the_place() {
    let mut view = three(4);
    arrive(&mut view, "a", "@@ 1 1\n total\n total\n end\n");
    look(&mut view, "total");
    view.step_hit(true);
    arrive(&mut view, "a", "@@ 1 1\n+total\n total\n total\n end\n");
    assert_eq!((view.tally().total, view.tally().at), (3, Some(2)));
    arrive(&mut view, "a", "@@ 1 1\n+total\n total\n sum\n end\n");
    assert_eq!(
        (view.tally().total, view.tally().at),
        (2, Some(1)),
        "the nearest that reads the same"
    );
    arrive(&mut view, "a", "@@ 1 1\n sum\n sum\n end\n");
    assert_eq!((view.tally().total, view.tally().at), (0, None));
}

/// A match far to the right of a long line comes in sight.
#[test]
fn a_long_line_is_scrolled_to_the_side() {
    let mut view = three(1);
    arrive(&mut view, "a", &format!("@@ 1 1\n+{}total\n+total\n", "x".repeat(300)));
    view.scroll_left(0.0, 50.0);
    look(&mut view, "total");
    assert!((255.0..=300.0).contains(&view.left), "{}", view.left);
    view.step_hit(true);
    assert_eq!(view.left, 0.0);
}
