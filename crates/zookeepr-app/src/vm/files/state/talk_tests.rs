use serde_json::{Value, json};
use zookeepr_proto::files::{ChangeKind, Changes};
use zookeepr_proto::notes::PlacedNote;

use super::*;
use crate::vm::files::changes::tests::change;
use crate::vm::files::comments::tests::note;
use crate::vm::files::doc::Side;
use crate::vm::files::state::{Showing, Status};

#[path = "saves_tests.rs"]
mod saves;

const PAGE: Showing = Showing { list: None, page: true };

/// The changes of the file `a`, lines 10 to 14 with a new 12, and the comments `notes`.
fn files(notes: Vec<PlacedNote>) -> Files {
    let mut files = Files::new("w1", []);
    let status = Status {
        git: true,
        comments: true,
        ..Status::default()
    };
    files.set_status(status, 0);
    files.set_live(true, 0);
    files.show(PAGE, 0);
    files.changes.set_size(files.changes.metrics(), 400.0);
    files.open_changes(None, 0);
    let lines = json!([
        { "kind": "same", "text": "ten" }, { "kind": "same", "text": "eleven" }, { "kind": "added", "text": "new" },
        { "kind": "same", "text": "thirteen" }, { "kind": "same", "text": "fourteen" }
    ]);
    for _ in 0..3 {
        for ask in files.take_asks() {
            let value = match &ask.call {
                Call::Changes(..) => serde_json::to_value(Changes {
                    files: vec![change(ChangeGroup::Unstaged, "a", ChangeKind::Modified, 1, 0)],
                    more: false,
                })
                .expect("json"),
                Call::Diff { files, .. } => {
                    let of = |id| json!({ "id": id, "hunks": [{ "old_start": 10, "new_start": 10, "lines": lines }] });
                    files.iter().map(of).collect()
                }
                Call::Comments => json!({ "notes": notes }),
                _ => continue,
            };
            answer(&mut files, &ask, Ok(value));
        }
        files.pump();
    }
    files
}

fn answer(files: &mut Files, ask: &Ask, value: Result<Value, String>) -> Option<String> {
    let say = files.answer(ask, Reply::of(ask, value), 1);
    files.pump();
    say
}

/// The rows of the changes: `#` and the comment, or the line.
fn rows(files: &Files) -> Vec<String> {
    use crate::vm::files::doc::{Doc, Row};
    let block = &files.changes.blocks[0];
    let doc = block.doc.as_ref().expect("the diff");
    let row = |row: &Row| match row {
        Row::Remark(at) => match &block.remarks[*at as usize].item {
            Item::Note(id) => format!("#{id}"),
            Item::Writing(_) => "#box".to_owned(),
        },
        Row::Gap(_) => "...".to_owned(),
        row => Doc::line_of(*row, Side::New)
            .map_or("-", |line| doc.text(line))
            .to_owned(),
    };
    block.rows.iter().map(row).collect()
}

fn one_ask(files: &mut Files, of: impl Fn(&Call) -> bool) -> Ask {
    let asks = files.take_asks();
    let ask = asks.iter().find(|ask| of(&ask.call));
    ask.unwrap_or_else(|| panic!("not among {asks:?}")).clone()
}

/// AC-FILES-41: what the core was asked before a comment was saved, changed or taken away does not undo that when it
/// answers late: the comments are asked for once more.
#[test]
fn a_late_list_of_comments_undoes_nothing() {
    let mut files = files(Vec::new());
    files.changes.step(true);
    let made = note("n1", ChangeGroup::Unstaged, 12, "new");
    let is_list = |call: &Call| *call == Call::Comments;

    files.comments_changed(2);
    let late = one_ask(&mut files, is_list);
    files.comment_here();
    files.write("why");
    files.save_writing();
    let save = one_ask(&mut files, |call| matches!(call, Call::AddComment { .. }));
    answer(&mut files, &save, Ok(serde_json::to_value(&made).expect("json")));
    let again = one_ask(&mut files, is_list);
    answer(&mut files, &late, Ok(json!({ "notes": [] })));
    assert_eq!(files.comments.notes().len(), 1, "it is there");

    files.remove(&Item::Note("n1".to_owned()));
    let remove = one_ask(&mut files, |call| matches!(call, Call::RemoveComment(_)));
    answer(&mut files, &remove, Ok(json!({})));
    let last = one_ask(&mut files, is_list);
    answer(&mut files, &last, Ok(json!({ "notes": [] })));
    answer(&mut files, &again, Ok(json!({ "notes": [made] })));
    assert!(files.comments.notes().is_empty(), "it does not come back");
}

/// `text` is saved from the box, and that is on its way.
fn save(files: &mut Files, text: &str) -> Ask {
    files.write(text);
    assert!(files.save_writing());
    one_ask(files, |call| {
        matches!(call, Call::AddComment { .. } | Call::EditComment { .. })
    })
}

/// The comment `id` with `text`, as the core gives it.
fn made(id: &str, text: &str) -> PlacedNote {
    let mut made = note(id, ChangeGroup::Unstaged, 12, "new");
    made.note.text = text.to_owned();
    made
}

fn texts(files: &Files) -> Vec<(&str, &str)> {
    let notes = files.comments.notes().iter();
    notes
        .map(|placed| (placed.note.id.as_str(), placed.note.text.as_str()))
        .collect()
}

/// AC-FILES-20: words added while a comment is being saved change the comment that was saved: while he still writes, when he
/// left the box, and when he saved once more, which goes to the core as soon as it knows the first.
#[test]
fn words_added_while_a_comment_is_saved_change_it() {
    for (leaves, again) in [(false, false), (true, false), (true, true)] {
        for kept in [Vec::new(), vec![made("n1", "old")]] {
            let changes = !kept.is_empty();
            let mut files = files(kept);
            files.changes.step(true);
            if changes {
                files.edit(&Item::Note("n1".to_owned()));
            } else {
                files.comment_here();
            }
            let ask = save(&mut files, "first");
            let boxed = files.comments.writings().next().expect("the box").id;
            files.edit(&Item::Writing(boxed));
            files.write("first and more");
            if again {
                assert!(files.save_writing());
                assert!(
                    files.take_asks().iter().all(|ask| ask.call == Call::Comments),
                    "not yet"
                );
            } else if leaves {
                files.close_writing();
            }
            let reply = if changes {
                json!({})
            } else {
                serde_json::to_value(made("n1", "first")).expect("json")
            };
            assert_eq!(answer(&mut files, &ask, Ok(reply)), None);
            assert_eq!(texts(&files), [("n1", "first")]);
            let writing = files.comments.writing(boxed).expect("his words");
            assert_eq!(
                (writing.text.as_str(), writing.note.as_deref()),
                ("first and more", Some("n1"))
            );
            assert_eq!((writing.open, files.comments.is_saving(writing)), (!leaves, again));
            if !again {
                files.edit(&Item::Writing(boxed));
                assert!(files.save_writing());
            }
            let ask = one_ask(&mut files, |call| matches!(call, Call::EditComment { .. }));
            assert_eq!(
                ask.params(),
                json!({ "worktree": "w1", "id": "n1", "text": "first and more" })
            );
            answer(&mut files, &ask, Ok(json!({})));
            assert_eq!(texts(&files), [("n1", "first and more")]);
            assert_eq!(files.comments.writings().count(), 0);
        }
    }
}

/// The list with the new comment comes before the answer: it is there once, and what he adds then changes it.
#[test]
fn a_list_may_have_the_comment_before_the_answer() {
    for more in [false, true] {
        let mut files = files(Vec::new());
        files.changes.step(true);
        files.comment_here();
        files.take_asks();
        files.comments_changed(2);
        let list = one_ask(&mut files, |call| *call == Call::Comments);
        let ask = save(&mut files, "first");
        let boxed = files.comments.writings().next().expect("the box").id;
        if more {
            files.edit(&Item::Writing(boxed));
            files.write("first and more");
        }
        answer(&mut files, &list, Ok(json!({ "notes": [made("n1", "first")] })));
        let note = files.comments.writing(boxed).map(|writing| writing.note.as_deref());
        assert_eq!(note, more.then_some(Some("n1")));
        if more {
            assert!(files.save_writing());
        }
        // Late, and it says nothing about the change that is on its way.
        answer(
            &mut files,
            &ask,
            Ok(serde_json::to_value(made("n1", "first")).expect("json")),
        );
        assert_eq!(
            files
                .comments
                .writing(boxed)
                .is_some_and(|of| files.comments.is_saving(of)),
            more
        );
        assert_eq!(texts(&files), [("n1", "first")]);
    }
}

/// What the core refuses opens again, but not over another box he writes in by then.
#[test]
fn a_refused_comment_takes_no_keys_from_another() {
    let mut files = files(vec![made("n1", "old")]);
    files.edit(&Item::Note("n1".to_owned()));
    let ask = save(&mut files, "changed");
    files.changes.step(true);
    files.comment_here();
    files.write("another");
    assert_eq!(answer(&mut files, &ask, Err("no".into())).as_deref(), Some("no"));
    assert_eq!(files.comments.open().map(|open| open.text.as_str()), Some("another"));
    let left = files
        .comments
        .writings()
        .find(|writing| !writing.open)
        .expect("the refused one");
    assert_eq!((left.text.as_str(), files.comments.is_saving(left)), ("changed", false));
}

/// The connection ended before the answer: the comments the core has then say whether it was saved.
#[test]
fn a_save_that_was_cut_off_is_known_by_the_comments() {
    let is_list = |call: &Call| *call == Call::Comments;
    // Whether the core has it then, what stands in the box, and which comment that is to change after it, if it stays.
    for (saved, stands, left) in [
        (true, "first", None),
        (true, "first and more", Some(Some("n1"))),
        (false, "first", Some(None)),
        (false, "first and more", Some(None)),
    ] {
        let has = if saved { vec![made("n1", "first")] } else { Vec::new() };
        let mut files = files(Vec::new());
        files.changes.step(true);
        files.comment_here();
        save(&mut files, "first");
        let boxed = files.comments.writings().next().expect("the box").id;
        files.set_live(false, 2);
        files.set_live(true, 3);
        files.edit(&Item::Writing(boxed));
        files.write(stands);
        files.close_writing();
        let list = one_ask(&mut files, is_list);
        answer(&mut files, &list, Ok(json!({ "notes": has })));
        let writing = files.comments.writing(boxed);
        assert_eq!(
            writing.map(|writing| writing.note.as_deref()),
            left,
            "{stands}, {has:?}"
        );
        assert_eq!(texts(&files).len(), has.len());
    }
    // A change of one, and one saved again before that was known.
    let mut files = files(vec![made("n1", "old")]);
    files.edit(&Item::Note("n1".to_owned()));
    save(&mut files, "changed");
    files.lose_message();
    files.set_live(false, 2);
    files.set_live(true, 3);
    let boxed = files.comments.writings().next().expect("the box").id;
    files.edit(&Item::Writing(boxed));
    files.write("changed twice");
    assert!(files.save_writing());
    let list = one_ask(&mut files, is_list);
    answer(&mut files, &list, Ok(json!({ "notes": [made("n1", "changed")] })));
    let ask = one_ask(&mut files, |call| matches!(call, Call::EditComment { .. }));
    assert_eq!(ask.params()["text"], "changed twice");
    answer(&mut files, &ask, Ok(json!({})));
    assert_eq!(files.comments.writings().count(), 0);
}

/// What the connection cut off reads as being saved until the comments tell, or until the window says that there is none, which
/// a refused list comes to as well.
#[test]
fn a_save_that_was_cut_off_is_not_called_unsaved_before_that_is_known() {
    let saving = |files: &Files| {
        let mut writings = files.comments.writings();
        writings.next().map(|writing| files.comments.is_saving(writing))
    };
    let is_list = |call: &Call| *call == Call::Comments;
    let gone = |files: &mut Files, gone: bool| {
        let status = Status { gone, ..files.status };
        files.set_status(status, 3);
    };
    for has in [false, true] {
        let mut files = files(Vec::new());
        files.changes.step(true);
        files.comment_here();
        save(&mut files, "first");
        files.set_live(false, 2);
        assert_eq!(saving(&files), Some(true), "it is not known");
        gone(&mut files, true);
        assert_eq!(saving(&files), Some(false), "nobody will tell");
        gone(&mut files, false);
        files.set_live(true, 4);
        assert_eq!(saving(&files), Some(true), "the core is asked");
        let list = one_ask(&mut files, is_list);
        answer(&mut files, &list, Err("it is busy".into()));
        assert_eq!(saving(&files), Some(false));
        files.comments_changed(5);
        let list = one_ask(&mut files, is_list);
        let notes = if has { vec![made("n1", "first")] } else { Vec::new() };
        answer(&mut files, &list, Ok(json!({ "notes": notes })));
        assert_eq!(saving(&files), (!has).then_some(false));
    }
}

/// He looks at another worktree while it is saved: the answer finds the box, and nothing is saved twice or said not to be.
#[test]
fn a_save_goes_on_while_he_is_elsewhere() {
    for back in [false, true] {
        let mut files = files(Vec::new());
        files.changes.step(true);
        files.comment_here();
        let ask = save(&mut files, "first");
        files.leave();
        let reply = Reply::of(&ask, Ok(serde_json::to_value(made("n1", "first")).expect("json")));
        if back {
            files.set_live(true, 3);
            files.answer(&ask, reply, 4);
        } else {
            files.answer_away(&ask, reply);
            files.set_live(true, 3);
        }
        assert_eq!(texts(&files), [("n1", "first")]);
        assert_eq!(files.comments.writings().count(), 0);
    }
}

/// Written under the change, saved, changed and taken away; what the core refuses stays in the box.
#[test]
fn a_comment_from_writing_to_removing() {
    let mut files = files(Vec::new());
    assert!(files.changes.step(true));
    assert!(files.comment_here());
    assert_eq!(
        rows(&files),
        ["...", "ten", "eleven", "new", "#box", "thirteen", "fourteen"]
    );
    assert!(!files.save_writing(), "empty");
    files.write(" why? \n");
    assert!(files.save_writing());
    let ask = one_ask(&mut files, |call| matches!(call, Call::AddComment { .. }));
    let sent = ask.params();
    assert_eq!(
        (
            &sent["path"],
            &sent["first"],
            &sent["last"],
            &sent["text"],
            &sent["side"]
        ),
        (&json!("a"), &json!(12), &json!(12), &json!("why?"), &json!("new"))
    );
    let quote = json!({ "code": ["new"], "before": ["ten", "eleven"], "after": ["thirteen", "fourteen"] });
    assert_eq!(sent["quote"], quote, "which lines he means");
    assert!(!files.save_writing(), "it is on its way");
    assert_eq!(
        answer(&mut files, &ask, Err("too long".into())).as_deref(),
        Some("too long")
    );
    assert_eq!(files.comments.open().map(|open| open.text.as_str()), Some(" why? \n"));

    assert!(files.save_writing());
    let ask = one_ask(&mut files, |call| matches!(call, Call::AddComment { .. }));
    let made = serde_json::to_value(note("n1", ChangeGroup::Unstaged, 12, "new")).expect("json");
    answer(&mut files, &ask, Ok(made));
    assert_eq!(rows(&files)[4], "#n1");

    let item = Item::Note("n1".to_owned());
    files.edit(&item);
    assert_eq!(rows(&files)[4], "#box");
    files.write("because");
    assert!(files.save_writing());
    let ask = one_ask(&mut files, |call| matches!(call, Call::EditComment { .. }));
    assert_eq!(ask.params(), json!({ "worktree": "w1", "id": "n1", "text": "because" }));
    answer(&mut files, &ask, Ok(json!({})));
    assert_eq!(
        (rows(&files)[4].as_str(), files.comments.current()),
        ("#n1", Some(&item))
    );
    files.remove(&item);
    one_ask(&mut files, |call| *call == Call::RemoveComment("n1".into()));
}

/// The change stays one with a comment in the middle, and the reader stays at his line when one comes above it.
#[test]
fn a_comment_divides_nothing_and_moves_nothing() {
    let mut files = files(Vec::new());
    let before = files.changes.position();
    files.changes.scroll_to(60.0);
    let place = files.changes.position();
    files.comments.set(vec![note("n1", ChangeGroup::Unstaged, 10, "ten")]);
    files.pump();
    assert_eq!(before, 0.0);
    assert!(files.changes.position() >= place);
    assert_eq!(
        rows(&files),
        ["...", "ten", "#n1", "eleven", "new", "thirteen", "fourteen"]
    );
    assert_eq!(files.changes.blocks[0].stops, [4]);
    files.changes.step(true);
    assert_eq!(files.changes.current(), Some((0, 4..5)));
}

/// The ones in the changes by their place, then those in other files, which open; folded ones are passed by.
#[test]
fn the_next_comment_is_found_wherever_it_is() {
    let mut other = note("n3", ChangeGroup::Unstaged, 7, "x");
    other.note.path = "b".to_owned();
    let mut sent = note("n4", ChangeGroup::Unstaged, 11, "eleven");
    sent.note.state = NoteState::Sent;
    let of = |id, line, code| note(id, ChangeGroup::Unstaged, line, code);
    let mut files = files(vec![of("n2", 13, "thirteen"), of("n1", 10, "ten"), sent, other]);
    let mut seen = Vec::new();
    while files.step_comment(true, 0) {
        let page = files.page().cloned();
        seen.push((files.comments.current().cloned().expect("one"), page));
    }
    let item = |id: &str| Item::Note(id.to_owned());
    let changes = Some(Page::Changes);
    assert_eq!(
        seen,
        [
            (item("n1"), changes.clone()),
            (item("n2"), changes),
            (item("n3"), Some(Page::File("b".to_owned())))
        ]
    );
}

#[test]
fn the_box_takes_more_lines_or_fewer() {
    let mut files = files(Vec::new());
    files.changes.step(true);
    files.comment_here();
    let lines = |files: &Files| {
        let open = files.comments.open().expect("a box");
        (open.anchor.first, open.anchor.last)
    };
    for (begin, down, want) in [
        (false, true, (12, 13)),
        (false, true, (12, 14)),
        (false, true, (12, 14)),
        (true, false, (11, 14)),
        (true, true, (12, 14)),
        (false, false, (12, 13)),
    ] {
        files.stretch(begin, down);
        files.pump();
        assert_eq!(lines(&files), want);
        let open = files.comments.open().expect("a box");
        assert_eq!(open.quote.code.len() as u32, want.1 - want.0 + 1, "with their text");
    }
    assert_eq!(rows(&files)[5], "#box", "under the last line");
}

/// One message at a time, and what it was refused for is told.
#[test]
fn a_message_goes_once() {
    let mut files = files(vec![note("n1", ChangeGroup::Unstaged, 12, "new")]);
    let agent: TerminalId = "t_1".parse().expect("an id");
    files.send(Message::Comments, agent.clone(), SendWhen::Idle);
    files.send(Message::Explain, agent, SendWhen::Now);
    let asks = files.take_asks();
    let [ask] = asks.as_slice() else { panic!("{asks:?}") };
    assert_eq!(ask.method(), "changes.send_notes");
    assert_eq!(
        ask.params(),
        json!({ "worktree": "w1", "terminal": "t_1", "when": "idle" })
    );
    assert_eq!(
        answer(&mut files, ask, Err("it asks something".into())).as_deref(),
        Some("it asks something")
    );
    assert_eq!(files.sending(), None);
}

/// It is on its way while he looks at another worktree, and is over when its answer comes there; a connection that ends
/// ends it too.
#[test]
fn a_message_stays_on_its_way_while_he_is_elsewhere() {
    let agent: TerminalId = "t_1".parse().expect("an id");
    let mut files = files(vec![note("n1", ChangeGroup::Unstaged, 12, "new")]);
    files.send(Message::Explain, agent.clone(), SendWhen::Idle);
    let serial = files.take_asks()[0].serial;
    files.leave();
    files.set_live(true, 3);
    assert_eq!(files.sending(), Some(&Message::Explain));
    files.send(Message::Explain, agent.clone(), SendWhen::Idle);
    assert!(
        !files
            .take_asks()
            .iter()
            .any(|ask| matches!(ask.call, Call::Send { .. }))
    );
    files.sent(serial + 100);
    assert!(files.sending().is_some(), "the answer to another one");
    files.sent(serial);
    assert_eq!(files.sending(), None);

    files.send(Message::Explain, agent, SendWhen::Idle);
    files.set_live(false, 4);
    assert_eq!(files.sending(), None);
}

/// `Delete` asks nothing: what an agent wrote, and what it was sent, is done with and stays.
#[test]
fn delete_takes_only_his_own_draft_away() {
    let agent = json!({ "by": "agent", "terminal": "t_1", "harness": "codex" });
    let mut theirs = note("n1", ChangeGroup::Unstaged, 12, "new");
    theirs.note.author = serde_json::from_value(agent).expect("an author");
    theirs.note.state = NoteState::Sent;
    let mut sent = note("n2", ChangeGroup::Unstaged, 12, "new");
    sent.note.state = NoteState::Sent;
    let mut files = files(vec![theirs, sent, note("n3", ChangeGroup::Unstaged, 12, "new")]);
    files.take_asks();
    for id in ["n1", "n2", "n3"] {
        files.put_away(&Item::Note(id.into()));
    }
    let calls: Vec<Call> = files.take_asks().into_iter().map(|ask| ask.call).collect();
    assert_eq!(
        calls,
        [
            Call::MarkComment("n1".into(), NoteState::Done),
            Call::MarkComment("n2".into(), NoteState::Done),
            Call::RemoveComment("n3".into()),
        ]
    );
}

/// One written while comparing with a branch says with which: its old lines are that branch's.
#[test]
fn a_comment_on_a_branch_names_the_branch() {
    let mut files = files(Vec::new());
    let main = Against::Branch("main".to_owned());
    files.compare_with(main.clone(), 2);
    let anchor = |group| Anchor {
        path: "a".to_owned(),
        group,
        side: Side::Old,
        first: 3,
        last: 3,
    };
    for (group, against) in [(ChangeGroup::Branch, main), (ChangeGroup::Unstaged, Against::Commit)] {
        files.comment_on(anchor(group));
        files.write("why?");
        assert!(files.save_writing());
        let ask = one_ask(&mut files, |call| matches!(call, Call::AddComment { .. }));
        assert_eq!(ask.params()["against"], serde_json::to_value(&against).expect("json"));
    }
}

/// `Enter`: his draft opens to be changed, what an agent wrote folds away and comes back.
#[test]
fn enter_changes_a_draft_and_folds_the_others() {
    let mut theirs = note("n1", ChangeGroup::Unstaged, 12, "new");
    let agent = json!({ "by": "agent", "terminal": "t_1", "harness": "codex" });
    theirs.note.author = serde_json::from_value(agent).expect("an author");
    let mut files = files(vec![theirs, note("n2", ChangeGroup::Unstaged, 12, "new")]);
    let item = |id: &str| Item::Note(id.to_owned());
    let folded = |files: &Files| files.comments.folded(&files.comments.note("n1").expect("it").note);
    files.open_or_turn(&item("n1"));
    assert!(folded(&files) && files.comments.open().is_none());
    files.open_or_turn(&item("n1"));
    assert!(!folded(&files));
    files.open_or_turn(&item("n2"));
    assert_eq!(files.comments.open().and_then(|open| open.note.as_deref()), Some("n2"));
}

#[test]
fn a_box_thrown_away_is_gone_from_the_page() {
    let mut files = files(vec![note("n1", ChangeGroup::Unstaged, 10, "ten")]);
    files.changes.step(true);
    files.comment_here();
    files.write("no");
    let open = Item::Writing(files.comments.open().expect("a box").id);
    files.go_to(Item::Note("n1".to_owned()));
    files.remove(&open);
    files.pump();
    assert_eq!(
        rows(&files),
        ["...", "ten", "#n1", "eleven", "new", "thirteen", "fourteen"]
    );
    assert_eq!(
        files.comments.current(),
        Some(&Item::Note("n1".to_owned())),
        "he stays where he was"
    );
}

/// The comments come before the diff, another file opens, another comparison is chosen: they are always under their lines.
#[test]
fn comments_find_their_lines_whatever_comes_first() {
    let of = |id: &str, path: &str| {
        let mut placed = note(id, ChangeGroup::Unstaged, 2, "two");
        placed.note.path = path.to_owned();
        placed
    };
    let mut files = files(Vec::new());
    let open = |files: &mut Files, path: &str| {
        files.open_file(path, None, 5);
        let ask = one_ask(files, |call| matches!(call, Call::Read(_)));
        answer(
            files,
            &ask,
            Ok(json!({ "kind": "text", "size": 1, "text": "one\ntwo\nthree\n" })),
        );
        let block = &files.file.blocks[0];
        let row = block
            .rows
            .iter()
            .position(|row| matches!(row, crate::vm::files::doc::Row::Remark(_)));
        (row, block.remarks.len())
    };
    files.comments.set(vec![of("n1", "x"), of("n2", "y")]);
    files.pump();
    assert_eq!(open(&mut files, "x"), (Some(2), 1));
    assert_eq!(open(&mut files, "y"), (Some(2), 1));

    files.comments.set(vec![note("n3", ChangeGroup::Unstaged, 12, "new")]);
    files.open_changes(None, 6);
    let list = json!({ "files": [change(ChangeGroup::Unstaged, "a", ChangeKind::Modified, 1, 0)], "more": false });
    for against in [Against::Branch("main".to_owned()), Against::Commit] {
        files.compare_with(against, 6);
        let ask = one_ask(&mut files, |call| matches!(call, Call::Changes(..)));
        answer(&mut files, &ask, Ok(list.clone()));
        let ask = one_ask(&mut files, |call| matches!(call, Call::Diff { .. }));
        let lines = json!([{ "kind": "same", "text": "eleven" }, { "kind": "added", "text": "new" }]);
        let Call::Diff { files: ids, .. } = &ask.call else {
            panic!("{ask:?}")
        };
        let diff = json!([{ "id": ids[0], "hunks": [{ "old_start": 11, "new_start": 11, "lines": lines }] }]);
        answer(&mut files, &ask, Ok(diff));
        assert_eq!(rows(&files), ["...", "eleven", "new", "#n3"]);
    }
}

/// AC-FILES-24: with nothing to go on to, the comment gone to last comes back in sight, once.
#[test]
fn the_only_comment_is_found_again_after_scrolling() {
    let mut files = files(vec![note("n1", ChangeGroup::Unstaged, 14, "fourteen")]);
    files.changes.set_size(files.changes.metrics(), 60.0);
    assert!(files.step_comment(true, 0));
    let there = files.changes.position();
    assert!(!files.step_comment(true, 0), "it is in sight");
    files.changes.scroll_to(0.0);
    assert!(there > 0.0 && files.step_comment(true, 0));
    assert_eq!(files.changes.position(), there);
}

/// `d` is for what somebody has: his own draft no agent got does not become one that was sent.
#[test]
fn a_draft_is_not_marked() {
    let mut files = files(vec![note("n1", ChangeGroup::Unstaged, 12, "new")]);
    files.mark("n1");
    assert!(files.take_asks().is_empty());
}

/// A key in the box changes no layout, however many files there are.
#[test]
fn what_he_types_places_nothing_anew() {
    let mut files = files(Vec::new());
    files.changes.step(true);
    files.comment_here();
    let before = (files.comments.revision(), files.changes.revision());
    files.write("a word");
    assert_eq!((files.comments.revision(), files.changes.revision()), before);
    assert_eq!(files.comments.open().map(|open| open.text.as_str()), Some("a word"));
}

/// A comparison shows a part: whether the code stands once is read from the file, of the version he sees alone.
#[test]
fn whether_the_code_stands_once_is_asked_of_the_file() {
    for (text, once) in [
        (
            "1\n2\n3\n4\n5\n6\n7\n8\n9\nten\neleven\nnew\nthirteen\nfourteen\n",
            true,
        ),
        (
            "new\n2\n3\n4\n5\n6\n7\n8\n9\nten\neleven\nnew\nthirteen\nfourteen\n",
            false,
        ),
        ("ten\nnew\nother\n", false),
    ] {
        let mut files = files(Vec::new());
        files.changes.step(true);
        files.comment_here();
        let ask = one_ask(&mut files, |call| matches!(call, Call::Stands { .. }));
        assert_eq!((ask.method(), ask.params()["path"].as_str()), ("files.read", Some("a")));
        answer(&mut files, &ask, Ok(json!({ "kind": "text", "size": 1, "text": text })));
        assert_eq!(files.comments.open().expect("a box").quote.alone, once, "{text}");
    }
}
