//! What opens a folder in the file manager (M2.U3 "Open in Explorer"): `explorer.exe` with the Windows path on
//! Windows (a WSL path through [`crate::wsl::linux_to_windows`] over the distro's automount root); `xdg-open` on
//! Linux; nothing for a server's paths, which name nothing here. Pure; `ui/file_manager.rs` has it run. Outside `ui/` and `vm/`, which never name WSL paths (D37).

use zookeepr_proto::model::EnvId;

use crate::editor_plan::Start;
use crate::vm::remove::HostOs;
use crate::vm::wsl_id;
use crate::wsl;

pub const EXPLORER: &str = "explorer.exe";

/// Whether opening a folder of environment `env` is offered at all: not for a server, nor for an id this build does not
/// know.
pub fn offered(env: &str) -> bool {
    matches!(env.parse(), Ok(EnvId::Native | EnvId::Wsl(_)))
}

/// What opens `path` of environment `env` in the file manager.
/// `automount_root` is the one the distro's core reported (default `/mnt/`). An error for an environment this host
/// cannot show and for a path [`wsl::linux_to_windows`] refuses.
pub fn reveal(host: HostOs, env: &str, path: &str, automount_root: Option<&str>) -> Result<Start, String> {
    let id = env.parse().map_err(|e| format!("cannot open {path} of {env}: {e}"))?;
    match (host, id) {
        (HostOs::Windows, EnvId::Native) => Ok(Start::new(EXPLORER, path)),
        (HostOs::Windows, EnvId::Wsl(distro)) => {
            let root = automount_root.unwrap_or(wsl_id::DEFAULT_AUTOMOUNT_ROOT);
            wsl::linux_to_windows(path, &distro, root)
                .map(|windows| Start::new(EXPLORER, windows))
                .map_err(|e| format!("cannot open {path} of {env}: {e}"))
        }
        (HostOs::Linux, EnvId::Native) => Ok(Start::new("xdg-open", path)),
        (HostOs::Linux, EnvId::Wsl(_)) | (_, EnvId::Ssh(_)) => Err(format!("cannot open {path} of {env} here")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_per_host_and_environment() {
        assert_eq!(HostOs::from_os("windows"), HostOs::Windows);
        assert_eq!(HostOs::from_os("linux"), HostOs::Linux);
        assert_eq!(
            reveal(HostOs::Windows, "native", r"C:\src\z", None),
            Ok(Start::new("explorer.exe", r"C:\src\z"))
        );
        // Native paths are passed as they are, whatever they hold.
        assert_eq!(
            reveal(HostOs::Windows, "native", r"C:\src\a..\..", Some("/win/")),
            Ok(Start::new("explorer.exe", r"C:\src\a..\.."))
        );
        assert_eq!(
            reveal(HostOs::Linux, "native", "/home/n/../z.", None),
            Ok(Start::new("xdg-open", "/home/n/../z."))
        );
        assert_eq!(
            reveal(HostOs::Linux, "wsl:Ubuntu", "/home/n/z", None),
            Err("cannot open /home/n/z of wsl:Ubuntu here".into())
        );
    }

    /// A server's path is never opened here, whatever it spells: `explorer.exe` starts a program and signs in to a share.
    /// Nor is the path of an id this build does not know.
    #[test]
    fn a_servers_path_is_never_opened_here() {
        for path in [
            r"C:\Windows\System32\calc.exe",
            r"\\host\share\x",
            "/etc/passwd",
            "https://example.com",
        ] {
            for host in [HostOs::Windows, HostOs::Linux] {
                for env in ["ssh:build", "ssh:", "ssh:../x", "", "docker:x", "wsl"] {
                    assert!(!offered(env), "{env}");
                    assert!(
                        reveal(host, env, path, Some("/mnt/")).is_err(),
                        "{host:?} {env:?} {path}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_folders_of_this_computer_and_its_distros_are_offered() {
        assert!(offered("native") && offered("wsl:Arch"));
    }

    #[test]
    fn a_distro_path_maps_over_its_automount_root() {
        for (root, path, windows) in [
            (None, "/mnt/c/src/z", r"C:\src\z"),
            (None, "/mnt/d", "D:\\"),
            (None, "/mnt/wsl/x", r"\\wsl.localhost\Arch\mnt\wsl\x"),
            (None, "/home/n", r"\\wsl.localhost\Arch\home\n"),
            (Some("/mnt/"), "/mnt/c/x", r"C:\x"),
            (Some("/win/"), "/win/c/x", r"C:\x"),
            (Some("/win/"), "/mnt/c/x", r"\\wsl.localhost\Arch\mnt\c\x"),
        ] {
            assert_eq!(
                reveal(HostOs::Windows, "wsl:Arch", path, root),
                Ok(Start::new("explorer.exe", windows)),
                "{path} under {root:?}"
            );
        }
    }

    #[test]
    fn a_refused_conversion_is_an_error() {
        for (env, root, path) in [
            ("wsl:Arch", None, "/home/n/../z"),
            ("wsl:Arch", None, "/home/n/z."),
            ("wsl:Arch", Some("/win/"), "/win/c/a /b"),
            ("wsl:Arch", Some("win"), "/home/n"),
            ("wsl:Arch", None, r"\\wsl$\Other\x"),
            ("wsl:", None, "/home/n"),
        ] {
            let error = reveal(HostOs::Windows, env, path, root).expect_err(path);
            assert!(error.starts_with(&format!("cannot open {path} of {env}: ")), "{error}");
        }
    }
}
