use serde_json::{Value, json};
use zookeepr_proto::files::{Against, ChangeGroup, ChangeKind};

use super::super::{Showing, Side, Status};
use super::*;
use crate::vm::files::ask::{Ask, Call};
use crate::vm::files::changes::tests::change;
use crate::vm::files::reply::Reply;
use crate::vm::files::view::Folded;

const ALL: Showing = Showing {
    list: Some(Side::Changes),
    page: true,
};

/// The core: what each file is now, in the group it stands in.
#[derive(Default)]
struct Core(Vec<(ChangeGroup, &'static str, &'static str)>);

impl Core {
    fn answer(&self, ask: &Ask) -> Option<Value> {
        let content = |id: &ChangeId| {
            let found = self
                .0
                .iter()
                .find(|(group, path, _)| (*group, *path) == (id.group, id.path.as_str()));
            found.map(|(_, _, content)| *content)
        };
        Some(match &ask.call {
            Call::Changes(_, asked) => {
                let files = self.0.iter().map(|(group, path, content)| {
                    let mut change = change(*group, path, ChangeKind::Modified, 1, 0);
                    change.content = asked.iter().any(|of| of == path).then(|| (*content).to_owned());
                    change
                });
                json!({ "files": files.collect::<Vec<_>>() })
            }
            Call::Diff { files, .. } => files
                .iter()
                .map(|id| {
                    let lines = json!([{ "kind": "added", "text": content(id) }]);
                    json!({ "id": id, "hunks": [{ "old_start": 1, "new_start": 1, "lines": lines }], "content": content(id) })
                })
                .collect(),
            _ => return None,
        })
    }

    /// Answers until nothing more is asked.
    fn settle(&self, files: &mut Files, now: u64) {
        loop {
            let asks = files.take_asks();
            let mut answered = false;
            for ask in &asks {
                if let Some(value) = self.answer(ask) {
                    files.answer(ask, Reply::of(ask, Ok(value)), now);
                    answered = true;
                }
            }
            if !answered {
                return;
            }
        }
    }
}

fn id(group: ChangeGroup, path: &str) -> ChangeId {
    ChangeId {
        group,
        path: path.to_owned(),
    }
}

fn open(core: &Core, kept: Kept) -> Files {
    let mut files = Files::with("w1", kept);
    files.set_live(true, 0);
    let status = Status {
        git: true,
        versions: true,
        ..Status::default()
    };
    files.set_status(status, 0);
    files.changes.set_size(files.changes.metrics(), 400.0);
    files.open_changes(None, 0);
    files.show(ALL, 0);
    core.settle(&mut files, 0);
    files
}

/// The ticked files, all of them folded and the others not.
fn ticked(files: &Files) -> Vec<String> {
    let blocks = files.changes.blocks.iter();
    let seen = |block: &&crate::vm::files::block::Block| {
        let seen = block.id().is_some_and(|id| files.changes.is_seen(id));
        assert_eq!(seen, block.folded == Some(Folded::Seen), "{}", block.path());
        seen
    };
    blocks.filter(seen).map(|block| block.path().to_owned()).collect()
}

use ChangeGroup::{Branch, Staged, Unstaged};

/// AC-FILES-91: a tick goes when the file is edited, also by as many lines, and stays for everything else: when it is staged,
/// while the app is away, and in a comparison he comes back to.
#[test]
fn a_tick_stands_for_what_he_saw() {
    let mut core = Core(vec![
        (Unstaged, "a", "a1"),
        (Unstaged, "b", "b1"),
        (Unstaged, "c", "c1"),
    ]);
    let mut files = open(&core, Kept::default());
    files.turn_tick(&id(Unstaged, "a"), 1);
    files.turn_tick(&id(Unstaged, "b"), 1);
    assert_eq!((ticked(&files), files.seen()), (vec!["a".into(), "b".into()], 2));

    core.0[1].2 = "b2";
    files.refresh(2);
    core.settle(&mut files, 2);
    assert_eq!((ticked(&files), files.seen()), (vec!["a".to_owned()], 1));

    core.0[0].0 = Staged;
    files.refresh(3);
    core.settle(&mut files, 3);
    assert_eq!(ticked(&files), ["a"], "staged");

    let kept = Kept {
        ticks: files.ticks().clone(),
        ..Kept::default()
    };
    let mut files = open(&core, kept);
    assert_eq!(ticked(&files), ["a"], "after a restart");

    let branch = Core(vec![(Branch, "a", "other"), (Branch, "c", "c1")]);
    files.compare_with(Against::Branch("main".into()), 4);
    branch.settle(&mut files, 4);
    assert_eq!(
        ticked(&files),
        Vec::<String>::new(),
        "another change than the one he saw"
    );
    files.compare_with(Against::Commit, 5);
    core.settle(&mut files, 5);
    assert_eq!(ticked(&files), ["a"]);
    files.turn_tick(&id(Staged, "a"), 6);
    assert_eq!((ticked(&files), files.ticks().has("a", "a1")), (Vec::new(), false));
}

/// He ticks what he sees: a file that was edited since its diff was read is not ticked by that.
#[test]
fn a_tick_is_of_the_diff_on_the_page() {
    let mut core = Core(vec![(Unstaged, "a", "a1")]);
    let mut files = open(&core, Kept::default());
    core.0[0].2 = "a2";
    files.turn_tick(&id(Unstaged, "a"), 1);
    assert_eq!(ticked(&files), ["a"], "nobody knows yet");
    files.refresh(2);
    core.settle(&mut files, 2);
    assert_eq!(ticked(&files), Vec::<String>::new());
}

/// Ticked in the list before its diff was read, as a large one is: the core says what it is.
#[test]
fn a_file_that_was_not_read_is_ticked_too() {
    let core = Core(vec![(Unstaged, "Cargo.lock", "l1"), (Unstaged, "a", "a1")]);
    let mut files = open(&core, Kept::default());
    files.turn_tick(&id(Unstaged, "Cargo.lock"), 1);
    assert_eq!(files.seen(), 1);
    assert!(files.ticks().is_empty());
    core.settle(&mut files, 1);
    assert_eq!((files.seen(), files.ticks().has("Cargo.lock", "l1")), (1, true));
}

/// A file that stands in both groups is seen with both.
#[test]
fn a_file_staged_in_part_counts_once() {
    let core = Core(vec![(Staged, "a", "a1"), (Unstaged, "a", "a2"), (Unstaged, "b", "b1")]);
    let mut files = open(&core, Kept::default());
    files.turn_tick(&id(Staged, "a"), 1);
    assert_eq!((files.seen(), files.list.count()), (0, 2));
    files.turn_tick(&id(Unstaged, "a"), 1);
    assert_eq!(files.seen(), 1);
}

/// AC-FILES-91: one key after the other goes through all of them.
#[test]
fn ticking_goes_on_to_the_next_file() {
    let core = Core(vec![
        (Unstaged, "a", "a1"),
        (Unstaged, "b", "b1"),
        (Unstaged, "c", "c1"),
    ]);
    let mut files = open(&core, Kept::default());
    files.turn_tick(&id(Unstaged, "b"), 0);
    files.tick_and_go_on(0, 1);
    let gone = files.changes.gone_to();
    assert_eq!((ticked(&files), gone), (vec!["a".into(), "b".into()], Some(2)));
    files.tick_and_go_on(2, 2);
    assert_eq!((files.seen(), files.changes.gone_to()), (3, Some(2)));
    files.tick_and_go_on(2, 3);
    assert_eq!(ticked(&files), ["a", "b"], "the same key takes it away");
}

/// What cannot tell an edit from none has no ticks: a core before alpha 8.
#[test]
fn an_older_core_has_no_ticks() {
    let core = Core(vec![(Unstaged, "a", "a1")]);
    let mut files = open(&core, Kept::default());
    files.set_status(
        Status {
            git: true,
            ..Status::default()
        },
        1,
    );
    files.turn_tick(&id(Unstaged, "a"), 1);
    assert!(!files.can_tick() && files.seen() == 0);
}

/// A file he opened that is gone is not offered again.
#[test]
fn a_file_that_cannot_be_read_is_no_recent_one() {
    let mut files = open(&Core::default(), Kept::default());
    for path in ["a", "gone"] {
        files.opened(path, 5);
        files.open_file(path, None, 0);
    }
    let asks = files.take_asks();
    let read = asks
        .iter()
        .find(|ask| ask.call == Call::Read("gone".into()))
        .expect("it");
    files.answer(read, Err("no such file".into()), 1);
    let left: Vec<&str> = files.recent().iter().map(|opened| opened.path.as_str()).collect();
    assert_eq!(left, ["a"]);
}
