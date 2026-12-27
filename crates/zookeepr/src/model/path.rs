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
            EnvId::Native | EnvId::Wsl(_) | EnvId::Ssh(_) => PathStyle::Posix,
        }
    }

    pub fn sep(self) -> char {
        match self {
            PathStyle::Posix => '/',
            PathStyle::Windows => '\\',
        }
    }

    /// Whether `c` separates components: `/` everywhere, `\` on Windows too.
    pub fn is_sep(self, c: char) -> bool {
        c == '/' || self == PathStyle::Windows && c == '\\'
    }
}

/// What follows the home folder in `raw`: everything for an empty input, `rest` for `~` and `~/rest` (`~\rest` on
/// Windows). `~user` names no home folder here.
fn home_part(style: PathStyle, raw: &str) -> Option<&str> {
    if raw.is_empty() {
        return Some(raw);
    }
    let rest = raw.strip_prefix('~')?;
    match rest.chars().next() {
        None => Some(rest),
        Some(c) if style.is_sep(c) => Some(&rest[1..]),
        Some(_) => None,
    }
}

/// `C:\…` or `C:/…`.
fn drive_path(raw: &str) -> bool {
    matches!(raw.as_bytes(), [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic())
}

/// What a person typed as a folder, as an absolute path in the environment's syntax: the way a shell or a file
/// dialog reads it. The result is not yet cleaned; [`normalize`] does that.
///
/// - Empty, `~` and `~/…` (`~\…` on Windows) start at `home`.
/// - An absolute path stays as typed: `/…` on POSIX; `C:\…`, `C:/…` and UNC on Windows.
/// - Anything else is relative and starts at `home`.
/// - The other syntax's absolute form is refused (`C:\x` in a Linux environment), as are the Windows forms that
///   have no folder to start from (`\x` without a drive, `C:x`, any name with a colon).
pub fn resolve(style: PathStyle, home: &str, raw: &str) -> Result<String, String> {
    let rest = match home_part(style, raw) {
        Some(rest) => rest,
        None => match style {
            PathStyle::Posix if raw.starts_with('/') => return Ok(raw.to_owned()),
            PathStyle::Posix if drive_path(raw) || raw.starts_with("\\\\") => {
                return Err(format!("{raw:?} is a Windows path; this environment takes Linux paths"));
            }
            PathStyle::Windows if drive_path(raw) || raw.starts_with("\\\\") || raw.starts_with("//") => {
                return Ok(raw.to_owned());
            }
            PathStyle::Windows if raw.starts_with('\\') || raw.starts_with('/') => {
                return Err(format!("{raw:?} has no drive; write it as C:{raw}"));
            }
            PathStyle::Windows if raw.contains(':') => {
                return Err(format!("{raw:?} is not a valid path; write a drive path as C:\\folder"));
            }
            _ => raw,
        },
    };
    if home.is_empty() {
        return Err("the home folder of this environment is unknown".to_owned());
    }
    if rest.is_empty() {
        return Ok(home.to_owned());
    }
    Ok(format!(
        "{}{}{rest}",
        home.trim_end_matches(|c| style.is_sep(c)),
        style.sep()
    ))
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

    const LINUX_HOME: &str = "/home/u";
    const WIN_HOME: &str = "C:\\Users\\u";

    fn linux(raw: &str) -> Result<String, String> {
        resolve(Posix, LINUX_HOME, raw)
    }

    fn win(raw: &str) -> Result<String, String> {
        resolve(Windows, WIN_HOME, raw)
    }

    #[test]
    fn posix_input_starts_at_home_unless_absolute() {
        for (raw, want) in [
            ("", "/home/u"),
            ("~", "/home/u"),
            ("~/", "/home/u"),
            ("~/src/app", "/home/u/src/app"),
            ("test", "/home/u/test"),
            ("src/app", "/home/u/src/app"),
            ("./a", "/home/u/./a"),
            ("../x", "/home/u/../x"),
            ("~user/x", "/home/u/~user/x"),
            ("~x", "/home/u/~x"),
            ("a\\b", "/home/u/a\\b"),
            ("C:", "/home/u/C:"),
            ("C:x\\y", "/home/u/C:x\\y"),
            ("1:\\a", "/home/u/1:\\a"),
            ("/", "/"),
            ("/srv/app", "/srv/app"),
            ("//srv/x", "//srv/x"),
        ] {
            assert_eq!(linux(raw).as_deref(), Ok(want), "{raw:?}");
        }
        assert_eq!(resolve(Posix, "/home/u/", "src").as_deref(), Ok("/home/u/src"));
        assert_eq!(resolve(Posix, "/home/u//", "~/src").as_deref(), Ok("/home/u/src"));
        assert_eq!(resolve(Posix, "/", "src").as_deref(), Ok("/src"));
        assert_eq!(resolve(Posix, "/", "~/src").as_deref(), Ok("/src"));
    }

    #[test]
    fn posix_refuses_windows_forms() {
        for bad in [
            "C:\\a",
            "c:/a",
            "Z:\\",
            "\\\\srv\\share",
            "\\\\wsl$\\Ubuntu\\home",
            "\\\\?\\C:\\a",
        ] {
            let err = linux(bad).expect_err(bad);
            assert!(err.contains("Windows path") && err.contains("Linux"), "{bad}: {err}");
        }
    }

    #[test]
    fn windows_input_starts_at_home_unless_absolute() {
        for (raw, want) in [
            ("", "C:\\Users\\u"),
            ("~", "C:\\Users\\u"),
            ("~\\", "C:\\Users\\u"),
            ("~/", "C:\\Users\\u"),
            ("~\\src", "C:\\Users\\u\\src"),
            ("~/src/app", "C:\\Users\\u\\src/app"),
            ("test", "C:\\Users\\u\\test"),
            ("src\\app", "C:\\Users\\u\\src\\app"),
            ("src/app", "C:\\Users\\u\\src/app"),
            ("~user", "C:\\Users\\u\\~user"),
            ("C:\\x", "C:\\x"),
            ("d:/x/y", "d:/x/y"),
            ("\\\\srv\\share\\x", "\\\\srv\\share\\x"),
            ("//srv/share", "//srv/share"),
            ("\\\\?\\C:\\x", "\\\\?\\C:\\x"),
        ] {
            assert_eq!(win(raw).as_deref(), Ok(want), "{raw:?}");
        }
        assert_eq!(resolve(Windows, "C:\\", "src").as_deref(), Ok("C:\\src"));
        assert_eq!(
            resolve(Windows, "C:\\Users\\u\\", "~/src").as_deref(),
            Ok("C:\\Users\\u\\src")
        );
    }

    #[test]
    fn windows_refuses_forms_without_a_folder_to_start_from() {
        for bad in [
            "\\src", "/src", "C:", "C:src", "C:src\\a", "1:\\a", "a:b\\c", "src\\a:b",
        ] {
            let err = win(bad).expect_err(bad);
            assert!(!err.contains("absolute"), "{bad}: {err}");
        }
        assert_eq!(
            win("\\src"),
            Err("\"\\\\src\" has no drive; write it as C:\\src".to_owned())
        );
        assert_eq!(win("/src"), Err("\"/src\" has no drive; write it as C:/src".to_owned()));
        assert_eq!(
            win("C:src"),
            Err("\"C:src\" is not a valid path; write a drive path as C:\\folder".to_owned())
        );
    }

    #[test]
    fn an_unknown_home_refuses_only_what_needs_it() {
        for raw in ["", "~", "~/x", "x", "x/y"] {
            let err = resolve(Posix, "", raw).expect_err(raw);
            assert!(err.contains("home folder"), "{raw}: {err}");
            assert!(resolve(Windows, "", raw).is_err(), "{raw}");
        }
        assert_eq!(resolve(Posix, "", "/srv").as_deref(), Ok("/srv"));
        assert_eq!(resolve(Windows, "", "C:\\x").as_deref(), Ok("C:\\x"));
    }

    #[test]
    fn resolved_input_normalises_to_the_folder_it_names() {
        let at = |style, home, raw| resolve(style, home, raw).and_then(|abs| normalize(style, &abs));
        assert_eq!(at(Posix, LINUX_HOME, "test").as_deref(), Ok("/home/u/test"));
        assert_eq!(at(Posix, LINUX_HOME, "~/").as_deref(), Ok("/home/u"));
        assert_eq!(at(Posix, LINUX_HOME, "../v/./x/").as_deref(), Ok("/home/v/x"));
        assert_eq!(
            at(Windows, WIN_HOME, "src/app").as_deref(),
            Ok("C:\\Users\\u\\src\\app")
        );
        assert_eq!(at(Windows, WIN_HOME, "~").as_deref(), Ok("C:\\Users\\u"));
        assert_eq!(at(Windows, WIN_HOME, "c:/x").as_deref(), Ok("C:\\x"));
    }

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
