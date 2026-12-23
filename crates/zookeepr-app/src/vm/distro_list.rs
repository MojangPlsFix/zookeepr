//! The WSL distros the app knows, and what a new reading of their registrations means while it runs (D37): which
//! left, which are new, and which ended their first-run setup. Pure: `wsl::registered` reads the registry, which
//! boots nothing.

use crate::vm::rail::{Distro, EnvState};
use crate::vm::wsl_id::same_name;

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
    /// Unregistered. A name registered again is here and in `new`.
    pub left: Vec<String>,
    /// Newly registered: drawn stopped until asked whether it runs, and not asked while it is being set up.
    pub new: Vec<String>,
    /// Known ones whose first-run setup just ended: to be asked now.
    pub set_up: Vec<String>,
}

/// Every registered distro the app knows, hidden ones included.
#[derive(Clone, Debug, Default)]
pub struct DistroList {
    distros: Vec<Distro>,
    setting_up: Vec<String>,
}

/// Distros of which none is in its first-run setup.
impl From<Vec<Distro>> for DistroList {
    fn from(distros: Vec<Distro>) -> DistroList {
        DistroList::new(distros, Vec::new())
    }
}

impl DistroList {
    /// The distros discovery found at start, and the names of those in their first-run setup.
    pub fn new(distros: Vec<Distro>, setting_up: Vec<String>) -> DistroList {
        DistroList { distros, setting_up }
    }

    pub fn distros(&self) -> &[Distro] {
        &self.distros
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
    /// state; one discovery found without a GUID (no registry then) is matched by name.
    pub fn register(&mut self, now: &[Registered]) -> Changes {
        let same = |d: &Distro, r: &Registered| {
            same_name(&d.name, &r.name) && d.guid.as_deref().is_none_or(|g| same_name(g, &r.guid))
        };
        let mut changes = Changes::default();
        self.distros.retain(|d| {
            let stays = now.iter().any(|r| same(d, r));
            if !stays {
                changes.left.push(d.name.clone());
            }
            stays
        });
        for r in now {
            let was_setting_up = self.setting_up(&r.name);
            match self.distros.iter_mut().find(|d| same(d, r)) {
                Some(d) => {
                    d.guid = Some(r.guid.clone());
                    if was_setting_up && !r.setting_up {
                        changes.set_up.push(d.name.clone());
                    }
                }
                None => {
                    self.distros.push(Distro {
                        name: r.name.clone(),
                        state: EnvState::Stopped,
                        guid: Some(r.guid.clone()),
                    });
                    changes.new.push(r.name.clone());
                }
            }
        }
        self.setting_up = now.iter().filter(|r| r.setting_up).map(|r| r.name.clone()).collect();
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registered(name: &str, guid: &str) -> Registered {
        Registered {
            name: name.into(),
            guid: guid.into(),
            setting_up: false,
        }
    }

    fn known(name: &str, guid: Option<&str>, state: EnvState) -> Distro {
        Distro {
            name: name.into(),
            state,
            guid: guid.map(Into::into),
        }
    }

    fn changes(left: &[&str], new: &[&str], set_up: &[&str]) -> Changes {
        let owned = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect();
        Changes {
            left: owned(left),
            new: owned(new),
            set_up: owned(set_up),
        }
    }

    /// AC-RAIL-23: a reading with the same registrations changes nothing; a new one joins at the end, drawn stopped;
    /// a gone one leaves; a known one keeps its state.
    #[test]
    fn distros_join_and_leave_as_registered() {
        let mut list = DistroList::from(vec![known("Ubuntu", Some("{a}"), EnvState::Connected)]);
        assert_eq!(list.register(&[registered("Ubuntu", "{A}")]), Changes::default());

        let now = [registered("Debian", "{d}"), registered("Ubuntu", "{a}")];
        assert_eq!(list.register(&now), changes(&[], &["Debian"], &[]));
        assert_eq!(
            list.distros(),
            [
                known("Ubuntu", Some("{a}"), EnvState::Connected),
                known("Debian", Some("{d}"), EnvState::Stopped),
            ]
        );

        assert_eq!(
            list.register(&[registered("Debian", "{d}")]),
            changes(&["Ubuntu"], &[], &[])
        );
        assert_eq!(list.distros(), [known("Debian", Some("{d}"), EnvState::Stopped)]);
    }

    #[test]
    fn a_later_query_sets_one_distros_state() {
        let mut list = DistroList::from(vec![
            known("Ubuntu", None, EnvState::Connected),
            known("Arch", None, EnvState::Connected),
        ]);
        list.set_state("Arch", EnvState::Stopped);
        assert_eq!(
            list.distros(),
            [
                known("Ubuntu", None, EnvState::Connected),
                known("Arch", None, EnvState::Stopped),
            ]
        );
    }

    /// AC-RAIL-23: the same name with another GUID is another distro: the old one leaves and the new one starts
    /// stopped. One found without a GUID is the same distro once the registry gives one.
    #[test]
    fn a_name_registered_again_is_a_new_distro() {
        let mut list = DistroList::from(vec![
            known("Ubuntu", Some("{a}"), EnvState::Connected),
            known("Arch", None, EnvState::Connected),
        ]);
        let now = [registered("Ubuntu", "{b}"), registered("arch", "{c}")];
        assert_eq!(list.register(&now), changes(&["Ubuntu"], &["Ubuntu"], &[]));
        assert_eq!(
            list.distros(),
            [
                known("Arch", Some("{c}"), EnvState::Connected),
                known("Ubuntu", Some("{b}"), EnvState::Stopped),
            ]
        );
    }

    /// AC-RAIL-23: a distro in its first-run setup is listed, and reported as set up once that ends, once.
    #[test]
    fn a_first_run_setup_ends_once() {
        let mut list = DistroList::default();
        let setting_up = Registered {
            setting_up: true,
            ..registered("Ubuntu", "{a}")
        };
        assert_eq!(
            list.register(std::slice::from_ref(&setting_up)),
            changes(&[], &["Ubuntu"], &[])
        );
        assert!(list.setting_up("ubuntu"));
        assert_eq!(list.register(&[setting_up]), Changes::default());
        assert_eq!(
            list.register(&[registered("Ubuntu", "{a}")]),
            changes(&[], &[], &["Ubuntu"])
        );
        assert!(!list.setting_up("Ubuntu"));
        assert_eq!(list.register(&[registered("Ubuntu", "{a}")]), Changes::default());
    }
}
