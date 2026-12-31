//! The user's own environment variables for new terminals and agents (AC-CONFIG-24): everywhere, in a project, in a worktree,
//! where the nearest one wins. They lie in the app's `config.toml`; a core gets those of its environment with
//! `core.settings`. A value may be a secret: [`Secret`] never prints it, and no error names one.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fmt;

use serde::{Deserialize, Serialize};

/// The `welcome.features` entry of a daemon that gives them to its terminals.
pub const VARIABLES: &str = "variables";

/// What a variable holds.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Secret {
        Secret(value.into())
    }

    /// The value, for the program that gets it and the field it is changed in.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(hidden)")
    }
}

/// Values by name.
pub type Named = BTreeMap<String, Secret>;

/// Those of one environment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Variables {
    pub everywhere: Named,
    /// By the root folder of the project.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub projects: BTreeMap<String, Named>,
    /// By the folder of the worktree.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub worktrees: BTreeMap<String, Named>,
}

/// Where a variable is set; the first one that has it wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    Worktree,
    Project,
    Everywhere,
}

/// The folders a terminal belongs to; outside every project there are none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub project: Option<String>,
    pub worktree: Option<String>,
}

/// A variable as it is set in one scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub name: &'a str,
    pub value: &'a Secret,
    pub scope: Scope,
    /// One of a nearer scope is in force instead.
    pub covered: bool,
}

impl Variables {
    pub fn is_empty(&self) -> bool {
        self.everywhere.is_empty() && self.projects.is_empty() && self.worktrees.is_empty()
    }

    /// Whether a terminal's folder decides anything here.
    pub fn has_places(&self) -> bool {
        !self.projects.is_empty() || !self.worktrees.is_empty()
    }

    /// Every variable set for `place`, the nearest scope first, by name within it. `windows`: names and folders are the
    /// same in capitals and small letters.
    pub fn at(&self, place: &Place, windows: bool) -> Vec<Entry<'_>> {
        let scopes = [
            (
                Scope::Worktree,
                folder(&self.worktrees, place.worktree.as_deref(), windows),
            ),
            (
                Scope::Project,
                folder(&self.projects, place.project.as_deref(), windows),
            ),
            (Scope::Everywhere, Some(&self.everywhere)),
        ];
        let mut all: Vec<Entry<'_>> = Vec::new();
        let mut nearer = HashSet::new();
        for (scope, named) in scopes {
            for (name, value) in named.into_iter().flatten() {
                let known = if windows {
                    Cow::Owned(name.to_ascii_uppercase())
                } else {
                    Cow::Borrowed(name.as_str())
                };
                let covered = !nearer.insert(known);
                all.push(Entry {
                    name,
                    value,
                    scope,
                    covered,
                });
            }
        }
        all
    }

    /// The names and values that a terminal of `place` gets where the user's home is `home`: those in force that may be set,
    /// a `~` at the start of a value read as that home. The settings and the lists show what was typed.
    pub fn given(&self, place: &Place, home: &str, windows: bool) -> impl Iterator<Item = (&str, Secret)> {
        self.fitting(place, home, windows).0.into_iter()
    }

    /// The names of those that a terminal of `place` starts without, as the system would not start it with them.
    pub fn left_out(&self, place: &Place, home: &str, windows: bool) -> Vec<&str> {
        self.fitting(place, home, windows).1
    }

    fn fitting(&self, place: &Place, home: &str, windows: bool) -> (Vec<(&str, Secret)>, Vec<&str>) {
        let (mut given, mut left, mut room) = (Vec::new(), Vec::new(), ROOM);
        for entry in self.at(place, windows).into_iter().filter(|entry| !entry.covered) {
            if refused(entry.name).is_some() || bad_value(entry.value.reveal()).is_some() {
                continue;
            }
            let value = expanded(entry.value, home, windows);
            let size = entry.name.len() + value.reveal().len() + 2;
            if too_long(entry.name, value.reveal(), windows).is_some() || !windows && size > room {
                left.push(entry.name);
                continue;
            }
            room = room.saturating_sub(size);
            given.push((entry.name, value));
        }
        (given, left)
    }
}

/// `value` with the home of the user, `home`, for a `~` alone or in front of a slash at its start, as a shell reads it in an
/// assignment; every other `~` stays, and so does one in quotes.
fn expanded(value: &Secret, home: &str, windows: bool) -> Secret {
    let slash = |rest: &str| rest.starts_with('/') || windows && rest.starts_with('\\');
    match value.reveal().strip_prefix('~') {
        Some("") => Secret::new(home),
        Some(rest) if slash(rest) => {
            let home = home.trim_end_matches(|c| c == '/' || windows && c == '\\');
            Secret::new(format!("{home}{rest}"))
        }
        _ => value.clone(),
    }
}

fn folder<'a>(all: &'a BTreeMap<String, Named>, at: Option<&str>, windows: bool) -> Option<&'a Named> {
    let at = at?;
    let mut found = all.iter().filter(|(folder, _)| same_folder(folder, at, windows));
    found.next().map(|(_, named)| named)
}

/// Whether two paths are the same folder; `windows` as in [`Variables::at`].
pub fn same_folder(a: &str, b: &str, windows: bool) -> bool {
    if !windows {
        return a.trim_end_matches('/') == b.trim_end_matches('/');
    }
    let plain = |c: char| if c == '/' { '\\' } else { c.to_ascii_lowercase() };
    let folder = |path: &str| {
        path.trim_end_matches(['/', '\\'])
            .chars()
            .map(plain)
            .collect::<String>()
    };
    folder(a) == folder(b)
}

/// The names that are zookeepr's, or that say of a program which terminal it runs in, by their beginning.
const OWN_BEGIN: [&str; 5] = ["ZOOKEEPR_", "TERM_PROGRAM", "TMUX", "KITTY_", "GHOSTTY_"];
/// The same, whole.
const OWN: [&str; 7] = [
    "TERM",
    "COLORTERM",
    "WT_SESSION",
    "WT_PROFILE_ID",
    "VTE_VERSION",
    "OSC7577_TOKEN",
    "PSMODULEPATH",
];

/// Why `name` cannot be set, in words that follow it; `None` when it can.
pub fn refused(name: &str) -> Option<&'static str> {
    let letters = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || !name.chars().all(letters) {
        return Some("is no name for a variable: letters, digits and _, not a digit first");
    }
    let name = name.to_ascii_uppercase();
    if name == "PATH" {
        return Some("is put together by your shell and zookeepr: add to it in your shell's own settings");
    }
    let own = OWN_BEGIN.iter().any(|begin| name.starts_with(begin)) || OWN.contains(&name.as_str());
    own.then_some("is set by zookeepr itself")
}

/// Why a variable cannot hold `value`; it does not repeat it.
pub fn bad_value(value: &str) -> Option<&'static str> {
    value.contains('\0').then_some("cannot hold a zero character")
}

/// The most bytes of one variable on Linux, `NAME=value` with the zero at its end (`MAX_ARG_STRLEN`), and of characters on
/// Windows. With a longer one no program starts at all.
const MOST: usize = 128 * 1024;
const MOST_WINDOWS: usize = 32_767;
/// The bytes of all of the user's on Linux, half of what it lets a program have with its arguments.
const ROOM: usize = 1024 * 1024;

/// Why no terminal could start with `name` set to `value`, in words that follow "the value"; it does not repeat it.
pub fn too_long(name: &str, value: &str, windows: bool) -> Option<&'static str> {
    // The `=` and the zero.
    if windows {
        let size = name.len() + value.encode_utf16().count() + 2;
        return (size > MOST_WINDOWS).then_some("is too long: Windows takes 32,767 characters");
    }
    let size = name.len() + value.len() + 2;
    (size > MOST).then_some("is too long: Linux takes 128 KB in one variable")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(pairs: &[(&str, &str)]) -> Named {
        let pairs = pairs.iter();
        pairs
            .map(|(name, value)| ((*name).to_owned(), Secret::new(*value)))
            .collect()
    }

    fn variables() -> Variables {
        Variables {
            everywhere: named(&[("A", "all"), ("B", "all"), ("C", "all")]),
            projects: [("/p".to_owned(), named(&[("A", "project"), ("B", "project")]))].into(),
            worktrees: [("/w".to_owned(), named(&[("A", "worktree"), ("b", "worktree")]))].into(),
        }
    }

    fn in_force(place: (Option<&str>, Option<&str>), windows: bool) -> Vec<String> {
        let place = Place {
            project: place.0.map(str::to_owned),
            worktree: place.1.map(str::to_owned),
        };
        let all = variables();
        let set = all.at(&place, windows).into_iter().filter(|entry| !entry.covered);
        let mut set: Vec<String> = set
            .map(|entry| format!("{}={}", entry.name, entry.value.reveal()))
            .collect();
        set.sort();
        set
    }

    #[test]
    fn the_nearest_one_wins() {
        // AC-CONFIG-24
        assert_eq!(in_force((None, None), false), ["A=all", "B=all", "C=all"]);
        assert_eq!(in_force((Some("/p"), None), false), ["A=project", "B=project", "C=all"]);
        assert_eq!(
            in_force((Some("/p"), Some("/w/")), false),
            ["A=worktree", "B=project", "C=all", "b=worktree"]
        );
        assert_eq!(in_force((Some("/q"), Some("/v")), false), ["A=all", "B=all", "C=all"]);
        // On Windows `b` is `B`, and a folder is the same however it is written.
        assert_eq!(
            in_force((Some("/P"), Some("\\W")), true),
            ["A=worktree", "C=all", "b=worktree"]
        );
    }

    #[test]
    fn a_tilde_at_the_start_is_the_home_as_in_a_shell() {
        // AC-CONFIG-24
        let read = |value: &str, home: &str, windows: bool| {
            let everywhere = Named::from([("A".to_owned(), Secret::new(value))]);
            let set = Variables {
                everywhere,
                ..Variables::default()
            };
            let given: Vec<_> = set.given(&Place::default(), home, windows).collect();
            assert_eq!(set.everywhere["A"].reveal(), value, "what was typed stays");
            given[0].1.reveal().to_owned()
        };
        for (value, want) in [
            ("~", "/home/u"),
            ("~/", "/home/u/"),
            ("~/.claude-work", "/home/u/.claude-work"),
        ] {
            assert_eq!(read(value, "/home/u", false), want);
        }
        for typed in [
            "'~/x'", "\"~/x\"", " ~/x", "a:~/b", "/x/~/y", "~name", "~name/x", "~\\x", "~~", "\\~/x", "",
        ] {
            assert_eq!(read(typed, "/home/u", false), typed);
        }
        assert_eq!(read("~/x", "/", false), "/x");
        for (value, want) in [
            ("~", r"C:\Users\u"),
            (r"~\x", r"C:\Users\u\x"),
            ("~/x", r"C:\Users\u/x"),
            ("~u", "~u"),
        ] {
            assert_eq!(read(value, r"C:\Users\u", true), want);
        }
        assert_eq!(read(r"~\x", r"C:\", true), r"C:\x");
    }

    #[test]
    fn a_value_is_never_printed() {
        let all = variables();
        let printed = format!("{all:?} {:?}", all.at(&Place::default(), false));
        assert!(printed.contains("hidden") && !printed.contains("all\""), "{printed}");
        let json = serde_json::to_string(&all).expect("json");
        assert_eq!(serde_json::from_str::<Variables>(&json).expect("read again"), all);
    }

    #[test]
    fn names_that_are_not_the_users_are_refused() {
        for name in ["EDITOR", "_x", "aws_profile", "Term2", "NODE_ENV"] {
            assert_eq!(refused(name), None, "{name}");
        }
        for name in ["", "1A", "A-B", "A=B", "A B", "Ä"] {
            assert!(refused(name).is_some_and(|why| why.contains("no name")), "{name}");
        }
        for name in ["TERM", "zookeepr_socket", "Tmux_Pane", "WT_SESSION", "PATH", "Path"] {
            assert!(refused(name).is_some_and(|why| !why.contains("no name")), "{name}");
        }
        assert!(bad_value("a\0b").is_some_and(|why| !why.contains("a\0")));
        assert_eq!(bad_value("two\nlines"), None);
    }

    #[test]
    fn one_that_no_program_would_start_with_is_left_out() {
        // AC-CONFIG-24
        let fits = |size: usize, windows| too_long("A", &"x".repeat(size), windows).is_none();
        assert!(fits(128 * 1024 - 3, false) && !fits(128 * 1024 - 2, false));
        assert!(fits(32_764, true) && !fits(32_765, true));
        let big = "x".repeat(120 * 1024);
        let mut everywhere = named(&[("A", "1"), ("Z", "2")]);
        everywhere.insert("HUGE".to_owned(), Secret::new("x".repeat(200_000)));
        // Each would do alone, but not all of them together.
        everywhere.extend((0..12).map(|i| (format!("B{i:02}"), Secret::new(big.clone()))));
        let variables = Variables {
            everywhere,
            ..Variables::default()
        };
        let place = Place::default();
        let given: Vec<&str> = variables.given(&place, "/h", false).map(|(name, _)| name).collect();
        assert_eq!((given.len(), given[0], given.last()), (10, "A", Some(&"Z")));
        assert_eq!(
            variables.left_out(&place, "/h", false),
            ["B08", "B09", "B10", "B11", "HUGE"]
        );
        // The home it is given can make it too long.
        let home = Variables {
            everywhere: named(&[("A", &format!("~/{}", "x".repeat(128 * 1024 - 10)))]),
            ..Variables::default()
        };
        assert_eq!(home.left_out(&place, "/home/somebody", false), ["A"]);
    }
}
