//! Where a tab belongs ([`tab_worktree`], M1.U22). The PROJECTS tree itself is `vm/tree.rs` (M2.U1); the palette
//! "Add project" step is a palette text step (`vm/palette.rs`, M2.U2).

/// The path that places a tab in a worktree ([`crate::vm::tree::Tree::tabs_of_selected`]): the worktree it started
/// in, fixed for its life, so a `cd` never moves the tab out of it; a record without one (written before the field
/// existed) falls back to its cwd.
pub fn tab_worktree<'a>(worktree: &'a str, cwd: &'a str) -> &'a str {
    if worktree.is_empty() { cwd } else { worktree }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// M1.U22: a tab stays in the project it started in after `cd /tmp`; a record without a worktree uses its cwd.
    #[test]
    fn a_tab_belongs_to_its_start_worktree_not_its_cwd() {
        assert_eq!(tab_worktree("/src/p_a", "/tmp"), "/src/p_a");
        assert_eq!(tab_worktree("", "/src/p_b"), "/src/p_b");
    }
}
