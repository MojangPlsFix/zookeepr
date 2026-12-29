//! The palette state's tests.

use super::*;

fn items(list: &[&'static str]) -> Vec<PaletteItem> {
    list.iter().map(|t| PaletteItem::new(*t, *t)).collect()
}

fn keys(p: &Palette) -> Vec<String> {
    p.results().iter().map(|r| p.items()[r.index].id.to_string()).collect()
}

fn run(id: &'static str) -> Outcome {
    Outcome::Run(Cow::Borrowed(id))
}

#[test]
fn selection_enter_escape() {
    let mut p = Palette::open(
        Mode::Commands,
        items(&["New worktree…", "Next worktree", "Open config file"]),
    );
    assert_eq!(p.mode(), &Mode::Commands);
    assert_eq!(p.selected().map(|i| i.id.as_ref()), Some("New worktree…"));
    assert_eq!(p.handle(PaletteKey::Up), Outcome::Stay);
    assert_eq!(p.selected_index(), Some(0));
    assert_eq!(p.handle(PaletteKey::Down), Outcome::Stay);
    p.handle(PaletteKey::Down);
    p.handle(PaletteKey::Down);
    assert_eq!(p.selected_index(), Some(2));
    assert_eq!(p.handle(PaletteKey::Up), Outcome::Stay);
    assert_eq!(p.handle(PaletteKey::Enter), run("Next worktree"));
    p.set_query("conf");
    assert_eq!(p.query(), "conf");
    assert_eq!(p.selected_index(), Some(0));
    assert_eq!(p.results().len(), 1);
    assert_eq!(p.handle(PaletteKey::Enter), run("Open config file"));
    // Same query keeps the selection.
    p.set_query("");
    p.handle(PaletteKey::Down);
    p.set_query("");
    assert_eq!(p.selected_index(), Some(1));
    p.set_query("qqq");
    assert!(p.results().is_empty());
    assert_eq!(p.selected(), None);
    p.handle(PaletteKey::Down);
    p.handle(PaletteKey::Up);
    assert_eq!(p.selected_index(), None);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    assert_eq!(p.handle(PaletteKey::Escape), Outcome::Close);
    assert_eq!(p.items().len(), 3);
    assert_eq!(p.error(), None);
}

#[test]
fn confirmation_mode() {
    let mut p = Palette::confirm("Start Ubuntu?", "Start Ubuntu", "env.start");
    assert_eq!(
        p.mode(),
        &Mode::Confirm {
            prompt: "Start Ubuntu?".into(),
            action: "env.start"
        }
    );
    assert_eq!(p.mode().placeholder(), "Start Ubuntu?");
    assert_eq!(p.handle(PaletteKey::Enter), run("env.start"));
    p.handle(PaletteKey::Down);
    assert_eq!(p.selected().map(|i| i.title.as_ref()), Some("Cancel"));
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Close);
    assert_eq!(p.handle(PaletteKey::Escape), Outcome::Close);
}

#[test]
fn groups_sort_first_and_headings_need_a_mix() {
    let list = vec![
        PaletteItem::new("wt:w_login", "Login rework").group(Group::Worktrees),
        PaletteItem::new("worktree.create", "New worktree…"),
        PaletteItem::new("worktree.next", "Next worktree"),
    ];
    let mut p = Palette::open(Mode::Commands, list);
    // f3-palette: the actions come first although the worktree is listed first.
    p.set_query("work");
    assert_eq!(keys(&p), ["worktree.create", "worktree.next", "wt:w_login"]);
    assert!(p.headings());
    p.set_query("next");
    assert_eq!(keys(&p), ["worktree.next"]);
    assert!(!p.headings(), "one kind: no heading");
    p.set_query("login");
    assert!(!p.headings());
    p.set_query("qqq");
    assert!(!p.headings());
    assert_eq!(
        [
            Group::Choices,
            Group::Actions,
            Group::Worktrees,
            Group::Local,
            Group::Remote
        ]
        .map(Group::heading),
        [
            None,
            Some("Actions"),
            Some("Worktrees"),
            Some("Local branches"),
            Some("Remote branches")
        ]
    );
    assert_eq!(
        [
            Group::Choices,
            Group::Actions,
            Group::Worktrees,
            Group::Local,
            Group::Remote
        ]
        .map(Group::slug),
        ["choices", "actions", "worktrees", "local", "remote"]
    );
}

#[test]
fn a_chooser_refresh_keeps_a_still_listed_selection() {
    let mut p = Palette::open(
        Mode::Pick("Which one"),
        items(&["harness:shell", "harness:codex", "harness:pi"]),
    );
    p.select("harness:codex");
    p.replace_chooser(
        &Mode::Pick("Which one"),
        items(&["harness:shell", "harness:claude", "harness:codex"]),
    );
    assert_eq!(p.items().len(), 3);
    assert_eq!(p.selected().map(|i| i.id.to_string()).as_deref(), Some("harness:codex"));
    p.replace_chooser(&Mode::Pick("Which one"), items(&["harness:shell", "harness:claude"]));
    assert_eq!(p.selected().map(|i| i.id.to_string()).as_deref(), Some("harness:shell"));
    let mut other = Palette::open(Mode::Commands, items(&["a"]));
    other.replace_chooser(&Mode::Pick("Which one"), items(&["b", "c"]));
    assert_eq!(other.items().len(), 1, "another step is left alone");
}

#[test]
fn select_by_key() {
    let mut p = Palette::open(Mode::Pick("Which one"), items(&["harness:shell", "harness:codex"]));
    p.select("harness:codex");
    assert_eq!(p.selected_index(), Some(1));
    p.select("harness:pi");
    assert_eq!(p.selected_index(), Some(1), "an absent key keeps the selection");
    assert_eq!(p.handle(PaletteKey::Enter), run("harness:codex"));
    assert_eq!(p.mode().placeholder(), "Which one");
    assert_eq!(p.mode().path(), None);
}

fn completions(paths: &[&'static str]) -> Vec<PaletteItem> {
    paths
        .iter()
        .map(|p| PaletteItem::new(format!("path:{p}"), *p).group(Group::Choices))
        .collect()
}

#[test]
fn add_project_step_submits_the_field_or_fills_a_completion() {
    let mut p = Palette::text(Step::AddProject, "");
    assert_eq!(p.mode().path().as_deref(), Some(ADD_PROJECT_PATH));
    assert_eq!(p.mode().placeholder(), ADD_PROJECT_PLACEHOLDER);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay, "empty");
    p.set_query("  ");
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay, "blank");
    p.set_query("/home/u/s");
    p.set_items(completions(&["/home/u/src", "/home/u/snap", "/elsewhere"]));
    // No row starts selected: Enter takes the typed path.
    assert_eq!(p.selected_index(), None);
    assert_eq!(
        keys(&p),
        ["path:/home/u/src", "path:/home/u/snap"],
        "a stale completion is dropped"
    );
    assert_eq!(p.results()[0].ranges, [0..9]);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Submit("/home/u/s".into()));
    // ↓ moves to a completion; Enter fills the field with it, ready for its children.
    p.handle(PaletteKey::Down);
    p.handle(PaletteKey::Down);
    p.handle(PaletteKey::Down);
    assert_eq!(p.selected_index(), Some(1));
    p.handle(PaletteKey::Up);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Fill("/home/u/src/".into()));
    p.handle(PaletteKey::Up);
    assert_eq!(p.selected_index(), None, "↑ from the first row returns to the field");
    p.handle(PaletteKey::Up);
    assert_eq!(p.selected_index(), None);
    p.set_query(" /home/u/src ");
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Submit("/home/u/src".into()));
}

#[test]
fn completions_follow_the_text() {
    let mut empty = Palette::text(Step::AddProject, "");
    assert_eq!(empty.completion_prefix(), Some(""), "the home folder's folders");
    empty.complete("", &["src".into(), "snap".into()]);
    assert_eq!(keys(&empty), ["path:src", "path:snap"]);
    let mut p = Palette::text(Step::AddProject, "");
    p.set_query("/home/u/s");
    assert_eq!(p.completion_prefix(), Some("/home/u/s"));
    p.complete("/home/u/", &["/home/u/x".into()]);
    assert!(p.items().is_empty(), "a stale answer is dropped");
    p.complete("/home/u/s", &["/home/u/src".into(), "/home/u/snap".into()]);
    assert_eq!(keys(&p), ["path:/home/u/src", "path:/home/u/snap"]);
    assert!(
        p.items()
            .iter()
            .all(|i| i.group == Group::Choices && i.title.starts_with("/home/u/s"))
    );
    assert_eq!(p.selected_index(), None);
    // The same answer again (a repeated request for the same text) keeps the selected row.
    p.handle(PaletteKey::Down);
    p.handle(PaletteKey::Down);
    assert_eq!(p.selected_index(), Some(1));
    p.complete("/home/u/s", &["/home/u/src".into(), "/home/u/snap".into()]);
    assert_eq!(p.selected_index(), Some(1));
    // A different answer keeps it too while it lists that row, and clears it when the row is gone.
    p.complete("/home/u/s", &["/home/u/snap".into()]);
    assert_eq!(p.selected().map(|i| &*i.id), Some("path:/home/u/snap"));
    p.complete("/home/u/s", &["/home/u/src".into()]);
    assert_eq!(keys(&p), ["path:/home/u/src"]);
    assert_eq!(p.selected_index(), None);
    let rename = Palette::text(Step::RenameTab("t".into()), "x");
    assert_eq!(rename.completion_prefix(), None);
    let mut commands = Palette::open(Mode::Commands, items(&["a"]));
    commands.set_query("a");
    assert_eq!(commands.completion_prefix(), None);
    commands.complete("a", &["/x".into()]);
    assert_eq!(keys(&commands), ["a"]);
}

#[test]
fn a_refusal_shows_until_the_text_changes() {
    let mut p = Palette::failed("/nope", "No such folder");
    assert_eq!((p.query(), p.error()), ("/nope", Some("No such folder")));
    assert_eq!(p.mode(), &Mode::Text(Step::AddProject));
    p.set_query("/nope");
    assert_eq!(p.error(), Some("No such folder"), "same text keeps it");
    p.set_query("/nop");
    assert_eq!(p.error(), None);
}

#[test]
fn rename_step() {
    let mut p = Palette::text(Step::RenameTab("t_zsh".into()), "zsh");
    assert_eq!(p.query(), "zsh");
    assert_eq!(p.mode().path().as_deref(), Some("Rename tab ›"));
    assert!(p.results().is_empty());
    assert_eq!(p.handle(PaletteKey::Down), Outcome::Stay);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Submit("zsh".into()));
    p.set_query("");
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    assert_eq!(p.handle(PaletteKey::Escape), Outcome::Close);
}

fn source(project: &str, base: &str, branches: &[&str]) -> Source {
    Source {
        project: project.into(),
        root: "/src/app".into(),
        home: String::new(),
        base: Some(base.into()),
        branches: branches
            .iter()
            .map(|name| new_worktree::Branch {
                name: (*name).into(),
                remote: name.starts_with("origin/"),
                checkout: None,
                end: None,
                behind: None,
            })
            .collect(),
    }
}

#[test]
fn branches_arriving_rebuild_the_open_step() {
    let mut waiting = Palette::text(
        Step::NewWorktree(Source {
            base: None,
            ..source("p_1", "x", &[])
        }),
        "",
    );
    assert!(waiting.branches_pending());
    waiting.branches_failed("p_1", "no git");
    assert!(!waiting.branches_pending(), "a failure is an answer");
    assert!(!Palette::open(Mode::Commands, Vec::new()).branches_pending());
    let mut p = Palette::text(Step::NewWorktree(source("p_1", "HEAD", &[])), "");
    assert!(!p.branches_pending(), "base known");
    p.set_query("fix");
    assert_eq!(keys(&p), ["create:fix", "create_from:fix"]);
    p.set_source(source("p_1", "origin/main", &["fix-ui", "origin/hotfix"]));
    assert_eq!(
        keys(&p),
        ["create:fix", "create_from:fix", "branch:fix-ui", "branch:origin/hotfix"]
    );
    assert_eq!(p.query(), "fix", "the typed name stays");
    assert_eq!(p.items()[0].title, "Create branch fix from origin/main");
    // Another project's answer is not this step's.
    p.set_source(source("p_2", "x", &["fix-other"]));
    assert!(!keys(&p).contains(&"branch:fix-other".to_owned()));
    assert_eq!(p.items()[0].title, "Create branch fix from origin/main");
    // The ref step takes it too, keeping its branch.
    p.handle(PaletteKey::Down);
    p.handle(PaletteKey::Enter);
    p.set_source(source("p_1", "origin/dev", &["origin/hotfix"]));
    assert_eq!(
        p.mode(),
        &Mode::Text(Step::From(
            source("p_1", "origin/dev", &["origin/hotfix"]),
            "fix".into()
        ))
    );
    assert_eq!(keys(&p), ["ref:origin/dev", "ref:origin/hotfix"]);
    // Any other palette is left alone.
    let mut commands = Palette::open(Mode::Commands, items(&["a"]));
    commands.set_source(source("p_1", "x", &["b"]));
    assert_eq!(keys(&commands), ["a"]);
}

#[test]
fn placeholders_and_paths() {
    assert_eq!(Mode::Commands.placeholder(), COMMAND_PLACEHOLDER);
    assert_eq!(Mode::Search.placeholder(), "Search everything");
    assert_eq!(Mode::MoveToGroup.placeholder(), MOVE_GROUP_PLACEHOLDER);
    assert_eq!(Mode::Text(Step::RenameTab("t".into())).placeholder(), "");
    assert_eq!(Mode::Commands.path(), None);
}

/// AC-PAL-28: what was used last stands on top, the latest first and chosen, under its own heading, until something is
/// typed; then the better match wins, and of two alike the one used last.
#[test]
fn what_was_used_last_is_on_top_until_something_is_typed() {
    let mut rows = items(&["Zoom in", "Zoom out", "Rename tab…", "Close tab"]);
    rows.push(PaletteItem::new("wt:w_1", "zoom-fix").group(Group::Worktrees));
    let used = ["wt:w_1", "gone", "Rename tab…", "Zoom out"].map(str::to_owned);
    let mut p = Palette::open(Mode::Commands, rows).last_used(&used);
    assert_eq!(keys(&p), ["wt:w_1", "Rename tab…", "Zoom out", "Zoom in", "Close tab"]);
    assert_eq!(p.selected().map(|item| item.id.as_ref()), Some("wt:w_1"));
    let groups = |p: &Palette| p.results().iter().map(|r| p.items()[r.index].group).collect::<Vec<_>>();
    let (last, action) = (Group::LastUsed, Group::Actions);
    assert_eq!(groups(&p), [last, last, last, action, action]);
    assert!(p.headings());

    p.set_query("zoom");
    assert_eq!(keys(&p), ["Zoom out", "Zoom in", "wt:w_1"], "each among its kind");
    p.set_query("tab");
    assert_eq!(keys(&p), ["Rename tab…", "Close tab"]);
    p.set_query("");
    assert_eq!(keys(&p)[..3], ["wt:w_1", "Rename tab…", "Zoom out"]);

    let unused = Palette::open(Mode::Commands, items(&["a", "b"])).last_used(&[]);
    assert!(!unused.headings(), "no heading over nothing");
}
