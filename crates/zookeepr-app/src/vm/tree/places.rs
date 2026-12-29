//! Where rows stand among each other: moving one by a key or by the pointer (AC-TREE-17, AC-TREE-27), and which project
//! the rows on screen belong to (AC-TREE-26).

use zookeepr_proto::model::Worktree;

use super::{Outcome, Reorder, RowKey, Tree, group_of};

/// The rows one can change places with, in their order, itself among them.
struct Siblings {
    /// Each with the position it has for the core.
    rows: Vec<(RowKey, u32)>,
    at: usize,
}

impl Siblings {
    /// The request that puts the row where its sibling `to` is; `None` where it stands already.
    fn moved(&self, to: usize) -> Option<Reorder> {
        let (key, _) = &self.rows[self.at];
        let order = self.rows.get(to).filter(|_| to != self.at)?.1;
        match key {
            RowKey::Project(id) => Some(Reorder::Project { id: id.clone(), order }),
            RowKey::Worktree(id) => Some(Reorder::Worktree { id: id.clone(), order }),
            RowKey::Group { .. } => None,
        }
    }
}

/// Where a dragged row would go when it is let go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Landing {
    /// It lands above this row, below the last one when there is none.
    pub row: usize,
    pub reorder: Reorder,
}

impl Tree {
    /// A worktree stays among the worktrees of its project and group, behind the main checkout, which never moves; a group
    /// has no order of its own.
    fn siblings(&self, key: &RowKey) -> Option<Siblings> {
        let rows: Vec<(RowKey, u32)> = match key {
            RowKey::Project(_) => {
                let of = |p: &zookeepr_proto::model::ProjectView| {
                    (RowKey::Project(p.project.id.as_str().to_owned()), p.project.order)
                };
                self.projects.iter().map(of).collect()
            }
            RowKey::Worktree(id) => {
                let w = self.worktrees.iter().find(|w| w.id.as_str() == id)?;
                let project = self.projects.iter().find(|p| p.project.id == w.project)?;
                let group = group_of(project, w);
                let beside = |s: &&Worktree| !s.main && group_of(project, s) == group;
                let of = |s: &Worktree| (RowKey::Worktree(s.id.as_str().to_owned()), s.order);
                self.members(project).into_iter().filter(beside).map(of).collect()
            }
            RowKey::Group { .. } => return None,
        };
        let at = rows.iter().position(|(row, _)| row == key)?;
        Some(Siblings { rows, at })
    }

    /// `project.move_up/down`, `worktree.move_up/down` on `key`: the position of the neighbouring sibling; nothing past the
    /// first or last one.
    pub fn reorder(&self, key: &RowKey, down: bool) -> Outcome {
        let moved = self.siblings(key).and_then(|siblings| {
            let to = if down {
                siblings.at + 1
            } else {
                siblings.at.checked_sub(1)?
            };
            siblings.moved(to)
        });
        moved.map_or(Outcome::None, Outcome::Reorder)
    }

    /// Whether the row can be dragged to another place: not among the matches of a filter, which are not all the rows.
    pub fn draggable(&self, key: &RowKey) -> bool {
        self.query.is_empty() && self.siblings(key).is_some_and(|siblings| siblings.rows.len() > 1)
    }

    /// Where row `key` goes when it is let go at `y`, counted in rows from the top of the first one: before or after the
    /// sibling there, whichever half of it `y` is in, a project with everything it shows. Beyond its siblings it is the
    /// nearest end of them. `None` where it would stay.
    pub fn landing(&self, key: &RowKey, y: f32) -> Option<Landing> {
        if !self.query.is_empty() {
            return None;
        }
        let siblings = self.siblings(key)?;
        let tops: Vec<usize> = siblings.rows.iter().filter_map(|(row, _)| self.index_of(row)).collect();
        let last = *tops.last().filter(|_| tops.len() == siblings.rows.len())?;
        let end = match key {
            RowKey::Project(_) => self.rows.len(),
            _ => last + 1,
        };
        let bottoms = tops.iter().skip(1).copied().chain([end]);
        let above = tops
            .iter()
            .zip(bottoms)
            .filter(|(top, bottom)| (*top + *bottom) as f32 / 2.0 < y)
            .count();
        // Its own place is free when it goes.
        let to = if above > siblings.at { above - 1 } else { above };
        Some(Landing {
            row: tops.get(above).copied().unwrap_or(end),
            reorder: siblings.moved(to)?,
        })
    }

    /// The row of the project that row `index` belongs to, itself for a project.
    pub fn project_row(&self, index: usize) -> Option<usize> {
        let upto = self.rows.get(..=index)?;
        upto.iter().rposition(|row| row.level == 0)
    }

    /// The first project row after `index`.
    pub fn next_project_row(&self, index: usize) -> Option<usize> {
        let after = self.rows.iter().skip(index + 1).position(|row| row.level == 0);
        after.map(|n| index + 1 + n)
    }
}

#[cfg(test)]
#[path = "places_tests.rs"]
mod tests;
