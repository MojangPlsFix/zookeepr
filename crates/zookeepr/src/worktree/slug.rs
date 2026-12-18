//! The folder name of a new worktree (PLAN §Create flow step 3, D33): the name in NFC; letters, marks, digits,
//! `.`, `_` and `-` kept, everything else a `-`; runs of `-` or `.` collapsed and both trimmed from the ends. In the
//! native Windows environment a reserved device name gets a trailing `_` (trailing dots and spaces are gone
//! already). Pure.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use zookeepr_proto::error::{ErrorBody, ErrorCode};

/// Windows device names, reserved with or without an extension and in any case.
const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
/// `COM<d>` / `LPT<d>` take these digits (the superscripts are reserved too).
const DEVICE_DIGITS: [char; 13] = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³'];

fn kept(c: char) -> bool {
    c.is_alphanumeric() || is_combining_mark(c) || matches!(c, '.' | '_' | '-')
}

/// Whether `stem` (the part before the first `.`) names a Windows device.
fn device(stem: &str) -> bool {
    let upper = stem.to_uppercase();
    if DEVICES.contains(&upper.as_str()) {
        return true;
    }
    let mut chars = upper.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    let rest: Vec<char> = chars.collect();
    (prefix == "COM" || prefix == "LPT") && rest.len() == 1 && DEVICE_DIGITS.contains(&rest[0])
}

/// The slug of `name`; `windows` is the native Windows environment. A name with nothing left is `invalid_name`.
pub fn slug(name: &str, windows: bool) -> Result<String, ErrorBody> {
    let mut out = String::with_capacity(name.len());
    for c in name.nfc() {
        let c = if kept(c) { c } else { '-' };
        if matches!(c, '-' | '.') && out.ends_with(c) {
            continue;
        }
        out.push(c);
    }
    let trimmed = out.trim_matches(['-', '.']);
    if trimmed.is_empty() {
        return Err(ErrorBody::new(
            ErrorCode::InvalidName,
            format!("{name:?} has no letters or digits to name a folder with"),
        ));
    }
    let mut slug = trimmed.to_owned();
    if windows && device(slug.split('.').next().unwrap_or_default()) {
        slug.push('_');
    }
    Ok(slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_table() {
        // AC-WTREE-06.
        let any = |name: &str, want: &str| {
            for windows in [false, true] {
                assert_eq!(slug(name, windows).unwrap(), want, "{name:?} windows={windows}");
            }
        };
        any("feat/login", "feat-login");
        any("U\u{308}ber Fix!", "\u{dc}ber-Fix");
        any("a  //  b", "a-b");
        any(".hidden.", "hidden");
        any("x..y", "x.y");
        any("日本語", "日本語");
        assert_eq!(slug("CON", true).unwrap(), "CON_");
        assert_eq!(slug("con.txt", true).unwrap(), "con.txt_");
        assert_eq!(slug("LPT9", true).unwrap(), "LPT9_");
        assert_eq!(slug("trail. ", true).unwrap(), "trail");
        assert_eq!(slug("CON", false).unwrap(), "CON");
        for windows in [false, true] {
            assert_eq!(slug("///", windows).unwrap_err().code, ErrorCode::InvalidName);
        }
    }

    #[test]
    fn marks_digits_and_underscores_stay() {
        // A combining mark with no precomposed form survives NFC as a mark.
        assert_eq!(slug("q\u{323}_1", false).unwrap(), "q\u{323}_1");
        assert_eq!(slug("v²", false).unwrap(), "v²");
        assert_eq!(slug("_x_", false).unwrap(), "_x_");
        assert_eq!(slug("a-.-b", false).unwrap(), "a-.-b");
    }

    #[test]
    fn device_names() {
        for name in ["prn", "Aux", "nul.tar.gz", "com1", "COM0", "lpt3", "COM¹", "lpt²"] {
            assert!(slug(name, true).unwrap().ends_with('_'), "{name}");
        }
        for name in ["console", "com", "com10", "lptx", "auxx", "x.con", "COMA", "cOM12"] {
            assert!(!slug(name, true).unwrap().ends_with('_'), "{name}");
        }
    }
}
