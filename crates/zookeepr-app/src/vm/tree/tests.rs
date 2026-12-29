use serde_json::{Value, json};

use super::*;

pub(super) const W_ZK_MAIN: &str = "w_00000001";
pub(super) const W_UI: &str = "w_00000002";
pub(super) const W_FIX: &str = "w_00000003";
pub(super) const W_LOGIN: &str = "w_00000004";
pub(super) const W_SPIKE: &str = "w_00000005";
pub(super) const W_REPLAY: &str = "w_00000006";
const W_HERDR_MAIN: &str = "w_00000007";
pub(super) const W_SCROLL: &str = "w_00000008";
const W_DOT_MAIN: &str = "w_00000009";
const W_NEW: &str = "w_0000000a";
const W_ORPHAN: &str = "w_0000000b";
const W_NOPE: &str = "w_0000000c";
pub(super) const P_ZK: &str = "p_00000001";
pub(super) const P_HERDR: &str = "p_00000002";
pub(super) const P_DOT: &str = "p_00000003";
const P_NOPE: &str = "p_00000004";
const P_GONE: &str = "p_00000005";

/// The readable name of a test id.
fn name(id: &str) -> &'static str {
    NAMES.iter().find(|(i, _)| *i == id).map_or("?", |(_, n)| n)
}

const NAMES: [(&str, &str); 17] = [
    (W_ZK_MAIN, "zk_main"),
    (W_UI, "ui"),
    (W_FIX, "fix"),
    (W_LOGIN, "login"),
    (W_SPIKE, "spike"),
    (W_REPLAY, "replay"),
    (W_HERDR_MAIN, "herdr_main"),
    (W_SCROLL, "scroll"),
    (W_DOT_MAIN, "dot_main"),
    (W_NEW, "new"),
    (W_ORPHAN, "orphan"),
    (W_NOPE, "nope"),
    (P_ZK, "zk"),
    (P_HERDR, "herdr"),
    (P_DOT, "dot"),
    (P_NOPE, "nope"),
    (P_GONE, "gone"),
];

fn project(id: &str, order: u32, extra: Value) -> ProjectView {
    let mut value = json!({"env": "native", "id": id, "name": name(id), "root": format!("/src/{}", name(id)),
                           "kind": "git", "order": order});
    if let (Some(value), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        value.extend(extra.clone());
    }
    serde_json::from_value(value).expect("project view")
}

fn worktree(id: &str, project: &str, order: u32, extra: Value) -> Worktree {
    let mut value = json!({"id": id, "project": project, "env": "native", "name": name(id),
                           "path": format!("/src/{}", name(id)), "main": order == 0, "order": order});
    if let (Some(value), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        value.extend(extra.clone());
    }
    serde_json::from_value(value).expect("worktree")
}

/// The c3-main shape: zookeepr (main, ui, fix, login aliased, group Experiments with spike and replay),
/// herdr (main, scrollback), dotfiles (main).
fn c3() -> (Vec<ProjectView>, Vec<Worktree>) {
    let projects = vec![
        project(
            P_ZK,
            0,
            json!({"icon": {"nf": "md-owl"}, "color": "clay", "groups": [{"name": "Experiments", "icon": {"nf": "flask"}, "color": "teal"}]}),
        ),
        project(P_HERDR, 1, json!({"alias": "herdr-app"})),
        project(P_DOT, 2, json!({})),
    ];
    let worktrees = vec![
        worktree(W_ZK_MAIN, P_ZK, 0, json!({"branch": "main"})),
        worktree(
            W_UI,
            P_ZK,
            1,
            json!({"branch": "ui", "status": {"ahead": 2, "behind": 1, "unstaged": 1}}),
        ),
        worktree(W_FIX, P_ZK, 2, json!({"branch": "fix/pty", "status": {"behind": 1}})),
        worktree(
            W_LOGIN,
            P_ZK,
            3,
            json!({"branch": "feat/login", "alias": "Login rework", "name": "Login rework"}),
        ),
        worktree(W_SPIKE, P_ZK, 4, json!({"group": "Experiments"})),
        worktree(W_REPLAY, P_ZK, 5, json!({"group": "Experiments"})),
        worktree(W_HERDR_MAIN, P_HERDR, 0, json!({})),
        worktree(W_SCROLL, P_HERDR, 1, json!({"group": "Gone"})),
        worktree(W_DOT_MAIN, P_DOT, 0, json!({})),
    ];
    (projects, worktrees)
}

pub(super) fn c3_tree() -> Tree {
    let (projects, worktrees) = c3();
    let mut tree = Tree::default();
    tree.refresh(&projects, &worktrees);
    tree
}

fn keys(tree: &Tree) -> Vec<(String, usize)> {
    tree.rows().iter().map(|r| (r.key.ui_key(), r.level)).collect()
}

pub(super) fn wt(id: &str) -> RowKey {
    RowKey::Worktree(id.into())
}

pub(super) fn proj(id: &str) -> RowKey {
    RowKey::Project(id.into())
}

pub(super) fn group() -> RowKey {
    RowKey::Group {
        project: P_ZK.into(),
        name: "Experiments".into(),
    }
}

fn status(v: Value) -> GitStatus {
    serde_json::from_value(v).expect("status")
}

#[test]
fn counters_show_only_what_is_non_zero() {
    assert_eq!(counters(None), "");
    assert_eq!(counters(Some(&status(json!({})))), "");
    for dirty in [
        json!({"staged": 1}),
        json!({"unstaged": 1}),
        json!({"conflicted": 1}),
        json!({"untracked": 1}),
    ] {
        assert_eq!(counters(Some(&status(dirty.clone()))), "*", "{dirty}");
    }
    assert_eq!(counters(Some(&status(json!({"untracked": 0})))), "");
    assert_eq!(
        counters(Some(&status(json!({"unstaged": 3, "ahead": 2, "behind": 1})))),
        "* ↑2 ↓1"
    );
    assert_eq!(counters(Some(&status(json!({"behind": 1})))), "↓1");
    assert_eq!(counters(Some(&status(json!({"staged": 1, "ahead": 2})))), "* ↑2");
    assert_eq!(counters(Some(&status(json!({"ahead": 4})))), "↑4");
}

/// AC-TREE-28: the changed lines take the place of the `*`, which stays where they were not counted or no line changed.
#[test]
fn a_rows_lines_take_the_place_of_the_star() {
    let row = |v: Value| {
        let w = worktree(W_UI, P_ZK, 1, json!({ "status": v }));
        match worktree_row(&w, 1).kind {
            RowKind::Worktree(row) => (row.lines.map(|l| (l.added, l.removed)), row.beside_lines().to_owned()),
            RowKind::Folder(_) => panic!("a worktree"),
        }
    };
    let dirty = json!({"unstaged": 1, "ahead": 2, "lines": {"added": 214, "removed": 31}});
    assert_eq!(row(dirty), (Some((214, 31)), "↑2".to_owned()));
    let alone = json!({"unstaged": 1, "lines": {"added": 0, "removed": 1}});
    assert_eq!(row(alone), (Some((0, 1)), String::new()));
    let mode = json!({"unstaged": 1, "behind": 3, "lines": {"added": 0, "removed": 0}});
    assert_eq!(row(mode).0, None, "a new mode alone");
    assert_eq!(row(json!({"unstaged": 1})).0, None, "not counted");
}

#[test]
fn icons_resolve_codepoints_and_curated_names() {
    let curated = [("owl", '\u{f03d2}'), ("flask", '\u{f0096}')];
    let nf = |s: &str| Icon::Nf(s.into());
    assert_eq!(icon_draw(None, &curated), None);
    assert_eq!(
        icon_draw(
            Some(&Icon::Image(zookeepr_proto::model::EnvPath("/i.png".into()))),
            &curated
        ),
        Some(IconDraw::Image("/i.png".into()))
    );
    assert_eq!(
        icon_draw(Some(&nf("U+F03D2")), &curated),
        Some(IconDraw::Glyph('\u{f03d2}'))
    );
    assert_eq!(
        icon_draw(Some(&nf("u+e7a8")), &curated),
        Some(IconDraw::Glyph('\u{e7a8}'))
    );
    assert_eq!(icon_draw(Some(&nf("U+ZZ")), &curated), None);
    assert_eq!(icon_draw(Some(&nf("U+D800")), &curated), None);
    assert_eq!(
        icon_draw(Some(&nf("md-owl")), &curated),
        Some(IconDraw::Glyph('\u{f03d2}'))
    );
    assert_eq!(
        icon_draw(Some(&nf("flask")), &curated),
        Some(IconDraw::Glyph('\u{f0096}'))
    );
    assert_eq!(icon_draw(Some(&nf("md-dog")), &curated), None);
}

#[test]
fn tint_takes_a_swatch_or_hex() {
    let swatches = [("clay", 0xbe8874), ("teal", 0x76a7a7)];
    assert_eq!(tint(None, &swatches), None);
    assert_eq!(tint(Some("teal"), &swatches), Some(0x76a7a7));
    assert_eq!(tint(Some("#a1B2c3"), &swatches), Some(0xa1b2c3));
    for bad in ["#12345", "#1234567", "#+12345", "#zzzzzz", "rose", ""] {
        assert_eq!(tint(Some(bad), &swatches), None, "{bad}");
    }
}

/// AC-TREE-01, AC-TREE-03, AC-TREE-19: levels, groups after the ungrouped worktrees, an unknown group shown
/// ungrouped.
#[test]
fn rows_flatten_projects_groups_and_worktrees() {
    let tree = c3_tree();
    let want: Vec<(String, usize)> = [
        (P_ZK, 0),
        (W_ZK_MAIN, 1),
        (W_UI, 1),
        (W_FIX, 1),
        (W_LOGIN, 1),
        ("p_00000001/Experiments", 1),
        (W_SPIKE, 2),
        (W_REPLAY, 2),
        (P_HERDR, 0),
        (W_HERDR_MAIN, 1),
        (W_SCROLL, 1),
        (P_DOT, 0),
        (W_DOT_MAIN, 1),
    ]
    .iter()
    .map(|(k, l)| (k.to_string(), *l))
    .collect();
    assert_eq!(keys(&tree), want);
    assert_eq!(tree.count(), Some(3));
    assert_eq!(tree.projects().len(), 3);
    assert_eq!(tree.worktrees().len(), 9);

    let RowKind::Folder(zk) = &tree.rows()[0].kind else {
        panic!("project row")
    };
    assert_eq!(
        zk,
        &Folder {
            name: "zk".into(),
            icon: Some(Icon::Nf("md-owl".into())),
            color: Some("clay".into()),
            open: true,
            tooltip: "/src/zk".into(),
        }
    );
    let RowKind::Folder(herdr) = &tree.rows()[8].kind else {
        panic!("project row")
    };
    assert_eq!(herdr.name, "herdr-app");
    let RowKind::Folder(g) = &tree.rows()[5].kind else {
        panic!("group row")
    };
    assert_eq!((g.name.as_str(), g.color.as_deref()), ("Experiments", Some("teal")));
    assert_eq!(g.icon, Some(Icon::Nf("flask".into())));
}

/// AC-TREE-04: the branch only when aliased; counters; the tooltip.
#[test]
fn worktree_rows_carry_branch_counters_and_tooltip() {
    let tree = c3_tree();
    let row = |key: &str| match &tree.rows()[tree.index_of(&wt(key)).expect(key)].kind {
        RowKind::Worktree(w) => w.clone(),
        RowKind::Folder(_) => panic!("{key} is a folder"),
    };
    let login = row(W_LOGIN);
    assert_eq!(
        (login.name.as_str(), login.branch.as_deref(), login.counters.as_str()),
        ("Login rework", Some("feat/login"), "")
    );
    assert_eq!(login.tooltip, "feat/login · /src/login");
    // The main checkout reads as its branch, unless aliased; without a branch, its directory name.
    assert_eq!(row(W_ZK_MAIN).name, "main");
    assert_eq!(row(W_HERDR_MAIN).name, "herdr_main");
    assert_eq!(row(W_FIX).name, "fix", "a linked worktree reads as its directory");
    let (projects, mut worktrees) = c3();
    worktrees[0].alias = Some("trunk".into());
    worktrees[0].name = "trunk".into();
    let mut aliased = Tree::default();
    aliased.refresh(&projects, &worktrees);
    let RowKind::Worktree(trunk) = &aliased.rows()[1].kind else {
        panic!("worktree")
    };
    assert_eq!(trunk.name, "trunk");
    let ui = row(W_UI);
    assert_eq!((ui.branch, ui.counters.as_str()), (None, "* ↑2 ↓1"));
    assert_eq!(row(W_SPIKE).tooltip, "/src/spike");

    let (projects, mut worktrees) = c3();
    worktrees[1].branch = None;
    worktrees[1].detached = Some("1a2b3c4".into());
    let mut t = Tree::default();
    t.refresh(&projects, &worktrees);
    let RowKind::Worktree(detached) = &t.rows()[2].kind else {
        panic!("worktree")
    };
    assert_eq!(detached.tooltip, "1a2b3c4 · /src/ui");
}

/// The strip shows the current worktree's tabs (by the worktree they started in).
#[test]
fn tabs_belong_to_the_current_worktree() {
    let tabs = [
        ("t1", "/src/ui"),
        ("t2", "/src/fix"),
        ("t3", "/src/ui"),
        ("t4", "/src/ui/sub"),
    ];
    let ids = |tree: &Tree| {
        tree.tabs_of_selected(&tabs, |t| t.1)
            .iter()
            .map(|t| t.0)
            .collect::<Vec<_>>()
    };
    assert!(ids(&Tree::default()).is_empty(), "nothing current");
    let mut tree = c3_tree();
    tree.select(W_UI);
    assert_eq!(ids(&tree), ["t1", "t3"]);
    tree.select(W_FIX);
    assert_eq!(ids(&tree), ["t2"]);
}

/// `focus_requested {project}` and Go to project: the project's first worktree in tree order.
#[test]
fn select_project_takes_its_first_worktree() {
    let mut tree = c3_tree();
    assert!(tree.select_project(P_HERDR));
    assert_eq!(tree.selected_id(), Some(W_HERDR_MAIN));
    assert!(!tree.select_project(P_HERDR), "already current");
    assert!(!tree.select_project(P_NOPE));
    // In tree order, the ungrouped ones first.
    let (projects, mut worktrees) = c3();
    worktrees.retain(|w| [W_UI, W_SPIKE].contains(&w.id.as_str()));
    worktrees[1].order = 0;
    let mut t = Tree::default();
    t.refresh(&projects, &worktrees);
    t.selected = None;
    assert!(t.select_project(P_ZK));
    assert_eq!(t.selected_id(), Some(W_UI));
}

/// The palette move actions act on the cursor row of their kind, else on the current worktree or its project.
#[test]
fn move_target_prefers_the_cursor() {
    let mut tree = c3_tree();
    tree.select(W_FIX);
    assert_eq!(tree.move_target(true), Some(proj(P_ZK)));
    assert_eq!(tree.move_target(false), Some(wt(W_FIX)));
    tree.set_cursor(&proj(P_DOT));
    assert_eq!(tree.move_target(true), Some(proj(P_DOT)));
    assert_eq!(tree.move_target(false), Some(wt(W_FIX)));
    tree.set_cursor(&wt(W_SCROLL));
    assert_eq!(tree.move_target(true), Some(proj(P_ZK)));
    assert_eq!(tree.move_target(false), Some(wt(W_SCROLL)));
    tree.set_cursor(&group());
    assert_eq!(tree.move_target(true), Some(proj(P_ZK)));
    assert_eq!(tree.move_target(false), Some(wt(W_FIX)));
    assert_eq!(Tree::default().move_target(true), None);
    assert_eq!(Tree::default().move_target(false), None);
}

#[test]
fn ui_keys() {
    assert_eq!(proj("p_a").ui_key(), "p_a");
    assert_eq!(wt("w_a").ui_key(), "w_a");
    assert_eq!(group().ui_key(), "p_00000001/Experiments");
}

/// AC-STATE-01: no count without projects.
#[test]
fn empty_tree() {
    let mut tree = Tree::default();
    assert!(!tree.refresh(&[], &[]));
    assert_eq!((tree.count(), tree.selected_id(), tree.rows().len()), (None, None, 0));
    assert!(tree.selected().is_none() && tree.selected_project().is_none());
    assert_eq!(tree.focus(), None);
    assert_eq!(tree.cursor(), None);
    assert_eq!(tree.handle(ListKey::Down), Outcome::None);
    assert_eq!(tree.step(true), None);
}

/// R1: the current worktree stays while it exists, else the first of its project, else the first overall.
#[test]
fn selection_survives_refreshes() {
    let (projects, worktrees) = c3();
    let mut tree = Tree::default();
    assert!(tree.refresh(&projects, &worktrees));
    assert_eq!(tree.selected_id(), Some(W_ZK_MAIN));
    assert!(!tree.refresh(&projects, &worktrees));

    assert!(!tree.select(W_NOPE));
    assert!(!tree.select(W_ZK_MAIN));
    assert!(tree.select(W_SCROLL));
    assert_eq!(tree.selected().map(|w| w.name.as_str()), Some("scroll"));
    assert_eq!(tree.selected_project().map(|p| p.project.id.as_str()), Some(P_HERDR));
    assert!(!tree.refresh(&projects, &worktrees));
    assert_eq!(tree.selected_id(), Some(W_SCROLL));

    // Gone: the first worktree of its project.
    let without: Vec<Worktree> = worktrees
        .iter()
        .filter(|w| w.id.as_str() != W_SCROLL)
        .cloned()
        .collect();
    assert!(tree.refresh(&projects, &without));
    assert_eq!(tree.selected_id(), Some(W_HERDR_MAIN));
    // Its project gone: the first worktree in tree order.
    let rest: Vec<Worktree> = worktrees
        .iter()
        .filter(|w| w.project.as_str() != P_HERDR)
        .cloned()
        .collect();
    assert!(tree.refresh(&projects, &rest));
    assert_eq!(tree.selected_id(), Some(W_ZK_MAIN));
    // Nothing left.
    assert!(tree.refresh(&projects, &[]));
    assert_eq!(tree.selected_id(), None);
    assert!(!tree.refresh(&projects, &[]));
}

/// The grouped worktrees come after the ungrouped ones in the selection fallback, as in the rows.
#[test]
fn fallback_uses_tree_order() {
    let (projects, mut worktrees) = c3();
    // In user order the grouped spike comes first, but the tree shows the ungrouped ui first.
    worktrees.retain(|w| [W_UI, W_SPIKE].contains(&w.id.as_str()));
    worktrees[0].order = 9;
    let mut tree = Tree::default();
    tree.refresh(&projects, &worktrees);
    assert_eq!(tree.selected_id(), Some(W_UI));
}

/// AC-TREE-15: `sidebar.focus` puts the cursor on the current row or its nearest visible ancestor.
#[test]
fn focus_finds_the_current_row() {
    let mut tree = c3_tree();
    tree.select(W_SPIKE);
    assert_eq!(tree.focus(), Some(6));
    assert_eq!(tree.cursor(), Some(&wt(W_SPIKE)));
    assert!(tree.toggle(&group()));
    assert_eq!(tree.focus(), Some(5));
    assert_eq!(tree.cursor(), Some(&group()));
    assert!(tree.toggle(&proj(P_ZK)));
    assert_eq!(tree.focus(), Some(0));
    assert_eq!(tree.cursor_index(), Some(0));

    // Without a current worktree: the first row.
    let (projects, _) = c3();
    let mut bare = Tree::default();
    bare.refresh(&projects[1..], &[]);
    assert_eq!(bare.focus(), Some(0));
    assert_eq!(bare.cursor(), Some(&proj(P_HERDR)));
}

#[test]
fn fold_state_is_kept_by_ui_key() {
    let mut tree = c3_tree();
    assert!(!tree.toggle(&wt(W_UI)));
    assert!(!tree.toggle(&proj(P_NOPE)));
    assert!(tree.toggle(&group()));
    assert!(tree.toggle(&proj(P_DOT)));
    assert_eq!(tree.collapsed().collect::<Vec<_>>(), ["p_00000001/Experiments", P_DOT]);
    assert_eq!(tree.index_of(&wt(W_SPIKE)), None);
    assert_eq!(tree.index_of(&wt(W_DOT_MAIN)), None);
    assert!(tree.toggle(&group()));
    assert_eq!(tree.collapsed().collect::<Vec<_>>(), [P_DOT]);

    let mut restored = c3_tree();
    restored.set_collapsed([P_ZK]);
    assert_eq!(restored.rows().len(), 6);
    assert_eq!(restored.collapsed().collect::<Vec<_>>(), [P_ZK]);
    let RowKind::Folder(zk) = &restored.rows()[0].kind else {
        panic!("folder")
    };
    assert!(!zk.open);
}

#[test]
fn set_cursor_needs_a_shown_row() {
    let mut tree = c3_tree();
    assert!(tree.set_cursor(&wt(W_FIX)));
    assert_eq!(tree.cursor_index(), Some(3));
    tree.toggle(&proj(P_DOT));
    assert!(!tree.set_cursor(&wt(W_DOT_MAIN)));
    assert_eq!(tree.cursor(), Some(&wt(W_FIX)));
}

/// Folding the cursor's ancestor moves the cursor onto the folded row.
#[test]
fn folding_away_the_cursor_moves_it_to_the_fold() {
    let mut tree = c3_tree();
    tree.set_cursor(&wt(W_SPIKE));
    tree.toggle(&proj(P_ZK));
    assert_eq!(tree.cursor(), Some(&proj(P_ZK)));
    // Without a cursor, folding sets none.
    let mut idle = c3_tree();
    idle.toggle(&proj(P_ZK));
    assert_eq!(idle.cursor(), None);
}

/// AC-TREE-22: data updates keep the cursor on its row; a removed cursor row leaves it at the same index.
#[test]
fn cursor_survives_refreshes() {
    let (projects, mut worktrees) = c3();
    let mut tree = Tree::default();
    tree.refresh(&projects, &worktrees);
    tree.select(W_FIX);
    tree.set_cursor(&wt(W_FIX));
    worktrees.insert(1, worktree(W_NEW, P_ZK, 1, json!({})));
    for w in &mut worktrees[2..6] {
        w.order += 1;
    }
    assert!(!tree.refresh(&projects, &worktrees));
    assert_eq!(tree.cursor(), Some(&wt(W_FIX)));
    assert_eq!(tree.cursor_index(), Some(4));
    assert_eq!(tree.selected_id(), Some(W_FIX));

    worktrees.retain(|w| w.id.as_str() != W_FIX);
    tree.refresh(&projects, &worktrees);
    assert_eq!(tree.cursor(), Some(&wt(W_LOGIN)));

    // The last row removed: the new last row.
    tree.set_cursor(&wt(W_DOT_MAIN));
    worktrees.retain(|w| w.id.as_str() != W_DOT_MAIN);
    tree.refresh(&projects, &worktrees);
    assert_eq!(tree.cursor(), Some(&proj(P_DOT)));

    tree.refresh(&[], &[]);
    assert_eq!(tree.cursor(), None);
    // No cursor stays none.
    tree.refresh(&projects, &worktrees);
    assert_eq!(tree.cursor(), None);
}

/// AC-TREE-15: ↑/↓ move, ←/→ fold, unfold or go to the parent / first child, Enter opens, Escape leaves.
#[test]
fn keys_walk_the_tree() {
    let mut tree = c3_tree();
    tree.select(W_UI);
    // Without a cursor ↑/↓ start at the current row; other keys do nothing but Escape.
    assert_eq!(tree.handle(ListKey::Left), Outcome::None);
    assert_eq!(tree.handle(ListKey::Leave), Outcome::Leave);
    assert_eq!(tree.handle(ListKey::Up), Outcome::Moved);
    assert_eq!(tree.cursor(), Some(&wt(W_UI)));
    let mut other = tree.clone();
    other.cursor = None;
    assert_eq!(other.handle(ListKey::Down), Outcome::Moved);
    assert_eq!(other.cursor(), Some(&wt(W_UI)));

    assert_eq!(tree.handle(ListKey::Down), Outcome::Moved);
    assert_eq!(tree.cursor(), Some(&wt(W_FIX)));
    assert_eq!(tree.handle(ListKey::Up), Outcome::Moved);
    assert_eq!(tree.handle(ListKey::Up), Outcome::Moved);
    assert_eq!(tree.handle(ListKey::Up), Outcome::Moved);
    assert_eq!(tree.cursor(), Some(&proj(P_ZK)));
    assert_eq!(tree.handle(ListKey::Up), Outcome::None);
    // ← on a top-level row with no parent, folded: nothing.
    assert_eq!(tree.handle(ListKey::Left), Outcome::Folded);
    assert_eq!(tree.handle(ListKey::Left), Outcome::None);
    assert_eq!(tree.handle(ListKey::Right), Outcome::Folded);
    // → on an open folder: its first child.
    assert_eq!(tree.handle(ListKey::Right), Outcome::Moved);
    assert_eq!(tree.cursor(), Some(&wt(W_ZK_MAIN)));
    // → on a worktree: nothing.
    assert_eq!(tree.handle(ListKey::Right), Outcome::None);

    // The group: ← folds, ← again goes to the project; → unfolds; ← from a member goes to the group.
    tree.set_cursor(&group());
    assert_eq!(tree.handle(ListKey::Left), Outcome::Folded);
    assert_eq!(tree.index_of(&wt(W_SPIKE)), None);
    assert_eq!(tree.handle(ListKey::Left), Outcome::Moved);
    assert_eq!(tree.cursor(), Some(&proj(P_ZK)));
    tree.set_cursor(&group());
    assert_eq!(tree.handle(ListKey::Right), Outcome::Folded);
    assert_eq!(tree.handle(ListKey::Down), Outcome::Moved);
    assert_eq!(tree.cursor(), Some(&wt(W_SPIKE)));
    assert_eq!(tree.handle(ListKey::Left), Outcome::Moved);
    assert_eq!(tree.cursor(), Some(&group()));
    // ← from an ungrouped worktree: the project.
    tree.set_cursor(&wt(W_SCROLL));
    assert_eq!(tree.handle(ListKey::Left), Outcome::Moved);
    assert_eq!(tree.cursor(), Some(&proj(P_HERDR)));

    // ↓ at the end, → on the last row: nothing.
    tree.set_cursor(&wt(W_DOT_MAIN));
    assert_eq!(tree.handle(ListKey::Down), Outcome::None);
    assert_eq!(tree.handle(ListKey::Right), Outcome::None);
    // → on an open project followed by a sibling project (no children shown): nothing.
    let (projects, worktrees) = c3();
    let mut empty = Tree::default();
    empty.refresh(&projects, &worktrees[..6]);
    empty.set_cursor(&proj(P_HERDR));
    assert_eq!(empty.handle(ListKey::Right), Outcome::None);

    // Enter: a worktree becomes current; a folder toggles.
    tree.set_cursor(&wt(W_FIX));
    assert_eq!(tree.handle(ListKey::Activate), Outcome::Open(W_FIX.into()));
    assert_eq!(tree.selected_id(), Some(W_FIX));
    tree.set_cursor(&proj(P_DOT));
    assert_eq!(tree.handle(ListKey::Activate), Outcome::Folded);
    assert_eq!(tree.index_of(&wt(W_DOT_MAIN)), None);
    assert_eq!(tree.handle(ListKey::Activate), Outcome::Folded);
    assert_eq!(tree.index_of(&wt(W_DOT_MAIN)), Some(12));
    assert_eq!(tree.handle(ListKey::Leave), Outcome::Leave);
    assert_eq!(tree.handle(ListKey::EnvPrev), Outcome::None);
    assert_eq!(tree.handle(ListKey::EnvNext), Outcome::None);
}

/// AC-TREE-16: `Delete` removes the row under the cursor, whatever it is.
#[test]
fn delete_targets_the_cursor_row() {
    let mut tree = c3_tree();
    tree.set_cursor(&wt(W_FIX));
    assert_eq!(tree.handle(ListKey::Remove), Outcome::Remove(wt(W_FIX)));
    tree.set_cursor(&proj(P_HERDR));
    assert_eq!(tree.handle(ListKey::Remove), Outcome::Remove(proj(P_HERDR)));
    tree.set_cursor(&group());
    assert_eq!(tree.handle(ListKey::Remove), Outcome::Remove(group()));
}

/// AC-TREE-17, AC-TREE-24: reorder among siblings; the main checkout never moves and nothing passes it.
#[test]
fn reorder_targets_the_neighbour_position() {
    let mut tree = c3_tree();
    let reorder = |id: &str, order: u32| Outcome::Reorder(Reorder::Worktree { id: id.into(), order });
    tree.set_cursor(&wt(W_LOGIN));
    assert_eq!(tree.handle(ListKey::ReorderUp), reorder(W_LOGIN, 2));
    assert_eq!(tree.handle(ListKey::ReorderDown), Outcome::None);
    tree.set_cursor(&wt(W_UI));
    assert_eq!(tree.handle(ListKey::ReorderUp), Outcome::None);
    assert_eq!(tree.handle(ListKey::ReorderDown), reorder(W_UI, 2));
    assert_eq!(tree.reorder(&wt(W_ZK_MAIN), true), Outcome::None);
    // In a group: only among its members.
    assert_eq!(tree.reorder(&wt(W_SPIKE), false), Outcome::None);
    assert_eq!(tree.reorder(&wt(W_SPIKE), true), reorder(W_SPIKE, 5));
    assert_eq!(tree.reorder(&wt(W_REPLAY), false), reorder(W_REPLAY, 4));
    assert_eq!(tree.reorder(&wt(W_REPLAY), true), Outcome::None);
    assert_eq!(tree.reorder(&wt(W_NOPE), true), Outcome::None);
    assert_eq!(tree.reorder(&group(), true), Outcome::None);

    let project = |id: &str, order: u32| Outcome::Reorder(Reorder::Project { id: id.into(), order });
    tree.set_cursor(&proj(P_HERDR));
    assert_eq!(tree.handle(ListKey::ReorderUp), project(P_HERDR, 0));
    assert_eq!(tree.handle(ListKey::ReorderDown), project(P_HERDR, 2));
    assert_eq!(tree.reorder(&proj(P_ZK), false), Outcome::None);
    assert_eq!(tree.reorder(&proj(P_DOT), true), Outcome::None);
    assert_eq!(tree.reorder(&proj(P_NOPE), true), Outcome::None);

    // A worktree whose project is unknown has no siblings to pass.
    let (projects, mut worktrees) = c3();
    worktrees.push(worktree(W_ORPHAN, P_GONE, 1, json!({})));
    let mut t = Tree::default();
    t.refresh(&projects, &worktrees);
    assert_eq!(t.reorder(&wt(W_ORPHAN), false), Outcome::None);
}

/// `worktree.next/prev`: visible tree order, wrapping; folded worktrees are skipped.
#[test]
fn step_walks_visible_worktrees() {
    let mut tree = c3_tree();
    assert_eq!(tree.selected_id(), Some(W_ZK_MAIN));
    assert_eq!(tree.step(false), Some(W_DOT_MAIN.into()));
    assert_eq!(tree.step(true), Some(W_ZK_MAIN.into()));
    assert_eq!(tree.step(true), Some(W_UI.into()));
    tree.select(W_LOGIN);
    tree.toggle(&group());
    assert_eq!(tree.step(true), Some(W_HERDR_MAIN.into()));
    assert_eq!(tree.step(false), Some(W_LOGIN.into()));
    // From a folded-away current worktree: its place in the unfolded order.
    tree.toggle(&group());
    tree.select(W_SPIKE);
    tree.toggle(&group());
    assert_eq!(tree.step(true), Some(W_HERDR_MAIN.into()));
    tree.select(W_SPIKE);
    assert_eq!(tree.step(false), Some(W_LOGIN.into()));

    // Without a current worktree: the first shown one. One worktree: nothing changes.
    let (projects, worktrees) = c3();
    let mut one = Tree::default();
    one.refresh(&projects[2..], &worktrees[8..]);
    assert_eq!(one.step(true), None);
    one.selected = None;
    assert_eq!(one.step(true), Some(W_DOT_MAIN.into()));
}

#[test]
fn the_filter_shows_matches_unfolded_with_marks() {
    let mut tree = c3_tree();
    tree.toggle(&proj(P_ZK));
    tree.set_query("replay");
    assert_eq!(tree.query(), "replay");
    assert_eq!(
        keys(&tree),
        [(P_ZK.into(), 0), (group().ui_key(), 1), (W_REPLAY.into(), 2)],
        "a folded project opens while filtering"
    );
    let ancestors: Vec<bool> = tree.marks().iter().map(|m| m.ancestor).collect();
    assert_eq!(ancestors, [true, true, false]);
    assert!(matches!(&tree.rows()[0].kind, RowKind::Folder(f) if f.open));
    assert_eq!(tree.marks()[2].name, Some(0..6));
    // Folding is off while filtering: no toggle, and Left goes to the parent.
    assert!(!tree.toggle(&proj(P_ZK)));
    assert!(tree.set_cursor(&group()));
    assert_eq!(tree.handle(ListKey::Left), Outcome::Moved);
    assert_eq!(tree.cursor(), Some(&proj(P_ZK)));
    assert_eq!(
        tree.collapsed().collect::<Vec<_>>(),
        [P_ZK],
        "the folded set is untouched"
    );
    // An empty query restores the folded tree and drops the marks.
    tree.set_query("");
    assert_eq!(keys(&tree)[..2], [(P_ZK.into(), 0), (P_HERDR.into(), 0)]);
    assert!(tree.marks().is_empty());
    assert_eq!(tree.cursor(), Some(&proj(P_ZK)));
}

#[test]
fn the_filter_searches_hidden_names_and_branches() {
    let mut tree = c3_tree();
    // `fix/pty` is the branch of `fix`, shown since the name does not say it.
    tree.set_query("PTY");
    assert_eq!(keys(&tree), [(P_ZK.into(), 0), (W_FIX.into(), 1)]);
    assert_eq!(tree.marks()[1].branch, Some(4..7), "highlighted where it shows");
    // A project's own name under its alias.
    let (mut projects, worktrees) = c3();
    projects[2].project.alias = Some("Config".into());
    tree.refresh(&projects, &worktrees);
    tree.set_query("dot");
    assert_eq!(keys(&tree), [(P_DOT.into(), 0), (W_DOT_MAIN.into(), 1)]);
    assert!(
        !tree.marks()[0].ancestor,
        "dotfiles matches by its own name, not as an ancestor"
    );
    // A group has no hidden text; `Gone` is not a group of herdr.
    tree.set_query("gone");
    assert!(tree.rows().is_empty());
    assert_eq!(tree.count(), Some(3), "the header still counts every project");
}

#[test]
fn the_filter_drops_a_cursor_it_hides_and_keeps_a_shown_one() {
    let mut tree = c3_tree();
    assert!(tree.set_cursor(&wt(W_UI)));
    tree.set_query("login");
    assert_eq!(tree.cursor(), None);
    assert!(tree.set_cursor(&wt(W_LOGIN)));
    tree.set_query("log");
    assert_eq!(tree.cursor(), Some(&wt(W_LOGIN)));
    tree.set_query("");
    assert_eq!(tree.cursor(), Some(&wt(W_LOGIN)));
    // Data updates refilter.
    let (projects, mut worktrees) = c3();
    worktrees.retain(|w| w.id.as_str() != W_LOGIN);
    tree.set_query("log");
    tree.refresh(&projects, &worktrees);
    assert!(tree.rows().is_empty());
    assert_eq!(tree.cursor(), None);
}

/// Hover, row actions and what updates leave alone (AC-TREE-11, AC-TREE-12, AC-KEY-13).
mod actions;

/// A tree with nothing current (the state a new tab must still resolve).
fn unselected() -> Tree {
    let mut tree = c3_tree();
    tree.selected = None;
    tree
}

fn target(tree: &Tree, visible: Option<&str>) -> Option<String> {
    tree.new_tab_target(visible).map(|w| w.id.as_str().to_owned())
}

#[test]
fn new_tab_opens_in_the_current_worktree_first() {
    let mut tree = c3_tree();
    tree.select(W_FIX);
    tree.set_cursor(&proj(P_HERDR));
    assert_eq!(target(&tree, Some("/src/dot_main")).as_deref(), Some(W_FIX));
}

#[test]
fn new_tab_without_a_current_worktree_uses_the_cursor_projects_primary() {
    let mut tree = unselected();
    tree.set_cursor(&proj(P_HERDR));
    assert_eq!(target(&tree, Some("/src/dot_main")).as_deref(), Some(W_HERDR_MAIN));
    tree.set_cursor(&group());
    assert_eq!(target(&tree, None).as_deref(), Some(W_ZK_MAIN));
}

#[test]
fn a_projects_primary_is_its_main_worktree_else_its_first() {
    let (projects, mut worktrees) = c3();
    // zookeepr's main checkout moves to the end of its list; herdr has none flagged main.
    for w in &mut worktrees {
        if w.id.as_str() == W_ZK_MAIN {
            w.order = 9;
        }
        if w.id.as_str() == W_HERDR_MAIN {
            w.main = false;
            w.order = 5;
        }
        if w.id.as_str() == W_SCROLL {
            w.order = 0;
        }
    }
    let mut tree = Tree::default();
    tree.refresh(&projects, &worktrees);
    tree.selected = None;
    tree.set_cursor(&proj(P_ZK));
    assert_eq!(target(&tree, None).as_deref(), Some(W_ZK_MAIN));
    tree.set_cursor(&proj(P_HERDR));
    assert_eq!(target(&tree, None).as_deref(), Some(W_SCROLL));
}

#[test]
fn new_tab_without_a_cursor_project_uses_the_visible_tabs_worktree() {
    let mut tree = unselected();
    tree.cursor = None;
    assert_eq!(target(&tree, Some("/src/scroll")).as_deref(), Some(W_SCROLL));
}

#[test]
fn new_tab_falls_back_to_the_first_projects_primary() {
    let mut tree = unselected();
    tree.cursor = None;
    assert_eq!(target(&tree, None).as_deref(), Some(W_ZK_MAIN));
    assert_eq!(target(&tree, Some("/elsewhere")).as_deref(), Some(W_ZK_MAIN));
}

#[test]
fn new_tab_skips_projects_without_a_worktree_and_is_none_without_any() {
    let (projects, worktrees) = c3();
    let mut tree = Tree::default();
    tree.refresh(&projects, &worktrees[8..]);
    tree.selected = None;
    tree.cursor = None;
    assert_eq!(target(&tree, None).as_deref(), Some(W_DOT_MAIN));
    tree.refresh(&projects, &[]);
    assert_eq!(target(&tree, None), None);
}
