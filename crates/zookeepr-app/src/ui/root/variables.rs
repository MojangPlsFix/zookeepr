//! The user's own environment variables on the settings page: the places of this environment they can be for, which one is
//! shown, and what the page writes into `config.toml`, for the user's own programs too (`vm/variables.rs`,
//! `vm/settings/sheet.rs`).

use gpui::{Context, Window};
use zookeepr_proto::variables::{Place, VARIABLES};

use super::{RootView, programs};
use crate::conn::env::EnvConn;
use crate::ui::theme;
use crate::ui::window::AppConfig;
use crate::vm::config::{ChangeError, Program, Trigger};
use crate::vm::edit::{Edit, ProgramSave};
use crate::vm::keymap::{Chord, Key};
use crate::vm::palette::PaletteItem;
use crate::vm::settings::sheet::steps::{Done, For, Write};
use crate::vm::settings::sheet::{Data, GONE, Kind};
use crate::vm::tree::RowKey;
use crate::vm::variables::{ALL, Spot};

/// The place the page shows, chosen last ([`Spot::id`]).
#[derive(Default)]
pub(super) struct Shown {
    pub(super) at: String,
}

/// The rows of the menu of an entry of the settings' lists.
const ENTRY_EDIT: &str = "entry.edit";
const ENTRY_REMOVE: &str = "entry.remove";

fn why(err: ChangeError) -> String {
    match err {
        ChangeError::Refused(why) => format!("{why}."),
        ChangeError::NotSaved(why) => format!("Not saved: {why}."),
    }
}

fn program_edit(program: Option<&Program>) -> Option<Edit> {
    Some(Edit::program(program, &theme::ICONS_WITH_DEFAULT, &theme::SWATCHES))
}

impl RootView {
    /// Whether there is a file for them and the core at hand gives them to its terminals; one without a connection takes them
    /// when it has one.
    pub(super) fn has_variables(&self, cx: &gpui::App) -> bool {
        let old = self.session.as_ref().is_some_and(|s| {
            let env = s.env();
            env.state.accepts_input() && !env.has_feature(VARIABLES)
        });
        cx.has_global::<AppConfig>() && self.session.is_some() && !old
    }

    /// All terminals, then the projects of the environment as the tree has them, each with its worktrees.
    pub(super) fn variable_places(&self, cx: &gpui::App) -> Vec<Spot> {
        let env = self.session.as_ref().map(|s| s.env());
        let mut spots = vec![Spot {
            windows: env.is_some_and(EnvConn::on_windows),
            ..Spot::default()
        }];
        let Some(env) = env else { return spots };
        let tree = self.projects.read(cx).tree();
        for project in tree.projects().iter().map(|p| &p.project) {
            let own = Spot {
                id: Self::place_id(&env.spec.id, &RowKey::Project(project.id.to_string())),
                env: env.spec.id.clone(),
                project: tree.name_of(&RowKey::Project(project.id.to_string())).to_owned(),
                worktree: String::new(),
                place: Place {
                    project: Some(project.root.as_str().to_owned()),
                    worktree: None,
                },
                windows: env.on_windows(),
            };
            let worktrees = tree.worktrees().iter().filter(|w| w.project == project.id);
            let worktrees = worktrees.map(|w| Spot {
                id: Self::place_id(&env.spec.id, &RowKey::Worktree(w.id.to_string())),
                worktree: w.display_name().to_owned(),
                place: Place {
                    worktree: Some(w.path.as_str().to_owned()),
                    ..own.place.clone()
                },
                ..own.clone()
            });
            let worktrees: Vec<Spot> = worktrees.collect();
            spots.push(own);
            spots.extend(worktrees);
        }
        spots
    }

    fn place_id(env: &str, row: &RowKey) -> String {
        match row {
            RowKey::Project(id) | RowKey::Group { project: id, .. } => format!("{env}|project:{id}"),
            RowKey::Worktree(id) => format!("{env}|worktree:{id}"),
        }
    }

    /// What is in force at the place shown, one of `places`.
    pub(super) fn variables_shown(&self, places: &[Spot], cx: &gpui::App) -> Data {
        let config = AppConfig::get(cx);
        let locked = config.loader().broken().is_some();
        let spot = places.iter().find(|spot| spot.id == self.variables.at);
        debug_assert!(spot.is_some(), "the place was settled");
        spot.map_or_else(Data::default, |spot| {
            spot.data(&config.config().variables_of(&spot.env), locked)
        })
    }

    /// A place that is gone, or of another environment, gives way to all terminals.
    pub(super) fn settle_variables(&mut self, cx: &gpui::App) {
        let at = &self.variables.at;
        if at != ALL && !self.variable_places(cx).iter().any(|spot| spot.id == *at) {
            self.variables.at = ALL.to_owned();
        }
    }

    /// The tree has other projects or worktrees: the open page offers those.
    pub(super) fn variable_places_changed(&mut self, cx: &mut Context<Self>) {
        self.sync_settings(cx);
    }

    /// The place `id` was chosen on the page.
    pub(super) fn show_variables_of(&mut self, id: &str, cx: &mut Context<Self>) {
        id.clone_into(&mut self.variables.at);
        self.sync_settings(cx);
    }

    /// Opens the page at the variables of the project or worktree `row`; `None`: at those of the current worktree.
    pub(super) fn open_variables(&mut self, row: Option<RowKey>, window: &mut Window, cx: &mut Context<Self>) {
        let current = || {
            let worktree = self.projects.read(cx).tree().selected()?;
            Some(RowKey::Worktree(worktree.id.to_string()))
        };
        let env = self.session.as_ref().map(|s| s.env().spec.id.clone());
        let row = row.or_else(current);
        self.variables.at = match (env, row) {
            (Some(env), Some(row)) => Self::place_id(&env, &row),
            _ => ALL.to_owned(),
        };
        self.settle_variables(cx);
        self.sync_settings(cx);
        self.open_settings(window, cx);
        if let Some(view) = self.settings().cloned() {
            view.update(cx, |view, cx| view.show_variables(window, cx));
        }
    }

    /// Makes the change; the cores have it at once.
    fn save_sheet(&mut self, write: &Write, cx: &mut Context<Self>) -> Result<Done, String> {
        let (applied, result) = AppConfig::change_sheet(cx, write);
        if applied {
            self.push_settings(cx);
        }
        self.sync_settings(cx);
        result.map_err(why)
    }

    /// `Remove`, `Paste .env` or `Undo` of the page.
    pub(super) fn write_sheet(&mut self, write: &Write, cx: &mut Context<Self>) {
        let result = self.save_sheet(write, cx);
        if let Some(view) = self.settings().cloned() {
            view.update(cx, |view, cx| view.written(write, result, cx));
        }
    }

    /// The Edit window of the entry `name` of the page's list `kind`, or of a new one.
    pub(super) fn edit_entry(&mut self, kind: Kind, name: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let edit = match kind {
            Kind::Variables => {
                let data = self.variables_shown(&self.variable_places(cx), cx);
                let line = name.map(|name| data.lines.iter().find(|line| line.name == name));
                match line {
                    _ if data.locked => None,
                    Some(None) => None,
                    line => Some(Edit::variable(&data, line.flatten())),
                }
            }
            Kind::Programs if AppConfig::get(cx).loader().broken().is_some() => None,
            Kind::Programs => match name.map(|name| programs::named(name, cx)) {
                Some(Err(_)) => None,
                Some(Ok(program)) => program_edit(Some(&program)),
                None => program_edit(None),
            },
        };
        if let Some(edit) = edit {
            self.show_edit(edit, window, cx);
        }
    }

    /// The menu of the entry `name`.
    pub(super) fn open_entry_menu(&mut self, kind: Kind, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.settings() else { return };
        let sheet = view.read(cx).sheet(kind);
        let mut items = Vec::new();
        if !sheet.data().locked {
            items.push(PaletteItem::new(ENTRY_EDIT, "Edit…").chord(Some(Chord::bare(Key::Enter))));
            if sheet.remove(name).is_some() {
                items.push(PaletteItem::new(ENTRY_REMOVE, "Remove").chord(Some(Chord::bare(Key::Delete))));
            }
        }
        if self.open_menu(name, items, 0, window, cx) {
            self.menu_entry = Some((kind, name.to_owned()));
        }
    }

    /// A row of that menu; false for any other.
    pub(super) fn pick_entry(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((kind, name)) = self.menu_entry.clone() else {
            return false;
        };
        match id {
            ENTRY_EDIT => self.edit_entry(kind, Some(&name), window, cx),
            ENTRY_REMOVE => {
                if let Some(view) = self.settings().cloned() {
                    view.update(cx, |view, cx| view.remove_entry(kind, &name, cx));
                }
            }
            _ => return false,
        }
        true
    }

    /// The button of the Edit window of a variable: it closes, or says why nothing was written.
    pub(super) fn save_variable(&mut self, write: &Write, window: &mut Window, cx: &mut Context<Self>) {
        let For::Put { name, .. } = &write.of else { return };
        // Its project or worktree may have gone meanwhile.
        let here = self.selected_env() == Some(write.spot.env.as_str());
        let gone = here && !self.variable_places(cx).iter().any(|spot| spot.id == write.spot.id);
        let result = if gone {
            Err(GONE[1].replace("{place}", &write.spot.label()))
        } else {
            self.save_sheet(write, cx).map(drop)
        };
        self.entry_saved(Kind::Variables, name, result, window, cx);
    }

    /// Likewise of a program.
    pub(super) fn save_program(&mut self, save: &ProgramSave, window: &mut Window, cx: &mut Context<Self>) {
        // What he left as it was is as the file has it now, not as it was last read.
        if AppConfig::reload(cx, Trigger::Focus) {
            self.push_settings(cx);
        }
        let edit = save.over(programs::own(cx));
        let (applied, result) = AppConfig::change_program(cx, &edit);
        if applied {
            self.push_settings(cx);
        }
        self.sync_settings(cx);
        self.entry_saved(Kind::Programs, &save.to.name, result.map_err(why), window, cx);
    }

    fn entry_saved(
        &mut self,
        kind: Kind,
        name: &str,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(why) = result {
            if let Some(modal) = self.edit_modal().cloned() {
                modal.update(cx, |modal, cx| modal.refuse(why, window, cx));
            }
            return;
        }
        if let Some(view) = self.settings().cloned() {
            view.update(cx, |view, cx| view.show_entry(kind, name, cx));
        }
        self.end_edit(window, cx);
    }
}
