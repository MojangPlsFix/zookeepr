use super::*;
use crate::vm::markdown;

/// Every block is as high as its text says, and a guess is 10.
struct Heights<'a> {
    page: Arc<Page>,
    measured: &'a mut Vec<usize>,
}

impl Measure for Heights<'_> {
    fn measure(&mut self, at: usize) -> f32 {
        self.measured.push(at);
        self.page.blocks[at]
            .text
            .split(' ')
            .next()
            .and_then(|height| height.parse().ok())
            .unwrap_or(20.0)
    }

    fn guess(&self, _: usize) -> f32 {
        10.0
    }

    /// Lines 10 high of 10 bytes each.
    fn place(&mut self, _: usize, range: Range<usize>) -> (f32, f32) {
        ((range.start / 10 * 10) as f32, 10.0)
    }
}

const ROOM: Room = Room {
    width: 100.0,
    height: 100.0,
    text: 14.0,
};

/// A view of one block for each of `heights`, and one with only its text for any other word.
fn view(blocks: &[&str]) -> View {
    let mut view = View::default();
    view.read(page(blocks));
    view
}

fn page(blocks: &[&str]) -> Arc<Page> {
    Arc::new(markdown::read(&blocks.join("\n\n"), &|| false).expect("read"))
}

fn lay_out(view: &mut View, room: Room) -> Vec<(usize, f32)> {
    let mut measured = Vec::new();
    let page = Arc::clone(view.page());
    view.lay_out(
        room,
        &mut Heights {
            page,
            measured: &mut measured,
        },
    )
}

fn seen(view: &mut View) -> Vec<(usize, f32)> {
    lay_out(view, ROOM)
}

#[test]
fn only_what_is_in_sight_is_laid_out() {
    let blocks = vec!["40 a"; 5_000];
    let mut view = view(&blocks);
    let mut measured = Vec::new();
    let page = Arc::clone(view.page());
    let got = view.lay_out(
        ROOM,
        &mut Heights {
            page,
            measured: &mut measured,
        },
    );
    assert_eq!(got, [(0, 0.0), (1, 40.0), (2, 80.0)]);
    assert_eq!(measured.iter().max(), Some(&2));
    // Three are known by now.
    assert_eq!(view.furthest(), 3.0 * 40.0 + 4_997.0 * 10.0 - 100.0);
}

/// Scrolling goes by what the blocks take, whatever was guessed of them.
#[test]
fn a_wrong_guess_moves_nothing_under_the_reader() {
    let mut view = view(&["50", "30", "70", "20", "90", "60"]);
    seen(&mut view);
    view.show(4);
    assert_eq!(seen(&mut view), [(4, 0.0), (5, 90.0)]);
    view.scroll_by(-30.0);
    assert_eq!(seen(&mut view), [(2, -60.0), (3, 10.0), (4, 30.0)]);
    view.scroll_by(-100.0);
    assert_eq!(seen(&mut view), [(0, -40.0), (1, 10.0), (2, 40.0)]);
    view.scroll_by(-1_000.0);
    assert_eq!(seen(&mut view)[0], (0, 0.0));
    // The end is at the bottom, not above it.
    view.scroll_by(10_000.0);
    assert_eq!(seen(&mut view), [(4, -50.0), (5, 40.0)]);
    assert_eq!(view.position(), view.furthest());
    view.scroll_to(60.0);
    assert_eq!(seen(&mut view)[0], (1, -10.0));
    view.scroll_to(f64::MAX);
    assert_eq!(seen(&mut view), [(4, -50.0), (5, 40.0)]);
    // A page that fits does not scroll.
    let mut short = super::tests::view(&["20", "30"]);
    short.scroll_by(500.0);
    assert_eq!(seen(&mut short), [(0, 0.0), (1, 20.0)]);
    assert_eq!(short.furthest(), 0.0);
}

/// An agent writes the file: before, after and in what he reads.
#[test]
fn what_he_reads_stays_where_it_is_while_the_text_changes() {
    let mut view = view(&["40 a", "40 b", "40 c", "40 d", "40 e", "40 f"]);
    seen(&mut view);
    view.show(2);
    seen(&mut view);
    view.scroll_by(15.0);
    let before = seen(&mut view);
    assert_eq!(before[0], (2, -15.0));
    view.press(Pos { block: 3, byte: 3 });
    view.extend(Pos { block: 3, byte: 4 });

    view.read(page(&[
        "40 a", "90 new", "30 more", "40 b", "40 c", "40 d", "40 e", "40 f",
    ]));
    assert_eq!(seen(&mut view)[0], (4, -15.0));
    assert_eq!(view.copy().as_deref(), Some("d"));
    view.read(page(&["40 b", "40 c", "40 d", "10 x", "40 e", "40 f", "40 g"]));
    assert_eq!(seen(&mut view)[..2], [(1, -15.0), (2, 25.0)]);
    // The one at the top is another now, and what was selected is gone.
    view.read(page(&["40 b", "40 c and on", "40 z", "10 x", "40 e", "40 f", "40 g"]));
    assert_eq!(seen(&mut view)[0], (1, -15.0));
    assert_eq!(view.copy(), None);
    view.read(page(&["40 q"]));
    assert_eq!(seen(&mut view), [(0, 0.0)]);
    view.read(Arc::default());
    assert_eq!(seen(&mut view), []);
}

#[test]
fn another_width_keeps_the_part_of_the_block_he_reads() {
    let mut view = view(&["80", "80", "80", "80"]);
    seen(&mut view);
    view.show(1);
    view.scroll_by(0.0);
    seen(&mut view);
    view.scroll_by(40.0);
    assert_eq!(seen(&mut view)[0], (1, -40.0));
    let narrow = Room { width: 50.0, ..ROOM };
    assert_eq!(lay_out(&mut view, narrow)[0], (1, -40.0));
}

#[test]
fn the_source_line_leads_to_its_block_and_back() {
    let mut view = view(&["40", "40", "40[^1]", "40", "40", "40", "[^1]: 40"]);
    for (line, block) in [(1, 0), (4, 1), (5, 2), (6, 2), (900, 5)] {
        view.show_line(line);
        // At the end, more than it is in sight.
        let seen = seen(&mut view);
        assert!(seen.iter().any(|(at, _)| *at == block), "{line}: {seen:?}");
    }
    view.show_line(5);
    seen(&mut view);
    assert_eq!(view.line(), 5);
}

#[test]
fn copying_gives_plain_text() {
    let text = [
        "# Head",
        "one **two** three",
        "- a\n- b\n  1. c",
        "```\nx\n\ty\n```",
        "| p | q |\n|--|--|\n| r | s |",
        "---",
        "- [x] end",
    ];
    let mut view = view(&text);
    assert_eq!(view.copy(), None);
    view.select_all();
    let want = "Head\n\none two three\n\n- a\n- b\n  1. c\n\nx\n\ty\n\np\tq\nr\ts\n\n[x] end";
    assert_eq!(view.copy().as_deref(), Some(want));
    // Backwards, and over a part.
    view.press(Pos { block: 2, byte: 1 });
    view.extend(Pos { block: 1, byte: 4 });
    assert_eq!(view.copy().as_deref(), Some("two three\n\n- a"));
    assert_eq!(
        (view.selected(0), view.selected(1), view.selected(2)),
        (None, Some(4..13), Some(0..1))
    );
    view.select(Pos { block: 1, byte: 5 }, false);
    assert_eq!(view.copy().as_deref(), Some("two"));
    view.select(Pos { block: 5, byte: 3 }, true);
    assert_eq!(view.copy().as_deref(), Some("\ty"));
    view.deselect();
    assert_eq!(view.copy(), None);
}

#[test]
fn wide_code_scrolls_for_itself() {
    let mut view = view(&["a", "b"]);
    view.scroll_left(1, 50.0, 30.0);
    assert_eq!((view.left(0), view.left(1)), (0.0, 30.0));
    view.scroll_left(1, -50.0, 30.0);
    assert_eq!(view.left(1), 0.0);
}

/// What is looked for comes in sight wherever it stands, and he stays at it while the text is written above it.
#[test]
fn a_place_that_was_found_comes_in_sight() {
    let look = |view: &mut View, text: &str| view.look_for(Needle::new(text).as_ref());
    let far = format!("400 {}total", "a ".repeat(150));
    let blocks = ["40 total", "40 b", "40 c", &far, "40 d", "40 total"];
    let mut view = view(&blocks);
    seen(&mut view);
    look(&mut view, "total");
    assert_eq!((view.hits().all().len(), view.hits().at()), (3, Some(0)));
    assert_eq!(seen(&mut view)[0], (0, 0.0), "it is in sight already");
    view.step_hit(true);
    // 300 px into a block of 400: in the middle of the view.
    assert_eq!(seen(&mut view)[0], (3, -250.0));
    assert_eq!(
        view.take_aside().map(|(pos, end)| (pos.block, end - pos.byte)),
        Some((3, 5))
    );
    let (all, gone) = view.found(3);
    assert_eq!((all.len(), gone), (1, all.first().cloned()));

    let more = ["40 total", "40 new", "40 b", "40 c", &far, "40 d", "40 total"];
    view.read(page(&more));
    assert_eq!((view.hits().at(), seen(&mut view)[0]), (Some(1), (4, -250.0)));
    view.step_hit(true);
    view.step_hit(true);
    assert_eq!((view.hits().at(), seen(&mut view)[0].0), (Some(0), 0), "round");
    view.select_hit();
    assert_eq!(view.copy().as_deref(), Some("total"));
    look(&mut view, "nowhere");
    assert_eq!((view.hits().at(), seen(&mut view)[0].0), (None, 0));
}

/// The line stands open when another file comes: the first place in it is found, from the beginning.
#[test]
fn a_text_that_comes_later_is_looked_through() {
    let mut view = View::default();
    view.look_for(Needle::new("total").as_ref());
    view.read(page(&["40 a", "40 b", "40 c", "40 d", "40 total"]));
    let at = seen(&mut view);
    assert!(
        view.hits().at() == Some(0) && at.iter().any(|(block, _)| *block == 4),
        "{at:?}"
    );
}

/// Of a line of code only the beginning is drawn, so what is found behind that is counted and not marked.
#[test]
fn what_is_found_in_a_line_of_megabytes_is_marked_where_it_is_drawn() {
    let long = "e".repeat(100_000);
    let mut view = View::default();
    let text = format!("e\n\n```\n{long}\nb e\n{long}\n```\n");
    view.read(Arc::new(markdown::read(&text, &|| false).expect("read")));
    view.look_for(Needle::new("e").as_ref());
    assert_eq!(view.hits().all().len(), 200_002);
    let (found, gone) = view.found(1);
    assert_eq!((found.len(), gone), (2 * BYTES_MAX + 1, None));
    assert!(found.contains(&(100_003..100_004)), "the line between them");
    let (found, gone) = view.found(0);
    assert_eq!((found.len(), gone), (1, Some(0..1)));
}
