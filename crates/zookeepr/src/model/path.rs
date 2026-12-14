//! Pure path normalisation for `(env, root)` dedupe (D37, D53).
//!
//! POSIX environments (Linux, macOS, every WSL distro) keep paths case-sensitive and byte-exact apart from a
//! lexical clean-up. Windows paths are normalised to `C:\a\b` (uppercase drive, backslashes, no trailing
//! separator) and compare case-insensitively. Symlinks are not resolved here (that needs the filesystem).

use zookeepr_proto::model::EnvId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathStyle {
    Posix,
    Windows,
}

impl PathStyle {
    /// The syntax of `env` as seen by this build: only the native environment of a Windows build is Windows.
    pub fn of(env: &EnvId, windows_host: bool) -> Self {
        match env {
            EnvId::Native if windows_host => PathStyle::Windows,
            _ => PathStyle::Posix,
        }
    }
}

/// An absolute path in the environment's syntax, cleaned lexically (`.`, `..`, empty and trailing separators).
pub fn normalize(style: PathStyle, raw: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err("path is empty".to_owned());
    }
    if raw.contains('\0') {
        return Err("path contains a NUL byte".to_owned());
    }
    match style {
        PathStyle::Posix => posix(raw),
        PathStyle::Windows => windows(raw),
    }
}

fn clean<'a>(parts: impl Iterator<Item = &'a str>, floor: usize) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for part in parts {
        match part {
            "" | "." => {}
            ".." => {
                if out.len() > floor {
                    out.pop();
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn posix(raw: &str) -> Result<String, String> {
    if !raw.starts_with('/') {
        return Err(format!("{raw:?} is not an absolute path"));
    }
    let parts = clean(raw.split('/'), 0);
    let mut out = String::from("/");
    out.push_str(&parts.join("/"));
    Ok(out)
}

fn windows(raw: &str) -> Result<String, String> {
    let s = raw.replace('/', "\\");
    if let Some(verbatim) = s.strip_prefix("\\\\?\\") {
        // `\\?\C:\a` is the drive path `C:\a`; `\\?\UNC\srv\share` is `\\srv\share`.
        return match verbatim.get(..4).filter(|p| p.eq_ignore_ascii_case("UNC\\")) {
            Some(_) => unc(raw, &verbatim[4..]),
            None => drive(raw, verbatim),
        };
    }
    if let Some(rest) = s.strip_prefix("\\\\") {
        if rest.starts_with('.') {
            return Err(format!("{raw:?} is a device path"));
        }
        return unc(raw, rest);
    }
    drive(raw, &s)
}

fn unc(raw: &str, rest: &str) -> Result<String, String> {
    let parts = clean(rest.split('\\'), 2);
    if parts.len() < 2 {
        return Err(format!("{raw:?} has no UNC share"));
    }
    Ok(format!("\\\\{}", parts.join("\\")))
}

fn drive(raw: &str, s: &str) -> Result<String, String> {
    let bytes = s.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        let letter = char::from(bytes[0]).to_ascii_uppercase();
        let parts = clean(s[3..].split('\\'), 0);
        return Ok(format!("{letter}:\\{}", parts.join("\\")));
    }
    Err(format!("{raw:?} is not an absolute path"))
}

/// The comparison key of a normalised path.
pub fn dedupe_key(style: PathStyle, normalized: &str) -> String {
    match style {
        PathStyle::Posix => normalized.to_owned(),
        PathStyle::Windows => normalized.to_lowercase(),
    }
}

/// The default project name: the last component, or `root` / the drive letter / the share for a root.
pub fn base_name(style: PathStyle, normalized: &str) -> String {
    let sep = match style {
        PathStyle::Posix => '/',
        PathStyle::Windows => '\\',
    };
    if let Some(last) = normalized
        .rsplit(sep)
        .next()
        .filter(|s| !s.is_empty() && !s.ends_with(':'))
    {
        return last.to_owned();
    }
    match style {
        PathStyle::Posix => "root".to_owned(),
        PathStyle::Windows => normalized
            .chars()
            .next()
            .map_or_else(|| "root".to_owned(), |c| c.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PathStyle::{Posix, Windows};

    #[test]
    fn posix_cleans_lexically() {
        assert_eq!(normalize(Posix, "/a/b/").as_deref(), Ok("/a/b"));
        assert_eq!(normalize(Posix, "//a/./b//c").as_deref(), Ok("/a/b/c"));
        assert_eq!(normalize(Posix, "/a/b/../c").as_deref(), Ok("/a/c"));
        assert_eq!(normalize(Posix, "/../..").as_deref(), Ok("/"));
        assert_eq!(normalize(Posix, "/").as_deref(), Ok("/"));
        assert_eq!(normalize(Posix, "/Zoo Ä 東京/app").as_deref(), Ok("/Zoo Ä 東京/app"));
    }

    #[test]
    fn posix_rejects_relative_empty_nul_and_windows_syntax() {
        for bad in ["", "a/b", "./a", "C:\\a", "\\\\wsl$\\Ubuntu\\home", "/a\0b"] {
            assert!(normalize(Posix, bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn posix_is_case_sensitive() {
        assert_ne!(dedupe_key(Posix, "/a/App"), dedupe_key(Posix, "/a/app"));
    }

    #[test]
    fn windows_normalises_drive_and_separators() {
        assert_eq!(normalize(Windows, "C:\\src\\app").as_deref(), Ok("C:\\src\\app"));
        assert_eq!(normalize(Windows, "c:/SRC/App\\").as_deref(), Ok("C:\\SRC\\App"));
        assert_eq!(normalize(Windows, "d:\\a\\..\\b\\.").as_deref(), Ok("D:\\b"));
        assert_eq!(normalize(Windows, "C:\\").as_deref(), Ok("C:\\"));
        assert_eq!(normalize(Windows, "c:\\..").as_deref(), Ok("C:\\"));
    }

    #[test]
    fn windows_unc_keeps_server_and_share() {
        assert_eq!(
            normalize(Windows, "\\\\srv\\share\\a\\").as_deref(),
            Ok("\\\\srv\\share\\a")
        );
        assert_eq!(normalize(Windows, "//srv/share/..").as_deref(), Ok("\\\\srv\\share"));
        assert!(normalize(Windows, "\\\\srv").is_err());
        assert!(normalize(Windows, "\\\\.\\C:\\a").is_err());
        assert!(normalize(Windows, "\\\\.\\pipe").is_err());
    }

    #[test]
    fn windows_verbatim_forms_collapse_to_plain_paths() {
        assert_eq!(
            normalize(Windows, "\\\\?\\C:\\Users\\a\\").as_deref(),
            Ok("C:\\Users\\a")
        );
        assert_eq!(normalize(Windows, "//?/c:/x").as_deref(), Ok("C:\\x"));
        assert_eq!(
            normalize(Windows, "\\\\?\\UNC\\srv\\share\\a").as_deref(),
            Ok("\\\\srv\\share\\a")
        );
        assert_eq!(
            normalize(Windows, "\\\\?\\unc\\srv\\share").as_deref(),
            Ok("\\\\srv\\share")
        );
        for bad in ["\\\\?\\", "\\\\?\\UNC\\srv", "\\\\?\\a", "\\\\?\\C:", "\\\\?\\UNC"] {
            assert!(normalize(Windows, bad).is_err(), "{bad:?}");
        }
        let plain = normalize(Windows, "C:\\Users\\a").unwrap();
        let verbatim = normalize(Windows, "\\\\?\\C:\\USERS\\a").unwrap();
        assert_eq!(dedupe_key(Windows, &plain), dedupe_key(Windows, &verbatim));
    }

    #[test]
    fn posix_rejects_verbatim_and_drive_forms() {
        assert!(normalize(Posix, "\\\\?\\C:\\a").is_err());
        assert!(normalize(Posix, "C:/a").is_err());
    }

    #[test]
    fn windows_rejects_relative_and_posix() {
        for bad in ["", "src\\app", "C:app", "C:", "/a/b", "1:\\a", "C:\\a\0"] {
            assert!(normalize(Windows, bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn windows_key_ignores_case_and_separator_spelling() {
        let a = normalize(Windows, "C:\\src\\app").unwrap();
        let b = normalize(Windows, "c:/SRC/App\\").unwrap();
        assert_ne!(a, b);
        assert_eq!(dedupe_key(Windows, &a), dedupe_key(Windows, &b));
    }

    #[test]
    fn only_native_windows_hosts_use_windows_style() {
        assert_eq!(PathStyle::of(&EnvId::Native, true), Windows);
        assert_eq!(PathStyle::of(&EnvId::Native, false), Posix);
        assert_eq!(PathStyle::of(&EnvId::Wsl("U".into()), true), Posix);
        assert_eq!(PathStyle::of(&EnvId::Wsl("U".into()), false), Posix);
    }

    #[test]
    fn base_names() {
        assert_eq!(base_name(Posix, "/a/notes"), "notes");
        assert_eq!(base_name(Posix, "/"), "root");
        assert_eq!(base_name(Windows, "C:\\a\\notes"), "notes");
        assert_eq!(base_name(Windows, "C:\\"), "C");
        assert_eq!(base_name(Windows, "\\\\srv\\share"), "share");
    }
}
