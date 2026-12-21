//! What opens a folder in the file manager (M2.U3 "Open in Explorer"): `explorer.exe` with the Windows path on
//! Windows (a WSL path through [`crate::wsl::linux_to_windows`] over the distro's automount root); `xdg-open` on
//! Linux. Pure; `open_path.rs` runs it. Outside `ui/` and `vm/`, which never name WSL paths (D37).

use crate::vm::remove::HostOs;
use crate::vm::wsl_id;
use crate::wsl;

/// The program and argument that open `path` of environment `env` (`native`, `wsl:<distro>`) in the file manager.
/// `automount_root` is the one the distro's core reported (default `/mnt/`). An error for an environment this host
/// cannot show and for a path [`wsl::linux_to_windows`] refuses.
pub fn reveal(
    host: HostOs,
    env: &str,
    path: &str,
    automount_root: Option<&str>,
) -> Result<(&'static str, String), String> {
    match (host, env.strip_prefix(wsl_id::PREFIX)) {
        (HostOs::Windows, None) => Ok(("explorer.exe", path.to_owned())),
        (HostOs::Windows, Some(distro)) => {
            let root = automount_root.unwrap_or(wsl_id::DEFAULT_AUTOMOUNT_ROOT);
            wsl::linux_to_windows(path, distro, root)
                .map(|windows| ("explorer.exe", windows))
                .map_err(|e| format!("cannot open {path} of {env}: {e}"))
        }
        (HostOs::Linux, None) => Ok(("xdg-open", path.to_owned())),
        (HostOs::Linux, Some(_)) => Err(format!("cannot open {path} of {env} here")),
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
            Ok(("explorer.exe", r"C:\src\z".into()))
        );
        // Native paths are passed as they are, whatever they hold.
        assert_eq!(
            reveal(HostOs::Windows, "native", r"C:\src\a..\..", Some("/win/")),
            Ok(("explorer.exe", r"C:\src\a..\..".into()))
        );
        assert_eq!(
            reveal(HostOs::Linux, "native", "/home/n/../z.", None),
            Ok(("xdg-open", "/home/n/../z.".into()))
        );
        assert_eq!(
            reveal(HostOs::Linux, "wsl:Ubuntu", "/home/n/z", None),
            Err("cannot open /home/n/z of wsl:Ubuntu here".into())
        );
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
                Ok(("explorer.exe", windows.into())),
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
