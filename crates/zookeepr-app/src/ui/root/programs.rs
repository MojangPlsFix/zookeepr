//! The user's own programs (`[[programs]]` of `config.toml`): their rows in the new-tab menu, their tabs, and what an
//! agent does with them (`zookeepr program …`).

use gpui::{Context, Window};
use zookeepr_proto::app_ask::{ProgramRemoved, ProgramRow};
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::model::Icon;

use super::RootView;
use super::app_asks::refused;
use crate::conn::env::{Dress, EnvConn};
use crate::conn::env_file_path;
use crate::ui::window::AppConfig;
use crate::vm::app_asks;
use crate::vm::config::{ChangeError, Program, ProgramEdit, Trigger};
use crate::vm::env_look::{EnvEdit, Look};
use crate::vm::palette::PaletteItem;
use crate::vm::{jump, programs, tabs as tabs_vm};

/// The programs of the file.
pub(super) fn own(cx: &gpui::App) -> &[Program] {
    cx.try_global::<AppConfig>()
        .map_or(&[], |config| &config.config().programs)
}

/// How an agent reads `program`.
fn row(program: &Program) -> ProgramRow {
    ProgramRow {
        name: program.name.clone(),
        icon: program.icon.clone(),
        color: program.color.clone(),
    }
}

/// The programs for an agent.
pub(super) fn rows(cx: &gpui::App) -> Vec<ProgramRow> {
    own(cx).iter().map(row).collect()
}

/// The program an agent calls `name`.
pub(super) fn named(name: &str, cx: &gpui::App) -> Result<Program, ErrorBody> {
    let own = own(cx);
    let program = own.iter().find(|program| program.name == name);
    program.cloned().ok_or_else(|| {
        let names: Vec<&str> = own.iter().map(|program| program.name.as_str()).collect();
        app_asks::no_program(name, &names)
    })
}

/// The name, icon and colour of `program` as `terminal.new` takes them there: a picture is one of this computer, which a distro reads
/// at another path and a server not at all.
pub(super) fn dress_in(program: &Program, conn: &EnvConn) -> Dress {
    let icon = match program.look().icon() {
        Some(Icon::Image(_)) if !conn.takes_picture() => None,
        Some(Icon::Image(path)) => {
            let root = super::paste::automount_root(conn);
            Some(env_file_path(path.as_str(), &conn.spec.id, root))
        }
        _ => program.icon.clone(),
    };
    Dress {
        name: Some(program.name.clone()),
        icon,
        color: program.color.clone(),
    }
}

fn typed(name: &str, command: Vec<String>) -> Result<Program, ErrorBody> {
    Program::new(name, command).map_err(|why| refused(ChangeError::Refused(why)))
}

impl RootView {
    /// The new-tab menu's rows: `entries`, then the user's own programs.
    pub(super) fn chooser_items(&self, entries: &[tabs_vm::ChooserEntry], cx: &gpui::App) -> Vec<PaletteItem> {
        let mut items = jump::harness_items(entries, &self.keymap);
        items.extend(programs::rows(own(cx), &self.keymap));
        items
    }

    /// The new-tab menu for the programs the selected environment has now.
    pub(super) fn choose_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let entries = tabs_vm::chooser_entries(s.env().harnesses());
        if let Some(chooser) = tabs_vm::Chooser::new(entries, self.ui.new_tab_kind()) {
            self.open_chooser(chooser, window, cx);
        }
    }

    /// A new tab of the user's program `name` in the current worktree; false when the file has none of that name. One
    /// that cannot start says so like any other tab ([`crate::vm::remove::spawn_failed`]).
    pub(super) fn start_program(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(program) = own(cx).iter().find(|p| p.name == name).cloned() else {
            return false;
        };
        if let Some(path) = self.new_tab_worktree(window, cx) {
            self.open_program_tab(Some(&path), &program.command, Some(&program), window, cx);
        }
        true
    }

    fn change_program(&mut self, edit: &ProgramEdit, cx: &mut Context<Self>) -> Result<(), ErrorBody> {
        let (applied, result) = AppConfig::change_program(cx, edit);
        if applied {
            self.push_settings(cx);
        }
        result.map_err(refused)
    }

    /// The program called `name` in the file as it is now: the user reads what an agent changed about it.
    fn program_now(&mut self, name: &str, cx: &mut Context<Self>) -> Result<Program, ErrorBody> {
        if AppConfig::reload(cx, Trigger::Focus) {
            self.push_settings(cx);
        }
        named(name, cx)
    }

    /// Adds a program for `who`. It starts nothing.
    pub(super) fn add_program_for_agent(
        &mut self,
        name: &str,
        command: Vec<String>,
        look: &EnvEdit,
        who: &str,
        cx: &mut Context<Self>,
    ) -> Result<ProgramRow, ErrorBody> {
        let program = typed(name, command)?.with_look(look.of(&Look::default()));
        self.change_program(&ProgramEdit::Add(program.clone()), cx)?;
        self.tell_change(app_asks::program_added(who, &program.name, &program.line()));
        Ok(row(&program))
    }

    /// Gives the program `name` the new name and command of `to` and the look of `look`, as far as they have them.
    pub(super) fn edit_program_for_agent(
        &mut self,
        name: &str,
        to: (Option<String>, Option<Vec<String>>),
        look: &EnvEdit,
        who: &str,
        cx: &mut Context<Self>,
    ) -> Result<ProgramRow, ErrorBody> {
        let old = self.program_now(name, cx)?;
        let (name, command) = to;
        let new = typed(
            name.as_deref().unwrap_or(&old.name),
            command.unwrap_or_else(|| old.command.clone()),
        )?
        .with_look(look.of(&old.look()));
        let edit = ProgramEdit::Change {
            name: old.name.clone(),
            to: new.clone(),
        };
        self.change_program(&edit, cx)?;
        if new.name != old.name {
            self.tell_change(app_asks::program_renamed(who, &old.name, &new.name));
        }
        if new.command != old.command {
            let lines = (&*old.line(), &*new.line());
            self.tell_change(app_asks::program_changed(who, &new.name, lines));
        }
        if new.look() != old.look() {
            self.tell_change(app_asks::program_looks(who, &new.name));
        }
        Ok(row(&new))
    }

    pub(super) fn remove_program_for_agent(
        &mut self,
        name: &str,
        who: &str,
        cx: &mut Context<Self>,
    ) -> Result<ProgramRemoved, ErrorBody> {
        let old = self.program_now(name, cx)?;
        self.change_program(&ProgramEdit::Remove(old.name.clone()), cx)?;
        self.tell_change(app_asks::program_removed(who, &old.name, &old.line()));
        Ok(ProgramRemoved { removed: old.name })
    }
}
