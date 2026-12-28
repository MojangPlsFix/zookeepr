use zookeepr_proto::files::FileEntry;

use super::*;

pub(crate) fn entries(names: &[&str]) -> FileEntries {
    let entry = |name: &&str| {
        let (name, ignored) = name.strip_prefix('!').map_or((*name, false), |name| (name, true));
        let (name, kind) = name
            .strip_suffix('/')
            .map_or((name, EntryKind::File), |name| (name, EntryKind::Dir));
        FileEntry {
            name: name.to_owned(),
            kind,
            ignored,
        }
    };
    FileEntries {
        entries: names.iter().map(entry).collect(),
        more: false,
    }
}

fn answer(tree: &mut FileTree, dir: &str, names: &[&str]) {
    assert!(tree.want(dir));
    tree.sent(dir, 1, 0);
    assert!(!tree.listed(dir, 1, Ok(entries(names)), 0));
}

fn shown(tree: &FileTree) -> Vec<String> {
    let line = |row: &Row| {
        let mark = match &row.kind {
            Kind::Dir { open: true, .. } => "v ",
            Kind::Dir { open: false, .. } => "> ",
            Kind::File { mark: Some(_) } => "* ",
            Kind::File { mark: None } => "",
            Kind::Note { .. } => "# ",
        };
        let ignored = if row.ignored { " (ignored)" } else { "" };
        format!("{}{mark}{}{ignored}", "  ".repeat(row.level), row.name)
    };
    tree.rows().iter().map(line).collect()
}

/// A folder is asked for when it is opened, and once: what is under a closed one is not read.
#[test]
fn a_folder_is_read_when_it_is_opened() {
    let mut tree = FileTree::default();
    assert_eq!(
        (tree.unread(), shown(&tree)),
        (vec![String::new()], vec!["# Loading…".to_owned()])
    );
    answer(&mut tree, "", &["src/", "!target/", "a.txt"]);
    assert_eq!(shown(&tree), ["> src", "> target (ignored)", "a.txt"]);
    assert!(tree.unread().is_empty());
    tree.toggle("src");
    assert_eq!(tree.unread(), ["src"]);
    tree.sent("src", 2, 0);
    assert!(tree.unread().is_empty(), "it is on its way");
    tree.listed("src", 2, Ok(entries(&["api/", "main.rs"])), 0);
    tree.toggle("target");
    tree.sent("target", 3, 0);
    tree.listed("target", 3, Ok(entries(&["x"])), 0);
    assert_eq!(
        shown(&tree),
        [
            "v src",
            "  > api",
            "  main.rs",
            "v target (ignored)",
            "  x (ignored)",
            "a.txt"
        ]
    );
    tree.set_marks(HashMap::from([("src/main.rs".to_owned(), ChangeKind::Modified)]));
    assert_eq!(shown(&tree)[2], "  * main.rs");
    let changed = |tree: &FileTree| {
        let inside = |row: &&Row| matches!(row.kind, Kind::Dir { changed: true, .. });
        tree.rows()
            .iter()
            .filter(inside)
            .map(|row| row.path.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(changed(&tree), ["src"], "a dot on the folders above it alone");
    tree.set_marks(HashMap::from([("src/api/deep/new.rs".to_owned(), ChangeKind::Added)]));
    assert_eq!(changed(&tree), ["src", "src/api"], "however deep, and unread");
    tree.set_marks(HashMap::new());
    assert!(changed(&tree).is_empty());
}

/// Folders that were open come back open, read one after another as their folder shows them.
#[test]
fn what_was_open_comes_back() {
    let before = FileTree::new(["src", "src/api", "gone"].map(str::to_owned));
    let mut tree = FileTree::new(before.open().map(str::to_owned));
    answer(&mut tree, "", &["src/"]);
    assert_eq!(tree.unread(), ["src"]);
    answer(&mut tree, "src", &["api/"]);
    assert_eq!(tree.unread(), ["src/api"]);
    answer(&mut tree, "src/api", &[]);
    assert_eq!(shown(&tree), ["v src", "  v api", "    # Empty folder"]);
    // Folded, what is inside keeps its state.
    tree.toggle("src");
    assert_eq!(shown(&tree), ["> src"]);
    tree.toggle("src");
    assert_eq!(shown(&tree).len(), 3);
}

#[test]
fn a_stale_answer_changes_nothing_and_a_failure_keeps_what_was_read() {
    let mut tree = FileTree::default();
    answer(&mut tree, "", &["a"]);
    tree.sent("", 7, 0);
    assert!(!tree.listed("", 6, Ok(entries(&["old"])), 0));
    assert_eq!(shown(&tree), ["a"]);
    tree.listed("", 7, Err("no".into()), 0);
    assert_eq!((shown(&tree), tree.failed()), (vec!["a".to_owned()], None));

    let mut tree = FileTree::default();
    tree.sent("", 1, 0);
    tree.listed("", 1, Err("Permission denied".into()), 0);
    assert_eq!(tree.failed(), Some("Permission denied"));
    assert!(tree.unread().is_empty(), "not asked over and over");
    tree.retry();
    assert_eq!(tree.unread(), [""]);
}

/// The same keys as in the project tree, past the notes.
#[test]
fn keys_walk_fold_and_open() {
    let mut tree = FileTree::new(["src".to_owned(), "none".to_owned()]);
    answer(&mut tree, "", &["none/", "src/", "z"]);
    answer(&mut tree, "none", &[]);
    answer(&mut tree, "src", &["a", "b"]);
    assert_eq!(tree.focus(), Some(0));
    let mut press = |key, cursor: &str| {
        let outcome = tree.key(key);
        assert_eq!(tree.cursor(), Some(cursor), "{key:?}");
        outcome
    };
    assert_eq!(press(ListKey::Up, "none"), Outcome::None);
    assert_eq!(press(ListKey::Down, "src"), Outcome::Moved);
    assert_eq!(press(ListKey::Right, "src/a"), Outcome::Moved);
    assert_eq!(press(ListKey::Right, "src/a"), Outcome::None);
    assert_eq!(press(ListKey::Activate, "src/a"), Outcome::Open("src/a".into()));
    assert_eq!(press(ListKey::Left, "src"), Outcome::Moved);
    assert_eq!(press(ListKey::Left, "src"), Outcome::Folded);
    assert_eq!(press(ListKey::Left, "src"), Outcome::None);
    assert_eq!(press(ListKey::Down, "z"), Outcome::Moved);
    assert_eq!(press(ListKey::Down, "z"), Outcome::None);
    assert_eq!(press(ListKey::Leave, "z"), Outcome::Leave);
}

#[test]
fn a_revealed_file_has_the_cursor_once_its_folders_are_read() {
    let mut tree = FileTree::default();
    answer(&mut tree, "", &["src/"]);
    tree.reveal("src/api/client.ts");
    assert_eq!((tree.unread(), tree.cursor_index()), (vec!["src".to_owned()], None));
    answer(&mut tree, "src", &["api/"]);
    answer(&mut tree, "src/api", &["client.ts"]);
    assert_eq!(tree.cursor_index(), Some(2));
}

/// The connection was lost and is back: what was read stays on the screen while it is read again.
#[test]
fn what_was_read_stays_when_the_connection_is_back() {
    let mut tree = FileTree::new(["src".to_owned()]);
    answer(&mut tree, "", &["src/", "a"]);
    answer(&mut tree, "src", &["b"]);
    let before = shown(&tree);
    tree.dropped();
    tree.retry();
    assert_eq!(shown(&tree), before);
}

#[test]
fn the_cursor_goes_up_and_names_its_row() {
    let mut tree = FileTree::default();
    answer(&mut tree, "", &["a", "b"]);
    assert_eq!(tree.cursor_row(), None);
    tree.set_cursor("b");
    assert_eq!(tree.cursor_row().map(|row| row.name.as_str()), Some("b"));
    assert_eq!((tree.key(ListKey::Up), tree.cursor()), (Outcome::Moved, Some("a")));
}

/// The pointer is over a row until it leaves it or the row is gone.
#[test]
fn a_row_is_hovered_while_it_is_there() {
    let mut tree = FileTree::new(["src".to_owned()]);
    answer(&mut tree, "", &["src/", "a"]);
    answer(&mut tree, "src", &["b"]);
    assert!(tree.hover("src/b", true) && !tree.hover("a", false));
    answer(&mut tree, "", &["src/", "a", "c"]);
    assert_eq!(tree.hovered(), Some("src/b"));
    tree.toggle("src");
    assert_eq!(tree.hovered(), None);
}
