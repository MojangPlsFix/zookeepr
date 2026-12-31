//! The user's own variables in `config.toml` (AC-CONFIG-24): `[variables]` for all terminals, `[project_variables."<place>"]`
//! and `[worktree_variables."<place>"]` for those of one folder, where a place is the environment and the folder:
//! `wsl:Ubuntu:/home/u/shop`. A value may be a secret, so no problem here quotes one.

use std::collections::BTreeMap;

use toml::Value;
use toml::de::{DeTable, DeValue};
use zookeepr_proto::model::EnvId;
use zookeepr_proto::variables::{Named, Scope, Variables, bad_value, refused, same_folder, too_long};

use super::check::{IGNORED, Walk};
use super::{Config, Section, same_env};

/// The section of the variables of `scope`.
fn section(scope: Scope) -> Section {
    match scope {
        Scope::Everywhere => Section::Variables,
        Scope::Project => Section::ProjectVariables,
        Scope::Worktree => Section::WorktreeVariables,
    }
}

/// The path of the table that holds those of `scope`: for `folder` of environment `env`, where the scope is a folder's.
pub fn table(scope: Scope, env: &str, folder: &str) -> String {
    let section = section(scope).name();
    match scope {
        Scope::Everywhere => section.to_owned(),
        Scope::Project | Scope::Worktree => format!("{section}.{env}:{folder}"),
    }
}

/// The path of the table called `place` of `scope`.
pub fn table_of(scope: Scope, place: &str) -> String {
    match scope {
        Scope::Everywhere => section(scope).name().to_owned(),
        Scope::Project | Scope::Worktree => format!("{}.{place}", section(scope).name()),
    }
}

/// The parts of `place`: an environment and a folder of it.
fn split(place: &str) -> Option<(&str, &str)> {
    let colons = place.match_indices(':').map(|(at, _)| (&place[..at], &place[at + 1..]));
    let mut places = colons.filter(|(env, folder)| {
        let folder_begins = folder.starts_with(['/', '\\']) || folder.get(1..2) == Some(":");
        folder_begins && env.parse::<EnvId>().is_ok()
    });
    places.next()
}

impl Config {
    /// The variables for the terminals of environment `env`.
    pub fn variables_of(&self, env: &str) -> Variables {
        let of = |all: &BTreeMap<String, Named>| {
            let places = all.iter().filter_map(|(place, named)| Some((split(place)?, named)));
            let here = places.filter(|((at, _), named)| same_env(at, env) && !named.is_empty());
            here.map(|((_, folder), named)| (folder.to_owned(), named.clone()))
                .collect()
        };
        Variables {
            everywhere: self.variables.clone(),
            projects: of(&self.project_variables),
            worktrees: of(&self.worktree_variables),
        }
    }
}

impl Config {
    /// The place of `scope` in the file that is `folder` of `env`, as it is written there: the one whose variables terminals
    /// get where there are several, else an empty one. `windows` as in [`Variables::at`].
    pub fn written_place(&self, scope: Scope, env: &str, folder: &str, windows: bool) -> Option<(&str, &Named)> {
        let all = match scope {
            Scope::Everywhere => return None,
            Scope::Project => &self.project_variables,
            Scope::Worktree => &self.worktree_variables,
        };
        let here = all.iter().filter_map(|(place, named)| {
            let (at, its) = split(place)?;
            (same_env(at, env) && same_folder(its, folder, windows)).then_some((its, place.as_str(), named))
        });
        // The order in which `variables_of` and `Variables::at` find them.
        let first = here.min_by(|a, b| {
            let empty = a.2.is_empty().cmp(&b.2.is_empty());
            empty.then_with(|| a.0.cmp(b.0)).then_with(|| b.1.cmp(a.1))
        });
        first.map(|(_, place, named)| (place, named))
    }
}

impl Walk<'_> {
    /// The variables written in `file`, the table at `path`.
    pub(super) fn variables(&mut self, file: &DeTable<'_>, path: &str, out: &mut toml::Table) {
        // Those of all terminals are for every system.
        let folder = path.split_once('.').and_then(|(_, place)| split(place));
        let windows = folder.is_some_and(|(_, folder)| !folder.starts_with('/'));
        for (name, value) in file {
            let (at, name) = (name.span().start, name.get_ref().as_ref());
            let text = match value.get_ref() {
                DeValue::String(text) => Some(text.to_string()),
                DeValue::Integer(number) => Some(number.to_string()),
                DeValue::Boolean(flag) => Some(flag.to_string()),
                _ => None,
            };
            let wrong = match &text {
                _ if refused(name).is_some() => refused(name),
                Some(text) => bad_value(text).or_else(|| too_long(name, text, windows)),
                None if value.get_ref().is_table() => Some("is a section here, where only variables stand"),
                None => Some("must be a text in quotes"),
            };
            match (text, wrong) {
                (Some(text), None) => {
                    if let Some(why) = too_long(name, &text, cfg!(windows)).filter(|_| folder.is_none()) {
                        let what = format!("{name} {why}");
                        let path = Some(format!("{path}.{name}"));
                        self.report(at, path, what, "Terminals on Windows start without it".to_owned());
                    }
                    out.insert(name.to_owned(), Value::String(text));
                }
                (_, why) => {
                    let what = format!("{name} {}", why.unwrap_or_default());
                    self.report(at, Some(format!("{path}.{name}")), what, IGNORED.to_owned());
                }
            }
        }
    }

    /// Those of places: a table for each in `file`, the section `section`.
    pub(super) fn places(&mut self, file: &DeTable<'_>, section: &str, out: &mut toml::Table) {
        for (place, value) in file {
            let (at, place) = (place.span().start, place.get_ref().as_ref());
            let named = value.get_ref().as_table().filter(|_| split(place).is_some());
            let Some(named) = named else {
                let what = format!(
                    "\"{place}\" in [{section}] is no place: write [{section}.\"wsl:Ubuntu:/home/me/shop\"], the environment and the folder"
                );
                self.report(at, Some(section.to_owned()), what, IGNORED.to_owned());
                continue;
            };
            let mut set = toml::Table::new();
            self.variables(named, &format!("{section}.{place}"), &mut set);
            out.insert(place.to_owned(), Value::Table(set));
        }
    }
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::variables::Place;

    use super::super::{Key, change, check};
    use super::*;

    const FILE: &str = r#"
[variables]
EDITOR = "nvim"
PORT = 3000
TERM = "hunter2"
API_KEY = ["hunter2"]

[project_variables."wsl:Ubuntu:/home/u/shop"]
EDITOR = "code"

[worktree_variables."native:C:\\src\\shop"]
EDITOR = "vim"

[worktree_variables.shop]
API_KEY = "hunter2"
"#;

    #[test]
    fn a_place_is_read_with_its_environment() {
        // AC-CONFIG-24
        let checked = check(FILE, &Config::default(), &[]).expect("readable");
        let set = |env: &str, project: Option<&str>, worktree: Option<&str>| {
            let place = Place {
                project: project.map(str::to_owned),
                worktree: worktree.map(str::to_owned),
            };
            let all = checked.config.variables_of(env);
            let set = all
                .at(&place, env == "native")
                .into_iter()
                .filter(|entry| !entry.covered);
            let mut set: Vec<String> = set.map(|e| format!("{}={}", e.name, e.value.reveal())).collect();
            set.sort();
            set
        };
        assert_eq!(
            set("wsl:ubuntu", Some("/home/u/shop"), None),
            ["EDITOR=code", "PORT=3000"]
        );
        assert_eq!(
            set("wsl:Arch", Some("/home/u/shop"), None),
            ["EDITOR=nvim", "PORT=3000"]
        );
        assert_eq!(set("native", None, Some("C:\\src\\shop")), ["EDITOR=vim", "PORT=3000"]);
        // What is wrong is said without what it holds.
        let said: Vec<String> = checked.problems.iter().map(|problem| format!("{problem:?}")).collect();
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(said.iter().all(|said| !said.contains("hunter2")), "{said:?}");
        let broken = check("[variables]\nA = \"hunter2\nB = 1\n", &Config::default(), &[]).expect_err("broken");
        assert!(!format!("{broken:?}").contains("hunter2"));
    }

    #[test]
    fn a_change_finds_the_section_of_its_place() {
        let table = table(Scope::Project, "wsl:Ubuntu-22.04", "/home/u/my.shop");
        let key = Key {
            table: &table,
            name: "A",
        };
        let set = change("[app]\n", key, Some(&Value::String("1".to_owned()))).expect("set");
        assert_eq!(
            set,
            "[app]\n\n[project_variables.\"wsl:Ubuntu-22.04:/home/u/my.shop\"]\nA = \"1\"\n"
        );
        let config = check(&set, &Config::default(), &[]).expect("readable").config;
        assert_eq!(
            config.variables_of("wsl:Ubuntu-22.04").projects["/home/u/my.shop"].len(),
            1
        );
        // A section within a section stays one.
        let poll = change("", Key::at("usage.claude.poll"), Some(&Value::Boolean(false))).expect("set");
        assert_eq!(poll, "[usage.claude]\npoll = false\n");
        let gone = change(&set, key, None).expect("reset");
        assert!(
            check(&gone, &Config::default(), &[])
                .expect("readable")
                .config
                .project_variables
                .values()
                .all(BTreeMap::is_empty)
        );
    }
}
