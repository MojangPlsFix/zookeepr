//! Group membership from the app (M2.U5; D31, AC-PAL-13): `Move worktree to group…` opens a palette step listing
//! the worktree's project's groups (its own group left out) and, for a grouped worktree, `No group`; the chosen row
//! is P8's `worktree.move {id, group}` (`none` unassigns, R2). `Remove group` sends `group.remove {project, group}`
//! at once: the members stay, unassigned, so nothing is destroyed and no dialog asks (AC-MODAL-30); the notice has `Undo`.

use zookeepr_proto::model::{NONE, ProjectView, Style, Worktree};
use zookeepr_proto::workspace::{GROUP_REMOVE, GroupRemove, WORKTREE_MOVE, WorktreeMove};

use crate::icons::Icon;
use crate::vm::edit::Request;
use crate::vm::palette::{Group, Lead, PaletteItem};

/// The key prefix of a group row.
const GROUP_ROW: &str = "group:";
/// The key of the `No group` row.
const NO_GROUP_ROW: &str = "nogroup";
/// Accepted default (DECISIONS 2026-12-16): the unassign row.
pub const NO_GROUP: &str = "No group";

/// The open `Move worktree to group…` step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveToGroup {
    worktree: String,
    items: Vec<PaletteItem>,
}

impl MoveToGroup {
    /// The worktree it moves.
    pub fn worktree(&self) -> &str {
        &self.worktree
    }

    /// The step for `worktree` of `project`; `None` when there is nowhere to move it (no other group, not grouped).
    /// Group rows lead with the group's icon as the tree has it.
    pub fn new(project: &ProjectView, worktree: &Worktree) -> Option<MoveToGroup> {
        let groups = &project.project.groups;
        let own = worktree
            .group
            .as_deref()
            .filter(|g| groups.iter().any(|x| x.name == *g));
        let mut items: Vec<PaletteItem> = groups
            .iter()
            .filter(|g| Some(g.name.as_str()) != own)
            .map(|g| {
                let (icon, color) = (g.icon.clone(), g.color.clone());
                let lead = Lead::Own(Icon::Folder, Style { icon, color });
                PaletteItem::new(format!("{GROUP_ROW}{}", g.name), g.name.clone())
                    .group(Group::Choices)
                    .lead(lead)
            })
            .collect();
        if own.is_some() {
            items.push(
                PaletteItem::new(NO_GROUP_ROW, NO_GROUP)
                    .group(Group::Choices)
                    .lead(Lead::Blank),
            );
        }
        (!items.is_empty()).then(|| MoveToGroup {
            worktree: worktree.id.as_str().to_owned(),
            items,
        })
    }

    pub fn items(&self) -> Vec<PaletteItem> {
        self.items.clone()
    }

    /// The request of the chosen row `key`; `None` for a key that is not one of the step's rows.
    pub fn resolve(&self, key: &str) -> Option<Request> {
        self.items.iter().find(|i| i.id == key)?;
        let group = if key == NO_GROUP_ROW {
            NONE
        } else {
            key.strip_prefix(GROUP_ROW)?
        };
        let step = WorktreeMove {
            id: self.worktree.clone(),
            group: group.to_owned(),
        };
        Some(Request::new(WORKTREE_MOVE, &step))
    }
}

/// `Remove group`: `group.remove {project, group}`.
pub fn remove_group(project: &str, group: &str) -> Request {
    let remove = GroupRemove {
        project: project.to_owned(),
        group: group.to_owned(),
    };
    Request::new(GROUP_REMOVE, &remove)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn project() -> ProjectView {
        serde_json::from_value(
            json!({"env": "native", "id": "p_1", "name": "app", "root": "/src/app", "kind": "git",
            "order": 0, "groups": [{"name": "Experiments", "icon": {"nf": "flask"}}, {"name": "Later", "color": "teal"},
                                   {"name": "Pics", "icon": {"image": "/i/a.png"}}]}),
        )
        .expect("project")
    }

    fn worktree(group: Option<&str>) -> Worktree {
        serde_json::from_value(
            json!({"id": "w_1", "project": "p_1", "env": "native", "name": "fix", "path": "/src/fix",
            "main": false, "order": 1, "group": group}),
        )
        .expect("worktree")
    }

    fn rows(step: &MoveToGroup) -> Vec<(String, String, Lead)> {
        step.items()
            .into_iter()
            .map(|i| (i.id.into_owned(), i.title.into_owned(), i.lead))
            .collect()
    }

    #[test]
    fn an_ungrouped_worktree_lists_every_group() {
        let step = MoveToGroup::new(&project(), &worktree(None)).expect("step");
        let lead = |style: serde_json::Value| Lead::Own(Icon::Folder, serde_json::from_value(style).expect("a style"));
        assert_eq!(
            rows(&step),
            [
                (
                    "group:Experiments".into(),
                    "Experiments".into(),
                    lead(json!({"icon": {"nf": "flask"}}))
                ),
                ("group:Later".into(), "Later".into(), lead(json!({"color": "teal"}))),
                (
                    "group:Pics".into(),
                    "Pics".into(),
                    lead(json!({"icon": {"image": "/i/a.png"}}))
                ),
            ]
        );
        assert!(step.items().iter().all(|i| i.group == Group::Choices));
        assert_eq!(
            step.resolve("group:Later"),
            Some(Request {
                method: "worktree.move",
                params: json!({"id": "w_1", "group": "Later"})
            })
        );
        assert_eq!(step.resolve("nogroup"), None, "not a row of this step");
        assert_eq!(step.resolve("group:Nope"), None);
        assert_eq!(step.resolve("worktree.move"), None);
    }

    #[test]
    fn a_grouped_worktree_leaves_out_its_group_and_offers_no_group() {
        let step = MoveToGroup::new(&project(), &worktree(Some("Later"))).expect("step");
        let keys: Vec<String> = rows(&step).into_iter().map(|(k, _, _)| k).collect();
        assert_eq!(step.worktree(), "w_1");
        assert_eq!(keys, ["group:Experiments", "group:Pics", "nogroup"]);
        assert_eq!(rows(&step)[2], ("nogroup".into(), NO_GROUP.into(), Lead::Blank));
        assert_eq!(
            step.resolve("nogroup").map(|r| r.params),
            Some(json!({"id": "w_1", "group": "none"}))
        );
        // A group that is not (or no longer) one of the project's counts as ungrouped.
        let step = MoveToGroup::new(&project(), &worktree(Some("Gone"))).expect("step");
        assert_eq!(step.items().len(), 3);
    }

    #[test]
    fn nowhere_to_move_is_no_step() {
        let mut p = project();
        p.project.groups.truncate(1);
        assert_eq!(
            MoveToGroup::new(&p, &worktree(Some("Experiments"))).map(|s| s.items().len()),
            Some(1)
        );
        p.project.groups.clear();
        assert!(MoveToGroup::new(&p, &worktree(None)).is_none());
    }

    #[test]
    fn remove_sends_project_and_group() {
        assert_eq!(
            remove_group("p_1", "Later"),
            Request {
                method: "group.remove",
                params: json!({"project": "p_1", "group": "Later"})
            }
        );
    }
}
