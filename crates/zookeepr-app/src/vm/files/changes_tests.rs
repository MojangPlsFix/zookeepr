use zookeepr_proto::files::LineEnding;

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
        content: None,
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
            Kind::Folder { open } => {
                let Key::Folder(_, dir) = &row.key else {
                    panic!("{row:?}")
                };
                format!("{} {dir}", if *open { "v" } else { ">" })
            }
            Kind::File { at } => {
                let file = &list.files()[*at];
                format!("{} {}", letter(file.kind), name(&file.path))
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
        "v src/api",
        "  D c.ts",
        "v src/cart",
        "  M a.ts",
        "  M b.ts",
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
            "v src/api",
            "  D c.ts"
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
        ["v 3 files differ only in line endings", "  M c", "  M b", "  M d"]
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
