//! `Edit variables…`: the user's own variables for new terminals and agents as the palette shows them (AC-PAL-29): what is in
//! force in the current worktree and where it comes from, and the steps that set, change and take one away.

use std::borrow::Cow;

use zookeepr_proto::variables::{Entry, Place, Scope, Variables, bad_value, refused};

use super::config::variables::table;
use super::palette::{Group, Palette, PaletteItem, Step};

/// The action, listed as `Edit variables…`.
pub const OPEN: &str = "variables.open";
/// `copy.variables_placeholder`.
pub const PICK: &str = "Variables of new terminals and agents";
/// `copy.variables_note`.
pub const NOTE: &str = "For new terminals and agents. Kept as plain text in config.toml here, and by zookeepr on every connected distro and server.";

const ADD: &str = "varadd:";
const ONE: &str = "var:";
const CHANGE: &str = "varset:";
const REMOVE: &str = "varremove:";

/// The place they are for, a worktree or a project: the names the rows say and the folders the file is written with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Here {
    pub env: String,
    pub place: Place,
    pub project: String,
    pub worktree: String,
}

/// A variable the step sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub scope: Scope,
    /// Its table in `config.toml`.
    pub table: String,
    /// The path of the step: whose it is.
    path: String,
    /// The one it changes.
    pub old: Option<String>,
}

impl Target {
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// What a chosen row wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chosen {
    /// The rows of one variable.
    One(Scope, String),
    /// The step for a new one, or the one of that name.
    Set(Scope, Option<String>),
    Remove(Scope, String),
}

fn word(scope: Scope) -> &'static str {
    match scope {
        Scope::Worktree => "worktree",
        Scope::Project => "project",
        Scope::Everywhere => "everywhere",
    }
}

fn of_word(row: &str) -> Option<(Scope, &str)> {
    let (scope, name) = row.split_once(':')?;
    let scopes = [Scope::Worktree, Scope::Project, Scope::Everywhere];
    Some((scopes.into_iter().find(|s| word(*s) == scope)?, name))
}

/// What the row `key` wants; `None` for any other row.
pub fn of_row(key: &str) -> Option<Chosen> {
    let of = |begin: &str| of_word(key.strip_prefix(begin)?);
    if let Some((scope, name)) = of(ONE) {
        return Some(Chosen::One(scope, name.to_owned()));
    }
    if let Some((scope, _)) = of(ADD) {
        return Some(Chosen::Set(scope, None));
    }
    if let Some((scope, name)) = of(CHANGE) {
        return Some(Chosen::Set(scope, Some(name.to_owned())));
    }
    of(REMOVE).map(|(scope, name)| Chosen::Remove(scope, name.to_owned()))
}

/// Whether the name says that its value is not for everyone's eyes.
fn is_private(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASS", "PWD", "CREDENTIAL", "AUTH", "COOKIE"]
        .iter()
        .any(|part| name.contains(part))
}

impl Here {
    /// Whose the variables of `scope` are, in words; `None` where there is no such place.
    fn whose(&self, scope: Scope) -> Option<String> {
        match scope {
            Scope::Worktree => self
                .place
                .worktree
                .as_ref()
                .map(|_| format!("worktree {}", self.worktree)),
            Scope::Project => self.place.project.as_ref().map(|_| format!("project {}", self.project)),
            Scope::Everywhere => Some("all terminals".to_owned()),
        }
    }

    /// The nearest scope there is here.
    fn nearest(&self) -> Scope {
        match (&self.place.worktree, &self.place.project) {
            (Some(_), _) => Scope::Worktree,
            (None, Some(_)) => Scope::Project,
            (None, None) => Scope::Everywhere,
        }
    }

    /// `copy.variables_of`: the placeholder of the list and the rows of one, opened at this place.
    pub fn title(&self) -> String {
        format!("Variables of {}", self.whose(self.nearest()).unwrap_or_default())
    }

    /// The row that adds one for this place.
    pub fn add_row(&self) -> String {
        format!("{ADD}{}:", word(self.nearest()))
    }

    pub fn target(&self, scope: Scope, old: Option<String>) -> Option<Target> {
        let folder = match scope {
            Scope::Worktree => self.place.worktree.as_deref()?,
            Scope::Project => self.place.project.as_deref()?,
            Scope::Everywhere => "",
        };
        Some(Target {
            scope,
            table: table(scope, &self.env, folder),
            path: format!("Variable for {} ›", self.whose(scope)?),
            old,
        })
    }

    /// Those set for this place, the nearest first, then the rows that add one.
    pub fn rows(&self, variables: &Variables, windows: bool) -> Vec<PaletteItem> {
        let row = |entry: Entry<'_>| {
            let whose = self.whose(entry.scope).unwrap_or_default();
            let mut item = PaletteItem::new(
                format!("{ONE}{}:{}", word(entry.scope), entry.name),
                entry.name.to_owned(),
            );
            item.group = Group::Choices;
            item.detail = Some(match is_private(entry.name) {
                true => Cow::Borrowed("hidden"),
                false => Cow::Owned(entry.value.reveal().replace(char::is_control, " ")),
            });
            item.end = Some(Cow::Owned(match entry.covered {
                true => format!("{whose}, overridden"),
                false => whose,
            }));
            item
        };
        let set = variables.at(&self.place, windows).into_iter().map(row);
        let add = [Scope::Worktree, Scope::Project, Scope::Everywhere].into_iter();
        let add = add.filter_map(|scope| {
            let whose = self.whose(scope)?;
            Some(PaletteItem::new(
                format!("{ADD}{}:", word(scope)),
                format!("Add for {whose}…"),
            ))
        });
        set.chain(add).collect()
    }

    /// The rows of the variable `name` of `scope`.
    pub fn row_of(scope: Scope, name: &str) -> Vec<PaletteItem> {
        vec![
            PaletteItem::new(format!("{CHANGE}{}:{name}", word(scope)), format!("Edit {name}…")),
            PaletteItem::new(format!("{REMOVE}{}:{name}", word(scope)), format!("Remove {name}")),
        ]
    }

    /// The step that sets one of `scope`; with `old` it begins with what that one holds.
    pub fn step(&self, variables: &Variables, scope: Scope, old: Option<String>) -> Option<Palette> {
        let text = old.as_ref().and_then(|name| {
            let all = variables.at(&self.place, false);
            let found = all.iter().find(|entry| entry.scope == scope && entry.name == name)?;
            Some(format!("{name}={}", found.value.reveal()))
        });
        let target = self.target(scope, old)?;
        Some(Palette::text(Step::Variable(target), &text.unwrap_or_default()).noted(NOTE))
    }
}

/// The name and the value in `text`, or what is wrong with it, without the value.
pub fn parse(text: &str) -> Result<(&str, &str), String> {
    let Some((name, value)) = text.split_once('=') else {
        return Err("Write it as NAME=value".to_owned());
    };
    let name = name.trim();
    let why = refused(name).or_else(|| bad_value(value));
    match why {
        Some(why) if name.is_empty() => Err(format!("This {why}")),
        Some(why) => Err(format!("{name} {why}")),
        None => Ok((name, value)),
    }
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::variables::Secret;

    use super::*;

    fn here() -> Here {
        Here {
            env: "wsl:Ubuntu".to_owned(),
            place: Place {
                project: Some("/home/u/shop".to_owned()),
                worktree: Some("/home/u/shop.worktrees/login".to_owned()),
            },
            project: "shop".to_owned(),
            worktree: "login".to_owned(),
        }
    }

    fn variables() -> Variables {
        let mut all = Variables::default();
        all.everywhere.insert("EDITOR".to_owned(), Secret::new("nvim"));
        all.everywhere.insert("API_TOKEN".to_owned(), Secret::new("hunter2"));
        let project = [("EDITOR".to_owned(), Secret::new("code"))].into();
        all.projects.insert("/home/u/shop".to_owned(), project);
        all
    }

    #[test]
    fn the_rows_say_what_is_in_force_and_whose_it_is() {
        // AC-PAL-29
        let rows = here().rows(&variables(), false);
        let said: Vec<String> = rows
            .iter()
            .map(|row| {
                let of = |text: &Option<Cow<'static, str>>| text.clone().unwrap_or_default();
                format!("{} | {} | {}", row.title, of(&row.detail), of(&row.end))
            })
            .collect();
        assert_eq!(
            said,
            [
                "EDITOR | code | project shop",
                "API_TOKEN | hidden | all terminals",
                "EDITOR | nvim | all terminals, overridden",
                "Add for worktree login… |  | ",
                "Add for project shop… |  | ",
                "Add for all terminals… |  | ",
            ]
        );
        // A project alone has those of no worktree.
        let mut shop = here();
        shop.place.worktree = None;
        let rows = shop.rows(&variables(), false);
        assert_eq!(rows[3].title, "Add for project shop…");
        assert_eq!((rows.len(), shop.add_row()), (5, rows[3].id.to_string()));
        assert_eq!(shop.title(), "Variables of project shop");
        assert_eq!(here().title(), "Variables of worktree login");
        // Without a project there are only those for all.
        let nowhere = Here::default().rows(&Variables::default(), false);
        assert_eq!(nowhere.len(), 1);
        assert_eq!(of_row(&nowhere[0].id), Some(Chosen::Set(Scope::Everywhere, None)));
    }

    #[test]
    fn a_row_leads_to_its_step() {
        let rows = here().rows(&variables(), false);
        let Some(Chosen::One(scope, name)) = of_row(&rows[0].id) else {
            panic!("a variable's row");
        };
        let rows = Here::row_of(scope, &name);
        assert_eq!(
            of_row(&rows[1].id),
            Some(Chosen::Remove(Scope::Project, "EDITOR".to_owned()))
        );
        let Some(Chosen::Set(scope, old)) = of_row(&rows[0].id) else {
            panic!("the row that changes it");
        };
        let step = here().step(&variables(), scope, old).expect("a step");
        assert_eq!(step.query(), "EDITOR=code");
        let super::super::palette::Mode::Text(Step::Variable(target)) = step.mode() else {
            panic!("a text step");
        };
        assert_eq!(target.table, "project_variables.wsl:Ubuntu:/home/u/shop");
        assert_eq!(target.path(), "Variable for project shop ›");
        assert_eq!(of_row("wt:w_1"), None);
    }

    #[test]
    fn what_is_typed_is_a_name_and_a_value() {
        assert_eq!(parse("A = b=c"), Ok(("A", " b=c")));
        assert_eq!(parse("A="), Ok(("A", "")));
        assert_eq!(parse("A"), Err("Write it as NAME=value".to_owned()));
        assert_eq!(parse("TERM=hunter2"), Err("TERM is set by zookeepr itself".to_owned()));
        assert!(parse("=x").is_err_and(|why| why.starts_with("This is no name")));
        assert!(parse("A B=hunter2").is_err_and(|why| !why.contains("hunter2")));
    }
}
