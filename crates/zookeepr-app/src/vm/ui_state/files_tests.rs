use super::*;
use crate::vm::files::state::seen::Kept;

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

/// What he ticked and opened last is remembered beside the folders, each for itself, and goes with its worktree.
#[test]
fn ticks_and_the_files_opened_last_are_kept_too() {
    let mut files = FilesState::default();
    let mut kept = Kept::default();
    assert!(!files.record("native", "w1", kept.clone()), "nothing to save");
    kept.ticks.set("a", "1");
    assert!(files.record("native", "w1", kept.clone()));
    let folders = vec!["src".to_owned()];
    let both = Kept {
        open: folders,
        ..kept.clone()
    };
    assert!(files.record("native", "w3", both), "two of them at once");
    kept.recent.note("a", 5);
    assert!(files.record("native", "w1", kept.clone()) && files.record("native", "w2", kept.clone()));
    assert!(!files.record("native", "w1", kept.clone()));
    assert_eq!(files.kept_in("native", "w1"), kept);
    assert_eq!(files.kept_in("ssh:box", "w1"), Kept::default());
    files.keep("native", |worktree| worktree == "w1");
    assert_eq!(files.kept_in("native", "w2"), Kept::default());
    kept.ticks.clear("a", "1");
    assert!(files.record("native", "w1", kept));
    assert!(files.ticks.is_empty() && !files.recent.is_empty());
    let mut state = UiState {
        files,
        ..UiState::default()
    };
    state.forget_env("native");
    assert_eq!(state.files, FilesState::default());
}
