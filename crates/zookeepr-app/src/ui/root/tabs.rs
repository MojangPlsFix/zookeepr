//! The tab strip's wiring (M1.U13, M1.U14): the selected project's tabs, selection and the attached views, new,
//! close (behind the close dialog), cycle and move, and the `Exited with code N` bar's Restart.

use gpui::{AppContext as _, Context, Focusable as _, Window};
use zookeepr_proto::model::Style;
use zookeepr_proto::msg::TerminalInfo;

use super::front::Wants;
use super::programs;
use super::status::{tab_harness, tab_sign};
use super::{RootView, native_host};
use crate::conn::env::Place;
use crate::ui::close_confirm::{ConfirmEvent, ConfirmView};
use crate::ui::files::hub::Place as FilesPlace;
use crate::ui::tabs::TabsEvent;
use crate::ui::titlebar;
use crate::vm::close::{ACTION_CLOSE_TAB, ACTION_RESTART, Action, Dialog, Subject};
use crate::vm::config::{CoreOs, Program};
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
    /// Where the user went somewhere what was open closes; where the core's lists changed under him, only what is about
    /// something that went.
    pub(super) fn refresh_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let went = self.is_by_hand();
        let terminals = self.visible_terminals(cx);
        let worktree = self.projects.read(cx).tree().selected_id().map(str::to_owned);
        let Some(s) = self.session.as_mut() else { return };
        let remembered = worktree
            .as_deref()
            .and_then(|w| self.ui.remembered_tab(&s.env().spec.id, w))
            .filter(|tab| terminals.iter().any(|t| t.id.as_str() == *tab))
            .map(str::to_owned);
        let first_worktree = s.strip_worktree.is_none() && worktree.is_some();
        // The user went to another worktree: it shows, not the settings page over it. They stay where the current one went away.
        let moved = s.strip_worktree.is_some() && s.strip_worktree != worktree;
        let add = worktree.is_some();
        s.strip_worktree = worktree;
        // The strip was the one of this environment, and not of another one's.
        let same_env = s.strip_place.as_ref().is_some_and(|place| place.env == s.env().spec.id);
        let ids: Vec<String> = s.env().terminals.iter().map(|t| t.id.as_str().to_owned()).collect();
        let (pending, envs) = (&s.pending, &s.envs);
        let attached = |id: &str| envs.iter().any(|env| env.plan.is_attached(id));
        s.mirrors
            .retain(|id| pending.contains(id) || ids.iter().any(|t| t == id) || attached(id));
        // The worktree's pending tabs stand where their terminals will appear.
        let of_worktree = || s.pending.of_worktree(s.selected, s.strip_worktree.as_deref());
        let begins = of_worktree().find(|p| p.front).map(|p| p.key.clone());
        let pending: Vec<_> = of_worktree()
            .map(|p| {
                (
                    p.key.clone(),
                    p.beside.clone(),
                    (p.harness, p.title().to_owned(), p.style.clone()),
                )
            })
            .collect();
        let keep = s
            .active
            .as_deref()
            .filter(|a| {
                pending.iter().any(|(key, ..)| key == a)
                    || (!first_worktree && terminals.iter().any(|t| t.id.as_str() == *a))
            })
            .map(str::to_owned);
        // A closed visible tab gives way to its neighbour; the first worktree's strip was a different list (every
        // tab), so it keeps the remembered-tab rule above.
        let before: Vec<&str> = s.strip.tabs.iter().map(|t| t.id.as_str()).collect();
        let now: Vec<&str> = terminals.iter().map(|t| t.id.as_str()).collect();
        let is_gone = |id: &&str| !id.starts_with(tabs_vm::PENDING_PREFIX) && !ids.iter().any(|t| t == id);
        if same_env && before.iter().any(is_gone) {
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
            .or(begins)
            .or(remembered)
            .or_else(|| terminals.first().map(|t| t.id.as_str().to_owned()));
        let changed = active != s.active;
        let left = s.active.is_some() && changed;
        // Who goes to another environment leaves them there; where the shown one is removed on the page itself, it stays.
        if moved && went && same_env {
            self.leave_settings(window, cx);
        }
        // Behind the page of a file no tab was in front.
        let about = moved && same_env || left && !went && !self.files_page_shown();
        if (about || left && !went) && self.drop_moot(about, moved, cx) {
            self.focus_shown(window, cx);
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
                    style: t.style.clone(),
                }
            })
            .collect();
        let pinned = input.tabs.iter().filter(|tab| tab.pinned).count();
        for (key, beside, (harness, name, style)) in pending {
            let at = beside.and_then(|of| input.tabs.iter().position(|t| t.id == of));
            let tab = TabInput {
                id: key,
                harness,
                name,
                osc_title: None,
                user_title: None,
                status: None,
                msg: None,
                pinned: false,
                style,
            };
            input
                .tabs
                .insert(at.map_or(input.tabs.len(), |at| (at + 1).max(pinned)), tab);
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
        self.refresh_nav(cx);
    }

    /// The user's choice of a tab: it shows, in the place of the settings page too.
    pub(super) fn select_tab(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.chose();
        self.leave_settings(window, cx);
        self.show_tab(id, window, cx);
    }

    /// Makes `id` the visible tab: its mirror exists before the attach goes out; the attach plan detaches the LRU's overflow.
    /// Where the user goes to it, moving away from a visible one closes the overlays it owned (as Cancel). The keyboard goes
    /// there too, but not out of what is his when it comes by itself.
    pub(super) fn show_tab(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.as_ref();
        if self.is_by_hand() && session.is_some_and(|s| s.active.is_some() && s.active != id) {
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
        let mirrors = &s.mirrors;
        let freed = conn.show(attach, grid, |id| mirrors.waits(id, cx));
        if let Some(id) = reattach {
            s.mirrors.hold(id, cx);
        }
        s.mirrors.drop_ids(&freed);
        let plan = conn.plan.clone();
        s.mirrors.show(&plan, cx);
        s.active = id.clone();
        let here = self.projects.read(cx).tree().selected_id();
        s.pending.shown(s.selected, here, id.as_deref());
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
        // A new tab beside the others leaves the list where he has it.
        self.projects.update(cx, |p, cx| {
            if p.tree().selected_id() != Some(&id) {
                p.select(&id, cx);
            }
        });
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
        self.open_program_tab(cwd, argv, None, window, cx)
    }

    /// [`Self::open_tab`] that looks as `program` does.
    pub(super) fn open_program_tab(
        &mut self,
        cwd: Option<&str>,
        argv: &[String],
        program: Option<&Program>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let zoom = self.ui.zoom_state().terminal;
        let worktree = self.projects.read(cx).tree().selected_id().map(str::to_owned);
        let Some(s) = self.session.as_mut() else { return false };
        let grid = s.area_grid(self.font, zoom);
        let env = s.selected;
        let dress = program.map(|program| programs::dress_in(program, &s.envs[env]));
        let dress = dress.unwrap_or_default();
        // Drawn from this computer's file until the core has told about the tab.
        let style = Style {
            icon: program.and_then(|p| p.style().icon).filter(|_| dress.icon.is_some()),
            color: dress.color.clone(),
        };
        let Some(request) = s.envs[env].new_program_terminal(cwd, argv, &dress, grid) else {
            self.not_started(env, "open the terminal", cx);
            return false;
        };
        let key = s.pending.open((env, worktree), request, s.active.clone());
        s.pending.dress(style, dress.name);
        self.select_tab(Some(key), window, cx);
        self.note_asked(Wants::Front, window, cx);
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
            // His keys went into a tab that is no more: they stay in what he writes in since.
            let previous = over.into_iter().find_map(|p| p.previous).filter(|p| exists(p));
            s.active = None;
            self.show_tab(previous, window, cx);
        }
        // Why the other tab is in front again is said already.
        self.front.told = true;
        self.refresh_tabs(window, cx);
    }

    /// Nothing was sent for a new tab, and `what` could not be done: what he types for it goes to nobody, not to the tab that
    /// stays in front.
    fn not_started(&mut self, env: usize, what: &str, cx: &mut Context<Self>) {
        if let Some((id, s)) = self.active_tab().zip(self.session.as_ref()) {
            s.mirrors.drop_strays(id, cx);
        }
        self.front.told = true;
        self.tell_unsent(env, false, what, cx);
    }

    /// `tab.close`, `×`: a running tab's foreground program is read first (`terminal.list`), then
    /// [`Self::decide_close`] runs on the answer; an exited one is decided at once.
    pub(super) fn close_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if id == tabs_vm::PAGE {
            return self.close_files_page(window, cx);
        }
        self.note_asked(Wants::Deed, window, cx);
        let Some(s) = self.session.as_mut() else { return };
        // One that only begins ends nothing.
        if let Some(pending) = s.pending.close(id) {
            return self.drop_pending(vec![pending], window, cx);
        }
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
            let env = s.selected;
            let sent = s.envs[env].check_close(id);
            self.tell_unsent(env, sent, "close the tab", cx);
        } else {
            let env = s.selected;
            self.decide_close(env, id, Some(window), cx);
        }
    }

    /// Opens `dialog` for the selected environment: its action goes to that environment's core, and it closes as
    /// Cancel when the visible session moves on (`dismiss_overlays`) or its subject leaves the lists
    /// (`dismiss_moot_dialog`). False when it may not ask now.
    pub(super) fn open_dialog(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.may_ask(window, cx) {
            return false;
        }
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
                Some(action) => {
                    this.note_asked(Wants::Deed, window, cx);
                    this.perform(action, &env, Some(window), cx);
                }
                None => {}
            }
            cx.notify();
        })
        .detach();
        self.note_invoker(window, cx);
        self.focus_opened(&view.focus_handle(cx), window, cx);
        self.replace_leaving(cx);
        self.dialog = Some(view);
        cx.notify();
        true
    }

    /// The selected environment's lists changed: an open dialog whose subject left them (its tab closed, its
    /// worktree or project went elsewhere) closes as Cancel.
    pub(super) fn dismiss_moot_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(view), Some(s)) = (&self.dialog, &self.session) else {
            return;
        };
        let gone = s.env().lacks(view.read(cx).dialog().subject());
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
            TabsEvent::Go(way) => self.go(way, window, cx),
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
                    let env = s.selected;
                    let sent = s.envs[env].pin(&id, false);
                    self.tell_unsent(env, sent, "unpin the tab", cx);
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

    /// A bar's action `label` on tab `id`: the exited bar (AC-STATE-16), the resume-failed line (AC-STATE-15) and
    /// the actions of an exited or lost agent (M3.U5).
    pub(super) fn exited_action(&mut self, label: &str, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match label {
            ACTION_CLOSE_TAB => self.close_tab(id, window, cx),
            ACTION_RESTART | ACTION_SHELL => self.restart_tab(id, window, cx),
            ACTION_RESUME => {
                if let Some(s) = self.session.as_mut() {
                    let env = s.selected;
                    let sent = s.envs[env].resume_terminal(id);
                    self.tell_unsent(env, sent, "resume the agent", cx);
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
        let worktree = self.projects.read(cx).tree().selected_id().map(str::to_owned);
        let Some(s) = self.session.as_mut() else { return false };
        let env = s.selected;
        let Some(request) = s.envs[env].spawn_agent(harness, place) else {
            self.not_started(env, "start the agent", cx);
            return false;
        };
        let key = s.pending.open_agent(
            (env, worktree),
            request,
            s.active.clone(),
            (Harness::of_key(harness), replaces),
        );
        self.select_tab(Some(key), window, cx);
        self.note_asked(Wants::Front, window, cx);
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
        let next = crate::vm::agents::next_waiting(&all, current, self.jumped.as_ref());
        if let Some((target, jumped)) = next.map(|(to, jumped)| (Target::of(to), jumped)) {
            self.jumped = Some(jumped);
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
    /// new-tab chooser, sending nothing (AC-TABS-25). While a core that just started does not know all programs yet, the tab
    /// opens too: the core waits for its `PATH`, and what is typed waits in the tab.
    pub(super) fn quick_launch(&mut self, harness: Harness, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        if harness != Harness::Shell && !s.env().state.accepts_input() {
            let env = s.selected;
            return self.not_started(env, "start the agent", cx);
        }
        if tabs_vm::available(harness, s.env().harnesses()) || !s.env().harnesses_known() {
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
