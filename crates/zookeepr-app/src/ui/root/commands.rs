//! The root's action ids (D29): running a palette or keymap action, whether one applies now, and the tree row
//! actions.

use crate::ui::root::front::Wants;
use gpui::{Context, Window};
use zookeepr_proto::usage::USAGE_REFRESH;

use super::agents::{AGENT_MARK_UNREAD, AGENT_NEXT_BLOCKED, AGENTS_FOCUS, AGENTS_MARK_READ, PANEL_RESET_SECTIONS};
use super::comment_actions;
use super::editing;
use super::file_actions::{self, EDIT_COPY};
use super::flows;
use super::programs::own;
use super::search::SESSION_GOTO;
use super::servers;
use super::tab_menu::{AGENT_RESTART, TAB_CLOSE_OTHERS, TAB_COPY_PATH, TAB_PIN, TAB_TO_WORKTREE};
use super::terminal_actions::TERMINAL_CLEAR;
use super::trail::{BACK, FORWARD};
use super::{
    AGENTS_INSTALL_ALL, CONFIG_OPEN, CONFIG_RELOAD, CORE_STOP, ERRORS_OPEN, FULL_SCREEN, LOGS_OPEN, PANEL_RESET_WIDTH,
    PANEL_SEARCH, PROJECT_ADD, PROJECT_MOVE_DOWN, PROJECT_MOVE_UP, PROJECT_UNDO_REMOVE, RootView, SETTINGS_OPEN,
    SIDEBAR_FOCUS, SIDEBAR_TOGGLE, SKILLS_OPEN, TAB_CLOSE, TAB_CLOSED, TAB_MOVE_LEFT, TAB_MOVE_RIGHT, TAB_NEW,
    TAB_NEXT, TAB_PREV, TAB_RENAME, TAB_REOPEN, WORKTREE_CREATE, WORKTREE_MOVE_DOWN, WORKTREE_MOVE_UP, WORKTREE_NEXT,
    WORKTREE_PREV,
};
use crate::ui::actions;
use crate::ui::window::AppConfig;
use crate::vm::config::Trigger;
use crate::vm::env_chooser::{Chooser, Command};
use crate::vm::find::EDIT_FIND;
use crate::vm::jump;
use crate::vm::metrics::{ZoomAction, ZoomPick, ZoomTarget};
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::palette::{Mode, Palette};
use crate::vm::programs;
use crate::vm::scroll_step::ScrollStep;
use crate::vm::setup::Plan;
use crate::vm::tabs::{self as tabs_vm, Move};
use crate::vm::trail::Way;
use crate::vm::update;
use crate::vm::variables;

impl RootView {
    /// Runs action `id` when [`RootView::handles`] accepts it; true when it ran.
    pub fn run_action(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.note_row(window, cx);
        self.run_noted(id, window, cx)
    }

    /// [`Self::run_action`] of a row of the palette or a menu: it is about what the keyboard was on when that opened.
    pub(super) fn run_noted(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A quick-launch chord of a program that is not on PATH opens the chooser (AC-TABS-25): it runs while
        // the palette lists the action only for available programs.
        if let Some(harness) = jump::launch_harness(id)
            && self.session.is_some()
        {
            self.quick_launch(harness, window, cx);
            return true;
        }
        if let Some(name) = programs::of_action(id) {
            return self.session.is_some() && self.start_program(name, window, cx);
        }
        if !self.handles(id, cx) {
            return false;
        }
        if let Some(action) = ZoomAction::from_id(id) {
            if self.files_page_shown() && self.zoom_pages(action, cx) {
                return true;
            }
            self.change_zoom(cx, |zoom| zoom.apply(ZoomTarget::Terminal, action));
            return true;
        }
        if let Some(pick) = ZoomPick::from_id(id) {
            self.change_zoom(cx, |zoom| zoom.set(pick.target, pick.step));
            return true;
        }
        if self.files_page_shown() && self.page_action(id, window, cx) {
            return true;
        }
        if let Some(step) = ScrollStep::from_action(id) {
            // A covered terminal is not there to scroll.
            if !self.terminal_covered()
                && let Some(view) = self.active_tab().and_then(|tab| self.terminal_view(tab))
            {
                view.update(cx, |view, cx| view.scroll_step(step, cx));
            }
            return true;
        }
        if id == EDIT_FIND {
            if !self.terminal_covered()
                && let Some(view) = self.active_tab().and_then(|tab| self.terminal_view(tab))
            {
                view.update(cx, |view, cx| view.open_find(window, cx));
            }
            return true;
        }
        match id {
            actions::PALETTE_OPEN => {
                let chooser = match &self.session {
                    Some(s) => Chooser::new(&s.rail.read(cx).model().envs),
                    None => Chooser::new(&[]),
                };
                let mut items = actions::command_items_with_envs(&self.keymap, &chooser, &|id| self.handles(id, cx));
                self.name_switches(&mut items, cx);
                if let Some(s) = &self.session {
                    programs::add_actions(&mut items, own(cx), &self.keymap);
                    items.extend(jump::worktree_items(
                        s.env().projects(),
                        &s.env().listed_worktrees(),
                        self.projects.read(cx).status(),
                    ));
                }
                let palette = Palette::open(Mode::Commands, items).last_used(&self.ui.last_used);
                self.open_palette(palette, window, cx);
                self.chooser = Some(chooser);
            }
            SETTINGS_OPEN => self.open_settings(window, cx),
            CONFIG_OPEN => match AppConfig::get(cx).config_path() {
                Ok(path) => cx.open_with_system(&path),
                Err(e) => {
                    tracing::error!(shown = true, error = %e, "the config file cannot be opened");
                    self.notice = Some(Notice::new(
                        NoticeKind::Error,
                        format!("Could not open the config file: {e}"),
                    ));
                    cx.notify();
                }
            },
            CONFIG_RELOAD => {
                if AppConfig::reload(cx, Trigger::Action) {
                    self.push_settings(cx);
                }
                // He asked for it: at once, also under a held press.
                self.take_config(cx);
            }
            SIDEBAR_TOGGLE => self.toggle_panel(cx),
            SIDEBAR_FOCUS => self.focus_tree(window, cx),
            PANEL_SEARCH => self.focus_filter(window, cx),
            BACK => self.go(Way::Back, window, cx),
            FORWARD => self.go(Way::Forward, window, cx),
            WORKTREE_NEXT | WORKTREE_PREV => {
                self.chose();
                self.projects.update(cx, |p, cx| p.step(id == WORKTREE_NEXT, cx));
            }
            PROJECT_MOVE_UP => self.move_row(true, false, cx),
            PROJECT_MOVE_DOWN => self.move_row(true, true, cx),
            WORKTREE_MOVE_UP => self.move_row(false, false, cx),
            WORKTREE_MOVE_DOWN => self.move_row(false, true, cx),
            PANEL_RESET_WIDTH => self.reset_panel_width(cx),
            PANEL_RESET_SECTIONS => self.reset_sections(cx),
            SESSION_GOTO => self.open_search(window, cx),
            AGENTS_FOCUS => self.focus_agents(window, cx),
            FULL_SCREEN => window.toggle_fullscreen(),
            AGENT_NEXT_BLOCKED => self.next_waiting(window, cx),
            AGENTS_MARK_READ => self.mark_all_read(cx),
            AGENT_MARK_UNREAD => self.mark_unread(cx),
            TAB_PIN => self.pin_tab(cx),
            TAB_CLOSE_OTHERS | TAB_COPY_PATH | TAB_TO_WORKTREE => self.run_tab(id, window, cx),
            AGENT_RESTART => self.restart_agent(window, cx),
            PROJECT_ADD => self.open_add_project(window, cx),
            PROJECT_UNDO_REMOVE => {
                if let Some(removed) = self.removed.clone() {
                    self.undo_removal(&removed, cx);
                }
            }
            WORKTREE_CREATE => self.open_new_worktree(window, cx),
            LOGS_OPEN => self.open_logs(cx),
            update::CHECK => self.check_updates_by_hand(cx),
            SKILLS_OPEN => self.open_skills(window, cx),
            ERRORS_OPEN => self.open_errors(window, cx),
            AGENTS_INSTALL_ALL => self.run_setup(Plan::All, cx),
            USAGE_REFRESH => self.reload_usage(cx),
            CORE_STOP => self.quit(cx),
            TERMINAL_CLEAR => self.clear_terminal(cx),
            TAB_NEW => {
                if let Some(s) = &self.session {
                    s.tabs.update(cx, |tabs, cx| tabs.new_tab(cx));
                }
            }
            TAB_CLOSE => {
                if let Some(id) = self.named_tab().map(str::to_owned) {
                    self.close_tab(&id, window, cx);
                }
            }
            variables::OPEN => self.open_variables(self.menu_row.clone(), window, cx),
            TAB_REOPEN if self.reopens_page(cx) => self.reopen_page(window, cx),
            TAB_REOPEN => self.reopen_tab(None, window, cx),
            TAB_CLOSED => self.list_closed(window, cx),
            TAB_NEXT => self.cycle_tab(true, window, cx),
            TAB_PREV => self.cycle_tab(false, window, cx),
            TAB_RENAME => self.edit_tab(window, cx),
            TAB_MOVE_LEFT => self.move_tab(Move::Left, cx),
            TAB_MOVE_RIGHT => self.move_tab(Move::Right, cx),
            id if file_actions::is_file(id) => self.run_file(id, window, cx),
            id if comment_actions::is_comment(id) => self.run_comment(id, window, cx),
            id if editing::is_edit(id) => return self.run_edit(id, window, cx),
            id if flows::is_flow(id) => return self.run_flow(id, window, cx),
            id if servers::is_server(id) => self.run_server(id, window, cx),
            // An id `handles` accepts but no arm runs; `every_palette_row_runs` keeps listed rows off it.
            _ => return false,
        }
        true
    }

    /// Whether [`RootView::run_action`] runs `id` now; the palettes list exactly these actions, and those of the user's
    /// own programs beside them.
    /// Always: the palette, panel, tree, zoom, Add project and logs actions; with the [`AppConfig`] global the
    /// config actions; once connected the search and the tab, worktree and quit actions.
    pub fn handles(&self, id: &str, cx: &gpui::App) -> bool {
        if ZoomAction::from_id(id).is_some() || ZoomPick::from_id(id).is_some() {
            return true;
        }
        if ScrollStep::from_action(id).is_some() || id == EDIT_FIND {
            return self.session.is_some();
        }
        match id {
            actions::PALETTE_OPEN
            | SIDEBAR_TOGGLE
            | SIDEBAR_FOCUS
            | PANEL_SEARCH
            | WORKTREE_NEXT
            | WORKTREE_PREV
            | PROJECT_MOVE_UP
            | PROJECT_MOVE_DOWN
            | WORKTREE_MOVE_UP
            | WORKTREE_MOVE_DOWN
            | PANEL_RESET_WIDTH
            | PANEL_RESET_SECTIONS
            | PROJECT_ADD
            | FULL_SCREEN
            | ERRORS_OPEN
            | LOGS_OPEN => true,
            BACK => self.can_go(Way::Back, cx),
            FORWARD => self.can_go(Way::Forward, cx),
            CONFIG_OPEN | CONFIG_RELOAD => cx.has_global::<AppConfig>(),
            update::CHECK => self.updates.is_some(),
            SETTINGS_OPEN => cx.has_global::<AppConfig>() && self.session.is_some(),
            EDIT_COPY => self.files_page_shown() && self.files.page.read(cx).selection(cx).is_some(),
            id if file_actions::is_file(id) => self.file_handles(id, cx),
            id if comment_actions::is_comment(id) => self.comment_handles(id, cx),
            id if editing::is_edit(id) => self.edit_handles(id, cx),
            id if servers::is_server(id) => self.server_handles(id, cx),
            id if flows::is_flow(id) => self.flow_handles(id, cx),
            AGENTS_MARK_READ => self.anything_unread(cx),
            PROJECT_UNDO_REMOVE => self.can_undo(),
            SESSION_GOTO | AGENTS_FOCUS | AGENT_NEXT_BLOCKED | WORKTREE_CREATE | CORE_STOP | SKILLS_OPEN
            | AGENTS_INSTALL_ALL | USAGE_REFRESH | TAB_NEW | TAB_NEXT | TAB_PREV | TAB_MOVE_LEFT | TAB_MOVE_RIGHT => {
                self.session.is_some()
            }
            TAB_CLOSE => self.session.is_some() && self.menu_tab_here(),
            TAB_REOPEN if self.reopens_page(cx) => true,
            TAB_REOPEN | TAB_CLOSED => self.session.as_ref().is_some_and(|s| s.env().keeps_closed()),
            variables::OPEN => self.has_variables(cx),
            AGENT_MARK_UNREAD => self.mark_target(cx).is_some(),
            TAB_PIN => self.pin_target(cx).is_some(),
            TAB_RENAME | TAB_CLOSE_OTHERS | TAB_COPY_PATH | TAB_TO_WORKTREE => self.tab_handles(id, cx),
            AGENT_RESTART => self.restart_target().is_some(),
            TERMINAL_CLEAR => self.can_clear(),
            id => jump::launch_harness(id).is_some_and(|harness| {
                self.session
                    .as_ref()
                    .is_some_and(|s| tabs_vm::available(harness, s.env().harnesses()))
            }),
        }
    }

    /// Enter on the open palette's row `id`: the palette closes, then the row runs (an environment choice, a
    /// place the search found, a worktree jump, a program for a new tab, or an action). False when nothing runs it.
    pub fn run_row(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // The command list alone has the environments' rows.
        if self.chooser.is_some() && self.ui.record_used(id) {
            self.changed(cx);
        }
        let command = self.palette_command(id);
        let moved = self.take_move(id);
        let found = self.search.as_ref().and_then(|s| s.resolve(id)).cloned();
        // Closing the start confirmation would drop a jump that asked for it: the start keeps it.
        if let Some(Command::Start(env)) = &command {
            self.lists.jump.confirm(env);
        }
        let starts = matches!(command, Some(Command::Start(_)));
        let file = self.files.take_menu();
        self.close_palette(window, cx);
        if starts {
            self.note_asked(Wants::Front, window, cx);
        }
        if let Some(request) = moved {
            if let Err(why) = self.send_request(request, cx) {
                self.notice = Some(Notice::new(NoticeKind::Error, why));
                cx.notify();
            }
            return true;
        }
        if let Some(target) = found {
            self.open_session(target, window, cx);
            return true;
        }
        match command {
            Some(command) => {
                self.env_command(command, window, cx);
                true
            }
            None => {
                self.files.set_menu(file);
                let ran = self.pick(id, window, cx) || self.run_noted(id, window, cx);
                // The list of agents for that file may be open now.
                if self.palette.is_none() {
                    self.files.set_menu(None);
                }
                ran
            }
        }
    }
}
