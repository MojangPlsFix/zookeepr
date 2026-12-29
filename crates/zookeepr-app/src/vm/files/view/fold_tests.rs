use zookeepr_proto::files::ChangeGroup;

use super::super::tests::{arrive, id, three};
use super::super::{Hit, Metrics};
use super::*;
use crate::vm::files::changes::tests::{change, list};
use crate::vm::files::comments::Remark;

const HEADER: f32 = 20.0;

fn of(files: &[(&str, u32)]) -> CodeView {
    let changed = |(path, lines): &(&str, u32)| change(ChangeGroup::Unstaged, path, ChangeKind::Modified, *lines, 0);
    let mut view = three(1);
    view.show_changes(&list(files.iter().map(changed).collect()));
    view
}

/// The folded files, each with why.
fn folded(view: &CodeView) -> Vec<(String, Folded)> {
    let of = |block: &Block| Some((block.path().to_owned(), block.folded?));
    view.blocks.iter().filter_map(of).collect()
}

fn wanted(view: &CodeView) -> Vec<String> {
    let ids = view.wanted().map(|(ids, _)| ids).unwrap_or_default();
    ids.into_iter().map(|id| id.path).collect()
}

#[test]
fn large_and_generated_files_fold_by_themselves_and_are_not_read() {
    let mut view = of(&[
        ("Cargo.lock", 3),
        ("big.rs", 2_000),
        ("lock.rs", 3),
        ("nearly.rs", 1_999),
        ("web/app.min.js", 1),
        ("web/package-lock.json", 1),
    ]);
    let by_itself = [
        ("web/app.min.js", Folded::Generated),
        ("web/package-lock.json", Folded::Generated),
        ("Cargo.lock", Folded::Generated),
        ("big.rs", Folded::Large),
    ];
    assert_eq!(folded(&view), by_itself.map(|(path, why)| (path.to_owned(), why)));
    assert_eq!(wanted(&view), ["nearly.rs", "lock.rs"], "the nearest first");

    // One that is in conflict is to be resolved, however it is called.
    let conflict = change(ChangeGroup::Unstaged, "Cargo.lock", ChangeKind::Conflicted, 9_000, 0);
    view.show_changes(&list(vec![conflict]));
    assert_eq!(folded(&view), []);
}

/// What he turned by hand stays so when the list comes anew, and only the header is left of a folded file.
#[test]
fn a_file_is_folded_and_opened_by_hand() {
    let mut view = of(&[("a", 1), ("b", 1), ("c", 2_000)]);
    let text = format!("@@ 1 1\n{}", "+x\n".repeat(40));
    for path in ["a", "b"] {
        arrive(&mut view, path, &text);
    }
    let whole = view.total();
    // From the middle of the file he is in: its header stays before him, and the next file comes up.
    view.scroll_to(200.0);
    view.turn_fold(0);
    assert_eq!((view.position(), view.total()), (0.0, whole - 400.0));
    assert_eq!(view.hit(HEADER + 1.0), Some(Hit::Header(1)));
    assert_eq!(
        folded(&view),
        [("a".to_owned(), Folded::ByHand), ("c".to_owned(), Folded::Large)]
    );
    view.turn_fold(2);
    view.show_changes(&list(
        ["a", "b", "c"]
            .map(|path| change(ChangeGroup::Unstaged, path, ChangeKind::Modified, 2_000, 0))
            .to_vec(),
    ));
    assert_eq!(
        folded(&view),
        [("a".to_owned(), Folded::ByHand), ("b".to_owned(), Folded::Large)]
    );
    view.turn_fold(0);
    assert_eq!(view.hit(HEADER + 1.0), Some(Hit::Row(0, 0)), "with its lines");
}

/// The next change is not in a file that is folded away as seen; another folded one is a place to stop at.
#[test]
fn going_on_passes_what_he_has_seen() {
    let mut view = of(&[("a", 1), ("b", 1), ("c", 2_000), ("d", 1)]);
    view.set_size(
        Metrics {
            line: 10.0,
            note: 14.0,
            header: HEADER,
        },
        1_000.0,
    );
    for path in ["a", "b", "d"] {
        arrive(&mut view, path, "@@ 1 1\n+x\n");
    }
    view.set_seen(HashSet::from([id("b")]));
    assert_eq!(folded(&view)[0], ("b".to_owned(), Folded::Seen));
    let gone = |view: &mut CodeView| {
        view.step(true);
        view.gone_to().map(|at| view.blocks[at].path().to_owned())
    };
    let steps = [gone(&mut view), gone(&mut view), gone(&mut view)];
    assert_eq!(steps.map(Option::unwrap_or_default), ["a", "c", "d"]);
    view.next_unseen(3);
    assert_eq!(view.gone_to(), Some(0), "from the last one on to the first");
}

/// A tick says more than how he left the file before, both ways.
#[test]
fn a_tick_folds_what_he_had_opened() {
    let mut view = of(&[("a", 2_000)]);
    view.turn_fold(0);
    view.set_seen(HashSet::from([id("a")]));
    assert_eq!(folded(&view), [("a".to_owned(), Folded::Seen)]);
    view.open(&id("a"));
    assert_eq!(folded(&view), [], "to look again");
    view.set_seen(HashSet::new());
    assert_eq!(folded(&view), [("a".to_owned(), Folded::Large)]);
}

/// A file with comments that wait does not fold by itself, one that he folded is read for them, and no box he writes in
/// goes out of sight.
#[test]
fn comments_are_not_folded_away() {
    let mut view = of(&[("Cargo.lock", 3), ("b", 3)]);
    view.set_commented(["Cargo.lock", "b"].into_iter());
    assert_eq!(folded(&view), []);
    view.set_seen(HashSet::from([id("b")]));
    assert!(wanted(&view).contains(&"b".to_owned()));
    let remark = |item: Item| Remark {
        item,
        under: Ok((crate::vm::files::doc::Side::New, 1)),
        height: None,
    };
    let at = view.blocks.iter().position(|block| block.path() == "b").expect("b");
    arrive(&mut view, "b", "@@ 1 1\n+x\n");
    view.set_remarks(|block| match block.path() {
        "b" => vec![remark(Item::Note("n1".into()))],
        _ => Vec::new(),
    });
    assert!(view.blocks[at].folded.is_some() && view.holds(&Item::Note("n1".into())));
    assert_eq!(view.remarks().count(), 1, "one can go to it");
    view.open_for(&Item::Note("n1".into()));
    assert_eq!(view.blocks[at].folded, None);
    view.turn_fold(at);
    view.set_remarks(|block| match block.path() {
        "b" => vec![remark(Item::Writing(4))],
        _ => Vec::new(),
    });
    assert_eq!(view.blocks[at].folded, None);
}
