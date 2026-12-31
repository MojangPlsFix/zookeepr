//! What the user reads about a project that is a folder and not a git repository (user, 2026-12-27): git is no prerequisite,
//! only worktrees need it.

use zookeepr_proto::model::{Project, ProjectKind, WaitsFor};

use crate::vm::notice::{Notice, NoticeKind};

/// Whether worktrees can be made in `project`.
pub fn has_worktrees(project: &Project) -> bool {
    project.kind == ProjectKind::Git
}

/// What git is on a machine where a repository was added as a folder; `None` when git is not what is missing.
fn git_there(project: &Project) -> Option<&'static str> {
    match project.waits_for? {
        WaitsFor::Git => Some("git is not installed there"),
        WaitsFor::NewerGit => Some("the git there is older than 2.31"),
        WaitsFor::Repository | WaitsFor::Unknown => None,
    }
}

/// The notice for a repository that was just added as a folder.
pub fn added(project: &Project) -> Option<Notice> {
    let why = git_there(project)?;
    let text = format!("{} was added as a folder: {why}. Worktrees need it.", project.name);
    Some(Notice::new(NoticeKind::Info, text))
}

/// Why `New worktree…` does nothing in the folder project `project`.
pub fn no_worktrees(project: &Project) -> Notice {
    let name = project.alias.as_deref().unwrap_or(&project.name);
    let text = match (git_there(project), project.waits_for) {
        (Some(why), _) => format!("No worktrees in {name} yet: {why}."),
        (None, Some(WaitsFor::Repository)) => {
            format!("{name} is a folder without a git repository. Run git init there to use worktrees.")
        }
        (None, _) => format!("{name} is a plain folder. To use worktrees, add its git repository as a project."),
    };
    Notice::new(NoticeKind::Info, text)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn project(kind: &str, waits_for: Option<&str>) -> Project {
        let mut p = json!({"id": "p_a", "name": "app", "root": "/a", "kind": kind, "order": 0});
        if let Some(waits_for) = waits_for {
            p["waits_for"] = json!(waits_for);
        }
        serde_json::from_value(p).expect("a project")
    }

    #[test]
    fn a_repository_without_git_says_what_is_missing() {
        for (waits_for, why) in [("git", "not installed"), ("newer_git", "older than 2.31")] {
            let p = project("folder", Some(waits_for));
            assert!(added(&p).expect("a notice").text.contains(why));
            assert!(no_worktrees(&p).text.contains(why));
        }
    }

    #[test]
    fn a_plain_folder_is_added_without_a_word() {
        for waits_for in [Some("repository"), Some("a newer build's"), None] {
            assert_eq!(added(&project("folder", waits_for)), None);
        }
        assert!(
            no_worktrees(&project("folder", Some("repository")))
                .text
                .contains("git init")
        );
        assert!(!no_worktrees(&project("folder", None)).text.contains("git init"));
    }

    #[test]
    fn only_a_git_project_has_worktrees() {
        assert!(has_worktrees(&project("git", None)));
        assert!(!has_worktrees(&project("folder", None)));
        assert!(!has_worktrees(&project("a newer build's", None)));
    }
}
