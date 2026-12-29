use std::sync::Arc;

use zookeepr_proto::files::{Change, ChangeGroup, ChangeId, ChangeKind, Changes, FileDiff};

use super::super::{Showing, Status};
use super::*;
use crate::vm::files::ask::Ask;
use crate::vm::files::doc::{Doc, Row};
use crate::vm::files::reply::Reply;

fn change(path: &str, kind: ChangeKind, lines: Option<u32>) -> Change {
    Change {
        group: ChangeGroup::Unstaged,
        path: path.into(),
        old_path: None,
        kind,
        added: lines,
        removed: lines,
        endings: None,
        only: None,
        content: None,
    }
}

fn id(path: &str) -> ChangeId {
    ChangeId {
        group: ChangeGroup::Unstaged,
        path: path.into(),
    }
}

/// The changes of a worktree with `files` on the page, listed and compared; returned with what was asked since.
fn compared(versions: bool, files: Vec<Change>) -> (Files, Vec<Ask>) {
    let mut state = Files::new("w", []);
    state.set_live(true, 0);
    let status = Status {
        git: true,
        versions,
        ..Status::default()
    };
    state.set_status(status, 0);
    state.open_changes(None, 0);
    state.show(Showing { list: None, page: true }, 0);
    let listed = state.take_asks();
    let ask = listed
        .iter()
        .find(|ask| matches!(ask.call, Call::Changes(..)))
        .expect("the list is asked for");
    state.answer(ask, Ok(Reply::Changes(Changes { files, more: false })), 0);
    state.changes.set_size(state.changes.metrics(), 600.0);
    state.pump();
    for ask in state.take_asks() {
        let Call::Diff { files, .. } = &ask.call else { continue };
        let docs = files.iter().map(|id| {
            let binary = !id.path.ends_with(".svg");
            let diff = FileDiff {
                id: id.clone(),
                hunks: Vec::new(),
                binary,
                more: false,
                ended: false,
                stamp: None,
                content: None,
            };
            let doc = if binary {
                Doc::compared(&diff, 3)
            } else {
                Doc::plain("<svg/>", false)
            };
            (id.clone(), Arc::new(doc))
        });
        let docs = docs.collect();
        state.answer(&ask, Ok(Reply::Diff(docs)), 0);
    }
    let asked = state.take_asks();
    (state, asked)
}

fn pictured(state: &Files) -> Vec<String> {
    let blocks = state.changes.blocks.iter();
    blocks
        .filter(|block| block.rows.contains(&Row::Pictures))
        .map(|block| block.path().to_owned())
        .collect()
}

#[test]
fn changed_pictures_take_the_place_of_their_lines_where_the_core_gives_both_sides() {
    let files = || {
        vec![
            change("a.png", ChangeKind::Modified, None),
            change("b.svg", ChangeKind::Modified, Some(1)),
            change("c.bin", ChangeKind::Modified, None),
        ]
    };
    assert_eq!(pictured(&compared(true, files()).0), ["a.png", "b.svg"]);
    assert_eq!(pictured(&compared(false, files()).0), Vec::<String>::new());
}

#[test]
fn an_svg_turns_to_its_lines_and_back_and_a_raster_stays() {
    let files = vec![
        change("a.png", ChangeKind::Modified, None),
        change("b.svg", ChangeKind::Modified, Some(1)),
    ];
    let mut state = compared(true, files).0;
    assert!(state.turns() && !state.shows_code());
    state.turn_look();
    assert_eq!(pictured(&state), ["a.png"]);
    assert!(state.shows_code());
    assert_eq!(state.as_code(), [Kind::Svg], "it is kept for every SVG");
    state.turn_look();
    assert_eq!(pictured(&state), ["a.png", "b.svg"]);
}

#[test]
fn a_side_is_asked_for_once_as_the_comparison_names_it() {
    let mut state = compared(true, vec![change("a.png", ChangeKind::Modified, None)]).0;
    let of = state.version_of(&id("a.png"), true);
    state.want_picture(&of);
    state.want_picture(&of);
    let asks = state.take_asks();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].method(), "changes.file");
    assert_eq!(
        asks[0].params(),
        serde_json::json!({
            "worktree": "w", "against": "commit", "file": {"group": "unstaged", "path": "a.png"}, "old": true,
        })
    );
    // A side of another comparison is not asked for.
    state.compare_with(zookeepr_proto::files::Against::Branch("main".into()), 1);
    state.take_asks();
    state.pictured(&of);
    state.want_picture(&of);
    assert_eq!(state.take_asks(), []);
}

#[test]
fn a_new_diff_of_a_picture_says_it_may_be_another() {
    let mut state = compared(true, vec![change("a.png", ChangeKind::Modified, None)]).0;
    assert_eq!(state.take_renewed(), [id("a.png")]);
    assert_eq!(state.take_renewed(), []);
}
