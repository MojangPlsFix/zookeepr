//! The paths `files.*` and `changes.*` take: relative to a worktree's root, `/` between their parts, never out of it.
//! Pure.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use zookeepr_proto::error::ErrorBody;

/// Names Windows opens as devices, wherever they stand and whatever follows their first dot.
const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "conin$", "conout$"];

fn is_device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim_end_matches(' ');
    let numbered = |prefix: &str| {
        stem.split_at_checked(3).is_some_and(|(head, number)| {
            head.eq_ignore_ascii_case(prefix)
                && matches!(
                    number,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
        })
    };
    DEVICES.iter().any(|device| stem.eq_ignore_ascii_case(device)) || numbered("com") || numbered("lpt")
}

/// `path` if it names something below the root; `windows` is whether the core runs on it, where `\` and `:` lead
/// elsewhere (separators, drives, streams), trailing dots and spaces are dropped from names, and some names are devices.
///
/// # Errors
/// `bad_request` for an empty, absolute or drive path, one with `..`, `.`, empty parts or a NUL, and on Windows also
/// for those forms.
pub fn below(windows: bool, path: &str) -> Result<&str, ErrorBody> {
    let refused = |why: &str| {
        Err(ErrorBody::bad_request(format!(
            "not a path inside the worktree ({why}): {path:?}"
        )))
    };
    if path.is_empty() {
        return refused("empty");
    }
    if path.contains('\0') {
        return refused("a NUL");
    }
    if windows && path.contains(['\\', ':']) {
        return refused("`/` separates its parts, and there is no drive");
    }
    for part in path.split('/') {
        match part {
            "" => return refused("it is relative, with no empty part"),
            "." | ".." => return refused("no `.` or `..`"),
            _ => {}
        }
        if windows && (part.ends_with(['.', ' ']) || is_device(part)) {
            return refused("a name Windows reads as another");
        }
    }
    Ok(path)
}

/// Whether a link's target is a network share or a device, which following it would have Windows sign in to or open.
#[must_use]
pub fn is_share(target: &str) -> bool {
    // Windows takes either slash for the other.
    let target = target.replace('/', r"\");
    let Some(rest) = target.strip_prefix(r"\\").or_else(|| target.strip_prefix(r"\?")) else {
        return false;
    };
    // `\\?\C:\…` is the long form of a local path, `\??\C:\…` what the system makes of one, and `\\?\Volume{…}\` a disk of
    // this computer without its letter, as a folder that one is mounted in leads to. A `..` in one climbs over that beginning
    // too: `\\?\C:\..\UNC\server` is a share.
    !rest.strip_prefix(r"?\").is_some_and(|local| {
        let volume = local.get(..7).is_some_and(|name| name.eq_ignore_ascii_case("Volume{"));
        let up = |part: &str| part.starts_with("..") && part.trim_end_matches(['.', ' ']).is_empty();
        (volume || local.as_bytes().get(1) == Some(&b':')) && !local.split('\\').any(up)
    })
}

/// Links on one way, as Linux counts them.
const LINKS_MAX: usize = 40;

/// Whether the way to `path` below `root` goes over a network share or a device; `link` says where the link at a place leads,
/// if there is one. Each part is looked at only when everything before it is known to be here: looking is asking.
pub fn leads_away(root: &Path, path: &str, link: impl Fn(&Path) -> Option<PathBuf>) -> bool {
    let mut here = root.to_owned();
    let mut ahead: VecDeque<OsString> = path.split('/').map(OsString::from).collect();
    let mut links = 0;
    while let Some(part) = ahead.pop_front() {
        match Path::new(&part).components().next() {
            Some(Component::ParentDir) => _ = here.pop(),
            // The beginning of a whole path takes the place of what is before it.
            Some(Component::Prefix(_) | Component::RootDir) => here.push(part),
            Some(Component::Normal(_)) => {
                here.push(part);
                let Some(target) = link(&here) else { continue };
                links += 1;
                if links > LINKS_MAX || is_share(&target.to_string_lossy()) {
                    return true;
                }
                here.pop();
                let parts = target.components().rev();
                parts.for_each(|part| ahead.push_front(part.as_os_str().to_owned()));
            }
            Some(Component::CurDir) | None => {}
        }
    }
    false
}

/// The way to a path below the root, part by part, with the links on it followed by what they say.
#[derive(Debug)]
pub struct Way {
    windows: bool,
    path: String,
    here: PathBuf,
    ahead: VecDeque<OsString>,
    links: usize,
}

impl Way {
    /// # Errors
    /// Those of [`below`].
    pub fn new(windows: bool, path: &str) -> Result<Way, ErrorBody> {
        Ok(Way {
            windows,
            path: below(windows, path)?.to_owned(),
            here: PathBuf::new(),
            ahead: path.split('/').map(OsString::from).collect(),
            links: 0,
        })
    }

    /// Goes on to the next part; false at the end.
    ///
    /// # Errors
    /// `bad_request` when a link led out of the worktree.
    pub fn step(&mut self) -> Result<bool, ErrorBody> {
        while let Some(part) = self.ahead.pop_front() {
            if part != ".." {
                self.here.push(part);
                return Ok(true);
            }
            if !self.here.pop() {
                return Err(self.out());
            }
        }
        Ok(false)
    }

    fn out(&self) -> ErrorBody {
        ErrorBody::bad_request(format!("{:?} goes through a link out of the worktree", self.path))
    }

    /// Where it is, from the root.
    #[must_use]
    pub fn here(&self) -> &Path {
        &self.here
    }

    /// Here is a link to `target`.
    ///
    /// # Errors
    /// `bad_request` when that is out of the worktree, or one of too many.
    pub fn follow(&mut self, target: &Path) -> Result<(), ErrorBody> {
        self.links += 1;
        if self.links > LINKS_MAX {
            return Err(self.out());
        }
        self.here.pop();
        for part in target.components().rev() {
            match part {
                Component::CurDir => {}
                Component::Normal(part) if !self.windows || below(true, &part.to_string_lossy()).is_ok() => {
                    self.ahead.push_front(part.to_owned());
                }
                Component::ParentDir => self.ahead.push_front("..".into()),
                _ => return Err(self.out()),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing that leads out of the worktree gets through, on either system.
    #[test]
    fn only_paths_below_the_root() {
        for path in [
            "",
            "/etc/passwd",
            "..",
            "../x",
            "a/../../x",
            "a/..",
            "./a",
            "a//b",
            "a/",
            "a\0b",
        ] {
            assert!(below(false, path).is_err(), "{path:?}");
            assert!(below(true, path).is_err(), "{path:?} on Windows");
        }
        for path in [
            r"C:\x",
            "C:/x",
            "C:x",
            r"\\server\share",
            r"a\..\..\x",
            "a:stream",
            ".. ",
            "a./b",
            "a /b",
            "nul",
            "src/AUX.c",
            "com1",
            "Lpt9.txt",
        ] {
            assert!(below(true, path).is_err(), "{path:?} on Windows");
        }
        // Ordinary names of Linux, and on Windows names that only look like a device's.
        for path in [
            "a",
            "src/a.rs",
            "..a",
            ".git/config",
            "a b/c.d",
            "con-text",
            "console.log",
            "com10",
            "nullable",
        ] {
            assert_eq!(below(false, path).unwrap(), path);
            assert_eq!(below(true, path).unwrap(), path);
        }
        for path in [r"a\b", "a:b", "nul", "x."] {
            assert_eq!(below(false, path).unwrap(), path, "a name like any other on Linux");
        }
    }

    /// A disk that is mounted in a folder, as Windows names where that leads.
    const VOLUME: &str = r"\\?\Volume{26a21bda-a627-11d7-9931-806e6f6e6963}\";

    #[test]
    fn a_share_is_not_followed() {
        for target in [
            r"\\server\share",
            "//server/share",
            r"\\?\UNC\server\share",
            r"\\.\pipe\x",
            r"/\server\share",
            r"\/server/share",
            r"\??\UNC\server\share",
            r"\\?\C:\..\UNC\server\share",
            "//?/C:/../UNC/server/share",
            "//?/c:/x/../../unc/server/share",
            r"\??\C:\.. \UNC\server\share",
            &format!(r"{VOLUME}..\UNC\server\share"),
        ] {
            assert!(is_share(target), "{target}");
        }
        for target in [
            r"\\?\C:\x",
            "//?/C:/x",
            r"\??\C:\x",
            r"C:\x",
            r"C:\..\x",
            r"\\?\C:\..x\y",
            "../x",
            "/home/x",
            VOLUME,
        ] {
            assert!(!is_share(target), "{target}");
        }
    }

    /// Every link is followed to where it leads, and nothing behind a share is looked at.
    #[test]
    fn a_share_is_found_behind_any_number_of_links() {
        let root = Path::new("/w");
        let away = |path: &str, links: &[(&str, &str)]| {
            let link = |at: &Path| {
                assert!(!is_share(&at.to_string_lossy()), "{at:?} was asked for");
                let found = links.iter().find(|(link, _)| Path::new(link) == at);
                found.map(|(_, target)| PathBuf::from(target))
            };
            leads_away(root, path, link)
        };
        let share = "//server/share/x";
        for (path, links, is) in [
            ("a/b", &[][..], false),
            ("a", &[("/w/a", share)], true),
            ("a/b", &[("/w/a", share)], true),
            ("a", &[("/w/a", "b"), ("/w/b", share)], true),
            ("a", &[("/w/a", "c/../b"), ("/w/b", "/d"), ("/d", share)], true),
            ("a/x", &[("/w/a", "/d"), ("/d/x", "../e"), ("/e", share)], true),
            ("a/x", &[("/w/a", "/d"), ("/d/x", "../e"), ("/w/e", share)], false),
            ("a", &[("/w/a", "b"), ("/w/b", "/d/e")], false),
            ("a", &[("/w/a", "b"), ("/w/b", "a")], true),
        ] {
            assert_eq!(away(path, links), is, "{path} {links:?}");
        }
        // As many as Linux follows, and one more.
        let chain = |links: usize| {
            let next = |at: &Path| at.file_name()?.to_str()?.parse::<usize>().ok().filter(|at| *at < links);
            leads_away(root, "0", |at| next(at).map(|at| PathBuf::from((at + 1).to_string())))
        };
        assert_eq!((chain(LINKS_MAX), chain(LINKS_MAX + 1)), (false, true));
    }

    /// Follows `links` on the way to `path`; `None` when one leads out.
    fn way(path: &str, links: &[(&str, &str)]) -> Option<String> {
        let mut way = Way::new(false, path).unwrap();
        while way.step().ok()? {
            if let Some((_, target)) = links.iter().find(|(link, _)| Path::new(link) == way.here()) {
                way.follow(Path::new(target)).ok()?;
            }
        }
        Some(way.here().to_str().unwrap().to_owned())
    }

    #[test]
    fn a_link_is_followed_within_the_worktree_alone() {
        for (path, links, end) in [
            ("a/b", &[][..], Some("a/b")),
            ("a/b", &[("a", "c")], Some("c/b")),
            ("a/b", &[("a/b", "../d/./e")], Some("d/e")),
            ("a/b", &[("a", "c"), ("c", "x/y"), ("x/y/b", "../z")], Some("x/z")),
            ("a/b", &[("a", "c/../d")], Some("d/b")),
            ("a/b", &[("a", "./c")], Some("c/b")),
            ("a/b", &[("a", "nul")], Some("nul/b")),
            ("a/b", &[("a", "..")], None),
            ("a/b", &[("a/b", "../../x")], None),
            ("a/b", &[("a", "c/../../d")], None),
            ("a/b", &[("a", "/etc")], None),
            ("a/b", &[("a/b", "/tmp/worktree/a/c")], None),
            ("a", &[("a", "b"), ("b", "a")], None),
        ] {
            // As paths: Windows joins with its own separator.
            assert_eq!(
                way(path, links).as_deref().map(Path::new),
                end.map(Path::new),
                "{path} {links:?}"
            );
        }
        assert!(Way::new(false, "../x").is_err());
        let mut windows = Way::new(true, "a").unwrap();
        assert!(windows.step().unwrap() && windows.follow(Path::new("nul")).is_err());
        let mut windows = Way::new(true, "a").unwrap();
        assert!(windows.step().unwrap() && windows.follow(Path::new("b")).is_ok());
    }

    #[test]
    fn as_many_links_as_that_are_followed_and_no_more() {
        let chain: Vec<(String, String)> = (0..=LINKS_MAX)
            .map(|n| (format!("l{n}"), format!("l{}", n + 1)))
            .collect();
        let chain: Vec<(&str, &str)> = chain.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(way("l1", &chain), Some(format!("l{}", LINKS_MAX + 1)));
        assert_eq!(way("l0", &chain), None);
    }
}
