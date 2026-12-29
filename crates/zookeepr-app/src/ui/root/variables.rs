//! `Edit variables…` in the window: the list for the current worktree, its steps, and what they write into `config.toml`
//! (`vm/variables.rs`).

use gpui::{Context, Window};
use toml::Value;
use zookeepr_proto::variables::{Place, VARIABLES, Variables};

use super::RootView;
use crate::ui::window::AppConfig;
use crate::vm::config::{ChangeError, Key};
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::palette::{Mode, Palette, Step};
use crate::vm::variables::{self, Chosen, Here, NOTE, PICK, Target};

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

    /// The current worktree and the variables of its environment.
    fn variables_here(&self, cx: &gpui::App) -> Option<(Here, Variables, bool)> {
        let env = self.session.as_ref()?.env();
        let tree = self.projects.read(cx).tree();
        let worktree = tree.selected();
        let mut projects = env.projects().iter().map(|p| &p.project);
        let project = worktree.and_then(|w| projects.find(|p| p.id == w.project));
        let here = Here {
            env: env.spec.id.clone(),
            place: Place {
                project: project.map(|p| p.root.as_str().to_owned()),
                worktree: worktree.map(|w| w.path.as_str().to_owned()),
            },
            project: project
                .map(|p| p.alias.as_ref().unwrap_or(&p.name).clone())
                .unwrap_or_default(),
            worktree: worktree.map(|w| w.name.clone()).unwrap_or_default(),
        };
        let variables = AppConfig::get(cx).config().variables_of(&env.spec.id);
        Some((here, variables, env.windows_server()))
    }

    pub(super) fn open_variables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((here, variables, windows)) = self.variables_here(cx) {
            let rows = here.rows(&variables, windows);
            self.open_palette(Palette::open(Mode::Pick(PICK), rows).noted(NOTE), window, cx);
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
                self.open_palette(Palette::open(Mode::Pick(PICK), Here::row_of(scope, &name)), window, cx);
            }
            Chosen::Set(scope, old) => {
                if let Some(step) = here.step(&variables, scope, old) {
                    self.open_text(step, false, window, cx);
                }
            }
            Chosen::Remove(scope, name) => {
                if let Some(target) = here.target(scope, None) {
                    self.write_variables(&[(&target.table, &name, None)], cx);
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
                self.write_variables(&keys, cx);
            }
            Err(why) => {
                let step = Step::Variable(target.clone());
                let palette = Palette::text(step, text).noted(NOTE).refused(&why);
                self.open_text(palette, false, window, cx);
            }
        }
    }

    /// Writes them; the cores get them at once, and a notice says what went wrong.
    fn write_variables(&mut self, keys: &[(&str, &str, Option<&str>)], cx: &mut Context<Self>) {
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
        }
    }
}
