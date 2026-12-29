//! The WSL distros of [`AppConfig`] (D37; DECISIONS "A distro is added by the user"): those the user added, which are
//! environments, and those `+` offers. Nothing here starts or enters one.

use std::sync::Arc;

use super::AppConfig;
use crate::conn::Launch;
use crate::vm::distro_list::{Added, Changes, Registered, used_before};
use crate::vm::env_snapshot::{EnvKey, Snapshots};
use crate::vm::rail::{Distro, EnvState, wsl_env_id};
use crate::vm::ui_state::{UiState, UiStore};

/// The names of the running distros, `None` when that cannot be told. Asked off the UI thread.
pub type DistroQuery = Arc<dyn Fn() -> Option<Vec<String>> + Send + Sync>;

impl AppConfig {
    /// The launch of distro `name`'s core.
    pub fn distro_launch(&self, name: &str) -> Launch {
        (self.distro_launch)(name)
    }

    /// Replaces the launch a distro shown after a reload gets.
    #[cfg(feature = "ui-test")]
    pub fn set_distro_launch(&mut self, launch: Box<dyn Fn(&str) -> Launch>) {
        self.distro_launch = launch;
    }

    /// The running-state query.
    pub fn distro_query(&self) -> DistroQuery {
        self.distro_query.clone()
    }

    /// Replaces the running-state query (tests answer for their stand-in distros).
    pub fn set_distro_query(&mut self, query: DistroQuery) {
        self.distro_query = query;
    }

    /// Every registered distro the user added (`docker-desktop*` removed, hidden ones included) with its state at start, or
    /// as a later running-state query found it ([`AppConfig::set_distro_state`]).
    pub fn distros(&self) -> &[Distro] {
        self.distros.distros()
    }

    /// The distros of this computer that are not added.
    pub fn offered(&self) -> &[Distro] {
        self.distros.offered()
    }

    /// The distros the rail does not have: the offered ones, then the hidden ones, for which it says true.
    pub fn addable(&self) -> impl Iterator<Item = (&Distro, bool)> {
        let environments = &self.config().environments;
        let hidden = self.distros().iter();
        let hidden = hidden.filter(|d| environments.is_hidden(&wsl_env_id(&d.name)));
        let offered = self.offered().iter().map(|d| (d, false));
        offered.chain(hidden.map(|d| (d, true)))
    }

    /// The distros shown: [`AppConfig::distros`] without the hidden ones (AC-RAIL-22).
    pub fn visible_distros(&self) -> Vec<Distro> {
        let environments = &self.config().environments;
        self.distros()
            .iter()
            .filter(|d| !environments.is_hidden(&wsl_env_id(&d.name)))
            .cloned()
            .collect()
    }

    /// Of the distros discovery found, those that `ui` names are added. The first start that finds any decides about those of
    /// an app from before: what the user had in use stays, the others are offered. True when that has to be saved.
    pub fn take_added(&mut self, ui: &mut UiState, store: &UiStore, unix_secs: u64) -> bool {
        let first = ui.distros.is_none();
        if first {
            ui.distros = self.first_added(self.offered(), ui, Some(store), unix_secs);
        }
        let Some(added) = &mut ui.distros else {
            return false;
        };
        self.distros.take_added(added);
        first
    }

    /// Those of `distros` that an app from before had in use; `None` while there are none to decide about.
    fn first_added(
        &self,
        distros: &[Distro],
        ui: &UiState,
        store: Option<&UiStore>,
        unix_secs: u64,
    ) -> Option<Vec<Added>> {
        let looks = &self.config().environments.looks;
        let used = |distro: &&Distro| {
            let key = EnvKey {
                id: wsl_env_id(&distro.name),
                name: distro.name.clone(),
                guid: distro.guid.clone(),
            };
            let kept = store.and_then(|store| Snapshots::default().open(store, key, unix_secs).cached);
            used_before(distro, kept.as_ref(), ui, looks)
        };
        (!distros.is_empty()).then(|| distros.iter().filter(used).map(Added::of).collect())
    }

    /// Takes over the registrations as the watcher read them ([`DistroList::register`]), also into `ui`.
    ///
    /// [`DistroList::register`]: crate::vm::distro_list::DistroList::register
    pub fn register_distros(
        &mut self,
        now: &[Registered],
        ui: &mut UiState,
        store: Option<&UiStore>,
        unix_secs: u64,
    ) -> Changes {
        if ui.distros.is_none() {
            // Discovery listed none at the start.
            let distros: Vec<Distro> = now
                .iter()
                .map(|r| Distro {
                    name: r.name.clone(),
                    state: EnvState::Stopped,
                    guid: Some(r.guid.clone()),
                })
                .collect();
            ui.distros = self.first_added(&distros, ui, store, unix_secs);
        }
        // Still nothing to decide about.
        let mut none = Vec::new();
        self.distros.register(now, ui.distros.as_mut().unwrap_or(&mut none))
    }

    /// The user adds the distro `name`, for good with `ui`; false when it is not there to add.
    pub fn add_distro(&mut self, name: &str, ui: &mut UiState) -> bool {
        let Some(distro) = self.distros.add(name) else {
            return false;
        };
        ui.distros.get_or_insert_default().push(Added::of(distro));
        true
    }

    /// The user takes the distro `name` out again; false when it is not added.
    pub fn remove_distro(&mut self, name: &str, ui: &mut UiState) -> bool {
        let Some(distro) = self.distros.remove(name) else {
            return false;
        };
        ui.distros.get_or_insert_default().retain(|added| !added.is(distro));
        true
    }

    /// Records that distro `name` was found in `state` (its bridge ended and it no longer runs).
    pub fn set_distro_state(&mut self, name: &str, state: EnvState) {
        self.distros.set_state(name, state);
    }

    /// Whether distro `name` is in its first-run setup, when it is neither asked whether it runs nor connected.
    pub fn setting_up(&self, name: &str) -> bool {
        self.distros.setting_up(name)
    }
}
