//! The Agents page (M3.U12, D47): opening it from the palette, the rail settings button or the question's `Choose`,
//! sending its requests to each environment's own daemon, merging the answers, following the rail's environments, and
//! its keys. Opening it settles what was offered: the user decides here. The harnesses' versions are read with each
//! environment, and again when an agent starts or ends, or while an update runs that this app did not ask for.

use std::time::Duration;

use gpui::{AppContext as _, Context, Focusable as _, KeyDownEvent, Window};
use zookeepr_proto::setup::SetupStatus;

use super::RootView;
use super::front::ByItself as _;
use super::setup::serving;
use crate::ui::actions;
use crate::ui::skills::{SkillsEvent, SkillsView};
use crate::vm::conn_state::not_connected;
use crate::vm::rail::env_label;
use crate::vm::setup::{Plan, SetupCall};
use crate::vm::skills::{Command, EnvInfo, Page, PageKey};

/// How often the versions are read while an update runs whose end nobody tells.
const ELSEWHERE: Duration = Duration::from_secs(5);

impl RootView {
    /// `skills.open`: the page over every rail environment, one read of each connected one.
    pub(super) fn open_skills(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.skills.is_some() {
            return;
        }
        let mut page = Page::open(&self.skills_envs(cx));
        if self.setup_runs() {
            page.ran(None);
        }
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
        self.focus_opened(&view.focus_handle(cx), window, cx);
        self.replace_leaving(cx);
        self.skills = Some(view);
        for env in read {
            self.read_page(&env, cx);
        }
        cx.notify();
    }

    /// Escape, the close button or the scrim: the page closes and focus returns to its invoker.
    fn close_skills(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.skills.take() {
            view.update(cx, |view, _| view.end_timers());
            self.leave(view, cx);
            self.restore_invoker(window, cx);
            cx.notify();
        }
    }

    /// The rail's environments as the page lists them: visible ones in rail order, with their state and home. One that
    /// takes no requests yet is starting: the page reads it once it does.
    fn skills_envs(&self, cx: &gpui::App) -> Vec<EnvInfo> {
        let Some(s) = &self.session else { return Vec::new() };
        let rail = &s.rail.read(cx).model().envs;
        rail.iter()
            .map(|env| {
                let conn = s.envs.iter().find(|conn| conn.spec.id == env.id);
                let welcome = conn.and_then(|conn| conn.welcome.as_ref());
                EnvInfo {
                    id: env.id.clone(),
                    label: env_label(&env.id, &env.name),
                    state: serving(env.state, conn),
                    home: welcome.map_or_else(String::new, |w| w.env.home.clone()),
                }
            })
            .collect()
    }

    /// Reads `env` for the open page: the answer that the user decides here carries the status. An older core only
    /// has the status, and no versions.
    fn read_page(&mut self, env: &str, cx: &mut Context<Self>) {
        if let Some(at) = self.env_at(env)
            && let Some(s) = &mut self.session
        {
            s.envs[at].versions.opened();
            s.envs[at].read_versions();
            self.show_versions(at, cx);
        }
        let sets_up = self
            .session
            .as_ref()
            .and_then(|s| s.envs.iter().find(|conn| conn.spec.id == env))
            .is_some_and(|conn| conn.sets_up());
        let call = if sets_up {
            SetupCall::Answer { choose: true }
        } else {
            SetupCall::Status
        };
        self.send_page(env, call, cx);
    }

    /// Sends `call` to `env`'s daemon; the page shows the failure when no live connection takes it.
    fn send_page(&mut self, env: &str, call: SetupCall, cx: &mut Context<Self>) {
        let Some(name) = self
            .session
            .as_ref()
            .and_then(|s| s.envs.iter().find(|conn| conn.spec.id == env))
            .map(|conn| conn.spec.name.clone())
        else {
            return;
        };
        if self.send_setup(env, call.clone()) {
            return;
        }
        if let Some(view) = self.skills.clone() {
            view.update(cx, |view, cx| {
                view.update_page(cx, |page| page.failed(env, &call, &not_connected(&name)))
            });
        }
    }

    /// What the page asked for: a request to one environment, a "Set up all", or the start of a stopped distro.
    fn skills_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Send { env, key, action } => self.send_page(&env, action.call(&key), cx),
            Command::Close => self.close_skills(window, cx),
            Command::Start(env) => self.start_asked(&env, window, cx),
            Command::InstallAll => self.run_setup(Plan::All, cx),
            Command::Copy(command) => self.copy_text(command, cx),
            Command::Sessions { env, key, update } => {
                if let Some(conn) = self.conn_at(&env) {
                    conn.update_sessions(&key, update);
                }
            }
            Command::Update(harnesses) => {
                for (env, harness) in harnesses {
                    if let Some(at) = self.env_at(&env)
                        && let Some(s) = &mut self.session
                    {
                        s.envs[at].update_harness(&harness);
                        self.show_versions(at, cx);
                    }
                }
            }
        }
    }

    pub(super) fn env_at(&self, id: &str) -> Option<usize> {
        self.session.as_ref()?.envs.iter().position(|conn| conn.spec.id == id)
    }

    /// The open page shows what the connection of environment `env` knows of its harnesses' versions.
    pub(super) fn show_versions(&mut self, env: usize, cx: &mut Context<Self>) {
        if let (Some(view), Some(s)) = (&self.skills, &self.session) {
            let conn = &s.envs[env];
            view.update(cx, |view, cx| {
                view.update_page(cx, |page| page.set_versions(&conn.spec.id, &conn.versions))
            });
        }
    }

    /// The versions of environment `env` changed. An update asked for elsewhere is looked at until it ends or the page
    /// closes; nothing else reads them on a timer.
    pub(super) fn versions_changed(&mut self, env: usize, cx: &mut Context<Self>) {
        self.show_versions(env, cx);
        // An agent may have started or ended while the answer was on its way.
        self.reread_versions(env, cx);
        let (Some(view), Some(s)) = (self.skills.clone(), &self.session) else {
            return;
        };
        let conn = &s.envs[env];
        let task = conn.versions.updates_elsewhere().then(|| {
            let id = conn.spec.id.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ELSEWHERE).await;
                // The root may be gone, and the environment with it.
                let _ = this.by_itself(cx, |this, cx| {
                    if let Some(at) = this.env_at(&id)
                        && let Some(s) = &mut this.session
                    {
                        s.envs[at].read_versions();
                        this.show_versions(at, cx);
                    }
                });
            })
        });
        view.update(cx, |view, _| view.reread(env, task));
    }

    /// Terminals of environment `env` changed: the open page's versions are read again once an agent started or ended.
    pub(super) fn reread_versions(&mut self, env: usize, cx: &mut Context<Self>) {
        if self.skills.is_none() {
            return;
        }
        if self.session.as_mut().is_some_and(|s| s.envs[env].follow_agents()) {
            self.show_versions(env, cx);
        }
        if let Some(conn) = self.session.as_mut().map(|s| &mut s.envs[env])
            && !conn.versions.asking
            && conn.versions_outdated()
            && conn.read_versions()
        {
            self.show_versions(env, cx);
        }
    }

    /// `call` of environment `env` ended: the open page shows it.
    pub(super) fn page_answered(
        &mut self,
        env: usize,
        call: &SetupCall,
        result: &Result<SetupStatus, String>,
        cx: &mut Context<Self>,
    ) {
        let (Some(view), Some(s)) = (self.skills.clone(), self.session.as_ref()) else {
            return;
        };
        let (id, sets_up) = (s.envs[env].spec.id.clone(), s.envs[env].sets_up());
        view.update(cx, |view, cx| {
            view.update_page(cx, |page| match result {
                Ok(status) => page.answered(&id, status, !sets_up, call),
                Err(message) => page.failed(&id, call, message),
            })
        });
        // What is there may have changed under the page: it is read again. A failed read is not retried.
        if result.is_err() && *call != SetupCall::Status && self.send_setup(&id, SetupCall::Status) {
            cx.notify();
        }
    }

    /// The rail's environments changed: the page's sections follow, and an environment that just connected is read.
    pub(super) fn sync_skills(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.skills.clone() else { return };
        let envs = self.skills_envs(cx);
        let read = view.update(cx, |view, cx| view.update_page(cx, |page| page.sync(&envs)));
        for env in read {
            self.read_page(&env, cx);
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

    /// Whether the open page reads versions again on its own ([`SkillsView::rereads`]), for tests.
    pub fn follows_an_update(&self, cx: &gpui::App) -> bool {
        self.skills.as_ref().is_some_and(|view| view.read(cx).rereads())
    }

    /// Whether the open page's summary is about to go by itself, for tests.
    pub fn times_summary(&self, cx: &gpui::App) -> bool {
        self.skills.as_ref().is_some_and(|view| view.read(cx).summary_timed())
    }

    /// The open Agents page's model, for tests.
    pub fn skills_page(&self, cx: &gpui::App) -> Option<Page> {
        self.skills.as_ref().map(|view| view.read(cx).page().clone())
    }
}
