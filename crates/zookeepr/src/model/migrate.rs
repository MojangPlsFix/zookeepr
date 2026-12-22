//! The `workspace.json` migration ladder (PLAN §Atomic writes: versioned state files).
//!
//! Version 1 (M1.D11) held plain-folder projects only, each with the metadata of its single worktree. Version 2
//! (M2.D1) adds git projects, whose `worktrees` list is the user's worktree order with the main checkout's entry
//! always first. The 1 → 2 rung makes every project satisfy that: its root entry exists and leads.
//! Version 3 adds a terminal record's `quiet` and `unread_hold`, both off when absent: its rung changes nothing.

use serde_json::{Map, Value, json};

use crate::store::Migration;

/// Rungs for every version below [`super::VERSION`].
pub const LADDER: &[Migration] = &[
    Migration {
        from: 1,
        apply: v1_to_v2,
    },
    Migration { from: 2, apply: Ok },
];

fn v1_to_v2(mut doc: Value) -> Result<Value, String> {
    let Some(projects) = doc.get_mut("projects") else {
        return Ok(doc);
    };
    let projects = projects.as_array_mut().ok_or("`projects` is not an array")?;
    for project in projects {
        let project = project.as_object_mut().ok_or("a project is not an object")?;
        main_first(project)?;
    }
    Ok(doc)
}

/// Moves the entry at the project's root to the front of `worktrees`, creating it when missing.
fn main_first(project: &mut Map<String, Value>) -> Result<(), String> {
    let root = project
        .get("root")
        .and_then(Value::as_str)
        .ok_or("a project has no `root`")?
        .to_owned();
    let worktrees = project.entry("worktrees").or_insert_with(|| json!([]));
    let worktrees = worktrees.as_array_mut().ok_or("`worktrees` is not an array")?;
    let main = match worktrees
        .iter()
        .position(|w| w.get("path").and_then(Value::as_str) == Some(&root))
    {
        Some(at) => worktrees.remove(at),
        None => json!({ "path": root, "tab_order": [] }),
    };
    worktrees.insert(0, main);
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::store::{Schema, migrate};

    const SCHEMA: Schema = Schema {
        current: 2,
        ladder: LADDER,
    };

    #[test]
    fn m1_folder_projects_keep_everything() {
        let v1 = json!({
            "version": 1, "env": "native",
            "projects": [{ "id": "p_00000001", "name": "notes", "root": "/n", "kind": "folder", "order": 0,
                           "worktrees": [{ "path": "/n", "alias": "N", "tab_order": ["t_00000001"] }] }],
            "terminals": [{ "id": "t_00000001", "worktree": "/n" }]
        });
        let v2 = migrate(v1.clone(), 1, &SCHEMA).unwrap();
        let mut expected = v1;
        expected["version"] = json!(2);
        assert_eq!(v2, expected);
    }

    #[test]
    fn the_root_entry_is_created_or_moved_to_the_front() {
        let v1 = json!({
            "version": 1, "env": "native",
            "projects": [
                { "id": "p_1", "root": "/a", "worktrees": [{ "path": "/x" }, { "path": "/a", "alias": "A" }] },
                { "id": "p_2", "root": "/b" },
                { "id": "p_3", "root": "/c", "worktrees": [{ "path": "/d" }] }
            ]
        });
        let v2 = migrate(v1, 1, &SCHEMA).unwrap();
        assert_eq!(
            v2["projects"][0]["worktrees"],
            json!([{ "path": "/a", "alias": "A" }, { "path": "/x" }])
        );
        assert_eq!(
            v2["projects"][1]["worktrees"],
            json!([{ "path": "/b", "tab_order": [] }])
        );
        assert_eq!(
            v2["projects"][2]["worktrees"],
            json!([{ "path": "/c", "tab_order": [] }, { "path": "/d" }])
        );
    }

    #[test]
    fn a_document_without_projects_only_gains_the_version() {
        let v2 = migrate(json!({"version": 1, "env": "native"}), 1, &SCHEMA).unwrap();
        assert_eq!(v2, json!({"version": 2, "env": "native"}));
    }

    #[test]
    fn malformed_projects_fail_the_rung() {
        for bad in [
            json!({"version": 1, "projects": {}}),
            json!({"version": 1, "projects": [1]}),
            json!({"version": 1, "projects": [{"id": "p_1"}]}),
            json!({"version": 1, "projects": [{"root": 5}]}),
            json!({"version": 1, "projects": [{"root": "/a", "worktrees": {}}]}),
        ] {
            assert!(v1_to_v2(bad.clone()).is_err(), "{bad}");
        }
    }
}
