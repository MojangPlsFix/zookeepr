//! The Agent skills page (M3.U12, D47): opening it from the palette or the rail settings button, sending its
//! `skill.status` / `skill.install` / `skill.remove` requests to each environment's own daemon, merging the
//! answers, following the rail's environments, and its keys.

use gpui::{AppContext as _, Context, Focusable as _, KeyDownEvent, Window};
use zookeepr_proto::skill::SkillStatus;

use super::{RootView, not_connected};
use crate::conn::env::SkillCall;
use crate::ui::actions;
use crate::ui::skills::{SkillsEvent, SkillsView};
use crate::vm::rail::env_label;
use crate::vm::skills::{Action, Command, EnvInfo, Page, PageKey};

impl RootView {
    /// `skills.open`: the page over every rail environment, one `skill.status` to each connected one.
    pub(super) fn open_skills(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.skills.is_some() {
            return;
        }
        let page = Page::open(&self.skills_envs(cx));
        let read = page.connected();
        let view = cx.new(|cx| {
            let mut view = SkillsView::new(page, cx);
            view.slide_in(cx);
            view
        });
        cx.subscribe_in(&view, window, |this, _, event: &SkillsEvent, window, cx| match event {
            SkillsEvent::Close => this.close_skills(window, cx),
            SkillsEvent::Run(command) => this.skills_command(command.clone(), window, cx),
        })
        .detach();
        self.note_invoker(window, cx);
        window.focus(&view.focus_handle(cx), cx);
        self.replace_leaving();
        self.skills = Some(view);
        for env in read {
            self.skills_send(&env, SkillCall::Status, cx);
        }
        cx.notify();
    }

    /// Escape, the close button or the scrim: the page closes and focus returns to its invoker.
    fn close_skills(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.skills.take() {
            self.leave(view, cx);
            self.restore_invoker(window, cx);
            cx.notify();
        }
    }

    /// The rail's environments as the page lists them: visible ones in rail order, with their state and home.
    fn skills_envs(&self, cx: &gpui::App) -> Vec<EnvInfo> {
        let Some(s) = &self.session else { return Vec::new() };
        s.rail
            .read(cx)
            .model()
            .envs
            .iter()
            .map(|env| EnvInfo {
                id: env.id.clone(),
                label: env_label(&env.id, &env.name),
                state: env.state,
                home: s
                    .envs
                    .iter()
                    .find(|e| e.spec.id == env.id)
                    .and_then(|e| e.welcome.as_ref())
                    .map_or_else(String::new, |w| w.env.home.clone()),
            })
            .collect()
    }

    /// Sends `call` to `env`'s daemon; the page shows the failure when no live connection takes it.
    fn skills_send(&mut self, env: &str, call: SkillCall, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let Some(conn) = s.envs.iter_mut().find(|e| e.spec.id == env) else {
            return;
        };
        if conn.skill(call) {
            return;
        }
        let message = not_connected(&conn.spec.name);
        if let Some(view) = self.skills.clone() {
            view.update(cx, |view, cx| {
                view.update_page(cx, |page| page.failed(env, call.target(), &message))
            });
        }
    }

    /// What the page asked for: a request to one environment, or the start confirmation of a stopped distro.
    fn skills_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Send { env, target, action } => {
                let call = match action {
                    Action::Install | Action::Update => SkillCall::Install(target),
                    Action::Remove => SkillCall::Remove(target),
                };
                self.skills_send(&env, call, cx);
            }
            Command::Start(env) => self.ask_to_start_env(&env, window, cx),
        }
    }

    /// `skill.*` `call` of environment `env` ended.
    pub(super) fn skills_answer(
        &mut self,
        env: usize,
        call: SkillCall,
        result: Result<SkillStatus, String>,
        cx: &mut Context<Self>,
    ) {
        let (Some(view), Some(s)) = (self.skills.clone(), self.session.as_ref()) else {
            return;
        };
        let Some(id) = s.envs.get(env).map(|e| e.spec.id.clone()) else {
            return;
        };
        match result {
            Ok(status) => view.update(cx, |view, cx| {
                view.update_page(cx, |page| page.answered(&id, &status, call.target()))
            }),
            Err(message) => {
                view.update(cx, |view, cx| {
                    view.update_page(cx, |page| page.failed(&id, call.target(), &message))
                });
                // The row may have changed under the page (a target modified since): read it again. A failed read
                // is not retried.
                if call != SkillCall::Status {
                    self.skills_send(&id, SkillCall::Status, cx);
                }
            }
        }
    }

    /// The rail's environments changed: the page's sections follow, and an environment that just connected is read.
    pub(super) fn sync_skills(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.skills.clone() else { return };
        let envs = self.skills_envs(cx);
        let read = view.update(cx, |view, cx| view.update_page(cx, |page| page.sync(&envs)));
        for env in read {
            self.skills_send(&env, SkillCall::Status, cx);
        }
    }

    /// An open page takes its keys and swallows every other chord (it is modal). True when the page is open.
    pub(super) fn skills_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.skills.clone() else {
            return false;
        };
        if let Some(key) = actions::chord_from_keystroke(&event.keystroke).and_then(PageKey::from_chord) {
            view.update(cx, |view, cx| view.handle_key(key, cx));
        }
        cx.stop_propagation();
        true
    }

    /// The open Agent skills page's model, for tests.
    pub fn skills_page(&self, cx: &gpui::App) -> Option<Page> {
        self.skills.as_ref().map(|view| view.read(cx).page().clone())
    }
}
