use serde_json::{Value, json};
use zookeepr_proto::files::{Change, ChangeGroup, Changes};

use super::super::block::NOT_UTF8;
use super::super::changes::tests::change;
use super::super::pace::POLL_MS;
use super::*;

#[path = "state/walk_tests.rs"]
mod walk;

const TREE: Showing = Showing {
    list: Some(Side::Files),
    page: false,
};
const LIST: Showing = Showing {
    list: Some(Side::Changes),
    page: false,
};
const PAGE: Showing = Showing {
    list: Some(Side::Changes),
    page: true,
};

fn status(checked_at_ms: u64, working: bool) -> Status {
    Status {
        focused: false,
        git: true,
        checked_at_ms,
        lines: None,
        counts: None,
        working,
        comments: false,
        versions: false,
        gone: false,
    }
}

/// A connected worktree under git of which `showing` is on the screen.
fn files(showing: Showing) -> Files {
    let mut files = Files::new("w1", []);
    files.set_status(status(1, false), 0);
    files.set_live(true, 0);
    files.show(showing, 0);
    files.changes.set_size(files.changes.metrics(), 400.0);
    files
}

/// The questions that go now, by what they ask for.
fn sent(files: &mut Files) -> (Vec<String>, Vec<Ask>) {
    let asks = files.take_asks();
    let name = |ask: &Ask| match &ask.call {
        Call::List(dir) => format!("dir {dir}"),
        Call::Read(path) => format!("file {path}"),
        Call::Find(text) => format!("find {text}"),
        Call::Changes(of) => format!("list {:?}", of.against),
        Call::Diff { files, .. } => format!("diff {}", files.len()),
        Call::Bases(None) => "bases".to_owned(),
        Call::Bases(Some(of)) => format!("bases of {of}"),
        Call::Stage { stage, part, .. } => {
            format!("stage {stage}{}", if part.is_some() { " part" } else { "" })
        }
        other => format!("{other:?}"),
    };
    (asks.iter().map(name).collect(), asks)
}

fn answer(files: &mut Files, ask: &Ask, value: Value, now: u64) -> Option<String> {
    files.answer(ask, Reply::of(ask, Ok(value)), now)
}

fn listed(paths: &[(&str, ChangeKind)]) -> Value {
    let of = |(path, kind): &(&str, ChangeKind)| -> Change { change(ChangeGroup::Unstaged, path, *kind, 1, 0) };
    serde_json::to_value(Changes {
        files: paths.iter().map(of).collect(),
        more: false,
    })
    .expect("json")
}

fn folder(names: &[&str]) -> Value {
    let of = |name: &&str| json!({ "name": name.trim_end_matches('/'), "kind": if name.ends_with('/') { "dir" } else { "file" } });
    json!({ "entries": names.iter().map(of).collect::<Vec<_>>() })
}

fn diff_of(ask: &Ask) -> Value {
    let Call::Diff { files, .. } = &ask.call else {
        panic!("{ask:?}")
    };
    let of = |id: &ChangeId| json!({ "id": id, "hunks": [{ "old_start": 1, "new_start": 1, "lines": [{ "kind": "added", "text": id.path }] }] });
    files.iter().map(of).collect()
}

#[test]
fn a_closed_sidebar_asks_nothing() {
    let mut files = files(Showing::default());
    files.set_status(status(2, true), 5);
    files.poll(10_000);
    assert_eq!((files.due(), sent(&mut files).0.len()), (None, 0));
    files.show(TREE, 10_000);
    assert_eq!(sent(&mut files).0, ["list Commit", "dir "]);
}

/// AC-FILES-76: the branch compared with is old from ten commits on; a core that answers only for the usual base says it of
/// that one. The question goes with the choice, and an answer about the branch before says nothing of this one.
#[test]
fn an_old_base_is_named_from_ten_commits_on() {
    let behind =
        |branch: &str, count: u32| json!({ "branch": branch, "of": format!("origin/{branch}"), "count": count });
    let told = |files: &Files| files.old_base().map(|b| (b.of.clone(), b.count));
    let mut files = files(LIST);
    let (_, asks) = sent(&mut files);
    let old = json!({ "branches": ["main", "next"], "behind": behind("main", 400) });
    answer(&mut files, &asks[1], old.clone(), 100);
    assert_eq!(told(&files), None, "compared with the last commit");

    files.compare_with(Against::Branch("main".into()), 200);
    let (names, asks) = sent(&mut files);
    assert_eq!(names, ["list Branch(\"main\")", "bases of main"]);
    assert_eq!(told(&files), Some(("origin/main".to_owned(), 400)));

    files.compare_with(Against::Branch("next".into()), 300);
    assert_eq!(told(&files), None);
    let (names, newer) = sent(&mut files);
    assert_eq!(names, ["list Branch(\"next\")", "bases of next"]);
    for (count, shown) in [(9, None), (10, Some(("origin/next".to_owned(), 10)))] {
        let mut answered = old.clone();
        answered["compared"] = behind("next", count);
        answer(&mut files, &newer[1], answered, 400);
        assert_eq!(told(&files), shown);
    }
    let mut late = old;
    late["compared"] = behind("main", 400);
    answer(&mut files, &asks[1], late, 500);
    assert_eq!(told(&files), None);
}

/// While an agent works, what is shown is asked for 3 s after the last answer; a move of the status alone does not hurry it.
/// Without one the status moves are all there is.
#[test]
fn an_agent_at_work_keeps_the_list_current() {
    let mut files = files(LIST);
    let (names, asks) = sent(&mut files);
    assert_eq!(names, ["list Commit", "bases"]);
    answer(&mut files, &asks[0], listed(&[("a", ChangeKind::Modified)]), 100);
    assert_eq!(files.due(), None);
    files.set_status(status(2, true), 200);
    assert_eq!((sent(&mut files).0.len(), files.due()), (0, Some(100 + POLL_MS)));
    files.poll(100 + POLL_MS);
    let (names, asks) = sent(&mut files);
    assert_eq!((names, files.due()), (vec!["list Commit".to_owned()], None));
    answer(&mut files, &asks[0], listed(&[]), 4_000);
    files.set_status(status(3, false), 4_001);
    assert_eq!(sent(&mut files).0, ["list Commit"]);
}

/// What an editor writes nobody tells of: with the user at the window it is looked for every ten seconds, not for a tenth of
/// the time a slow answer takes, and not while he is elsewhere.
#[test]
fn at_rest_it_is_looked_at_now_and_then() {
    let mut files = files(LIST);
    let (_, asks) = sent(&mut files);
    let at_the_window = |focused, checked| Status {
        focused,
        ..status(checked, false)
    };
    files.set_status(at_the_window(true, 1), 0);
    answer(&mut files, &asks[0], listed(&[]), 100);
    assert_eq!(files.due(), Some(100 + IDLE_POLL_MS));
    files.poll(100 + IDLE_POLL_MS);
    let (names, asks) = sent(&mut files);
    assert_eq!(names, ["list Commit"]);
    answer(&mut files, &asks[0], listed(&[]), 13_100);
    assert_eq!(files.due(), Some(13_100 + 30_000), "it took 3 s");
    files.set_status(at_the_window(false, 1), 14_000);
    assert_eq!(files.due(), None);
}

/// The core's first look after a start: it saves a question when it found what the list has. A file that came between the
/// list and that look is asked for, whichever answer is first: nobody else would.
#[test]
fn the_first_look_is_asked_after_only_when_it_found_something_else() {
    let look = |counts| Status {
        counts,
        ..status(7, false)
    };
    for (counts, more) in [
        (Some((0, 1)), false),
        (Some((0, 2)), true),
        (Some((1, 0)), true),
        (None, true),
    ] {
        for before in [false, true] {
            let mut files = Files::new("w1", []);
            files.set_status(status(0, false), 0);
            files.set_live(true, 0);
            files.show(LIST, 0);
            let (_, asks) = sent(&mut files);
            if before {
                files.set_status(look(counts), 50);
                assert_eq!(sent(&mut files).0, Vec::<String>::new(), "one at a time");
            }
            let list = asks.iter().find(|ask| matches!(ask.call, Call::Changes(..)));
            let list = list.expect("the list is asked for");
            answer(&mut files, list, listed(&[("a", ChangeKind::Modified)]), 100);
            if !before {
                files.set_status(look(counts), 150);
            }
            assert_eq!(sent(&mut files).0.len(), usize::from(more), "{counts:?} {before}");
        }
    }
}

/// A list that was cut knows no sums.
#[test]
fn a_cut_list_gives_no_lines() {
    let mut files = files(LIST);
    let (_, asks) = sent(&mut files);
    let mut cut = listed(&[("a", ChangeKind::Modified)]);
    cut["more"] = json!(true);
    answer(&mut files, &asks[0], cut, 1);
    assert_eq!(files.lines(), LineCount::default());
}

/// Another comparison is chosen while the answer to the first is on its way.
#[test]
fn the_answer_to_another_comparison_is_not_shown() {
    let mut files = files(PAGE);
    files.open_changes(None, 0);
    let (_, first) = sent(&mut files);
    let main = Against::Branch("main".into());
    files.compare_with(main.clone(), 1);
    let (names, second) = sent(&mut files);
    assert_eq!(names, [format!("list {main:?}"), "bases of main".to_owned()]);
    answer(&mut files, &second[0], listed(&[("new", ChangeKind::Modified)]), 5);
    answer(&mut files, &first[0], listed(&[("old", ChangeKind::Modified)]), 9);
    assert_eq!(files.list.files()[0].path, "new");
    // And the diff of a file with the same name in both.
    let (_, diffs) = sent(&mut files);
    files.compare_with(Against::Commit, 10);
    let (_, list) = sent(&mut files);
    answer(&mut files, &list[0], listed(&[("new", ChangeKind::Modified)]), 11);
    answer(&mut files, &diffs[0], diff_of(&diffs[0]), 12);
    assert!(files.changes.blocks[0].doc.is_none());
}

/// Staging changes the list: it is asked for at once, and once more when an older question was on its way.
#[test]
fn staging_asks_for_the_list_again() {
    let mut files = files(LIST);
    let (_, asks) = sent(&mut files);
    answer(&mut files, &asks[0], listed(&[("a", ChangeKind::Modified)]), 1);
    files.set_status(status(2, false), 2);
    let (_, before) = sent(&mut files);
    files.stage(vec!["a".into()], true);
    let (names, stage) = sent(&mut files);
    assert_eq!(names, ["stage true"]);
    assert_eq!(answer(&mut files, &stage[0], json!({}), 3), None);
    assert_eq!(sent(&mut files).0.len(), 0, "one at a time");
    answer(&mut files, &before[0], listed(&[("a", ChangeKind::Modified)]), 4);
    assert_eq!(sent(&mut files).0, ["list Commit"]);
    let refused = files.answer(&stage[0], Err("index.lock exists".into()), 5);
    assert_eq!(refused.as_deref(), Some("index.lock exists"));
}

/// Git refuses all of them for one in conflict: that one is left out, and alone it is said why.
#[test]
fn a_file_in_conflict_is_never_asked_to_be_staged() {
    let mut files = files(LIST);
    let (_, asks) = sent(&mut files);
    let both = listed(&[("a", ChangeKind::Modified), ("b", ChangeKind::Conflicted)]);
    answer(&mut files, &asks[0], both, 1);
    sent(&mut files);
    assert_eq!(files.stage(vec!["b".into()], true), Some(super::super::block::CONFLICT));
    assert_eq!(sent(&mut files).0.len(), 0);
    assert_eq!(files.stage(vec!["a".into(), "b".into()], true), None);
    let (_, asks) = sent(&mut files);
    let Call::Stage { paths, .. } = &asks[0].call else {
        panic!("{asks:?}")
    };
    assert_eq!(paths, &["a"]);
}

/// A new file shows in the folder it is in, or in the first read folder around it; one that only changed reads nothing.
#[test]
fn a_new_file_reads_its_folder_again() {
    let mut files = files(TREE);
    let (_, asks) = sent(&mut files);
    answer(&mut files, &asks[0], listed(&[]), 1);
    answer(&mut files, &asks[1], folder(&["src/", "a"]), 1);
    files.toggle_dir("src", 2);
    let (names, asks) = sent(&mut files);
    assert_eq!(names, ["dir src"]);
    answer(&mut files, &asks[0], folder(&["b"]), 3);
    for (at, change, want) in [
        (2, ("a", ChangeKind::Modified), vec![]),
        (3, ("src/new/x", ChangeKind::Added), vec!["dir src".to_owned()]),
        (4, ("src/new/x", ChangeKind::Added), vec![]),
        (
            5,
            ("a", ChangeKind::Deleted),
            vec!["dir ".to_owned(), "dir src".to_owned()],
        ),
    ] {
        files.set_status(status(at, false), at);
        let (_, asks) = sent(&mut files);
        answer(&mut files, &asks[0], listed(&[change]), at);
        let (names, asks) = sent(&mut files);
        assert_eq!(names, want, "{change:?}");
        for ask in &asks {
            answer(&mut files, ask, folder(&["src/", "a"]), at);
        }
    }
}

/// Without git nothing says what changed: the open folders are read again while an agent works.
#[test]
fn without_git_the_folders_are_read_again() {
    let mut files = Files::new("w1", ["src".to_owned()]);
    files.set_live(true, 0);
    files.set_status(
        Status {
            working: true,
            ..Status::default()
        },
        0,
    );
    files.show(TREE, 0);
    let (names, asks) = sent(&mut files);
    assert_eq!(names, ["dir "]);
    answer(&mut files, &asks[0], folder(&["src/"]), 10);
    let (names, asks) = sent(&mut files);
    assert_eq!(names, ["dir src"]);
    answer(&mut files, &asks[0], folder(&["b"]), 20);
    assert_eq!(files.due(), Some(10 + POLL_MS));
    files.poll(10 + POLL_MS);
    assert_eq!(sent(&mut files).0, ["dir ", "dir src"]);
}

/// Diffs are asked for while the tab is on the screen, one question at a time, and the file a click named is gone to as
/// soon as the list knows it.
#[test]
fn a_click_leads_to_the_file() {
    let mut files = files(LIST);
    let (_, asks) = sent(&mut files);
    let id = |path: &str| ChangeId {
        group: ChangeGroup::Unstaged,
        path: path.to_owned(),
    };
    files.open_changes(Some((id("b"), true)), 1);
    files.show(PAGE, 1);
    files.changes.set_size(files.changes.metrics(), 40.0);
    assert_eq!(files.changes.blocks.len(), 0);
    let many = [
        ("a", ChangeKind::Modified),
        ("b", ChangeKind::Modified),
        ("c", ChangeKind::Modified),
    ];
    answer(&mut files, &asks[0], listed(&many), 2);
    assert_eq!(files.changes.sticky().map(|(at, _)| at), Some(1));
    let (names, _) = sent(&mut files);
    assert!(names.contains(&"diff 3".to_owned()), "{names:?}");
    assert_eq!(files.list.cursor(), Some(&changes::Key::File(id("b"))));
}

#[test]
fn a_file_opens_at_a_line_and_the_next_one_replaces_it() {
    let mut files = files(PAGE);
    sent(&mut files);
    let text = |of: &str| json!({ "kind": "text", "size": 1, "text": format!("{of}\n").repeat(100) });
    files.open_file("a", Some(50), 1);
    let (names, first) = sent(&mut files);
    assert_eq!(names, ["file a"]);
    files.open_file("b", None, 2);
    let (_, second) = sent(&mut files);
    answer(&mut files, &second[0], text("b"), 3);
    answer(&mut files, &first[0], text("a"), 4);
    let shown = files.file.blocks[0].doc.as_ref().expect("the file");
    assert_eq!((shown.text(0), files.file.position()), ("b", 0.0));
    files.open_file("b", Some(50), 5);
    assert!(files.file.position() > 0.0);
    files.close();
    assert_eq!((files.page(), files.file.blocks.len()), (None, 0));
}

/// The connection goes while everything is on its way: nothing waits for ever, and it is asked for again.
#[test]
fn a_lost_connection_asks_again_when_it_is_back() {
    let mut files = files(PAGE);
    files.open_changes(None, 0);
    let (_, asks) = sent(&mut files);
    answer(&mut files, &asks[0], listed(&[("a", ChangeKind::Modified)]), 1);
    assert_eq!(sent(&mut files).0, ["diff 1"]);
    files.set_live(false, 2);
    files.refresh(3);
    assert_eq!(sent(&mut files).0.len(), 0);
    files.set_live(true, 4);
    assert_eq!(sent(&mut files).0, ["list Commit", "bases", "diff 1"]);
}

/// What is compared is named while there is nothing to show, and the base he chose stays his after a look at the rest.
#[test]
fn an_empty_comparison_says_why_and_the_chosen_base_stays() {
    let mut files = files(PAGE);
    files.open_changes(None, 0);
    let (_, asks) = sent(&mut files);
    answer(&mut files, &asks[0], listed(&[]), 1);
    let said = |files: &Files| files.no_changes().expect("nothing").0;
    assert_eq!(said(&files), "Nothing changed.");
    files.compare_with(Against::Branch("origin/main".into()), 2);
    assert_eq!(said(&files), "Comparing with origin/main…");
    let (_, asks) = sent(&mut files);
    answer(&mut files, &asks[0], listed(&[]), 3);
    assert_eq!(said(&files), "Everything here is already in origin/main.");
    files.compare_with(Against::Commit, 4);
    assert_eq!(files.base(), Some("origin/main"));
}

/// The numbers of the button: what the core counted by itself, else the list; nothing without git.
#[test]
fn the_button_counts_since_the_last_commit() {
    let mut files = files(LIST);
    let (_, asks) = sent(&mut files);
    answer(
        &mut files,
        &asks[0],
        listed(&[("a", ChangeKind::Modified), ("b", ChangeKind::Modified)]),
        1,
    );
    assert_eq!(files.lines().added, 2);
    let counted = LineCount { added: 13, removed: 6 };
    let new = Status {
        lines: Some(counted),
        ..status(1, false)
    };
    files.set_status(new, 2);
    assert_eq!(files.lines(), counted);
    files.set_status(Status { git: false, ..new }, 3);
    assert_eq!(files.lines(), LineCount::default());
}

/// The core lists a file whose name is not UTF-8 with marks in it, and then knows no such file.
#[test]
fn a_name_that_is_not_utf8_is_said_to_be_the_reason() {
    let mut files = files(PAGE);
    let odd = "caf\u{fffd}.txt";
    files.open_file(odd, None, 0);
    let (_, asks) = sent(&mut files);
    let read = asks
        .iter()
        .find(|ask| matches!(ask.call, Call::Read(_)))
        .expect("a question");
    files.answer(read, no_such_file(read), 1);
    assert_eq!(files.view().expect("the file").blocks[0].notes, [NOT_UTF8]);

    files.stage(vec![odd.to_owned()], true);
    let (_, asks) = sent(&mut files);
    let stage = asks
        .iter()
        .find(|ask| matches!(ask.call, Call::Stage { .. }))
        .expect("a question");
    assert_eq!(files.answer(stage, no_such_file(stage), 2).as_deref(), Some(NOT_UTF8));
}

fn no_such_file(ask: &Ask) -> Result<Reply, String> {
    Reply::of(ask, Err("there is no such file".to_owned()))
}

/// Two presses are one stage; once the diff was read again, or git refused, the same lines can be asked for anew.
#[test]
fn the_same_lines_are_staged_once() {
    let mut files = files(PAGE);
    sent(&mut files);
    let taken = Taken {
        id: ChangeId {
            group: ChangeGroup::Unstaged,
            path: "a".to_owned(),
        },
        part: zookeepr_proto::files::Part {
            stamp: "s".to_owned(),
            ignore_spacing: false,
            blocks: Vec::new(),
        },
    };
    let press = |files: &mut Files| {
        files.stage_part(taken.clone(), true);
        let (names, asks) = sent(files);
        (names.iter().filter(|name| *name == "stage true part").count(), asks)
    };
    let (first, asks) = press(&mut files);
    assert_eq!((first, press(&mut files).0), (1, 0));
    let stage = asks
        .iter()
        .find(|ask| matches!(ask.call, Call::Stage { .. }))
        .expect("it");
    files.answer(stage, Reply::of(stage, Err("busy".to_owned())), 1);
    assert_eq!(press(&mut files).0, 1, "refused");

    // The answer comes while he is elsewhere, and he may be back before it: the same.
    for (back, reply, again) in [
        (false, Err("busy".to_owned()), 1),
        (true, Err("busy".to_owned()), 1),
        (false, Ok(json!({})), 0),
        (true, Ok(json!({})), 0),
    ] {
        let mut files = files_of_taken();
        let (_, asks) = press(&mut files);
        let stage = asks
            .iter()
            .find(|ask| matches!(ask.call, Call::Stage { .. }))
            .expect("it");
        files.leave();
        if back {
            files.set_live(true, 2);
            assert_eq!(press(&mut files).0, 0, "it is still on its way");
            files.answer(stage, Reply::of(stage, reply), 3);
        } else {
            files.answer_away(stage, Reply::of(stage, reply));
            files.set_live(true, 3);
        }
        assert_eq!(press(&mut files).0, again, "back {back}");
    }

    // The connection ends before the answer, here or while he is elsewhere.
    for elsewhere in [false, true] {
        let mut files = files_of_taken();
        assert_eq!(press(&mut files).0, 1);
        if elsewhere {
            files.leave();
            files.lose_message();
        } else {
            files.set_live(false, 2);
        }
        files.set_live(true, 3);
        assert_eq!(press(&mut files).0, 1, "elsewhere {elsewhere}");
    }
}

/// The changes in front, with nothing on its way.
fn files_of_taken() -> Files {
    let mut files = files(PAGE);
    sent(&mut files);
    files
}

#[test]
fn a_press_on_the_same_place_waits_after_rows_moved() {
    let mut files = files(PAGE);
    sent(&mut files);
    assert!(files.means((10.0, 20.0), 5));
    assert!(files.means((10.0, 20.0), 6), "nothing moved");
    files.moved = Some(100);
    assert!(!files.means((12.0, 17.0), 599));
    assert!(files.means((10.0, 40.0), 200), "another place");
    assert!(files.means((10.0, 40.0), 600));
}

/// He typed when the connection went: what fits is asked for once it is back.
#[test]
fn a_search_goes_on_after_a_lost_connection() {
    let mut files = files(TREE);
    sent(&mut files);
    files.set_find("car", 1);
    assert_eq!(sent(&mut files).0, ["find car"]);
    files.set_live(false, 2);
    files.set_find("cart", 3);
    assert!(sent(&mut files).0.is_empty());
    files.set_live(true, 4);
    let (names, asks) = sent(&mut files);
    assert_eq!(names.iter().filter(|name| *name == "find cart").count(), 1, "{names:?}");
    let find = asks.iter().find(|ask| matches!(ask.call, Call::Find(_))).expect("it");
    answer(&mut files, find, json!({ "paths": ["cart.ts"] }), 5);
    assert_eq!(files.find.rows()[0].path, "cart.ts");
}

#[test]
fn a_file_opened_without_a_connection_is_read_when_it_is_back() {
    let mut files = files(PAGE);
    sent(&mut files);
    files.set_live(false, 1);
    files.open_file("a", None, 2);
    assert!(sent(&mut files).0.is_empty());
    files.set_live(true, 3);
    assert!(sent(&mut files).0.contains(&"file a".to_owned()));
}

/// The first comparison that fails says why; one that fails later leaves what was read.
#[test]
fn a_comparison_that_fails_says_so_or_keeps_the_list() {
    let mut files = files(PAGE);
    files.open_changes(None, 0);
    let (_, asks) = sent(&mut files);
    files.answer(&asks[0], Err("git is not there".into()), 1);
    assert_eq!(files.no_changes(), Some(("git is not there".to_owned(), true)));
    files.set_status(status(2, false), 2);
    let (_, asks) = sent(&mut files);
    answer(&mut files, &asks[0], listed(&[]), 3);
    files.set_status(status(3, false), 4);
    let (_, asks) = sent(&mut files);
    files.answer(&asks[0], Err("busy".into()), 5);
    assert_eq!(files.no_changes(), Some(("Nothing changed.".to_owned(), false)));
}

/// Another comparison shows nothing of the last one, not even for a file that is in both; the layout stays as it was.
#[test]
fn another_comparison_starts_afresh() {
    let mut files = files(PAGE);
    files.open_changes(None, 0);
    files.changes.set_split(true);
    let (_, asks) = sent(&mut files);
    answer(&mut files, &asks[0], listed(&[("a", ChangeKind::Modified)]), 1);
    let (_, diffs) = sent(&mut files);
    answer(&mut files, &diffs[0], diff_of(&diffs[0]), 2);
    assert!(files.changes.blocks[0].doc.is_some());
    files.compare_with(Against::Branch("main".into()), 3);
    let (_, asks) = sent(&mut files);
    answer(&mut files, &asks[0], listed(&[("a", ChangeKind::Modified)]), 4);
    assert!(
        files.changes.blocks[0].doc.is_none(),
        "still the lines of the last commit"
    );
    assert!(files.changes.split() && files.changes.height() == 400.0);
    assert_eq!(sent(&mut files).0, ["diff 1"]);
}

/// Without the changes in spacing the list and every diff are others.
#[test]
fn leaving_spacing_out_asks_for_everything_anew() {
    let mut files = files(PAGE);
    files.open_changes(None, 0);
    let (_, asks) = sent(&mut files);
    answer(&mut files, &asks[0], listed(&[("a", ChangeKind::Modified)]), 1);
    let (_, diffs) = sent(&mut files);
    answer(&mut files, &diffs[0], diff_of(&diffs[0]), 2);
    let ignores = |ask: &Ask| match &ask.call {
        Call::Changes(of) | Call::Diff { of, .. } => of.ignore_spacing,
        other => panic!("{other:?}"),
    };
    files.set_ignore_spacing(false, 3);
    assert!(sent(&mut files).0.is_empty(), "as it was");
    files.set_ignore_spacing(true, 3);
    let (names, asks) = sent(&mut files);
    assert_eq!((names, ignores(&asks[0])), (vec!["list Commit".to_owned()], true));
    answer(&mut files, &asks[0], listed(&[("a", ChangeKind::Modified)]), 4);
    let (names, asks) = sent(&mut files);
    assert_eq!((names, ignores(&asks[0])), (vec!["diff 1".to_owned()], true));
}

/// He looks at another tab and comes back: the changes are where he left them.
#[test]
fn the_changes_keep_their_place_while_nobody_looks() {
    let mut files = files(PAGE);
    files.open_changes(None, 0);
    let (_, asks) = sent(&mut files);
    let many: Vec<String> = (10..60).map(|at| format!("f{at}")).collect();
    let many: Vec<_> = many.iter().map(|path| (path.as_str(), ChangeKind::Modified)).collect();
    answer(&mut files, &asks[0], listed(&many), 1);
    files.changes.scroll_to(300.0);
    let place = files.changes.position();
    files.rest();
    files.show(PAGE, 2);
    assert_eq!((files.changes.position(), place > 0.0), (place, true));
}

#[test]
fn a_file_on_the_screen_gets_its_colours_once() {
    let mut files = files(PAGE);
    files.open_file("a.rs", None, 0);
    let (_, asks) = sent(&mut files);
    let read = asks.iter().find(|ask| matches!(ask.call, Call::Read(_))).expect("it");
    answer(
        &mut files,
        read,
        json!({ "kind": "text", "size": 1, "text": "let x;" }),
        1,
    );
    let (page, key, doc) = files.undressed().expect("a file without colours");
    assert!(files.undressed().is_none(), "they are being made");
    files.dressed(&page, &key, &doc, Dress::of("a.rs", &doc));
    assert!(files.file.blocks[0].dress.is_some() && files.undressed().is_none());
}

/// A stage made with no page open moves nothing under a press of a page that is read much later.
#[test]
fn a_stage_with_no_page_open_guards_no_later_press() {
    let list_alone = Showing {
        list: Some(Side::Changes),
        page: false,
    };
    let mut files = files(list_alone);
    let (_, asks) = sent(&mut files);
    let one = listed(&[("a", ChangeKind::Modified)]);
    answer(&mut files, &asks[0], one.clone(), 1);
    assert!(files.means((10.0, 20.0), 2));
    files.stage(vec!["a".into()], true);
    let (_, asks) = sent(&mut files);
    files.answer(&asks[0], Reply::of(&asks[0], Ok(json!({}))), 3);
    let (_, asks) = sent(&mut files);
    answer(&mut files, &asks[0], one, 4);
    files.show(PAGE, 5_000);
    files.open_changes(None, 5_000);
    let (_, asks) = sent(&mut files);
    let diff = asks.iter().find(|ask| matches!(ask.call, Call::Diff { .. }));
    let diff = diff.expect("the page reads its diff");
    let read = diff_of(diff);
    answer(&mut files, diff, read, 5_001);
    assert!(files.means((10.0, 20.0), 5_100));
}
