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
            quote: Quote {
                code: vec![code.to_owned()],
                ..Quote::default()
            },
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
    range.note.quote.code = ["thirteen", "fourteen"].map(str::to_owned).to_vec();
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
    let first = comments.write(anchor(1), Quote::default(), None);
    comments.open_mut().expect("a box").text = "half a".to_owned();
    comments.close();
    assert_eq!(
        comments.writing(first).map(|w| (w.open, w.text.as_str())),
        Some((false, "half a"))
    );
    // An empty one leaves nothing, the same lines bring the text back.
    let second = comments.write(anchor(2), Quote::default(), None);
    comments.close();
    assert_eq!(comments.writing(second), None);
    assert_eq!(comments.write(anchor(1), Quote::default(), None), first);
    assert_eq!(comments.open().expect("a box").text, "half a");

    // One that was opened to be changed and was not is the comment again.
    comments.set(vec![note("n1", ChangeGroup::Unstaged, 5, "x")]);
    let third = comments.write(anchor(5), Quote::default(), Some("n1"));
    assert_eq!(comments.open().expect("a box").text, "about n1");
    comments.close();
    assert_eq!(
        (comments.writing(third), comments.current()),
        (None, Some(&Item::Note("n1".to_owned())))
    );

    // Another comment with the same words is no reason to throw these away.
    let mut saved = note("n2", ChangeGroup::Unstaged, 9, "x");
    saved.note.text = "half a".to_owned();
    comments.set(vec![saved.clone()]);
    assert!(comments.writing(first).is_some());

    // Saved while the answer was not heard: it is not offered to be saved again.
    comments.reopen(first);
    comments.open_mut().expect("a box").saving = true;
    comments.close();
    comments.dropped();
    comments.set(vec![saved.clone()]);
    assert_eq!(comments.writing(first), None);

    // One that did not arrive stays, also when another says the same later.
    let lost = comments.write(anchor(3), Quote::default(), None);
    comments.open_mut().expect("a box").text = "other".to_owned();
    comments.open_mut().expect("a box").saving = true;
    comments.close();
    comments.dropped();
    comments.set(vec![saved.clone()]);
    saved.note.text = "other".to_owned();
    comments.set(vec![saved]);
    assert!(comments.writing(lost).is_some());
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

/// The base of a branch comparison is one state for each branch; the files themselves are the same in all.
#[test]
fn a_comment_on_the_base_belongs_to_its_branch() {
    let main = Against::Branch("main".to_owned());
    let in_branch = |placed: PlacedNote, against: &Against| {
        let key = Key::File(ChangeId {
            group: ChangeGroup::Branch,
            path: "a".to_owned(),
        });
        let doc = doc();
        let mut comments = Comments::default();
        comments.set(vec![placed]);
        let (doc, groups) = (Some(&doc), None);
        let shown = Shown {
            key: &key,
            doc,
            against,
            groups,
        };
        comments.remarks(&shown, |_| true)[0].under
    };
    let on = |side, line, code| {
        let mut placed = note("n1", ChangeGroup::Branch, line, code);
        (placed.note.side, placed.note.against) = (side, main.clone());
        placed
    };
    let other = Against::Branch("next".to_owned());
    let (old, new) = (on(notes::Side::Old, 12, "old"), on(notes::Side::New, 12, "new"));
    assert_eq!(in_branch(old.clone(), &main), Ok((Side::Old, 12)));
    assert_eq!(in_branch(old, &other), Err(Apart::Elsewhere));
    assert_eq!(in_branch(new, &other), Ok((Side::New, 12)));
}

/// Where nothing is staged the index is the last commit: a comment on a line that was staged away is under the old line.
#[test]
fn a_comment_on_an_old_line_stays_when_it_is_unstaged() {
    use ChangeGroup::{Staged, Unstaged};
    let mut old = note("n1", Staged, 12, "old");
    old.note.side = notes::Side::Old;
    assert_eq!(under_in(Unstaged, &[Unstaged], &old), Ok((Side::Old, 12)));
    assert_eq!(under_in(Unstaged, &[Staged, Unstaged], &old), Err(Apart::Elsewhere));
    // One in the file as it is stands under a line of the commit only when neither differs.
    let same = note("n1", Unstaged, 12, "old");
    assert_eq!(under_in(Staged, &[Unstaged], &same), Err(Apart::Elsewhere));
}

/// The core keeps the first 500 characters of a line.
#[test]
fn a_comment_stands_under_a_line_longer_than_what_is_kept_of_it() {
    let long = "x".repeat(KEPT_CHARS);
    let doc = Doc::compared(&diff("a", &format!("@@ 1 1\n+{long} and more\n+other")), 3);
    let key = Key::File(ChangeId {
        group: ChangeGroup::Unstaged,
        path: "a".to_owned(),
    });
    let mut comments = Comments::default();
    comments.set(vec![note("n1", ChangeGroup::Unstaged, 1, &long)]);
    let shown = Shown {
        key: &key,
        doc: Some(&doc),
        against: &Against::Commit,
        groups: None,
    };
    assert_eq!(comments.remarks(&shown, |_| true)[0].under, Ok((Side::New, 1)));
}

/// What he wrote and did not save is only taken for saved when the core has that very comment of his.
#[test]
fn what_is_not_saved_outlives_other_comments() {
    let mut comments = Comments::default();
    let anchor = Anchor {
        path: "a".to_owned(),
        group: ChangeGroup::Unstaged,
        side: Side::New,
        first: 1,
        last: 1,
    };
    let kept = comments.write(anchor, Quote::default(), None);
    comments.open_mut().expect("a box").text = "mine".to_owned();
    comments.close();
    let mut elsewhere = note("n1", ChangeGroup::Unstaged, 1, "x");
    (elsewhere.note.path, elsewhere.note.text) = ("b".to_owned(), "mine".to_owned());
    let mut an_agents = agents(note("n2", ChangeGroup::Unstaged, 1, "x"));
    an_agents.note.text = "mine".to_owned();
    comments.set(vec![elsewhere, an_agents, note("n3", ChangeGroup::Unstaged, 1, "x")]);
    assert_eq!(
        comments.writing(kept).map(|writing| writing.text.as_str()),
        Some("mine")
    );
    // He writes the same once more, and that is on its way: the box is still his.
    comments.reopen(kept);
    let mut before = note("n4", ChangeGroup::Unstaged, 7, "x");
    before.note.text = "mine".to_owned();
    comments.set(vec![before.clone()]);
    assert!(comments.open().is_some());
    let open = comments.open_mut().expect("the box");
    (open.open, open.saving) = (false, true);
    comments.set(vec![before]);
    assert!(comments.writing(kept).is_some());
}

#[test]
fn a_saved_comment_is_there_once_beside_the_others() {
    let mut comments = Comments::default();
    comments.set(["n1", "n2"].map(|id| note(id, ChangeGroup::Unstaged, 1, "x")).to_vec());
    comments.add(note("n3", ChangeGroup::Unstaged, 1, "x"));
    comments.add(note("n2", ChangeGroup::Unstaged, 1, "x"));
    let ids: Vec<_> = comments.notes().iter().map(|placed| placed.note.id.as_str()).collect();
    assert_eq!(ids, ["n1", "n3", "n2"]);
    assert_eq!(comments.drafts(), 3);
}

/// The number on the button and the marks in the tree: his drafts and what agents left that is not done.
#[test]
fn what_waits_is_counted() {
    let mut sent = note("n1", ChangeGroup::Unstaged, 1, "x");
    (sent.note.state, sent.note.path) = (NoteState::Sent, "sent".to_owned());
    let mut done = agents(note("n2", ChangeGroup::Unstaged, 1, "x"));
    (done.note.state, done.note.path) = (NoteState::Done, "done".to_owned());
    let mut comments = Comments::default();
    let open = ["n3", "n4"].map(|id| agents(note(id, ChangeGroup::Unstaged, 1, "x")));
    comments.set([vec![sent, done], open.to_vec()].concat());
    assert_eq!((comments.waiting(), comments.drafts()), (2, 0));
    assert_eq!(comments.files(), HashSet::from(["a"]));
}

#[test]
fn lines_and_comments_are_named_in_words() {
    assert_eq!(
        (send_label(1), send_label(3)),
        ("Send 1 comment".to_owned(), "Send 3 comments".to_owned())
    );
    assert_eq!(
        (lines((4, 4)), lines((4, 7))),
        ("Line 4".to_owned(), "Lines 4–7".to_owned())
    );
}

/// AC-FILES-22: the box is on the lines he chose, wherever they are by now; once they are gone it says so and keeps his words.
#[test]
fn a_box_goes_with_its_lines() {
    let key = Key::Plain("a".to_owned());
    let mut comments = Comments::default();
    let anchor = |first, last| Anchor {
        path: "a".to_owned(),
        group: ChangeGroup::Unstaged,
        side: Side::New,
        first,
        last,
    };
    let was = Doc::plain("fn a() {\n  one();\n}\nfn b() {\n  two();\n}\n", false);
    let id = comments.write(
        anchor(5, 6),
        Quote::of(&was.numbered(Side::New), 5, 6, was.is_whole()),
        None,
    );
    comments.open_mut().expect("a box").text = "words".to_owned();
    let mut look = |doc: Option<&Doc>| {
        let shown = Shown {
            key: &key,
            doc,
            against: &Against::Commit,
            groups: Some(&[]),
        };
        let now = comments.writing(id).expect("the box").now(&shown);
        comments.follow(vec![(id, now)]);
        let of = comments.writing(id).expect("the box");
        assert_eq!(of.text, "words");
        let under = comments.remarks(&shown, |_| true)[0].under;
        ((of.anchor.first, of.anchor.last), of.gone, under)
    };
    let plain = |text: &str| Doc::plain(text, false);
    let moved = plain("new\nfn a() {\n  one();\n}\nfn b() {\n  two();\n}\n");
    assert_eq!(look(Some(&moved)), ((6, 7), false, Ok((Side::New, 7))));
    assert_eq!(look(None).0, (6, 7), "the file is being read");
    let gone = plain("fn a() {\n  one();\n}\nfn c() {\n  three();\n}\nfn d() {}\n");
    assert_eq!(look(Some(&gone)), ((6, 7), true, Err(Apart::Outdated)));
    assert_eq!(look(Some(&was)), ((5, 6), false, Ok((Side::New, 6))), "back again");
}

/// Another box on the numbers of one whose lines are gone is another box.
#[test]
fn a_box_whose_lines_are_gone_is_not_opened_for_others() {
    let mut comments = Comments::default();
    let anchor = Anchor {
        path: "a".to_owned(),
        group: ChangeGroup::Unstaged,
        side: Side::New,
        first: 1,
        last: 1,
    };
    let first = comments.write(anchor.clone(), Quote::default(), None);
    comments.open_mut().expect("a box").text = "words".to_owned();
    comments.follow(vec![(first, Some(Now::Gone))]);
    assert_ne!(comments.write(anchor, Quote::default(), None), first);
    assert_eq!(comments.writing(first).map(|of| of.text.as_str()), Some("words"));
}
