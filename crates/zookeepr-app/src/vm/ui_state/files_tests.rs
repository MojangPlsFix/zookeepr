use super::*;
use crate::vm::files::state::Page;
use crate::vm::files::state::kept::Kept;
use crate::vm::tabs::Spot;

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

/// What he opened last is remembered beside the folders, each for itself, and goes with its worktree.
#[test]
fn the_files_opened_last_are_kept_too() {
    let mut files = FilesState::default();
    let mut kept = Kept::default();
    assert!(!files.record("native", "w1", kept.clone()), "nothing to save");
    kept.recent.note("a", 5);
    let folders = vec!["src".to_owned()];
    let both = Kept {
        open: folders,
        ..kept.clone()
    };
    assert!(files.record("native", "w3", both), "two of them at once");
    assert!(files.record("native", "w1", kept.clone()) && files.record("native", "w2", kept.clone()));
    assert!(!files.record("native", "w1", kept.clone()));
    assert_eq!(files.kept_in("native", "w1"), kept);
    let again = kept.clone();
    assert_eq!(files.kept_in("ssh:box", "w1"), Kept::default());
    files.keep("native", |worktree| worktree == "w1");
    assert_eq!(files.kept_in("native", "w2"), Kept::default());
    kept.recent.forget("a");
    assert!(files.record("native", "w1", kept) && files.recent.is_empty());
    assert!(files.record("native", "w1", again));
    let mut state = UiState {
        files,
        ..UiState::default()
    };
    state.forget_env("native");
    assert_eq!(state.files, FilesState::default());
}

/// The open tab of a worktree is kept with its place, goes when it is closed, and is written by what it shows.
#[test]
fn the_tab_of_a_file_is_kept_with_its_place() {
    let mut files = FilesState::default();
    let tab = |shows| PageTab {
        shows,
        spot: Spot::beside(&["t_1", "t_2"], Some("t_1")),
    };
    let file = tab(Page::File("a.rs".to_owned()));
    assert!(!files.record_tab("native", "w1", None), "nothing to save");
    assert!(
        files.record_tab("native", "w1", Some(file.clone())) && !files.record_tab("native", "w1", Some(file.clone()))
    );
    assert!(files.record_tab("native", "w2", Some(tab(Page::Changes))));
    let text = serde_json::to_string(&files).expect("json");
    assert!(
        text.contains(r#""w1":{"shows":{"file":"a.rs"},"spot":{"left":["t_1"],"right":["t_2"]}}"#),
        "{text}"
    );
    let mut back: FilesState = serde_json::from_str(&text).expect("what was written");
    assert_eq!(back.tab_in("native", "w1"), Some(&file));
    back.keep("native", |worktree| worktree == "w1");
    assert!(back.tab_in("native", "w2").is_none());
    assert!(back.record_tab("native", "w1", None));
    assert_eq!(back, FilesState::default());
}

/// The list instead of the tree is there after the next start; the tree, and a file from before there was a choice, says
/// nothing of it.
#[test]
fn the_way_the_changes_stand_is_kept() {
    let mut files = FilesState::default();
    let json = |files: &FilesState| serde_json::to_value(files).expect("JSON");
    assert!(!json(&files).as_object().expect("an object").contains_key("as_list"));
    files.as_list = true;
    let back: FilesState = serde_json::from_value(json(&files)).expect("the state");
    assert!(back.as_list);
}
