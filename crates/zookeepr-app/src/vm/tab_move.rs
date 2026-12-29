//! `Move tab to worktree…` (AC-TABS-40): the list of worktrees a tab can move to.

use zookeepr_proto::model::Worktree;

use crate::vm::jump;
use crate::vm::palette::{Group, PaletteItem};

/// `copy.palette_tab_to_worktree`.
pub const PICK: &str = "Move tab to worktree";
/// What a row's key starts with; the tab's id and the worktree's follow.
const ROW: &str = "tabto:";

/// `worktrees` without the one at `path`, where the tab is, those of its project first.
pub fn places(worktrees: &[Worktree], path: &str) -> Vec<Worktree> {
    let own = worktrees.iter().find(|w| w.path.as_str() == path).map(|w| &w.project);
    let others = worktrees.iter().filter(|w| w.path.as_str() != path);
    let (mut near, far): (Vec<Worktree>, Vec<Worktree>) = others.cloned().partition(|w| Some(&w.project) == own);
    near.extend(far);
    near
}

/// The palette's rows of worktrees as places for `tab`.
pub fn items(tab: &str, rows: Vec<PaletteItem>) -> Vec<PaletteItem> {
    let place = |mut row: PaletteItem| {
        let key = format!("{ROW}{tab}:{}", jump::worktree_of(&row.id)?);
        row.id = key.into();
        row.group = Group::Choices;
        Some(row)
    };
    rows.into_iter().filter_map(place).collect()
}

/// The tab and the worktree a row's key names.
pub fn of_row(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix(ROW)?.split_once(':')
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_tab_can_go_to_every_other_worktree_its_projects_first() {
        // AC-TABS-40
        let worktree = |id: &str, project: &str| -> Worktree {
            serde_json::from_value(json!({
                "id": id, "project": project, "env": "native", "name": id, "path": format!("/{id}"), "main": false, "order": 0,
            }))
            .expect("a worktree")
        };
        let all = [worktree("w_x", "p_1"), worktree("w_a", "p_2"), worktree("w_b", "p_2")];
        let ids = |path: &str| -> Vec<String> {
            let places = places(&all, path);
            places.iter().map(|w| w.id.as_str().to_owned()).collect()
        };
        assert_eq!(ids("/w_a"), ["w_b", "w_x"]);
        assert_eq!(ids("/gone"), ["w_x", "w_a", "w_b"]);
        let rows = items(
            "t_1",
            vec![PaletteItem::new("wt:w_b", "w_b"), PaletteItem::new("tab.new", "New")],
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(of_row(&rows[0].id), Some(("t_1", "w_b")));
        assert_eq!(of_row("wt:w_b"), None);
    }
}
