//! A dropped or copied file's path as the terminal's machine reads it (`vm::paste` quotes it): a WSL distro gets the
//! Linux path of a drive path or of its own UNC path, over the distro's real automount root (Windows Terminal's and
//! Orca's rule, [`crate::wsl::windows_to_linux`]); anything else stays. Here rather than in `vm/` because only the
//! connection side may name WSL paths (D37 audit, `tests/fast_env_audit.rs`); pure string work, nothing is touched.

use crate::vm::paste::{PasteTarget, Refusal};
use crate::wsl::{self, PathError};

/// `path` for the terminal of `target`; another distro's path, a network share and a control character are refused.
pub fn paste_path(path: &str, target: &PasteTarget) -> Result<String, Refusal> {
    if path.chars().any(char::is_control) {
        return Err(Refusal::Control);
    }
    let Some(t) = &target.wsl else {
        return Ok(path.to_owned());
    };
    wsl::windows_to_linux(path, &t.distro, &t.automount_root).map_err(|err| match err {
        PathError::ForeignDistro(distro) => Refusal::OtherDistro {
            distro,
            target: t.distro.clone(),
        },
        _ => Refusal::Unreachable {
            path: path.to_owned(),
            target: t.distro.clone(),
        },
    })
}

/// [`paste_path`] of every path, then `vm::paste::paths_text`: the paste of dropped or copied files.
pub fn paths_paste(paths: &[String], target: &PasteTarget) -> Result<String, Refusal> {
    let paths = paths
        .iter()
        .map(|p| paste_path(p, target))
        .collect::<Result<Vec<_>, _>>()?;
    crate::vm::paste::paths_text(&paths, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conn::env_file_path;

    fn wsl_target() -> PasteTarget {
        PasteTarget::new("wsl:Ubuntu", "/bin/bash", true, Some("/mnt/"), None, true)
    }

    fn native(shell: &str) -> PasteTarget {
        PasteTarget::new("native", shell, true, None, None, true)
    }

    #[test]
    fn windows_paths_are_translated_into_the_distro() {
        let t = wsl_target();
        assert_eq!(paste_path(r"\\wsl.localhost\Ubuntu\home\x", &t), Ok("/home/x".into()));
        assert_eq!(paste_path(r"\\wsl$\ubuntu\home\x", &t), Ok("/home/x".into()));
        assert_eq!(
            paste_path(r"C:\Users\me\a b.png", &t),
            Ok("/mnt/c/Users/me/a b.png".into())
        );
        assert_eq!(paste_path("/already/linux", &t), Ok("/already/linux".into()));
        assert_eq!(
            paste_path(r"\\wsl$\Other\x", &t),
            Err(Refusal::OtherDistro {
                distro: "Other".into(),
                target: "Ubuntu".into()
            })
        );
        assert_eq!(
            paste_path(r"\\server\share\x", &t),
            Err(Refusal::Unreachable {
                path: r"\\server\share\x".into(),
                target: "Ubuntu".into()
            })
        );
        let rooted = PasteTarget::new("wsl:Ubuntu", "/bin/sh", true, Some("/"), None, true);
        assert_eq!(paste_path(r"D:\x", &rooted), Ok("/d/x".into()));
        // The native environment keeps the path; a control character is refused everywhere.
        assert_eq!(paste_path(r"C:\x", &native("pwsh.exe")), Ok(r"C:\x".into()));
        assert_eq!(paste_path("/tmp/a\nb", &native("pwsh.exe")), Err(Refusal::Control));
        assert_eq!(paste_path("C:\\a\x1bb", &t), Err(Refusal::Control));
    }

    /// The paste and the image chooser over the same paths, under the default and a custom automount root: paste
    /// refuses what the chooser leaves unchanged.
    #[test]
    fn paste_and_chooser_map_paths_over_the_automount_root() {
        for (root, path, pasted, chosen) in [
            ("/mnt/", r"C:\a\b.png", Some("/mnt/c/a/b.png"), "/mnt/c/a/b.png"),
            ("/win/", r"C:\a\b.png", Some("/win/c/a/b.png"), "/win/c/a/b.png"),
            ("/win", r"D:\", Some("/win/d"), "/win/d"),
            ("/win/", r"\\wsl$\ubuntu\home\x.png", Some("/home/x.png"), "/home/x.png"),
            ("/win/", r"\\wsl.localhost\Other\x", None, r"\\wsl.localhost\Other\x"),
            ("/win/", r"\\server\share\x", None, r"\\server\share\x"),
            ("/win/", "/home/n/../x.", Some("/home/n/../x."), "/home/n/../x."),
            ("/win/", r"C:\a\..\b. ", Some("/win/c/a/../b. "), "/win/c/a/../b. "),
            ("win", r"C:\x", None, r"C:\x"),
        ] {
            let target = PasteTarget::new("wsl:Ubuntu", "/bin/sh", true, Some(root), None, true);
            assert_eq!(paste_path(path, &target).ok().as_deref(), pasted, "{path} under {root}");
            assert_eq!(
                env_file_path(path, "wsl:Ubuntu", Some(root)),
                chosen,
                "{path} under {root}"
            );
        }
        assert_eq!(env_file_path(r"C:\x.png", "wsl:Ubuntu", None), "/mnt/c/x.png");
        for env in ["native", "wsl:"] {
            assert_eq!(env_file_path(r"C:\x.png", env, Some("/win/")), r"C:\x.png", "{env}");
        }
    }

    #[test]
    fn dropped_files_paste_translated_and_quoted() {
        let t = wsl_target();
        let paths = [r"C:\Users\me\a b.png".to_owned(), r"C:\Users\me\it's.txt".to_owned()];
        assert_eq!(
            paths_paste(&paths, &t),
            Ok(r"'/mnt/c/Users/me/a b.png' '/mnt/c/Users/me/it'\''s.txt' ".into())
        );
        let ps = native("powershell.exe");
        let win = [r"C:\x\a b.txt".to_owned(), r"C:\x\b.png".to_owned()];
        assert_eq!(paths_paste(&win, &ps), Ok(r"'C:\x\a b.txt' C:\x\b.png ".into()));
        // One refused path refuses the whole drop.
        let mixed = [r"C:\ok.txt".to_owned(), r"\\wsl$\Other\x".to_owned()];
        assert!(matches!(paths_paste(&mixed, &t), Err(Refusal::OtherDistro { .. })));
        assert_eq!(paths_paste(&[], &t), Ok(String::new()));
    }
}
