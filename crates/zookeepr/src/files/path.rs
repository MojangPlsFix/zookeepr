//! The paths `files.*` and `changes.*` take: relative to a worktree's root, `/` between their parts, never out of it.
//! Pure.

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
    let Some(rest) = target.strip_prefix(r"\\").or_else(|| target.strip_prefix("//")) else {
        return false;
    };
    // `\\?\C:\…` is the long form of a local path.
    !rest
        .strip_prefix(r"?\")
        .is_some_and(|local| local.as_bytes().get(1) == Some(&b':'))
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

    #[test]
    fn a_share_is_not_followed() {
        for target in [
            r"\\server\share",
            "//server/share",
            r"\\?\UNC\server\share",
            r"\\.\pipe\x",
        ] {
            assert!(is_share(target), "{target}");
        }
        for target in [r"\\?\C:\x", r"C:\x", "../x", "/home/x"] {
            assert!(!is_share(target), "{target}");
        }
    }
}
