//! `Edit variables…` in the window: the list for the current worktree, or for the project or worktree in whose menu it was
//! chosen, its steps, and what they write into `config.toml` (`vm/variables.rs`).

use std::borrow::Cow;

use gpui::{Context, Window};
use toml::Value;
use zookeepr_proto::variables::{Place, VARIABLES, Variables};

use super::RootView;
use crate::ui::window::AppConfig;
use crate::vm::close::Subject;
use crate::vm::config::{ChangeError, Key};
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::palette::{Mode, Palette, Step};
use crate::vm::tree::RowKey;
use crate::vm::variables::{self, Chosen, Here, NOTE, PICK, Target};

/// The row in whose menu the list was chosen. It is meant until the list closes, whatever is current by then.
pub(super) struct Of {
    row: RowKey,
    here: Here,
}

impl Of {
    /// The list goes with it.
    pub(super) fn subject(&self) -> Subject<'_> {
        match &self.row {
            RowKey::Project(id) | RowKey::Group { project: id, .. } => Subject::Project(id),
            RowKey::Worktree(id) => Subject::Worktree(id),
        }
    }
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

    /// The current worktree.
    fn current_place(&self, cx: &gpui::App) -> Option<Here> {
        let env = self.session.as_ref()?.env();
        let worktree = self.projects.read(cx).tree().selected();
        let mut projects = env.projects().iter().map(|p| &p.project);
        let project = worktree.and_then(|w| projects.find(|p| p.id == w.project));
        Some(Here {
            env: env.spec.id.clone(),
            place: Place {
                project: project.map(|p| p.root.as_str().to_owned()),
                worktree: worktree.map(|w| w.path.as_str().to_owned()),
            },
            project: project
                .map(|p| p.alias.as_ref().unwrap_or(&p.name).clone())
                .unwrap_or_default(),
            worktree: worktree.map(|w| w.name.clone()).unwrap_or_default(),
        })
    }

    /// The project or worktree of `row`, named as the tree names it.
    fn variables_at(&self, row: &RowKey, cx: &gpui::App) -> Option<Here> {
        let env = self.session.as_ref()?.env();
        let tree = self.projects.read(cx).tree();
        let worktree = match row {
            RowKey::Worktree(id) => Some(tree.worktrees().iter().find(|w| w.id.as_str() == id)?),
            _ => None,
        };
        let id = tree.project_of(row)?;
        let project = tree.projects().iter().find(|p| p.project.id.as_str() == id)?;
        Some(Here {
            env: env.spec.id.clone(),
            place: Place {
                project: Some(project.project.root.as_str().to_owned()),
                worktree: worktree.map(|w| w.path.as_str().to_owned()),
            },
            project: tree.name_of(&RowKey::Project(id.to_owned())).to_owned(),
            worktree: worktree.map(|w| w.display_name().to_owned()).unwrap_or_default(),
        })
    }

    /// The place the open list is for, and the variables of its environment.
    fn variables_here(&self, cx: &gpui::App) -> Option<(Here, Variables, bool)> {
        let here = match &self.variables_of {
            Some(of) => of.here.clone(),
            None => self.current_place(cx)?,
        };
        let env = &self.session.as_ref()?.envs[self.env_index(&here.env)?];
        let variables = AppConfig::get(cx).config().variables_of(&here.env);
        Some((here, variables, env.windows_server()))
    }

    /// Opens the variables of the project or worktree `row`; `None`: those of the current worktree.
    pub(super) fn open_variables(&mut self, row: Option<RowKey>, window: &mut Window, cx: &mut Context<Self>) {
        self.variables_of = match row {
            Some(row) => match self.variables_at(&row, cx) {
                Some(here) => Some(Of { row, here }),
                // It is gone.
                None => return,
            },
            None => None,
        };
        self.list_variables(window, cx);
    }

    fn list_variables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((here, variables, windows)) = self.variables_here(cx) {
            let rows = here.rows(&variables, windows);
            let mut palette = Palette::open(self.variables_mode(), rows).noted(NOTE);
            if self.variables_of.is_some() {
                palette.select(&here.add_row());
            }
            self.open_palette(palette, window, cx);
        }
    }

    fn variables_mode(&self) -> Mode {
        let of = self.variables_of.as_ref();
        Mode::Variables(of.map_or(Cow::Borrowed(PICK), |of| Cow::Owned(of.here.title())))
    }

    /// Back in the list of a row once something in it changed.
    fn relist_variables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.variables_of.is_some() {
            self.list_variables(window, cx);
        }
    }

    /// A row of the list was chosen; false for any other.
    pub(super) fn variable_pick(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(chosen) = variables::of_row(key) else {
            return false;
        };
        let Some((here, variables, _)) = self.variables_here(cx) else {
            return true;
        };
        match chosen {
            Chosen::One(scope, name) => {
                self.open_palette(
                    Palette::open(self.variables_mode(), Here::row_of(scope, &name)),
                    window,
                    cx,
                );
            }
            Chosen::Set(scope, old) => {
                if let Some(step) = here.step(&variables, scope, old) {
                    self.open_text(step, false, window, cx);
                }
            }
            Chosen::Remove(scope, name) => {
                if let Some(target) = here.target(scope, None)
                    && self.write_variables(&[(&target.table, &name, None)], cx)
                {
                    self.relist_variables(window, cx);
                }
            }
        }
        true
    }

    /// `NAME=value` was typed for `target`; what is wrong with it stands under the field.
    pub(super) fn set_variable(&mut self, target: &Target, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        match variables::parse(text) {
            Ok((name, value)) => {
                let renamed = target.old.as_deref().filter(|old| *old != name);
                let mut keys = vec![(target.table.as_str(), name, Some(value))];
                keys.extend(renamed.map(|old| (target.table.as_str(), old, None)));
                if self.write_variables(&keys, cx) {
                    self.relist_variables(window, cx);
                }
            }
            Err(why) => {
                let step = Step::Variable(target.clone());
                let palette = Palette::text(step, text).noted(NOTE).refused(&why);
                self.open_text(palette, false, window, cx);
            }
        }
    }

    /// Writes them; the cores get them at once. False when that failed, which a notice says.
    fn write_variables(&mut self, keys: &[(&str, &str, Option<&str>)], cx: &mut Context<Self>) -> bool {
        let keys = keys.iter().map(|(table, name, value)| {
            let value = value.map(|value| Value::String(value.to_owned()));
            (Key { table, name }, value)
        });
        let (applied, result) = AppConfig::change_keys(cx, &keys.collect::<Vec<_>>());
        if applied {
            self.push_settings(cx);
        }
        if let Err(ChangeError::Refused(why) | ChangeError::NotSaved(why)) = result {
            self.notice = Some(Notice::new(NoticeKind::Error, format!("Not saved: {why}")));
            cx.notify();
            return false;
        }
        true
    }
}
