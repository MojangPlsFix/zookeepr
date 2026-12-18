//! What opens a folder in the file manager (M2.U3 "Open in Explorer"): `explorer.exe` with the Windows path on
//! Windows (a WSL path through the `wslpath -w` mapping: `/mnt/c/x` is `C:\\x`, any other is the distro's share);
//! `xdg-open` on Linux. Pure; `open_path.rs` runs it. Outside `ui/` and `vm/`, which never name WSL paths (D37).

use crate::vm::remove::HostOs;

/// The program and argument that open `path` of environment `env` (`native`, `wsl:<distro>`) in the file manager;
/// `None` for an environment this host cannot show.
pub fn reveal(host: HostOs, env: &str, path: &str) -> Option<(&'static str, String)> {
    match (host, env.strip_prefix("wsl:")) {
        (HostOs::Windows, None) => Some(("explorer.exe", path.to_owned())),
        (HostOs::Windows, Some(distro)) => Some(("explorer.exe", wsl_windows_path(distro, path))),
        (HostOs::Linux, None) => Some(("xdg-open", path.to_owned())),
        (HostOs::Linux, Some(_)) => None,
    }
}

/// `wslpath -w` for `path` in `distro`: a `/mnt/<drive>` path is that drive's, any other the distro's share.
pub fn wsl_windows_path(distro: &str, path: &str) -> String {
    if let Some(rest) = path.strip_prefix("/mnt/") {
        let mut chars = rest.chars();
        if let Some(drive) = chars.next().filter(char::is_ascii_alphabetic) {
            let tail = chars.as_str();
            if tail.is_empty() || tail.starts_with('/') {
                let tail = tail.trim_start_matches('/').replace('/', "\\");
                return format!("{}:\\{tail}", drive.to_ascii_uppercase());
            }
        }
    }
    format!("\\\\wsl.localhost\\{distro}{}", path.replace('/', "\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_per_host_and_environment() {
        assert_eq!(HostOs::from_os("windows"), HostOs::Windows);
        assert_eq!(HostOs::from_os("linux"), HostOs::Linux);
        assert_eq!(
            reveal(HostOs::Windows, "native", r"C:\src\z"),
            Some(("explorer.exe", r"C:\src\z".into()))
        );
        assert_eq!(
            reveal(HostOs::Windows, "wsl:Ubuntu", "/home/n/src/z"),
            Some(("explorer.exe", r"\\wsl.localhost\Ubuntu\home\n\src\z".into()))
        );
        assert_eq!(
            reveal(HostOs::Linux, "native", "/home/n/z"),
            Some(("xdg-open", "/home/n/z".into()))
        );
        assert_eq!(reveal(HostOs::Linux, "wsl:Ubuntu", "/home/n/z"), None);
    }

    #[test]
    fn wslpath_mapping() {
        assert_eq!(wsl_windows_path("Arch", "/mnt/c/src/z"), r"C:\src\z");
        assert_eq!(wsl_windows_path("Arch", "/mnt/d"), r"D:\");
        assert_eq!(wsl_windows_path("Arch", "/mnt/d/"), r"D:\");
        // Not a drive: the distro's share.
        assert_eq!(
            wsl_windows_path("Arch", "/mnt/wsl/x"),
            r"\\wsl.localhost\Arch\mnt\wsl\x"
        );
        assert_eq!(wsl_windows_path("Arch", "/mnt/1/x"), r"\\wsl.localhost\Arch\mnt\1\x");
        assert_eq!(wsl_windows_path("Arch", "/home/n"), r"\\wsl.localhost\Arch\home\n");
    }
}
