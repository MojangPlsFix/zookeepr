//! `fs.complete {prefix}` → `[path]` (PLAN §Wire methods; the palette's add-project prompt, M2.U2, AC-STATE-24).
//!
//! Deciding code only: [`plan`] splits a typed prefix into the directory to list and the partial name (`~`, a
//! relative path and an empty prefix start at the environment's home folder, as in a shell) and refuses every UNC
//! form (`\\server\share`, `\\wsl$\…`, `\\?\…`: D32, D37, completion never touches a network share or boots a
//! distro through `\\wsl$`); [`select`] filters that directory's entries. The IO shell (`ipc::conn`) reads the
//! directory between the two.
//!
//! Paths keep the user's spelling: the completions are the prefix's directory part followed by each matching
//! subdirectory name, so `c:/src/zo` completes to `c:/src/zookeepr`. Only directories are offered (a project is a
//! folder); hidden ones only when the partial name starts with a dot. Matching is case-sensitive on POSIX and
//! case-insensitive on Windows.

use serde::{Deserialize, Serialize};
use zookeepr_proto::error::ErrorBody;

use crate::model::{PathStyle, resolve};

/// The wire method.
pub const FS_COMPLETE: &str = "fs.complete";

/// Most completions one answer carries.
pub const MAX_RESULTS: usize = 50;

/// Most directory entries one request reads, so a huge directory cannot stall the connection.
pub const MAX_SCAN: usize = 4096;

/// `fs.complete` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsComplete {
    pub prefix: String,
}

/// What to read for a prefix: the directory and the partial name its entries must start with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    /// The directory to read, as the OS takes it: absolute (`C:\` for a bare `C:`, home for a relative prefix).
    pub dir: String,
    /// The text every completion starts with: the prefix up to its last separator, as typed (`C:\` for a bare
    /// `C:`, `~/` for a bare `~`, empty for a bare name).
    pub head: String,
    /// The typed part of the last component.
    pub partial: String,
}

/// One directory entry as the IO shell read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// A directory, or a link to one.
    pub dir: bool,
}

fn is_sep(windows: bool, c: char) -> bool {
    c == '/' || windows && c == '\\'
}

/// Whether `path` starts with two separators, which on Windows is a UNC (or verbatim, or device) path.
fn is_unc(windows: bool, path: &str) -> bool {
    let mut chars = path.chars();
    windows && chars.next().is_some_and(|c| is_sep(true, c)) && chars.next().is_some_and(|c| is_sep(true, c))
}

/// The refusal of a UNC prefix; a WSL share names the environment that owns its files (R6, AC-GIT-20).
fn unc(windows: bool, prefix: &str) -> ErrorBody {
    let err = ErrorBody::bad_request(format!(
        "{prefix} is a UNC path; paths are completed on local drives only"
    ));
    let mut parts = prefix.split(|c| is_sep(windows, c)).filter(|p| !p.is_empty());
    match (parts.next(), parts.next()) {
        (Some(host), Some(distro))
            if host.eq_ignore_ascii_case("wsl$") || host.eq_ignore_ascii_case("wsl.localhost") =>
        {
            err.with_hint(format!("add it in environment wsl:{distro}"))
        }
        _ => err,
    }
}

/// Splits `prefix` for listing, the way a shell completes a word: the part up to the last separator names the
/// directory, the rest is the partial name. `~` and `~/…` start at `home`, as does a relative or empty prefix;
/// an absolute POSIX path, or on Windows a drive path (`C:\src\a`, `c:/src/a`, or a bare `C:`), is listed as typed.
/// UNC prefixes and the other syntax's absolute paths are refused with `bad_request`.
pub fn plan(windows: bool, home: &str, prefix: &str) -> Result<Listing, ErrorBody> {
    let style = if windows { PathStyle::Windows } else { PathStyle::Posix };
    let mut chars = prefix.chars();
    let (first, second) = (chars.next(), chars.next());
    if is_unc(windows, prefix) {
        return Err(unc(windows, prefix));
    }
    // A bare drive names its root, `C:\`; the typed `~` completes to `~/`.
    let bare = if windows && prefix.len() == 2 && first.is_some_and(|c| c.is_ascii_alphabetic()) && second == Some(':')
    {
        Some(format!("{prefix}\\"))
    } else if prefix == "~" {
        Some(format!("~{}", style.sep()))
    } else {
        None
    };
    let (head, partial) = match bare {
        Some(head) => (head, ""),
        None => {
            let at = prefix.rfind(|c| is_sep(windows, c)).map_or(0, |at| at + 1);
            (prefix[..at].to_owned(), &prefix[at..])
        }
    };
    let dir = resolve(style, home, &head).map_err(ErrorBody::bad_request)?;
    // `~`, a relative or an empty prefix start at `home`, which may itself be a share.
    if is_unc(windows, &dir) {
        return Err(unc(windows, &dir));
    }
    Ok(Listing {
        dir,
        head,
        partial: partial.to_owned(),
    })
}

/// Whether `name` starts with `partial`: exactly on POSIX, ignoring case on Windows.
fn starts_with(windows: bool, name: &str, partial: &str) -> bool {
    if !windows {
        return name.starts_with(partial);
    }
    let mut name = name.chars().flat_map(char::to_lowercase);
    partial
        .chars()
        .flat_map(char::to_lowercase)
        .all(|p| name.next() == Some(p))
}

/// The completions of `listing` among `entries`: matching directories (hidden ones only for a dotted partial),
/// sorted by name ignoring case, at most [`MAX_RESULTS`].
pub fn select(windows: bool, listing: &Listing, entries: Vec<Entry>) -> Vec<String> {
    let dotted = listing.partial.starts_with('.');
    let mut names: Vec<String> = entries
        .into_iter()
        .filter(|e| e.dir && (dotted || !e.name.starts_with('.')))
        .filter(|e| starts_with(windows, &e.name, &listing.partial))
        .map(|e| e.name)
        .collect();
    names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    names
        .into_iter()
        .take(MAX_RESULTS)
        .map(|name| format!("{}{name}", listing.head))
        .collect()
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::error::ErrorCode;

    use super::*;

    fn listing(dir: &str, partial: &str) -> Listing {
        Listing {
            dir: dir.into(),
            head: dir.into(),
            partial: partial.into(),
        }
    }

    fn entries(list: &[(&str, bool)]) -> Vec<Entry> {
        list.iter()
            .map(|&(name, dir)| Entry { name: name.into(), dir })
            .collect()
    }

    const HOME: &str = "/home/u";
    const WIN_HOME: &str = "C:\\Users\\u";

    /// A listing of `dir` for the text `head` and `partial`, when they differ from `dir`.
    fn at(dir: &str, head: &str, partial: &str) -> Listing {
        Listing {
            dir: dir.into(),
            head: head.into(),
            partial: partial.into(),
        }
    }

    fn posix(prefix: &str) -> Result<Listing, ErrorBody> {
        plan(false, HOME, prefix)
    }

    fn windows(prefix: &str) -> Result<Listing, ErrorBody> {
        plan(true, WIN_HOME, prefix)
    }

    #[test]
    fn posix_prefixes_split_at_the_last_slash() {
        assert_eq!(posix("/home/u/sr"), Ok(listing("/home/u/", "sr")));
        assert_eq!(posix("/home/u/"), Ok(listing("/home/u/", "")));
        assert_eq!(posix("/"), Ok(listing("/", "")));
        // `//` is no UNC prefix on POSIX: an ordinary absolute path.
        assert_eq!(posix("//srv/x"), Ok(listing("//srv/", "x")));
        // A backslash is an ordinary name character on POSIX.
        assert_eq!(posix("/a\\b"), Ok(listing("/", "a\\b")));
        // An absolute prefix lists as typed, whatever the home.
        assert_eq!(plan(false, "", "/src/zo"), Ok(listing("/src/", "zo")));
    }

    #[test]
    fn posix_relative_prefixes_start_at_home() {
        // Nothing typed, or a bare name: home's folders, completions spelled as typed.
        assert_eq!(posix(""), Ok(at(HOME, "", "")));
        assert_eq!(posix("te"), Ok(at(HOME, "", "te")));
        assert_eq!(posix("src/ap"), Ok(at("/home/u/src/", "src/", "ap")));
        assert_eq!(posix("src/"), Ok(at("/home/u/src/", "src/", "")));
        assert_eq!(posix("./a"), Ok(at("/home/u/./", "./", "a")));
        assert_eq!(posix("../x"), Ok(at("/home/u/../", "../", "x")));
        // `~` completes to `~/`; `~user` is a name.
        assert_eq!(posix("~"), Ok(at(HOME, "~/", "")));
        assert_eq!(posix("~/"), Ok(at(HOME, "~/", "")));
        assert_eq!(posix("~/sr"), Ok(at(HOME, "~/", "sr")));
        assert_eq!(posix("~/a/b"), Ok(at("/home/u/a/", "~/a/", "b")));
        assert_eq!(posix("~u"), Ok(at(HOME, "", "~u")));
        assert_eq!(plan(false, "/home/u/", "x/y"), Ok(at("/home/u/x/", "x/", "y")));
    }

    #[test]
    fn posix_refuses_windows_paths_and_an_unknown_home() {
        for bad in ["C:/src/x", "C:/", "c:\\x/y"] {
            let err = posix(bad).expect_err(bad);
            assert_eq!(err.code, ErrorCode::BadRequest, "{bad}");
            assert!(err.message.contains("Windows path"), "{bad}: {}", err.message);
        }
        for relative in ["", "x", "~", "~/x", "x/y"] {
            let err = plan(false, "", relative).expect_err(relative);
            assert!(err.message.contains("home folder"), "{relative}: {}", err.message);
        }
    }

    #[test]
    fn windows_drive_prefixes_keep_their_spelling() {
        assert_eq!(windows("C:\\src\\zo"), Ok(listing("C:\\src\\", "zo")));
        assert_eq!(windows("c:/src/zo"), Ok(listing("c:/src/", "zo")));
        assert_eq!(windows("D:\\"), Ok(listing("D:\\", "")));
        assert_eq!(windows("C:"), Ok(listing("C:\\", "")));
        assert_eq!(windows("z:"), Ok(listing("z:\\", "")));
    }

    #[test]
    fn windows_relative_prefixes_start_at_home() {
        assert_eq!(windows(""), Ok(at(WIN_HOME, "", "")));
        assert_eq!(windows("C"), Ok(at(WIN_HOME, "", "C")));
        assert_eq!(windows("te"), Ok(at(WIN_HOME, "", "te")));
        assert_eq!(windows("src\\ap"), Ok(at("C:\\Users\\u\\src\\", "src\\", "ap")));
        assert_eq!(windows("src/ap"), Ok(at("C:\\Users\\u\\src/", "src/", "ap")));
        assert_eq!(windows("~"), Ok(at(WIN_HOME, "~\\", "")));
        assert_eq!(windows("~\\sr"), Ok(at(WIN_HOME, "~\\", "sr")));
        assert_eq!(windows("~/sr"), Ok(at(WIN_HOME, "~/", "sr")));
        assert_eq!(windows("~/a\\b"), Ok(at("C:\\Users\\u\\a\\", "~/a\\", "b")));
    }

    #[test]
    fn windows_refuses_forms_without_a_folder_to_start_from() {
        for bad in ["\\src", "/src", "C:src\\a", "c:x/y", "1:\\a", "é:\\a", "a:b\\c"] {
            let err = windows(bad).expect_err(bad);
            assert_eq!((err.code, err.hint), (ErrorCode::BadRequest, None), "{bad}");
            assert!(!err.message.contains("absolute"), "{bad}: {}", err.message);
        }
        // No separator yet: `C:src` is the start of a name for now.
        assert_eq!(windows("C:src"), Ok(at(WIN_HOME, "", "C:src")));
        let err = plan(true, "", "x").expect_err("home");
        assert!(err.message.contains("home folder"), "{}", err.message);
    }

    #[test]
    fn windows_refuses_a_listing_directory_on_a_share() {
        const SHARE: &str = "\\\\srv\\share\\u";
        for prefix in ["", "~", "~/", "~\\x\\y", "sub/", "x"] {
            let err = plan(true, SHARE, prefix).expect_err(prefix);
            assert_eq!(err.code, ErrorCode::BadRequest, "{prefix:?}");
            assert!(err.message.contains("UNC"), "{prefix:?}: {}", err.message);
        }
        let wsl = plan(true, "\\\\wsl$\\Ubuntu\\home\\u", "").expect_err("wsl home");
        assert_eq!(wsl.hint.as_deref(), Some("add it in environment wsl:Ubuntu"));
        // A drive path typed on top of a share home is still local.
        assert_eq!(plan(true, SHARE, "C:\\x\\y"), Ok(listing("C:\\x\\", "y")));
        // POSIX has no UNC.
        assert!(plan(false, "//srv/share", "").is_ok());
    }

    #[test]
    fn windows_refuses_every_unc_form() {
        for (prefix, hint) in [
            ("\\\\wsl$\\Ubuntu\\home", Some("add it in environment wsl:Ubuntu")),
            ("\\\\wsl.localhost\\Arch\\", Some("add it in environment wsl:Arch")),
            (
                "//WSL.LOCALHOST/Ubuntu-22.04/srv",
                Some("add it in environment wsl:Ubuntu-22.04"),
            ),
            ("\\\\wsl$", None),
            ("\\\\fileserver\\share\\app", None),
            ("\\\\?\\C:\\src", None),
            ("\\\\?\\UNC\\srv\\share", None),
            ("\\/x", None),
        ] {
            let err = windows(prefix).expect_err(prefix);
            assert_eq!(err.code, ErrorCode::BadRequest, "{prefix}");
            assert!(err.message.contains("UNC"), "{prefix}: {}", err.message);
            assert_eq!(err.hint.as_deref(), hint, "{prefix}");
        }
    }

    #[test]
    fn select_keeps_matching_directories_sorted() {
        let found = entries(&[
            ("zookeepr", true),
            ("Zed", true),
            ("zoo.txt", false),
            ("zebra", true),
            ("other", true),
            (".zcache", true),
        ]);
        assert_eq!(
            select(false, &listing("/src/", "z"), found.clone()),
            ["/src/zebra", "/src/zookeepr"],
            "POSIX: case-sensitive, files and hidden folders dropped"
        );
        assert_eq!(
            select(true, &listing("C:\\src\\", "z"), found.clone()),
            ["C:\\src\\zebra", "C:\\src\\Zed", "C:\\src\\zookeepr"],
            "Windows: case-insensitive"
        );
        assert_eq!(select(false, &listing("/src/", ".z"), found.clone()), ["/src/.zcache"]);
        assert_eq!(
            select(false, &listing("/src/", ""), found),
            ["/src/other", "/src/zebra", "/src/Zed", "/src/zookeepr"]
        );
        // Names equal but for case keep a stable order.
        assert_eq!(
            select(false, &listing("/", ""), entries(&[("b", true), ("B", true)])),
            ["/B", "/b"]
        );
    }

    #[test]
    fn select_caps_the_answer() {
        let many: Vec<Entry> = (0..MAX_RESULTS + 5)
            .map(|i| Entry {
                name: format!("d{i:03}"),
                dir: true,
            })
            .collect();
        let found = select(false, &listing("/", "d"), many);
        assert_eq!(found.len(), MAX_RESULTS);
        assert_eq!(found.first().map(String::as_str), Some("/d000"));
    }

    #[test]
    fn windows_matching_folds_case_both_ways() {
        assert!(starts_with(true, "Zookeepr", "zOO"));
        assert!(!starts_with(true, "Zoo", "zook"));
        assert!(starts_with(true, "x", ""));
        assert!(!starts_with(false, "Zoo", "zoo"));
        assert!(starts_with(false, "zoo", "zo"));
    }
}
