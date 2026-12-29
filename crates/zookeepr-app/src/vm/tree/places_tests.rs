use super::super::tests::*;
use super::*;

fn project(id: &str, order: u32) -> Reorder {
    Reorder::Project { id: id.into(), order }
}

fn worktree(id: &str, order: u32) -> Reorder {
    Reorder::Worktree { id: id.into(), order }
}

/// The rows, top to bottom: 0 zk, 1 main, 2 ui, 3 fix, 4 login, 5 Experiments, 6 spike, 7 replay, 8 herdr, 9 main,
/// 10 scroll, 11 dot, 12 main.
fn land(tree: &Tree, key: &RowKey, y: f32) -> Option<(usize, Reorder)> {
    tree.landing(key, y).map(|landing| (landing.row, landing.reorder))
}

/// AC-TREE-27: a worktree lands among the worktrees beside it, before or after the one under the pointer by the half it is
/// over, never above the main checkout or in a group; back at its own place it goes nowhere.
#[test]
fn a_dragged_worktree_stays_among_its_own() {
    let tree = c3_tree();
    let ui = wt(W_UI);
    for (y, want) in [
        (2.4, None),
        (3.4, None),
        (3.6, Some((4, worktree(W_UI, 2)))),
        (4.4, Some((4, worktree(W_UI, 2)))),
        (4.6, Some((5, worktree(W_UI, 3)))),
        (12.0, Some((5, worktree(W_UI, 3)))),
        (-3.0, None),
    ] {
        assert_eq!(land(&tree, &ui, y), want, "{y}");
    }
    let login = wt(W_LOGIN);
    assert_eq!(land(&tree, &login, 0.0), Some((2, worktree(W_LOGIN, 1))));
    assert_eq!(land(&tree, &login, 2.6), Some((3, worktree(W_LOGIN, 2))));
    // Within its group alone.
    assert_eq!(land(&tree, &wt(W_SPIKE), 11.0), Some((8, worktree(W_SPIKE, 5))));
    assert_eq!(land(&tree, &wt(W_REPLAY), 1.0), Some((6, worktree(W_REPLAY, 4))));
}

/// AC-TREE-27: a project moves over the others with all they show, and past the last row.
#[test]
fn a_dragged_project_passes_whole_projects() {
    let mut tree = c3_tree();
    let (zk, dot) = (proj(P_ZK), proj(P_DOT));
    assert_eq!(land(&tree, &dot, 9.6), None, "over the lower half of the one above");
    assert_eq!(land(&tree, &dot, 9.4), Some((8, project(P_DOT, 1))));
    assert_eq!(land(&tree, &dot, 3.9), Some((0, project(P_DOT, 0))));
    assert_eq!(land(&tree, &zk, 9.6), Some((11, project(P_ZK, 1))));
    assert_eq!(land(&tree, &zk, 40.0), Some((13, project(P_ZK, 2))));
    // Folded they are one row each: 0 zk, 1 herdr, 2 main, 3 scroll, 4 dot, 5 main.
    tree.toggle(&zk);
    assert_eq!(land(&tree, &dot, 0.4), Some((0, project(P_DOT, 0))));
    assert_eq!(land(&tree, &dot, 0.6), Some((1, project(P_DOT, 1))));
}

/// What cannot change its place is not dragged, and no row is while a filter hides some.
#[test]
fn only_what_has_a_place_is_dragged() {
    let mut tree = c3_tree();
    for (key, want) in [
        (proj(P_ZK), true),
        (wt(W_UI), true),
        (wt(W_ZK_MAIN), false),
        (group(), false),
        (wt(W_SCROLL), false),
    ] {
        assert_eq!(tree.draggable(&key), want, "{key:?}");
    }
    assert_eq!(land(&tree, &group(), 0.0), None);
    tree.set_query("log");
    assert!(!tree.draggable(&proj(P_ZK)));
    assert_eq!(land(&tree, &proj(P_ZK), 9.0), None);
}

/// AC-TREE-26: the project of the first row on screen, and the one that pushes it away.
#[test]
fn each_row_knows_its_project() {
    let tree = c3_tree();
    let of = |row: usize| (tree.project_row(row), tree.next_project_row(row));
    assert_eq!(of(0), (Some(0), Some(8)));
    assert_eq!(of(7), (Some(0), Some(8)));
    assert_eq!(of(8), (Some(8), Some(11)));
    assert_eq!(of(12), (Some(11), None));
    assert_eq!(of(13), (None, None));
}
