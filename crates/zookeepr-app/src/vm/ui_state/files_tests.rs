use super::*;

/// Each worktree has its own open folders again; what is closed or gone leaves nothing in the file.
#[test]
fn open_folders_are_kept_for_each_worktree() {
    let mut files = FilesState::default();
    let open = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    assert!(files.record_open("native", "w1", open(&["src"])));
    assert!(!files.record_open("native", "w1", open(&["src"])), "nothing to save");
    assert!(files.record_open("native", "w2", open(&["docs", "docs/ui"])));
    assert!(files.record_open("wsl:Ubuntu", "w1", open(&["lib"])));
    assert_eq!(files.open_in("native", "w1"), ["src"]);
    assert_eq!(files.open_in("wsl:Ubuntu", "w1"), ["lib"]);

    files.keep("native", |worktree| worktree == "w2");
    assert!(files.open_in("native", "w1").is_empty());
    assert_eq!(files.open_in("native", "w2"), ["docs", "docs/ui"]);
    assert_eq!(files.open_in("wsl:Ubuntu", "w1"), ["lib"], "another environment's");
    assert!(files.record_open("native", "w2", Vec::new()));
    assert_eq!(files.open.keys().collect::<Vec<_>>(), ["wsl:Ubuntu"]);
}
