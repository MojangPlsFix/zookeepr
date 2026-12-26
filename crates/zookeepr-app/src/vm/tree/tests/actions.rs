use super::*;

/// R2: one hovered row at a time; a late leave of the previous row keeps the next one; only changes report true.
#[test]
fn hover_follows_the_pointer() {
    let mut tree = c3_tree();
    assert_eq!(tree.hovered(), None);
    assert!(!tree.hover(&wt(W_FIX), false), "leaving a row that is not hovered");
    assert!(tree.hover(&wt(W_FIX), true));
    assert_eq!(tree.hovered(), Some(&wt(W_FIX)));
    assert!(!tree.hover(&wt(W_FIX), true), "no change, no repaint (AC-PERF-08)");
    assert!(tree.hover(&proj(P_ZK), true));
    assert!(!tree.hover(&wt(W_FIX), false), "the late leave of the previous row");
    assert_eq!(tree.hovered(), Some(&proj(P_ZK)));
    assert!(tree.hover(&proj(P_ZK), false));
    assert_eq!(tree.hovered(), None);
}

/// A hovered row folded or filtered away loses its hover; one still shown keeps it through updates.
#[test]
fn hover_leaves_with_its_row() {
    let (projects, worktrees) = c3();
    let mut tree = c3_tree();
    tree.hover(&wt(W_SPIKE), true);
    tree.refresh(&projects, &worktrees);
    assert_eq!(tree.hovered(), Some(&wt(W_SPIKE)));
    tree.toggle(&group());
    assert_eq!(tree.hovered(), None);

    tree.hover(&group(), true);
    tree.toggle(&group());
    assert_eq!(tree.hovered(), Some(&group()), "the folded row itself stays");
    tree.set_query("scroll");
    assert_eq!(tree.hovered(), None);
}

/// AC-TREE-12: `+` creates the worktree in the row's project, whatever the row.
#[test]
fn project_of_every_row() {
    let tree = c3_tree();
    assert_eq!(tree.project_of(&proj(P_HERDR)), Some(P_HERDR));
    assert_eq!(tree.project_of(&group()), Some(P_ZK));
    assert_eq!(tree.project_of(&wt(W_SCROLL)), Some(P_HERDR));
    assert_eq!(tree.project_of(&wt(W_NOPE)), None);
}

/// AC-TREE-12: `⋯` lists the actions of the row's kind.
#[test]
fn row_actions_by_kind() {
    assert_eq!(
        row_actions(&proj(P_ZK)),
        [
            "worktree.create",
            "project.rename",
            "group.create",
            "project.move_up",
            "project.move_down",
            "project.remove"
        ]
    );
    assert_eq!(
        row_actions(&group()),
        ["worktree.create", "group.rename", "group.remove"]
    );
    assert_eq!(
        row_actions(&wt(W_FIX)),
        [
            "worktree.create",
            "worktree.rename",
            "worktree.move",
            "worktree.reveal",
            "worktree.move_up",
            "worktree.move_down",
            "worktree.remove"
        ]
    );
}

/// AC-KEY-13: a git upsert (every worktree's counters change) moves neither the current worktree nor the cursor.
#[test]
fn ac_key_13_git_upserts_move_neither_selection_nor_cursor() {
    let (projects, worktrees) = c3();
    let mut tree = c3_tree();
    tree.select(W_FIX);
    tree.set_cursor(&wt(W_LOGIN));
    let dirty: Vec<Worktree> = worktrees
        .iter()
        .cloned()
        .map(|mut w| {
            w.status = Some(status(json!({"unstaged": 3, "ahead": 1})));
            w
        })
        .collect();
    assert!(!tree.refresh(&projects, &dirty), "no selection change announced");
    assert_eq!(tree.selected_id(), Some(W_FIX));
    assert_eq!(tree.cursor(), Some(&wt(W_LOGIN)));
    let RowKind::Worktree(row) = &tree.rows()[tree.index_of(&wt(W_FIX)).expect("shown")].kind else {
        panic!("a worktree row")
    };
    assert_eq!(row.counters, "* ↑1", "the update itself landed");
}
