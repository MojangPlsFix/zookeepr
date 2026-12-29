//! The tab strip's wiring (M1.U13, M1.U14): the selected project's tabs, selection and the attached views, new,
//! close (behind the close dialog), cycle, move and rename, and the `Exited with code N` bar's Restart.

use gpui::{AppContext as _, Context, Focusable as _, Window};
use zookeepr_proto::msg::TerminalInfo;

use super::programs;
use super::status::{tab_close_status, tab_harness, tab_sign};
use super::{RootEvent, RootView, native_host};
use crate::conn::env::Place;
use crate::ui::close_confirm::{ConfirmEvent, ConfirmView};
use crate::ui::files::hub::Place as FilesPlace;
use crate::ui::tabs::TabsEvent;
use crate::ui::titlebar;
use crate::vm::close::{
    ACTION_CLOSE_TAB, ACTION_RESTART, Action, Dialog, QuitStop, Subject, TabClose, TabFacts, close_refused,
    running_program, tab_close,
};
use crate::vm::config::CoreOs;
use crate::vm::palette::{Palette, Step};
use crate::vm::projects::tab_worktree;
use crate::vm::resume::{self, ACTION_RESUME, ACTION_SHELL, ACTION_START_FRESH};
use crate::vm::session::Target;
use crate::vm::setup::Plan;
use crate::vm::tabs::{self as tabs_vm, Harness, Move, Moved, PendingTab, StripInput, TabInput};

impl RootView {
    /// The current worktree's tabs, the pinned ones first (every tab while there is no project).
    fn visible_terminals(&self, cx: &gpui::App) -> Vec<TerminalInfo> {
        let Some(s) = self.session.as_ref() else {
            return Vec::new();
        };
        let terminals = &s.env().terminals;
        let tree = self.projects.read(cx).tree();
        if tree.count().is_none() {
            return terminals.clone();
        }
        let tabs = tree.tabs_of_selected(terminals, |t| tab_worktree(&t.worktree, &t.cwd));
        let mut tabs: Vec<TerminalInfo> = tabs.into_iter().cloned().collect();
        tabs.sort_by_key(|tab| !tab.pinned);
        tabs
    }

    /// Rebuilds the strip; keeps the visible tab when it is still listed, else shows its neighbour when it closed,
    /// else the worktree's remembered tab (AC-RAIL-19), else the first. The strip's first worktree (the tree filled
    /// after the tabs) shows its remembered tab even over a listed one.
    pub(super) fn refresh_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let terminals = self.visible_terminals(cx);
        let worktree = self.projects.read(cx).tree().selected_id().map(str::to_owned);
        let Some(s) = self.session.as_mut() else { return };
        let remembered = worktree
            .as_deref()
            .and_then(|w| self.ui.remembered_tab(&s.env().spec.id, w))
            .filter(|tab| terminals.iter().any(|t| t.id.as_str() == *tab))
            .map(str::to_owned);
        let first_worktree = s.strip_worktree.is_none() && worktree.is_some();
        // The user went to another worktree: it shows, not the settings page over it.
        let moved = s.strip_worktree.is_some() && s.strip_worktree != worktree;
        let add = worktree.is_some();
        s.strip_worktree = worktree;
        let ids: Vec<String> = s.env().terminals.iter().map(|t| t.id.as_str().to_owned()).collect();
        let pending = &s.pending;
        s.mirrors
            .retain(|id| pending.contains(id) || ids.iter().any(|t| t == id));
        // The selected environment's pending tabs stand where their terminals will appear.
        let pending = s.pending.of_env(s.selected);
        let pending: Vec<(String, Option<String>)> = pending.map(|p| (p.key.clone(), p.beside.clone())).collect();
        let keep = s
            .active
            .as_deref()
            .filter(|a| {
                pending.iter().any(|(key, _)| key == a)
                    || (!first_worktree && terminals.iter().any(|t| t.id.as_str() == *a))
            })
            .map(str::to_owned);
        // A closed visible tab gives way to its neighbour; the first worktree's strip was a different list (every
        // tab), so it keeps the remembered-tab rule above.
        let before: Vec<&str> = s.strip.tabs.iter().map(|t| t.id.as_str()).collect();
        let now: Vec<&str> = terminals.iter().map(|t| t.id.as_str()).collect();
        let is_gone = |id: &&str| !id.starts_with(tabs_vm::PENDING_PREFIX) && !ids.iter().any(|t| t == id);
        if before.iter().any(is_gone) {
            self.files.closed = None;
        }
        let neighbour = s
            .active
            .as_deref()
            .filter(|_| keep.is_none() && !first_worktree)
            .and_then(|a| tabs_vm::neighbour_after_close(&before, a, &now))
            .map(str::to_owned);
        let active = keep
            .or(neighbour)
            .or(remembered)
            .or_else(|| terminals.first().map(|t| t.id.as_str().to_owned()));
        let changed = active != s.active;
        if moved {
            self.leave_settings(window, cx);
        }
        if changed {
            self.show_tab(active.clone(), window, cx);
        }
        let label = self.worktree_label(cx);
        let toggle = !self.squeezed();
        let tree = self.projects.read(cx).tree();
        let place = tree.selected().zip(tree.selected_project()).and_then(|(w, p)| {
            let project = p.project.alias.as_deref().unwrap_or(&p.project.name);
            tabs_vm::place_line(project, w.display_name(), w.branch_beside())
        });
        let last_used = self.ui.new_tab_kind();
        let Some(s) = self.session.as_mut() else { return };
        let mut input = StripInput::new(titlebar::chrome(window, cx));
        input.chooser = tabs_vm::chooser_entries(s.env().harnesses());
        input.last_used = last_used;
        input.tabs = terminals
            .iter()
            .map(|t| {
                let (status, msg) = tab_sign(s.env(), t);
                TabInput {
                    id: t.id.as_str().to_owned(),
                    harness: tab_harness(t),
                    name: resume::tab_title(&t.title, resume::resuming(t.state.as_ref())),
                    osc_title: None,
                    user_title: None,
                    status,
                    msg,
                    pinned: t.pinned,
                }
            })
            .collect();
        for (key, beside) in pending {
            let at = beside.and_then(|of| input.tabs.iter().position(|t| t.id == of));
            let tab = TabInput {
                id: key,
                harness: Harness::Shell,
                name: Harness::Shell.name().to_owned(),
                osc_title: None,
                user_title: None,
                status: None,
                msg: None,
                pinned: false,
            };
            input.tabs.insert(at.map_or(input.tabs.len(), |at| at + 1), tab);
        }
        input.active = active;
        input.worktree_label = label;
        input.panel_toggle = toggle;
        input.add = add;
        input.place = place;
        s.strip = input.clone();
        s.strip_place = s.strip_worktree.clone().map(|worktree| FilesPlace {
            env: s.envs[s.selected].spec.id.clone(),
            worktree,
        });
        s.tabs.update(cx, |tabs, cx| tabs.set_input(input, cx));
        self.feed_tree_status(cx);
        self.sync_files(window, cx);
    }

    /// The user's choice of a tab: it shows, in the place of the settings page too.
    pub(super) fn select_tab(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_settings(window, cx);
        self.show_tab(id, window, cx);
    }

    /// Makes `id` the visible tab: its mirror exists before the attach goes out; the attach plan detaches the
    /// LRU's overflow. Moving away from a visible tab closes the overlays it owned (as Cancel).
    pub(super) fn show_tab(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.active.is_some() && s.active != id)
        {
            self.dismiss_overlays(cx);
        }
        let keymap = self.keymap.clone();
        let zoom = self.ui.zoom_state().terminal;
        let font = self.font;
        let Some(s) = self.session.as_mut() else { return };
        if let Some(id) = &id {
            let env = &s.envs[s.selected];
            let open = env.state.accepts_input();
            let native = CoreOs::of(&env.spec.id, native_host(cx)) == CoreOs::Windows;
            let console_host = native || env.windows_server();
            s.mirrors
                .ensure(id, s.selected, &keymap, font, zoom, open, console_host, window, cx);
        }
        let grid = s.attach_grid(font, zoom);
        let conn = &mut s.envs[s.selected];
        // A pending tab has no terminal to attach yet: the previous tab only stops being the visible one.
        let attach = id.as_deref().filter(|id| !s.pending.contains(id));
        // A mirror whose stream ended (a relaunched program, an exited one shown again) is attached anew: keys
        // typed until that attach paints wait for it, as they do for a new mirror, instead of going nowhere.
        let reattach = attach.filter(|id| !conn.plan.is_attached(id));
        let freed = conn.show(attach, grid);
        if let Some(id) = reattach {
            s.mirrors.hold(id, cx);
        }
        s.mirrors.drop_ids(&freed);
        let plan = conn.plan.clone();
        s.mirrors.show(&plan, cx);
        s.active = id.clone();
        // The worktree's visible tab, for the next start (AC-RAIL-19); a pending tab has no terminal id yet.
        let conn = &s.envs[s.selected];
        let env = conn.spec.id.clone();
        let tab = id
            .as_deref()
            .and_then(|id| conn.terminals.iter().find(|t| t.id.as_str() == id))
            .cloned();
        if self.settings.is_none() {
            self.focus_shown(window, cx);
        }
        let worktree = self.projects.read(cx).tree().selected().cloned();
        if let (Some(tab), Some(worktree)) = (tab, worktree)
            && tab_worktree(&tab.worktree, &tab.cwd) == worktree.path.as_str()
            && self.ui.remembered_tab(&env, worktree.id.as_str()) != Some(tab.id.as_str())
        {
            self.ui.record_tab(&env, worktree.id.as_str(), tab.id.as_str());
            self.changed(cx);
        }
        self.push_views(window, cx);
        cx.notify();
    }

    /// The worktree path a new tab opens in (`Tree::new_tab_target`), made current. Without any worktree (no
    /// project yet) the add-project prompt opens instead, the empty state's one action (AC-STATE-02), and this is
    /// `None`. Every new tab goes through [`Self::start_tab`] or the chooser ([`Self::open_chooser`]), which ask
    /// here.
    pub(super) fn new_tab_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let visible = self.session.as_ref().and_then(|s| {
            let id = s.active.as_deref()?;
            let info = s.env().terminals.iter().find(|t| t.id.as_str() == id)?;
            Some(tab_worktree(&info.worktree, &info.cwd).to_owned())
        });
        let target = self
            .projects
            .read(cx)
            .tree()
            .new_tab_target(visible.as_deref())
            .map(|w| (w.id.as_str().to_owned(), w.path.as_str().to_owned()));
        let Some((id, path)) = target else {
            self.open_add_project(window, cx);
            return None;
        };
        self.projects.update(cx, |p, cx| p.select(&id, cx));
        Some(path)
    }

    /// `terminal.new` of `argv` (empty: the shell) in `cwd` behind a pending tab, selected and focused at once: keys typed before the terminal
    /// exists wait in it and go out after its first paint, never to the previous tab. False when nothing was sent.
    pub(super) fn open_tab(
        &mut self,
        cwd: Option<&str>,
        argv: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let zoom = self.ui.zoom_state().terminal;
        let Some(s) = self.session.as_mut() else { return false };
        let grid = s.area_grid(self.font, zoom);
        let env = s.selected;
        let Some(request) = s.envs[env].new_terminal(cwd, argv, grid) else {
            return false;
        };
        let key = s.pending.open(env, request, s.active.clone());
        self.select_tab(Some(key), window, cx);
        self.refresh_tabs(window, cx);
        true
    }

    /// Pending tabs whose terminal will not exist: their views and held keys go, and the tab that was visible
    /// before the first of them shows again (else the strip's first).
    pub(super) fn drop_pending(&mut self, over: Vec<PendingTab>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let keys: Vec<String> = over.iter().map(|p| p.key.clone()).collect();
        s.mirrors.drop_ids(&keys);
        if s.active.as_ref().is_some_and(|a| keys.contains(a)) {
            let exists = |id: &str| s.pending.contains(id) || s.env().terminals.iter().any(|t| t.id.as_str() == id);
            let previous = over.into_iter().find_map(|p| p.previous).filter(|p| exists(p));
            s.active = None;
            self.show_tab(previous, window, cx);
        }
        self.refresh_tabs(window, cx);
    }

    /// `tab.close`, `×`: a running tab's foreground program is read first (`terminal.list`), then
    /// [`Self::decide_close`] runs on the answer; an exited one is decided at once.
    pub(super) fn close_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if id == tabs_vm::PAGE {
            return self.close_files_page(window, cx);
        }
        let Some(s) = self.session.as_mut() else { return };
        let Some(running) = s
            .env()
            .terminals
            .iter()
            .find(|t| t.id.as_str() == id)
            .map(|t| t.running)
        else {
            return;
        };
        if running {
            s.envs[s.selected].check_close(id);
        } else {
            self.decide_close(id, window, cx);
        }
    }

    /// Closes at once, or asks first when the tab runs something that closing would stop.
    pub(super) fn decide_close(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step) = self.judge_close(id, tab_close, cx) else {
            return;
        };
        match step {
            TabClose::Now(action) => {
                let Some(env) = self.session.as_ref().map(|s| s.env().spec.id.clone()) else {
                    return;
                };
                self.perform(action, &env, window, cx);
            }
            TabClose::Confirm(dialog) => self.open_dialog(dialog, window, cx),
        }
    }

    /// The core kept tab `id` of the selected environment (its agent is busy): ask.
    pub(super) fn ask_refused_close(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.judge_close(id, close_refused, cx) {
            self.open_dialog(dialog, window, cx);
        }
    }

    /// `decide` on what the selected environment knows about closing tab `id`; `None` when it lists no such tab.
    pub(super) fn judge_close<R>(
        &self,
        id: &str,
        decide: impl FnOnce(&TabFacts<'_>) -> R,
        cx: &gpui::App,
    ) -> Option<R> {
        let one = std::slice::from_ref(&id);
        self.with_tab_facts(one, |facts| facts.first().map(decide), cx)
            .flatten()
    }

    /// `decide` on what the selected environment knows about closing the tabs `ids` it lists.
    pub(super) fn with_tab_facts<R>(
        &self,
        ids: &[impl AsRef<str>],
        decide: impl FnOnce(&[TabFacts<'_>]) -> R,
        cx: &gpui::App,
    ) -> Option<R> {
        let tree = self.projects.read(cx).tree();
        let s = self.session.as_ref()?;
        let worktree = tree.selected().map_or(s.env().spec.name.as_str(), |w| w.display_name());
        let terminals = ids
            .iter()
            .filter_map(|id| s.env().terminals.iter().find(|t| t.id.as_str() == id.as_ref()));
        let facts = terminals.map(|info| TabFacts {
            id: info.id.as_str(),
            harness: tab_harness(info),
            status: tab_close_status(info),
            running: info.running,
            foreground_child: running_program(info, tab_harness(info)),
            worktree,
        });
        Some(decide(&facts.collect::<Vec<_>>()))
    }

    /// A decided (or confirmed) destructive action on environment `env`'s core.
    pub(super) fn perform(&mut self, action: Action, env: &str, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            action,
            Action::RemoveWorktree(_) | Action::RemoveProject { .. } | Action::HideWorktree(_)
        ) {
            self.send_removal(action, env, cx);
            return;
        }
        if let Action::CloseOthers(all) = &action {
            self.close_all_but(all, window, cx);
            return;
        }
        let Some(s) = self.session.as_mut() else { return };
        match action {
            Action::CloseTab { id, force } => {
                if let Some(conn) = s.envs.iter_mut().find(|e| e.spec.id == env) {
                    if force {
                        conn.close_terminal(&id);
                    } else {
                        conn.try_close(&id);
                    }
                }
            }
            Action::RestartAgent { id } => {
                if let Some(conn) = s.envs.iter_mut().find(|e| e.spec.id == env) {
                    conn.restart_agent(&id, true);
                }
            }
            Action::Quit => self.stop_and_exit(cx),
            Action::RestartHere => {
                if let Some(conn) = s.envs.iter_mut().find(|e| e.spec.id == env) {
                    conn.restart_here();
                }
            }
            Action::Leave => {
                // What did not stop is left alone, and nothing that did is started again.
                s.quit = Some(QuitStop::start(&[], |_| true));
                cx.emit(RootEvent::Exit);
            }
            Action::StayOpen => self.stay_open(cx),
            Action::Paste { terminal, text } => {
                if let Some(view) = s.mirrors.view(&terminal) {
                    view.update(cx, |v, cx| v.paste_confirmed(text, cx));
                }
            }
            Action::RemoveWorktree(_)
            | Action::RemoveProject { .. }
            | Action::HideWorktree(_)
            | Action::CloseOthers(_)
            | Action::RemoveServer { .. }
            | Action::RemoveDistro { .. }
            | Action::SetUp { .. }
            | Action::Agents(_)
            | Action::UpdateFirst { .. } => {}
        }
    }

    /// Opens `dialog` for the selected environment: its action goes to that environment's core, and it closes as
    /// Cancel when the visible session moves on (`dismiss_overlays`) or its subject leaves the lists
    /// (`dismiss_moot_dialog`).
    pub(super) fn open_dialog(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        let env = self
            .session
            .as_ref()
            .map(|s| s.env().spec.id.clone())
            .unwrap_or_default();
        let view = cx.new(|cx| {
            let mut view = ConfirmView::new(dialog, cx);
            view.slide_in(cx);
            view
        });
        cx.subscribe_in(&view, window, move |this, view, event: &ConfirmEvent, window, cx| {
            let ConfirmEvent::Resolved(resolution) = *event;
            // A dialog that already closed (dismissed) runs nothing.
            if this.dialog.as_ref() != Some(view) {
                return;
            }
            let view = view.read(cx);
            let action = view.dialog().action_for(resolution, view.state().checked());
            this.close_dialog(cx);
            this.restore_invoker(window, cx);
            match action {
                Some(Action::Agents(reply)) => this.setup_reply(reply, Plan::All, window, cx),
                Some(Action::UpdateFirst { update, named }) => this.update_first(update, named, cx),
                Some(Action::RemoveServer { key, uninstall }) => this.remove_server(&key, uninstall, window, cx),
                Some(Action::RemoveDistro { id }) => this.remove_distro(&id, Some(window), cx),
                Some(Action::SetUp { id, yes, from }) => this.set_up_answered(&id, yes, from, window, cx),
                Some(action) => this.perform(action, &env, window, cx),
                None => {}
            }
            cx.notify();
        })
        .detach();
        self.note_invoker(window, cx);
        window.focus(&view.focus_handle(cx), cx);
        self.replace_leaving(cx);
        self.dialog = Some(view);
        cx.notify();
    }

    /// The selected environment's lists changed: an open dialog whose subject left them (its tab closed, its
    /// worktree or project went elsewhere) closes as Cancel.
    pub(super) fn dismiss_moot_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(view), Some(s)) = (&self.dialog, &self.session) else {
            return;
        };
        let conn = s.env();
        let gone = view.read(cx).dialog().subject().gone(
            |id| id == tabs_vm::PAGE || conn.terminals.iter().any(|t| t.id.as_str() == id),
            |id| conn.worktrees().iter().any(|w| w.id.as_str() == id),
            |id| conn.projects().iter().any(|p| p.project.id.as_str() == id),
        );
        if gone {
            self.close_dialog(cx);
            self.restore_invoker(window, cx);
            cx.notify();
        }
    }

    /// The selected environment's core is gone (a crash, a restart): an open dialog that acts on its tabs,
    /// worktrees or projects closes as Cancel. Its action could not reach that core, and the one the app reconnects
    /// to may have resumed them differently (I8, E2E-31). `Quit zookeepr` spans every environment and
    /// stays.
    pub(super) fn dismiss_unreachable_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &self.dialog else { return };
        if view.read(cx).dialog().subject() == Subject::App {
            return;
        }
        self.close_dialog(cx);
        self.restore_invoker(window, cx);
        cx.notify();
    }

    pub(super) fn tabs_event(&mut self, event: TabsEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TabsEvent::Activate(id) => {
                self.select_tab(Some(id), window, cx);
                self.refresh_tabs(window, cx);
            }
            TabsEvent::Close(id) => self.close_tab(&id, window, cx),
            TabsEvent::Menu(id) if id == tabs_vm::PAGE => self.open_page_menu(window, cx),
            TabsEvent::Menu(id) => {
                if let Some(env) = self.selected_env().map(str::to_owned) {
                    self.open_tab_menu(&env, &id, window, cx);
                }
            }
            TabsEvent::Peek(id) => {
                if let Some(s) = self.session.as_mut() {
                    s.envs[s.selected].peek(&id);
                }
            }
            TabsEvent::Unpin(id) => {
                if let Some(s) = self.session.as_mut() {
                    s.envs[s.selected].pin(&id, false);
                }
            }
            // The user's own programs make a menu of a shell alone.
            TabsEvent::NewTab(_) if !programs::own(cx).is_empty() => self.choose_tab(window, cx),
            TabsEvent::NewTab(harness) => {
                // A shell-only chooser is no chooser, but the programs on PATH are read again all the same.
                if let Some(s) = self.session.as_mut() {
                    s.envs[s.selected].core_status();
                }
                self.start_tab(harness, window, cx);
            }
            TabsEvent::Choose(chooser) => self.open_chooser(chooser, window, cx),
            TabsEvent::ShowPanel => self.toggle_panel(cx),
            TabsEvent::Page => self.show_files_page(true, window, cx),
            TabsEvent::ClosePage => self.close_files_page(window, cx),
            TabsEvent::Files => self.toggle_files(window, cx),
            TabsEvent::ResetZoom => {
                // The label goes away with the reset: keyboard focus on it moves to the terminal.
                let held = self
                    .session
                    .as_ref()
                    .is_some_and(|s| s.tabs.read(cx).zoom_focused(window));
                self.run_action("zoom.reset", window, cx);
                if held {
                    self.focus_shown(window, cx);
                }
            }
            TabsEvent::CloseWindow => window.remove_window(),
            TabsEvent::Moved(moved) => self.follow_strip(moved, cx),
        }
    }

    /// A tab moved in the strip (drag, `tab.move_left/right`): the environment's tab list takes the strip's order at
    /// once: the next refresh rebuilds the strip from that list.
    fn follow_strip(&mut self, moved: Moved, cx: &mut Context<Self>) {
        let ids = self.tab_ids(cx);
        if moved == Moved::Order
            && let Some(s) = self.session.as_mut()
        {
            let env = &mut s.envs[s.selected];
            tabs_vm::follow_strip(&mut env.terminals, |t: &TerminalInfo| t.id.as_str(), &ids);
            if s.tab_wire.borrow().is_some() {
                env.tab_moved(s.tab_request.get() - 1);
            }
        }
        self.keep_spot(cx);
    }

    /// `tab.move_left` / `tab.move_right` on the visible tab (AC-TABS-24); a pending tab has no order yet.
    pub(super) fn move_tab(&mut self, direction: Move, cx: &mut Context<Self>) {
        if let Some(s) = &self.session
            && (self.files_page_shown() || !s.active.as_deref().is_some_and(|a| s.pending.contains(a)))
        {
            s.tabs.update(cx, |tabs, cx| tabs.move_active(direction, cx));
        }
    }

    /// `tab.rename`: the palette text step over the visible tab's title, selected (AC-TABS-23); a pending tab has
    /// no terminal to rename yet.
    pub(super) fn open_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.session else { return };
        let Some(prompt) = self
            .named_tab()
            .filter(|a| !s.pending.contains(a))
            .and_then(|id| s.tabs.read(cx).rename_prompt(id))
        else {
            return;
        };
        let palette = Palette::text(Step::RenameTab(prompt.id), &prompt.query);
        self.open_text(palette, true, window, cx);
    }

    /// A bar's action `label` on tab `id`: the exited bar (AC-STATE-16), the resume-failed line (AC-STATE-15) and
    /// the actions of an exited or lost agent (M3.U5).
    pub(super) fn exited_action(&mut self, label: &str, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match label {
            ACTION_CLOSE_TAB => self.close_tab(id, window, cx),
            ACTION_RESTART | ACTION_SHELL => self.restart_tab(id, window, cx),
            ACTION_RESUME => {
                if let Some(s) = self.session.as_mut() {
                    s.envs[s.selected].resume_terminal(id);
                }
            }
            ACTION_START_FRESH => self.start_fresh(id, window, cx),
            _ => {}
        }
    }

    /// Enter on the visible tab whose resume failed starts it fresh (`Could not resume — Start fresh`); true when
    /// the key was taken.
    pub(super) fn start_fresh_key(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.session.as_ref() else { return false };
        let failed = s
            .active
            .as_deref()
            .and_then(|id| s.env().terminals.iter().find(|t| t.id.as_str() == id))
            .filter(|t| !t.running && resume::failed(t.state.as_ref()))
            .map(|t| t.id.as_str().to_owned());
        match failed {
            Some(id) => {
                self.start_fresh(&id, window, cx);
                true
            }
            None => false,
        }
    }

    /// Start fresh after a failed resume: the same program anew where the tab belongs (an agent through
    /// `agent.spawn`, anything else as a shell), replacing the failed tab.
    fn start_fresh(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let conn = &mut s.envs[s.selected];
        let Some(info) = conn.terminals.iter().find(|t| t.id.as_str() == id).cloned() else {
            return;
        };
        let agent = resume::is_agent(&info).then(|| info.harness.clone()).flatten();
        let Some(harness) = agent else {
            self.restart_tab(id, window, cx);
            return;
        };
        let place = tab_worktree(&info.worktree, &info.cwd);
        let listed = conn
            .worktrees()
            .iter()
            .find(|w| w.path.as_str() == place)
            .map(|w| w.id.as_str().to_owned());
        let place = match &listed {
            Some(worktree) => Place::Worktree(worktree),
            None => Place::Cwd(place),
        };
        // The failed tab goes once the spawn is answered ok (session.rs); a refusal keeps it.
        self.open_agent_tab(&harness, Some(place), Some(id.to_owned()), window, cx);
    }

    /// `agent.spawn` behind a pending tab, selected and focused at once like [`Self::open_tab`]: keys typed before
    /// the agent exists wait in it, never reaching the previous tab. `replaces` is a failed tab closed once the
    /// spawn succeeds. False when nothing was sent.
    fn open_agent_tab(
        &mut self,
        harness: &str,
        place: Option<Place<'_>>,
        replaces: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(s) = self.session.as_mut() else { return false };
        let env = s.selected;
        let Some(request) = s.envs[env].spawn_agent(harness, place) else {
            return false;
        };
        let key = s.pending.open_agent(env, request, s.active.clone(), replaces);
        self.select_tab(Some(key), window, cx);
        self.refresh_tabs(window, cx);
        true
    }

    /// `agent.next_blocked`: shows the next agent of any connected environment that needs the user, in Attention's order.
    pub(super) fn next_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.sessions_now(cx);
        let current = self
            .session
            .as_ref()
            .and_then(|s| Some((s.env().spec.id.as_str(), s.active.as_deref()?)));
        let target = crate::vm::agents::next_waiting(&all, current).map(Target::of);
        if let Some(target) = target {
            self.open_session(target, window, cx);
        }
    }

    /// A new tab of `harness` in the current worktree: a shell through `terminal.new`, an agent through
    /// `agent.spawn` (the core asks the app to show it).
    pub(super) fn start_tab(&mut self, harness: Harness, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.new_tab_worktree(window, cx) else {
            return;
        };
        if harness == Harness::Shell {
            self.open_tab(Some(&path), &[], window, cx);
            return;
        }
        let selected = self.projects.read(cx).tree().selected_id().map(str::to_owned);
        if let Some(worktree) = selected {
            self.open_agent_tab(harness.id(), Some(Place::Worktree(&worktree)), None, window, cx);
        }
    }

    /// A quick-launch chord or palette action: the program's tab at once when the core reports it, else the
    /// new-tab chooser, sending nothing (AC-TABS-25).
    pub(super) fn quick_launch(&mut self, harness: Harness, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        if tabs_vm::available(harness, s.env().harnesses()) {
            self.start_tab(harness, window, cx);
            return;
        }
        self.choose_tab(window, cx);
    }

    /// Restart of an exited tab: a new shell where the tab belongs (its worktree), replacing the exited one.
    fn restart_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let Some(info) = s.env().terminals.iter().find(|t| t.id.as_str() == id) else {
            return;
        };
        let cwd = tab_worktree(&info.worktree, &info.cwd).to_owned();
        if self.open_tab(Some(&cwd), &[], window, cx)
            && let Some(s) = self.session.as_mut()
        {
            s.envs[s.selected].close_terminal(id);
        }
    }
}
