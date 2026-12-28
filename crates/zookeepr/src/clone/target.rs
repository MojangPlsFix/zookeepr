//! The folder a clone gets (pure; `look` says what is at a path).

use crate::model::PathStyle;

/// What is at a path a clone could take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Nothing, or an empty folder.
    Free,
    /// A checkout of the very repository.
    Same,
    Taken,
}

/// How many names are tried.
const NAMES: u32 = 1000;

/// Names Windows keeps for devices, whatever the extension.
const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "com", "lpt"];

fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_lowercase();
    let numbered = stem.len() == 4 && stem.ends_with(|c: char| c.is_ascii_digit());
    let word = if numbered { &stem[..3] } else { stem.as_str() };
    DEVICES.contains(&word) && numbered == matches!(word, "com" | "lpt")
}

/// The folder name for the repository `name`: as it is, but for what Windows takes no folder with.
#[must_use]
pub fn folder_name(style: PathStyle, name: &str) -> String {
    if style == PathStyle::Posix {
        return name.replace('/', "-");
    }
    let safe: String = name
        .chars()
        .map(|c| {
            if "<>:\"/\\|?*".contains(c) || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let safe = safe.trim_end_matches(['.', ' ']);
    if safe.is_empty() || is_device(safe) {
        return format!("{safe}_");
    }
    safe.to_owned()
}

/// `name` in the folder `parent`.
#[must_use]
pub fn join(style: PathStyle, parent: &str, name: &str) -> String {
    let parent = parent.trim_end_matches(|c| style.is_sep(c));
    format!("{parent}{}{name}", style.sep())
}

/// Whether the text a person typed for a target means the folder to clone into, not the clone's own.
#[must_use]
pub fn is_parent(style: PathStyle, typed: &str) -> bool {
    typed.is_empty() || typed == "~" || typed.ends_with(|c| style.is_sep(c))
}

/// `first`, or the next of its names (`zoo-2`) that is free or has the same repository already; whether it has.
pub fn free(first: &str, mut look: impl FnMut(&str) -> Place) -> Option<(String, bool)> {
    let names = std::iter::once(first.to_owned()).chain((2..=NAMES).map(|n| format!("{first}-{n}")));
    for path in names {
        match look(&path) {
            Place::Free => return Some((path, false)),
            Place::Same => return Some((path, true)),
            Place::Taken => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_free_name_is_offered_and_a_checkout_of_the_same_is_found() {
        let at = |taken: &'static [&'static str], same: &'static str| {
            free("/p/zoo", |path| match path {
                path if path == same => Place::Same,
                path if taken.contains(&path) => Place::Taken,
                _ => Place::Free,
            })
        };
        assert_eq!(at(&[], ""), Some(("/p/zoo".into(), false)));
        assert_eq!(at(&["/p/zoo"], ""), Some(("/p/zoo-2".into(), false)));
        assert_eq!(at(&["/p/zoo", "/p/zoo-2"], ""), Some(("/p/zoo-3".into(), false)));
        assert_eq!(at(&[], "/p/zoo"), Some(("/p/zoo".into(), true)));
        assert_eq!(at(&["/p/zoo"], "/p/zoo-2"), Some(("/p/zoo-2".into(), true)));
        assert_eq!(free("/p/zoo", |_| Place::Taken), None);
    }

    #[test]
    fn windows_gets_a_name_it_takes() {
        for (name, windows) in [
            ("zoo", "zoo"),
            ("Prüf stand", "Prüf stand"),
            ("a:b?", "a-b-"),
            ("zoo. ", "zoo"),
            ("...", "_"),
            ("con", "con_"),
            ("Aux.old", "Aux.old_"),
            ("com1", "com1_"),
            ("com", "com"),
            ("con1", "con1"),
            ("comx", "comx"),
            ("v9", "v9"),
            ("community", "community"),
        ] {
            assert_eq!(folder_name(PathStyle::Windows, name), windows, "{name}");
        }
        assert_eq!(folder_name(PathStyle::Posix, "a:b?"), "a:b?");
        assert_eq!(folder_name(PathStyle::Posix, "a/b"), "a-b");
    }

    #[test]
    fn a_text_that_ends_in_a_separator_is_the_folder_around_it() {
        for (style, typed, parent) in [
            (PathStyle::Posix, "~/work/", true),
            (PathStyle::Posix, "~", true),
            (PathStyle::Posix, "", true),
            (PathStyle::Posix, "~/work", false),
            (PathStyle::Posix, "work\\", false),
            (PathStyle::Windows, "C:\\work\\", true),
            (PathStyle::Windows, "C:/work", false),
        ] {
            assert_eq!(is_parent(style, typed), parent, "{typed}");
        }
        assert_eq!(join(PathStyle::Posix, "/", "zoo"), "/zoo");
        assert_eq!(join(PathStyle::Windows, "C:\\", "zoo"), "C:\\zoo");
        assert_eq!(join(PathStyle::Posix, "/home/u", "zoo"), "/home/u/zoo");
    }
}
