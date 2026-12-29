//! The user's own environment variables for new terminals and agents (AC-CONFIG-24): everywhere, in a project, in a worktree,
//! where the nearest one wins. They lie in the app's `config.toml`; a core gets those of its environment with
//! `core.settings`. A value may be a secret: [`Secret`] never prints it, and no error names one.

use std::collections::BTreeMap;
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
        for (scope, named) in scopes {
            for (name, value) in named.into_iter().flatten() {
                let covered = all.iter().any(|nearer| same_name(nearer.name, name, windows));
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
}

fn folder<'a>(all: &'a BTreeMap<String, Named>, at: Option<&str>, windows: bool) -> Option<&'a Named> {
    let at = at?;
    let mut found = all.iter().filter(|(folder, _)| same_folder(folder, at, windows));
    found.next().map(|(_, named)| named)
}

fn same_folder(a: &str, b: &str, windows: bool) -> bool {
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

fn same_name(a: &str, b: &str, windows: bool) -> bool {
    a == b || windows && a.eq_ignore_ascii_case(b)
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
}
