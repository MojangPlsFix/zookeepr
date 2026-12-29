//! The WSL distros the app knows: those the user added, which are its environments, and the others of this computer, which
//! are only offered to him (DECISIONS "A distro is added by the user"). And what a new reading of the registrations means
//! while the app runs (D37): which left, which are new, and which ended their first-run setup. Pure: `wsl::registered` reads
//! the registry, which boots nothing.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::vm::config::same_env;
use crate::vm::env_look::Look;
use crate::vm::env_snapshot::Content;
use crate::vm::rail::{Distro, EnvState, wsl_env_id};
use crate::vm::ui_state::UiState;
use crate::vm::wsl_id::same_name;

/// A distro the user added, as `ui.json` keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Added {
    pub name: String,
    /// The registration's GUID; `None` when it was added without a registry to read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guid: Option<String>,
}

impl Added {
    pub fn of(distro: &Distro) -> Added {
        Added {
            name: distro.name.clone(),
            guid: distro.guid.clone(),
        }
    }

    /// Whether `distro` is the one that was added: a renamed one is, another one registered under the name is not.
    pub fn is(&self, distro: &Distro) -> bool {
        match (&self.guid, &distro.guid) {
            (Some(own), Some(guid)) => same_name(own, guid),
            _ => same_name(&self.name, &distro.name),
        }
    }
}

/// Whether the user had `distro` in use in an app from before he added distros himself, which connected every one that
/// ran. `kept` is what that app kept of it, and it kept a file for every distro it knew: without one it never met this
/// registration. Lists come only from a core; the rest is what he did himself.
pub fn used_before(distro: &Distro, kept: Option<&Content>, ui: &UiState, looks: &BTreeMap<String, Look>) -> bool {
    let id = wsl_env_id(&distro.name);
    let this = |other: &String| same_env(other, &id);
    kept.is_some_and(|kept| {
        !kept.projects.is_empty()
            || !kept.tabs.is_empty()
            || ui.selected_env.as_ref().is_some_and(this)
            || ui.selection.keys().any(this)
            || ui.command_told.iter().any(this)
            || looks.keys().any(this)
    })
}

/// One installed registration (`docker-desktop*` left out).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registered {
    pub name: String,
    /// The registration's GUID: a name registered again has another.
    pub guid: String,
    /// `wsl --install` registered it and its first-run setup (the user's name and password) has not ended: until
    /// then its default user is root.
    pub setting_up: bool,
}

/// What one reading changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Added ones that were unregistered. A renamed one is here and, under its new name, in `new`.
    pub left: Vec<String>,
    /// Added ones that are listed now: drawn stopped until asked whether they run, and not asked while they are being set
    /// up.
    pub new: Vec<String>,
    /// Added ones whose first-run setup just ended: to be asked now.
    pub set_up: Vec<String>,
    /// Other distros can be added than before.
    pub offered: bool,
}

/// Every registered distro the app knows, hidden ones included.
#[derive(Clone, Debug, Default)]
pub struct DistroList {
    /// Those the user added.
    distros: Vec<Distro>,
    /// The others: nothing connects or starts them.
    offered: Vec<Distro>,
    setting_up: Vec<String>,
}

/// Distros that are added, of which none is in its first-run setup.
impl From<Vec<Distro>> for DistroList {
    fn from(distros: Vec<Distro>) -> DistroList {
        DistroList::new(distros, Vec::new())
    }
}

impl DistroList {
    /// These distros, all of them added, and the names of those in their first-run setup.
    pub fn new(distros: Vec<Distro>, setting_up: Vec<String>) -> DistroList {
        DistroList {
            distros,
            offered: Vec::new(),
            setting_up,
        }
    }

    /// The distros discovery found at start: none is added until [`DistroList::take_added`] says which are.
    pub fn found(distros: Vec<Distro>, setting_up: Vec<String>) -> DistroList {
        DistroList {
            distros: Vec::new(),
            offered: distros,
            setting_up,
        }
    }

    /// The offered ones that `added` names are added; it follows a distro that was renamed.
    pub fn take_added(&mut self, added: &mut [Added]) {
        for distro in std::mem::take(&mut self.offered) {
            match added.iter_mut().find(|a| a.is(&distro)) {
                Some(entry) => {
                    *entry = Added::of(&distro);
                    self.distros.push(distro);
                }
                None => self.offered.push(distro),
            }
        }
    }

    /// The distros the user added.
    pub fn distros(&self) -> &[Distro] {
        &self.distros
    }

    /// The distros of this computer that he did not.
    pub fn offered(&self) -> &[Distro] {
        &self.offered
    }

    /// The user adds the offered distro `name`; `None` when there is none.
    pub fn add(&mut self, name: &str) -> Option<&Distro> {
        let at = self.offered.iter().position(|d| same_name(&d.name, name))?;
        self.distros.push(self.offered.remove(at));
        self.distros.last()
    }

    /// The user takes the distro `name` out again; `None` when it is not added.
    pub fn remove(&mut self, name: &str) -> Option<&Distro> {
        let at = self.distros.iter().position(|d| same_name(&d.name, name))?;
        self.offered.push(self.distros.remove(at));
        self.offered.last()
    }

    pub fn set_state(&mut self, name: &str, state: EnvState) {
        if let Some(d) = self.distros.iter_mut().find(|d| d.name == name) {
            d.state = state;
        }
    }

    /// Whether distro `name` was in its first-run setup at the latest reading.
    pub fn setting_up(&self, name: &str) -> bool {
        self.setting_up.iter().any(|n| same_name(n, name))
    }

    /// Takes over the registrations as they are `now`. A known distro stays where it is in the list and keeps its
    /// state; one discovery found without a GUID (no registry then) is matched by name. A new one is offered, unless `added`
    /// names it (it was renamed, or discovery could not list it); an unregistered one leaves `added` too.
    pub fn register(&mut self, now: &[Registered], added: &mut Vec<Added>) -> Changes {
        let same = |d: &Distro, r: &Registered| {
            same_name(&d.name, &r.name) && d.guid.as_deref().is_none_or(|g| same_name(g, &r.guid))
        };
        let mut changes = Changes::default();
        self.distros.retain(|d| {
            let stays = now.iter().any(|r| same(d, r));
            if !stays {
                let renamed = d
                    .guid
                    .as_deref()
                    .is_some_and(|g| now.iter().any(|r| same_name(g, &r.guid)));
                if !renamed {
                    added.retain(|a| !a.is(d));
                }
                changes.left.push(d.name.clone());
            }
            stays
        });
        let offered = self.offered.len();
        self.offered.retain(|d| now.iter().any(|r| same(d, r)));
        changes.offered = self.offered.len() != offered;
        for r in now {
            if let Some(d) = self.distros.iter_mut().find(|d| same(d, r)) {
                d.guid = Some(r.guid.clone());
                if self.setting_up.iter().any(|n| same_name(n, &r.name)) && !r.setting_up {
                    changes.set_up.push(d.name.clone());
                }
            } else if let Some(d) = self.offered.iter_mut().find(|d| same(d, r)) {
                d.guid = Some(r.guid.clone());
            } else {
                let distro = Distro {
                    name: r.name.clone(),
                    state: EnvState::Stopped,
                    guid: Some(r.guid.clone()),
                };
                if added.iter().any(|a| a.is(&distro)) {
                    self.distros.push(distro);
                    changes.new.push(r.name.clone());
                } else {
                    self.offered.push(distro);
                    changes.offered = true;
                }
            }
        }
        for d in &self.distros {
            if let Some(entry) = added.iter_mut().find(|a| a.is(d)) {
                *entry = Added::of(d);
            }
        }
        self.setting_up = now.iter().filter(|r| r.setting_up).map(|r| r.name.clone()).collect();
        changes
    }
}

#[cfg(test)]
#[path = "distro_list_tests.rs"]
mod tests;
