//! The user's own environment variables on the settings page (AC-CONFIG-27): the places they can be for, and what is in force in
//! one of them with where it comes from. The list and its fields are `vm/settings/sheet.rs`.

use zookeepr_proto::variables::{Named, Place, Scope, Variables};

use super::config::Config;
use super::config::variables::{table, table_of};
use super::settings::select::Choice;
use super::settings::sheet::{Data, Kind, Line};
use super::settings::{Act, Cell, Look, Row};

pub mod dotenv;

/// The action, `Edit environment variables…` in the palette.
pub const OPEN: &str = "variables.open";
/// `copy.variables_title`.
pub const TITLE: &str = "Environment variables";
/// `copy.variables_for`: the select box, and what it says of all terminals and of one place.
pub const FOR: [&str; 3] = [
    "For",
    "New terminals and agents get them.",
    "Its new terminals and agents get them.",
];
/// `copy.variables_places`.
pub const PLACE_NAMES: [&str; 3] = ["All terminals", "Project {name}", "Worktree {project} › {name}"];
/// `copy.variables_named`.
pub const NAMED: &str = "For {place}";
/// The place of all terminals.
pub const ALL: &str = "";

/// What variables can be for: all terminals, a project or a worktree of the environment `env`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spot {
    /// Stays the same when the thing is renamed.
    pub id: String,
    pub env: String,
    /// The names of the project and the worktree, as the panel has them.
    pub project: String,
    pub worktree: String,
    pub place: Place,
    /// Names and folders are the same in capitals and small letters there.
    pub windows: bool,
}

impl Spot {
    pub fn scope(&self) -> Scope {
        match (&self.place.worktree, &self.place.project) {
            (Some(_), _) => Scope::Worktree,
            (None, Some(_)) => Scope::Project,
            (None, None) => Scope::Everywhere,
        }
    }

    pub fn label(&self) -> String {
        let [everywhere, project, worktree] = PLACE_NAMES;
        // Not one after the other: the first name may read like the second placeholder.
        match self.scope() {
            Scope::Everywhere => everywhere.to_owned(),
            Scope::Project => project.replace("{name}", &self.project),
            Scope::Worktree => {
                let (before, after) = worktree.split_once("{project}").unwrap_or((worktree, ""));
                [before, &self.project, &after.replace("{name}", &self.worktree)].concat()
            }
        }
    }

    /// Names are the same in capitals and small letters: those of a folder on Windows. Those of all terminals are for every
    /// system.
    fn folds(&self) -> bool {
        self.windows && self.scope() != Scope::Everywhere
    }

    pub fn same_name(&self, a: &str, b: &str) -> bool {
        a == b || self.folds() && a.eq_ignore_ascii_case(b)
    }

    /// `copy.variables_named`: for which place the Edit window is.
    pub fn named(&self) -> String {
        let label = self.label();
        let mut rest = label.chars();
        let first = rest.next().map(|c| c.to_ascii_lowercase());
        NAMED.replace("{place}", &first.into_iter().chain(rest).collect::<String>())
    }

    fn folder(&self) -> &str {
        let folder = match self.scope() {
            Scope::Everywhere => None,
            Scope::Project => self.place.project.as_deref(),
            Scope::Worktree => self.place.worktree.as_deref(),
        };
        folder.unwrap_or_default()
    }

    /// Its table in `config.toml`: the one that is there, however its environment and folder are written, else a new one.
    pub fn table(&self, config: &Config) -> String {
        match config.written_place(self.scope(), &self.env, self.folder(), self.windows) {
            Some((place, _)) => table_of(self.scope(), place),
            None => table(self.scope(), &self.env, self.folder()),
        }
    }

    /// The variables set for this very place.
    pub fn own<'a>(&self, config: &'a Config) -> Option<&'a Named> {
        if self.scope() == Scope::Everywhere {
            return Some(&config.variables);
        }
        let place = config.written_place(self.scope(), &self.env, self.folder(), self.windows);
        place.map(|(_, named)| named)
    }

    /// Whose those of the wider `scope` are.
    fn whose(&self, scope: Scope) -> String {
        match scope {
            Scope::Project => format!("project {}", self.project),
            Scope::Worktree | Scope::Everywhere => PLACE_NAMES[0].to_lowercase(),
        }
    }

    /// What is in force there, by name.
    pub fn data(&self, variables: &Variables, locked: bool) -> Data {
        let own = self.scope();
        let set = variables.at(&self.place, self.folds()).into_iter();
        let mut lines: Vec<Line> = set
            .filter(|entry| !entry.covered)
            .map(|entry| Line {
                name: entry.name.to_owned(),
                value: entry.value.clone(),
                hidden: is_private(entry.name),
                whose: (entry.scope != own).then(|| self.whose(entry.scope)),
                style: None,
            })
            .collect();
        lines.sort_by_cached_key(|line| line.name.to_ascii_uppercase());
        Data {
            kind: Kind::Variables,
            spot: self.clone(),
            lines,
            locked,
        }
    }
}

/// The control that chooses the place.
pub const PLACES: &str = "settings.control:variables";

/// The row above the list: a select box of the places, which `at` is one of.
pub fn row(spots: &[Spot], at: &str) -> Row {
    let chosen = spots.iter().find(|spot| spot.id == at);
    let label = chosen.map(Spot::label).unwrap_or_default();
    let choices = spots.iter().map(|spot| Choice {
        label: spot.label(),
        about: None,
        chosen: spot.id == at,
        act: Act::Place(spot.id.clone()),
    });
    Row {
        id: "variables".to_owned(),
        title: FOR[0].to_owned(),
        about: Some(FOR[if at == ALL { 1 } else { 2 }].to_owned()),
        cells: vec![Cell {
            id: PLACES.to_owned(),
            name: format!("{TITLE} for {label}"),
            label,
            look: Look::Select,
            act: Some(Act::Select(choices.collect())),
        }],
        ..Row::default()
    }
}

/// Whether the name says that its value is not for everyone's eyes.
pub fn is_private(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASS", "PWD", "CREDENTIAL", "AUTH", "COOKIE"]
        .iter()
        .any(|part| name.contains(part))
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::variables::Secret;

    use super::*;

    #[test]
    fn a_place_has_its_own_and_in_grey_those_of_the_wider_ones() {
        // AC-CONFIG-27
        let named = |pairs: &[(&str, &str)]| {
            let pairs = pairs.iter();
            pairs
                .map(|(name, value)| ((*name).to_owned(), Secret::new(*value)))
                .collect()
        };
        let variables = Variables {
            everywhere: named(&[("editor", "nvim"), ("API_TOKEN", "hunter2"), ("PORT", "1")]),
            projects: [("/shop".to_owned(), named(&[("PORT", "2")]))].into(),
            worktrees: [("/login".to_owned(), named(&[("Zed", "3")]))].into(),
        };
        let mut spot = Spot {
            id: "w".to_owned(),
            env: "wsl:Ubuntu".to_owned(),
            project: "shop".to_owned(),
            worktree: "login".to_owned(),
            place: Place {
                project: Some("/shop".to_owned()),
                worktree: Some("/login".to_owned()),
            },
            windows: false,
        };
        let said = |spot: &Spot| -> Vec<String> {
            let lines = spot.data(&variables, false).lines.into_iter();
            lines
                .map(|line| format!("{} {} {}", line.name, line.hidden, line.whose.unwrap_or_default()))
                .collect()
        };
        assert_eq!(
            said(&spot),
            [
                "API_TOKEN true all terminals",
                "editor false all terminals",
                "PORT false project shop",
                "Zed false ",
            ]
        );
        assert_eq!(spot.label(), "Worktree shop › login");
        assert_eq!(spot.table(&Config::default()), "worktree_variables.wsl:Ubuntu:/login");
        spot.place.worktree = None;
        assert_eq!(
            said(&spot),
            [
                "API_TOKEN true all terminals",
                "editor false all terminals",
                "PORT false "
            ]
        );
        assert_eq!(
            (spot.label().as_str(), spot.table(&Config::default()).as_str()),
            ("Project shop", "project_variables.wsl:Ubuntu:/shop")
        );
        let all = Spot::default();
        assert_eq!(
            (all.label().as_str(), all.table(&Config::default()).as_str()),
            ("All terminals", "variables")
        );
        assert!(said(&all).iter().all(|line| line.ends_with(' ')), "none is wider");
    }
}
