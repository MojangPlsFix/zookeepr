//! The warning for a git project on a Windows drive inside a WSL distro (M5.X3; research `projects-worktrees.md`:
//! "a `/mnt/<drive>/…` path added to a WSL environment is allowed with a warning").
//!
//! The project works: the distro's own git runs on it (AC-GIT-21). It is slow, though (every file access crosses
//! 9P), so the add shows a notice above the terminal (`copy.notice_drvfs`) that points at the Windows environment.
//! Folder projects are not warned about: no git runs over them.

use zookeepr_proto::model::{EnvId, Project, ProjectKind};

use crate::vm::remove::{Notice, NoticeKind};

/// Whether `root` is a drive of the host as a distro mounts it with the default automount root: `/mnt/<letter>`
/// or a path below it.
pub fn on_windows_drive(root: &str) -> bool {
    let Some(rest) = root.strip_prefix("/mnt/") else {
        return false;
    };
    let drive = rest.split('/').next().unwrap_or_default();
    drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic()
}

/// `copy.notice_drvfs` for `project`, just added to `env`: a git project on a Windows drive in a WSL distro.
pub fn warning(env: &EnvId, project: &Project) -> Option<Notice> {
    let wsl = match env {
        EnvId::Wsl(_) => true,
        EnvId::Native | EnvId::Ssh(_) => false,
    };
    (wsl && project.kind == ProjectKind::Git && on_windows_drive(&project.root.0)).then(|| {
        Notice::new(
            NoticeKind::Info,
            format!(
                "{} is on a Windows drive, which is slow in WSL. Prefer the Windows environment.",
                project.name
            ),
        )
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn project(root: &str, kind: &str) -> Project {
        serde_json::from_value(json!({
            "id": "p_a", "name": "app", "root": root, "kind": kind, "order": 0,
        }))
        .expect("a project")
    }

    fn wsl() -> EnvId {
        EnvId::Wsl("Ubuntu".into())
    }

    #[test]
    fn a_drive_is_one_letter_under_mnt() {
        for root in ["/mnt/c", "/mnt/c/", "/mnt/c/src/app", "/mnt/D/x", "/mnt/z/a b/東京"] {
            assert!(on_windows_drive(root), "{root}");
        }
        for root in [
            "/mnt",
            "/mnt/",
            "/mnt/wslg/x",
            "/mnt/cc/x",
            "/mnt/1/x",
            "/mnt/é/x",
            "/home/u/mnt/c/x",
            "/mntc/x",
            "mnt/c/x",
            "C:\\src\\app",
        ] {
            assert!(!on_windows_drive(root), "{root}");
        }
    }

    #[test]
    fn a_git_project_on_a_drive_in_a_distro_is_warned_about_by_name() {
        let notice = warning(&wsl(), &project("/mnt/c/src/app", "git")).expect("a notice");
        assert_eq!(notice.kind, NoticeKind::Info);
        assert_eq!(
            notice.text,
            "app is on a Windows drive, which is slow in WSL. Prefer the Windows environment."
        );
        assert_eq!(notice.reveal, None);
    }

    /// The notice is the spec's `copy.notice_drvfs` with the project's name.
    #[test]
    fn copy_matches_the_spec() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table =
            toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
        let template = spec["copy"]["notice_drvfs"].as_str().expect("copy.notice_drvfs");
        let notice = warning(&wsl(), &project("/mnt/c/x", "git")).expect("a notice");
        assert_eq!(notice.text, template.replace("{name}", "app"));
    }

    #[test]
    fn nothing_else_is_warned_about() {
        assert_eq!(warning(&wsl(), &project("/home/u/app", "git")), None, "ext4");
        assert_eq!(warning(&wsl(), &project("/mnt/c/Users/u", "folder")), None, "a folder");
        assert_eq!(
            warning(&EnvId::Native, &project("/mnt/c/src/app", "git")),
            None,
            "a native root is never a /mnt path"
        );
    }
}
