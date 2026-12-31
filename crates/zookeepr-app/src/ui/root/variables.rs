//! The user's own environment variables on the settings page: the places of this environment they can be for, which one is
//! shown, and what the page writes into `config.toml`, for the user's own programs too (`vm/variables.rs`,
//! `vm/settings/sheet.rs`).

use gpui::{Context, Window};
use zookeepr_proto::variables::{Place, VARIABLES};

use super::RootView;
use crate::conn::env::EnvConn;
use crate::ui::settings::SettingsView;
use crate::ui::window::AppConfig;
use crate::vm::config::ChangeError;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::settings::sheet::steps::{Done, Write};
use crate::vm::settings::sheet::{Data, Drafts};
use crate::vm::tree::RowKey;
use crate::vm::variables::{ALL, Spot};

/// What of the page outlives it.
#[derive(Default)]
pub(super) struct Shown {
    /// The place chosen last ([`Spot::id`]).
    pub(super) at: String,
    /// What was typed and could not be written.
    pub(super) drafts: [Drafts; 2],
}

fn not_saved(err: ChangeError) -> String {
    let (ChangeError::Refused(why) | ChangeError::NotSaved(why)) = err;
    format!("Not saved: {why}.")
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
        result.map_err(not_saved)
    }

    /// What the page asks for; it says at the field why something was not written, a notice once the page is gone.
    pub(super) fn write_sheet(&mut self, write: &Write, cx: &mut Context<Self>) {
        let view = self.settings().cloned();
        if let Some(view) = &view {
            view.update(cx, |view, _| view.writes(write.kind));
        }
        let result = self.save_sheet(write, cx);
        if let Some(view) = view {
            self.sync_settings(cx);
            view.update(cx, |view, cx| view.written(write, result, cx));
        } else if let Err(why) = result {
            self.say_not_saved(why, cx);
        }
    }

    fn say_not_saved(&mut self, why: String, cx: &mut Context<Self>) {
        self.notice = Some(Notice::new(NoticeKind::Error, why));
        cx.notify();
    }

    /// The page `view` goes: what is typed in it is written, or kept for the next one.
    pub(super) fn keep_sheets(&mut self, view: &mut SettingsView, cx: &mut Context<Self>) {
        for write in view.unwritten() {
            let result = self.save_sheet(&write, cx);
            if let Err(why) = &result {
                self.say_not_saved(why.clone(), cx);
            }
            view.kept(&write, result);
        }
        self.variables.drafts = view.drafts();
    }
}
