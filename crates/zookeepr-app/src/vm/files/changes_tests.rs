use zookeepr_proto::files::LineEnding;

use super::super::tree::name;
use super::*;

/// `src/a.rs M +2 -1` in `group`.
pub(crate) fn change(group: ChangeGroup, path: &str, kind: ChangeKind, added: u32, removed: u32) -> Change {
    Change {
        group,
        path: path.to_owned(),
        old_path: None,
        kind,
        added: Some(added),
        removed: Some(removed),
        endings: None,
        only: None,
    }
}

fn endings(path: &str) -> Change {
    Change {
        endings: Some(EndingChange(LineEnding::Crlf, LineEnding::Lf)),
        ..change(ChangeGroup::Unstaged, path, ChangeKind::Modified, 0, 0)
    }
}

pub(crate) fn list(files: Vec<Change>) -> ChangeList {
    let mut list = ChangeList::default();
    list.set(Changes { files, more: false });
    list
}

fn shown(list: &ChangeList) -> Vec<String> {
    let line = |row: &Row| {
        let text = match &row.kind {
            Kind::Group { count } => format!("[{} {count}]", group_title(row.key.group())),
            Kind::Folder { open, outer, .. } => {
                let Key::Folder(_, dir) = &row.key else {
                    panic!("{row:?}")
                };
                format!("{} {}", if *open { "v" } else { ">" }, nested::own(dir, *outer))
            }
            Kind::File { at, tail } => {
                let file = &list.files()[*at];
                let folder = nested::tail(&file.path, *tail);
                let folder = if *tail > 0 {
                    format!("  {folder}")
                } else {
                    String::new()
                };
                format!("{} {}{folder}", letter(file.kind), name(&file.path))
            }
            Kind::Endings { count, open } => format!("{} {}", if *open { "v" } else { ">" }, endings_row(*count)),
        };
        format!("{}{text}", "  ".repeat(row.level))
    };
    list.rows().iter().map(line).collect()
}

use ChangeGroup::{Staged, Unstaged};
use ChangeKind::{Added, Deleted, Modified};

/// The groups have headings only once something is staged; files stand under their folder, those of the root last.
#[test]
fn files_stand_under_their_folder_in_their_group() {
    let unstaged = [
        change(Unstaged, "README.md", Modified, 1, 1),
        change(Unstaged, "src/cart/b.ts", Modified, 2, 1),
        change(Unstaged, "src/api/c.ts", Deleted, 0, 3),
        change(Unstaged, "src/cart/a.ts", Modified, 1, 0),
    ];
    let list_of = |files: &[Change]| list(files.to_vec());
    let plain = [
        "v src",
        "  v api",
        "    D c.ts",
        "  v cart",
        "    M a.ts",
        "    M b.ts",
        "M README.md",
    ];
    assert_eq!(shown(&list_of(&unstaged)), plain);

    let mut files = unstaged.to_vec();
    files.push(change(Staged, "src/cart/a.ts", Added, 5, 0));
    let both = list_of(&files);
    assert_eq!(
        shown(&both)[..6],
        [
            "[Staged 1]",
            "v src/cart",
            "  A a.ts",
            "[Not staged 4]",
            "v src",
            "  v api",
        ]
    );
    assert_eq!((both.count(), both.lines()), (4, LineCount { added: 9, removed: 5 }));
    assert_eq!(both.marks()["src/cart/a.ts"], Added, "new, and changed again since");
    assert_eq!(shown(&list_of(&files[4..])), ["[Staged 1]", "v src/cart", "  A a.ts"]);
}

#[test]
fn many_files_with_other_line_endings_are_one_row() {
    let mut files = vec![change(Unstaged, "z/a", Modified, 1, 0), endings("z/b"), endings("a/c")];
    let mut few = list(files.clone());
    assert_eq!(shown(&few), ["v a", "  M c", "v z", "  M a", "  M b"]);
    assert_eq!(few.parts().len(), 3);

    files.push(endings("d"));
    few.set(Changes { files, more: false });
    let mut many = few;
    assert_eq!(shown(&many), ["v z", "  M a", "> 3 files differ only in line endings"]);
    assert_eq!(many.parts(), [Part::File(0), Part::Endings(Unstaged, 3)]);
    let row = Key::Endings(Unstaged);
    assert_eq!(many.paths(&row).len(), 3);
    assert_eq!(
        many.paths(&Key::Folder(Unstaged, "z".into())),
        ["z/a"],
        "not what its row does not show"
    );
    many.reveal(&ChangeId {
        group: Unstaged,
        path: "a/c".into(),
    });
    assert_eq!(
        shown(&many)[2..],
        ["v 3 files differ only in line endings", "  M c  a", "  M b  z", "  M d"]
    );
    assert_eq!(many.parts().len(), 4);
    many.toggle(&row);
    assert_eq!(shown(&many)[2..], ["> 3 files differ only in line endings"]);
    many.toggle(&row);
    assert_eq!(shown(&many).len(), 6);
}

/// The next list keeps what is folded and the cursor; a file that is gone gives the cursor to its neighbour.
#[test]
fn a_new_list_keeps_the_place() {
    let files = vec![
        change(Unstaged, "a/1", Modified, 1, 0),
        change(Unstaged, "a/2", Modified, 1, 0),
        change(Unstaged, "b/3", Modified, 1, 0),
    ];
    let mut list = list(files.clone());
    list.toggle(&Key::Folder(Unstaged, "b".into()));
    list.set_cursor(&Key::File(id(&files[1])));
    list.set(Changes {
        files: files.clone(),
        more: false,
    });
    assert_eq!((shown(&list).len(), list.cursor_index()), (4, Some(2)));
    let above = change(Unstaged, "a/0", Modified, 1, 0);
    list.set(Changes {
        files: [vec![above], files.clone()].concat(),
        more: false,
    });
    assert_eq!(list.cursor(), Some(&Key::File(id(&files[1]))), "one came above it");
    list.set(Changes {
        files: files.clone(),
        more: false,
    });
    list.set(Changes {
        files: vec![files[0].clone(), files[2].clone()],
        more: false,
    });
    assert_eq!(
        (shown(&list), list.cursor_index()),
        (vec!["v a".into(), "  M 1".into(), "> b".into()], Some(2))
    );
}

#[test]
fn a_renamed_file_is_staged_with_the_path_it_had() {
    let renamed = Change {
        old_path: Some("old".into()),
        ..change(Staged, "new", ChangeKind::Renamed, 0, 0)
    };
    let list = list(vec![renamed.clone()]);
    assert_eq!(list.paths(&Key::File(id(&renamed))), ["new", "old"]);
}

/// What is in conflict offers no `+`; a folder with others in it does.
#[test]
fn what_is_in_conflict_cannot_be_staged() {
    let conflict = change(Unstaged, "a/1", ChangeKind::Conflicted, 0, 0);
    let list = list(vec![
        conflict.clone(),
        change(Unstaged, "a/2", Modified, 1, 0),
        change(Unstaged, "b/3", ChangeKind::Conflicted, 0, 0),
    ]);
    assert!(!list.stageable(&Key::File(id(&conflict))));
    assert!(list.stageable(&Key::Folder(Unstaged, "a".into())));
    assert!(!list.stageable(&Key::Folder(Unstaged, "b".into())));
}

#[test]
fn keys_walk_the_list() {
    let mut list = list(vec![
        change(Unstaged, "a/1", Modified, 1, 0),
        change(Unstaged, "2", Modified, 1, 0),
    ]);
    assert_eq!(list.focus(), Some(1), "on the first file");
    assert_eq!(list.key(ListKey::Activate), Outcome::Open("a/1".into()));
    assert_eq!(
        (list.key(ListKey::Left), list.cursor_index()),
        (Outcome::Moved, Some(0))
    );
    assert_eq!(
        (list.key(ListKey::Left), shown(&list)[0].as_str()),
        (Outcome::Folded, "> a")
    );
    assert_eq!(
        (list.key(ListKey::Down), list.cursor_index()),
        (Outcome::Moved, Some(1))
    );
    assert_eq!(list.key(ListKey::Down), Outcome::None);
}

/// Files at every depth, the outermost folder with one of its own.
fn deep() -> Vec<Change> {
    [
        "app/src/ui/a.rs",
        "app/src/ui/files/b.rs",
        "app/src/vm/b.rs",
        "app/x",
        "docs/d.md",
    ]
    .map(|path| change(Unstaged, path, Modified, 1, 0))
    .to_vec()
}

fn folder(dir: &str) -> Key {
    Key::Folder(Unstaged, dir.into())
}

/// Both views have the files in one order; the list has their folders behind them.
#[test]
fn the_same_files_as_a_tree_and_as_a_list() {
    let mut list = list(deep());
    let tree = [
        "v app",
        "  v src",
        "    v ui",
        "      v files",
        "        M b.rs",
        "      M a.rs",
        "    v vm",
        "      M b.rs",
        "  M x",
        "v docs",
        "  M d.md",
    ];
    assert_eq!(shown(&list), tree);
    let parts = list.parts();
    list.set_cursor(&folder("app/src/ui"));
    list.set_as_list(true);
    let rows = [
        "M b.rs  …/ui/files",
        "M a.rs  …/src/ui",
        "M b.rs  …/src/vm",
        "M x  app",
        "M d.md  docs",
    ];
    assert_eq!(shown(&list), rows);
    assert_eq!(
        (list.parts(), list.cursor_index()),
        (parts, Some(0)),
        "on the first file of the folder"
    );
    // Back, the folder that hides the file has the cursor.
    list.set_as_list(false);
    list.toggle(&folder("app/src"));
    list.set_as_list(true);
    list.set_cursor(&Key::File(id(&change(Unstaged, "app/src/vm/b.rs", Modified, 1, 0))));
    list.set_as_list(false);
    assert_eq!(shown(&list), ["v app", "  > src", "  M x", "v docs", "  M d.md"]);
    assert_eq!(list.cursor(), Some(&folder("app/src")));
}

/// A folder folds with all below it and stands for that; going to a file unfolds all above it.
#[test]
fn a_folder_at_any_depth_holds_all_below_it() {
    let mut list = list(deep());
    assert_eq!(list.paths(&folder("app/src")).len(), 3);
    assert_eq!(
        list.paths(&folder("app/src/ui")),
        ["app/src/ui/files/b.rs", "app/src/ui/a.rs"]
    );
    list.toggle(&folder("app/src/ui"));
    list.toggle(&folder("app"));
    assert_eq!(shown(&list), ["> app", "v docs", "  M d.md"]);
    list.toggle(&folder("app"));
    assert_eq!(shown(&list)[2], "    > ui", "folded as it was left");
    list.toggle(&folder("app"));
    let of = id(&change(Unstaged, "app/src/ui/a.rs", Modified, 1, 0));
    list.reveal(&of);
    assert!(list.rows().iter().any(|row| row.key == Key::File(of.clone())));

    // Left goes to the folder around it, folds that, and on; Right into it.
    list.set_cursor(&Key::File(of));
    for (key, on, outcome) in [
        (ListKey::Left, "app/src/ui", Outcome::Moved),
        (ListKey::Left, "app/src/ui", Outcome::Folded),
        (ListKey::Left, "app/src", Outcome::Moved),
        (ListKey::Right, "app/src/ui", Outcome::Moved),
        (ListKey::Right, "app/src/ui", Outcome::Folded),
        (ListKey::Right, "app/src/ui/files", Outcome::Moved),
    ] {
        assert_eq!((list.key(key), list.cursor()), (outcome, Some(&folder(on))));
    }
}

/// What shares a row changes with the files; a folded folder stays so, and one press opens the row.
#[test]
fn a_folded_folder_stays_folded_when_its_row_changes() {
    let file = |path: &str| change(Unstaged, path, Modified, 1, 0);
    let set = |list: &mut ChangeList, paths: &[&str]| {
        list.set(Changes {
            files: paths.iter().map(|path| file(path)).collect(),
            more: false,
        });
    };
    let mut list = list(vec![file("a/b/1"), file("a/2")]);
    list.toggle(&folder("a"));
    set(&mut list, &["a/b/1"]);
    assert_eq!(shown(&list), ["> a/b"]);
    list.toggle(&folder("a/b"));
    assert_eq!(shown(&list), ["v a/b", "  M 1"]);
    list.toggle(&folder("a/b"));
    set(&mut list, &["a/b/1", "a/2"]);
    assert_eq!(shown(&list), ["v a", "  > b", "  M 2"]);
}

/// Staged with the key, a file or a folder leaves its group: the cursor goes on there, however many rows come above it, and at
/// the end back.
#[test]
fn the_cursor_goes_on_in_its_group_after_a_stage() {
    let mut list = list(deep());
    let stage = |list: &mut ChangeList, dir: &str| {
        let mut files = list.files().to_vec();
        for file in files
            .iter_mut()
            .filter(|file| file.path == dir || is_in(&file.path, dir))
        {
            file.group = Staged;
        }
        list.set(Changes { files, more: false });
    };
    let on = |list: &ChangeList| list.cursor().and_then(Key::path).map(str::to_owned);
    for (cursor, then) in [
        ("app/src/ui/files/b.rs", "app/src/ui/a.rs"),
        // The folder went with its last file.
        ("app/src/ui/a.rs", "app/src/vm"),
        ("app/src/vm", "app/x"),
        ("docs/d.md", "app/x"),
    ] {
        let mut keys = list.rows().iter().map(|row| row.key.clone());
        let key = keys.find(|key| key.group() == Unstaged && key.path() == Some(cursor));
        let key = key.expect(cursor);
        list.set_cursor(&key);
        stage(&mut list, cursor);
        assert_eq!(on(&list).as_deref(), Some(then), "from {cursor}");
        assert_eq!(list.cursor().map(Key::group), Some(Unstaged));
    }
    // Nothing is left there.
    stage(&mut list, "app/x");
    assert!(list.cursor_index().is_some());
}

/// 5,000 files in 800 folders: a folder of them folds with the 20 below it.
#[test]
fn a_large_tree_has_every_folder_once() {
    let path = |at: usize| format!("crates/part-{}/src/dir-{}/file-{at}.rs", at % 40, at % 800);
    let files: Vec<Change> = (0..5_000)
        .map(|at| change(Unstaged, &path(at), Modified, 1, 1))
        .collect();
    let mut list = list(files);
    assert_eq!(list.rows().len(), 1 + 40 + 800 + 5_000);
    list.toggle(&folder("crates/part-0/src"));
    assert_eq!(list.rows().len(), 1 + 40 + 780 + 4_875);
}
