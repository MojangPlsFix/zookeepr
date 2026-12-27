use zookeepr_proto::files::ChangeId;

use super::super::doc::tests::diff;
use super::*;

/// The comment `id` on line `first` of the new side of `a`, which read `code` then.
pub(crate) fn note(id: &str, group: ChangeGroup, first: u32, code: &str) -> PlacedNote {
    PlacedNote {
        note: Note {
            id: id.to_owned(),
            path: "a".to_owned(),
            old_path: None,
            group,
            against: Against::Commit,
            side: notes::Side::New,
            first,
            last: first,
            code: vec![code.to_owned()],
            before: Vec::new(),
            after: Vec::new(),
            text: format!("about {id}"),
            author: Author::User,
            created_ms: 0,
            state: NoteState::Draft,
        },
        at: Some((first, first)),
    }
}

fn agents(mut placed: PlacedNote) -> PlacedNote {
    placed.note.author = Author::Agent {
        terminal: "t_1".parse().expect("an id"),
        harness: "claude".to_owned(),
    };
    placed.note.state = NoteState::Sent;
    placed
}

/// Lines 10 to 14, of which 12 is new and an old 12 is gone.
fn doc() -> Doc {
    Doc::compared(
        &diff("a", "@@ 10 10\n ten\n eleven\n-old\n+new\n thirteen\n fourteen\n"),
        3,
    )
}

fn under_in(group: ChangeGroup, groups: &[ChangeGroup], placed: &PlacedNote) -> Result<(Side, u32), Apart> {
    let key = Key::File(ChangeId {
        group,
        path: "a".to_owned(),
    });
    let doc = doc();
    let mut comments = Comments::default();
    comments.set(vec![placed.clone()]);
    let shown = Shown {
        key: &key,
        doc: Some(&doc),
        against: &Against::Commit,
        groups: Some(groups),
    };
    comments.remarks(&shown, |_| true)[0].under
}

/// A comment is never under a line that reads otherwise than when it was made, whatever the numbers say.
#[test]
fn a_comment_stands_under_its_own_line_or_says_why_not() {
    use ChangeGroup::Unstaged;
    let is = |placed: &PlacedNote| under_in(Unstaged, &[Unstaged], placed);
    assert_eq!(is(&note("n1", Unstaged, 12, "new")), Ok((Side::New, 12)));
    assert_eq!(
        is(&note("n1", Unstaged, 13, "  thirteen")),
        Ok((Side::New, 13)),
        "spacing aside"
    );
    assert_eq!(
        is(&note("n1", Unstaged, 13, "thirt")),
        Err(Apart::Hidden),
        "only its beginning"
    );
    assert_eq!(
        is(&note("n1", Unstaged, 13, "new")),
        Err(Apart::Hidden),
        "the diff is older"
    );
    assert_eq!(is(&note("n1", Unstaged, 40, "x")), Err(Apart::Hidden), "not shown");
    let mut old = note("n1", Unstaged, 12, "old");
    old.note.side = notes::Side::Old;
    assert_eq!(is(&old), Ok((Side::Old, 12)));
    old.at = None;
    assert_eq!(is(&old), Err(Apart::Outdated));
    // A range stands under its last line that is shown.
    let mut range = note("n1", Unstaged, 13, "thirteen");
    (range.note.last, range.at) = (20, Some((13, 20)));
    range.note.code = ["thirteen", "fourteen"].map(str::to_owned).to_vec();
    assert_eq!(is(&range), Ok((Side::New, 14)));
}

/// Staging a file changes nothing in it: a comment on the unstaged change goes along, unless there are changes behind it.
#[test]
fn a_comment_stays_with_its_line_when_the_file_is_staged() {
    use ChangeGroup::{Branch, Staged, Unstaged};
    let placed = note("n1", Unstaged, 12, "new");
    assert_eq!(under_in(Staged, &[Staged], &placed), Ok((Side::New, 12)));
    assert_eq!(under_in(Staged, &[Staged, Unstaged], &placed), Err(Apart::Elsewhere));
    assert_eq!(under_in(Branch, &[], &placed), Ok((Side::New, 12)));
    let mut old = note("n1", Branch, 12, "old");
    (old.note.side, old.note.against) = (notes::Side::Old, Against::Branch("main".to_owned()));
    assert_eq!(under_in(Unstaged, &[Unstaged], &old), Err(Apart::Elsewhere));
}

#[test]
fn what_is_dealt_with_is_out_of_the_way() {
    let mut comments = Comments::default();
    let mut sent = note("n2", ChangeGroup::Unstaged, 1, "x");
    sent.note.state = NoteState::Sent;
    let mut done = agents(note("n4", ChangeGroup::Unstaged, 1, "x"));
    done.note.state = NoteState::Done;
    let all = vec![
        note("n1", ChangeGroup::Unstaged, 1, "x"),
        sent,
        agents(note("n3", ChangeGroup::Unstaged, 1, "x")),
        done,
    ];
    comments.set(all.clone());
    let folded = |comments: &Comments| {
        let notes = comments.notes().iter();
        notes.map(|placed| comments.folded(&placed.note)).collect::<Vec<_>>()
    };
    assert_eq!(folded(&comments), [false, true, false, true]);
    assert_eq!((comments.drafts(), comments.waiting()), (1, 2));

    // He looks at one again; once it is something else, what he turned counts no more.
    comments.turn("n2");
    assert!(!folded(&comments)[1]);
    comments.set(all.clone());
    assert!(!folded(&comments)[1]);
    let mut changed = all;
    changed[1].note.state = NoteState::Done;
    comments.set(changed);
    assert!(folded(&comments)[1]);
}

#[test]
fn a_closed_box_keeps_its_text() {
    let mut comments = Comments::default();
    let anchor = |first| Anchor {
        path: "a".to_owned(),
        group: ChangeGroup::Unstaged,
        side: Side::New,
        first,
        last: first,
    };
    let first = comments.write(anchor(1), None);
    comments.open_mut().expect("a box").text = "half a".to_owned();
    comments.close();
    assert_eq!(
        comments.writing(first).map(|w| (w.open, w.text.as_str())),
        Some((false, "half a"))
    );
    // An empty one leaves nothing, the same lines bring the text back.
    let second = comments.write(anchor(2), None);
    comments.close();
    assert_eq!(comments.writing(second), None);
    assert_eq!(comments.write(anchor(1), None), first);
    assert_eq!(comments.open().expect("a box").text, "half a");

    // One that was opened to be changed and was not is the comment again.
    comments.set(vec![note("n1", ChangeGroup::Unstaged, 5, "x")]);
    let third = comments.write(anchor(5), Some("n1"));
    assert_eq!(comments.open().expect("a box").text, "about n1");
    comments.close();
    assert_eq!(
        (comments.writing(third), comments.current()),
        (None, Some(&Item::Note("n1".to_owned())))
    );

    // Saved while the answer was not heard: it is not offered to be saved again.
    let mut saved = note("n2", ChangeGroup::Unstaged, 1, "x");
    saved.note.text = "half a".to_owned();
    comments.set(vec![saved]);
    assert_eq!(comments.writing(first), None);
}

#[test]
fn an_agent_that_asks_takes_nothing_and_one_that_works_has_a_choice() {
    let id = |id: &str| id.parse::<TerminalId>().expect("an id");
    let rows = takers(vec![
        (id("t_1"), "free".to_owned(), Stands::Free),
        (id("t_2"), "works".to_owned(), Stands::Works),
        (id("t_3"), "asks".to_owned(), Stands::Asks),
    ]);
    let rows: Vec<_> = rows.iter().map(|row| (row.title.as_str(), row.when)).collect();
    let (now, idle) = (Some(SendWhen::Now), Some(SendWhen::Idle));
    assert_eq!(rows, [("free", now), ("works", idle), ("works", now), ("asks", None)]);
}
