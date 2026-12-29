//! The agents' setup on the root (User decisions 2026-12-22): reading it when an environment connects, asking `Set up
//! your agents?` once nothing else is open, the bar that offers what came later, and "Set up all" with its summary.
//! What is offered and how the summary reads is decided in `vm/setup.rs`.

use std::time::Duration;

use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use zookeepr_proto::setup::SetupStatus;

use super::{RootView, Session, bar, bar_action};
use crate::conn::env::EnvConn;
use crate::ui::{press::released, tabs, test_ids::ui_id, theme};
use crate::vm::close;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::rail::{EnvState, NATIVE_ID};
use crate::vm::setup::{self, Env, Known, Offer, Plan, RUNNING, Reply, Run, SetupCall};
use crate::vm::trust;

/// The state of an environment for what is asked of its core: a connected one that is being restarted into this app's
/// build takes no request yet, so it is starting.
pub(super) fn serving(rail: EnvState, conn: Option<&EnvConn>) -> EnvState {
    match rail {
        EnvState::Connected if conn.is_some_and(|conn| !conn.admits()) => EnvState::Starting,
        state => state,
    }
}

/// Whether what environment `id` offers may open over the window: a question takes the keys, so a server's comes only
/// while it is selected.
pub(super) fn may_ask(s: &Session, id: &str) -> bool {
    s.env().spec.id == id || !trust::is_server(id)
}

/// Of `envs`, those that may ask now.
fn asking<'a>(s: &Session, mut envs: Vec<Env<'a>>) -> Vec<Env<'a>> {
    envs.retain(|env| may_ask(s, &env.id));
    envs
}

/// The rail's environments with what each core told of its setup.
fn envs_of<'a>(s: &'a Session, cx: &gpui::App) -> Vec<Env<'a>> {
    let rail = &s.rail.read(cx).model().envs;
    rail.iter()
        .map(|env| {
            let conn = s.envs.iter().find(|conn| conn.spec.id == env.id);
            Env {
                id: env.id.clone(),
                name: env.name.clone(),
                state: serving(env.state, conn),
                known: conn.map_or(Known::Nothing, EnvConn::setup),
            }
        })
        .collect()
}

impl RootView {
    fn setup_envs(&self, cx: &gpui::App) -> Vec<Env<'_>> {
        self.session.as_ref().map_or_else(Vec::new, |s| envs_of(s, cx))
    }

    /// The environments that may ask now ([`may_ask`]).
    fn asking_envs(&self, cx: &gpui::App) -> Vec<Env<'_>> {
        let s = self.session.as_ref();
        s.map_or_else(Vec::new, |s| asking(s, envs_of(s, cx)))
    }

    /// Sends `call` to environment `id`; false when its core cannot take it.
    pub(super) fn send_setup(&mut self, id: &str, call: SetupCall) -> bool {
        let conn = self
            .session
            .as_mut()
            .and_then(|s| s.envs.iter_mut().find(|conn| conn.spec.id == id));
        conn.is_some_and(|conn| conn.request_setup(call))
    }

    /// Environment `env` connected: what is set up there is read, window or not.
    pub(super) fn read_setup(&mut self, env: usize) {
        if let Some(s) = self.session.as_mut() {
            s.envs[env].read_setup();
        }
    }

    /// `harness_hooks` changed: what the page shows and the question offers was so before it. Both come back with what
    /// the cores tell now.
    pub(super) fn void_setup(&mut self, cx: &mut Context<Self>) {
        if let (Some(view), Some(s)) = (self.skills.clone(), &self.session) {
            let void = s.envs.iter().filter(|conn| conn.setup() == Known::Nothing);
            view.update(cx, |view, cx| {
                view.update_page(cx, |page| void.for_each(|conn| page.void(&conn.spec.id)))
            });
        }
        if let Some(window) = self.window.filter(|_| self.asks_setup(cx)) {
            let root = cx.weak_entity();
            // Before any key or click that follows.
            cx.defer(move |cx| {
                // The window may be gone, and the question with it.
                let _ = cx.update_window(window, |_, window, cx| {
                    root.update(cx, |root, cx| root.withdraw_question(window, cx))
                });
            });
        }
        cx.notify();
    }

    /// The open question closes without an answer.
    pub(super) fn withdraw_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asks(cx) {
            self.close_dialog(cx);
            self.restore_invoker(window, cx);
            cx.notify();
        }
    }

    /// `call` of environment `env` ended: a running "Set up all" follows, and the page unless what is told is `void`.
    pub(super) fn setup_answered(
        &mut self,
        env: usize,
        call: &SetupCall,
        result: &Result<SetupStatus, String>,
        void: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.session.as_ref().map(|s| s.envs[env].spec.id.clone()) else {
            return;
        };
        if !void {
            self.page_answered(env, call, result, cx);
        }
        let answer = result.as_ref().map_err(String::as_str);
        if let Some(run) = &mut self.setup_run
            && run.answered(&id, call, answer)
        {
            self.finish_run(cx);
        }
        cx.notify();
    }

    /// Whether something that opens on its own has to wait: there is no window, or something else is open in it.
    pub(super) fn covered(&self) -> bool {
        self.ask_view().is_some() || self.settings.is_some() || self.covered_for_question()
    }

    /// Whether a question of `ssh` has to wait: it comes before everything else that opens on its own,
    /// and shows over the settings page.
    pub(super) fn covered_for_question(&self) -> bool {
        self.window.is_none()
            || self.palette.is_some()
            || self.dialog.is_some()
            || self.page_open()
            || self.edit_modal().is_some()
            || self.typing_server()
            || self.usage.is_some()
            || self.update_card().is_some()
    }

    /// After every change of the root: once what covered the window is gone, however it closed, what waited for it opens,
    /// unless the close itself opens something else.
    pub(super) fn follow_cover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_given_up(window, cx);
        self.settle_app_asks(cx);
        self.follow_set_up(window, cx);
        self.follow_asking(window, cx);
        self.follow_unstopped(window, cx);
        self.follow_question(window, cx);
        let covered = self.covered();
        let was = std::mem::replace(&mut self.was_covered, covered);
        if covered != was {
            tabs::cover(covered, window, cx);
        }
        if was && !covered {
            cx.defer_in(window, |this, window, cx| this.open_waiting(window, cx));
        }
    }

    /// Opens what waited for a window with nothing else open: the question sessions wait for first, then the setup's, else
    /// what the update notice has to say.
    pub(super) fn open_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_question(window, cx);
        self.was_covered = self.covered();
        self.tell_failed_updates(cx);
        self.ask_update_first(window, cx);
        self.ask_setup(window, cx);
        self.show_unseen_update(cx);
    }

    /// Asks the question when it is due: once connected cores have told, with a window, with nothing else open and with no
    /// session waiting for the other question, which may still wait for what it is to name. An
    /// open one is withdrawn when something else is offered by now (an environment that was answered for joined): what
    /// is offered then comes by itself.
    fn ask_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.asks_setup(cx);
        if !asked && (self.setup_run.is_some() || self.update_first.is_some() || self.covered()) {
            return;
        }
        let question = match self.setup_offer(cx) {
            None => return,
            Some(Offer::Question { hooks }) => Some(setup::question(hooks)),
            Some(Offer::Bar(_)) => None,
        };
        if asked {
            if self.dialog(cx) != question.as_ref() {
                self.withdraw_question(window, cx);
            }
        } else if let Some(question) = question
            && !self.is_typing(window, cx)
        {
            self.open_dialog(question, window, cx);
        }
    }

    /// Whether the open dialog is the question. It belongs to no environment, so showing another one leaves it open.
    pub(super) fn asks_setup(&self, cx: &gpui::App) -> bool {
        self.dialog(cx)
            .is_some_and(|dialog| matches!(dialog.action, close::Action::Agents(_)))
    }

    /// Whether the open dialog is a question about the agents of every environment.
    pub(super) fn asks(&self, cx: &gpui::App) -> bool {
        self.asks_setup(cx) || self.asks_update_first(cx)
    }

    /// The user's answer to the question, for every environment connected now ([`Plan::All`]), or to the bar, for what
    /// it offered.
    pub(super) fn setup_reply(&mut self, reply: Reply, plan: Plan, window: &mut Window, cx: &mut Context<Self>) {
        match reply {
            Reply::InstallAll => self.run_setup(plan, cx),
            Reply::Choose => self.open_skills(window, cx),
            Reply::NotNow => {
                for env in setup::declined(&self.setup_envs(cx), &plan) {
                    self.send_setup(&env, SetupCall::Answer { choose: false });
                }
            }
        }
        cx.notify();
    }

    /// `agents.install_all`, the page's `Set up all` and the question's: one at a time.
    pub(super) fn run_setup(&mut self, plan: Plan, cx: &mut Context<Self>) {
        if self.setup_run.is_some() {
            return;
        }
        let (mut run, calls) = Run::start(&self.setup_envs(cx), &plan);
        for (env, call) in calls {
            if !self.send_setup(&env, call.clone()) {
                run.answered(&env, &call, Err("not connected"));
            }
        }
        self.setup_run = Some(run);
        self.show_run(None, cx);
        self.finish_run(cx);
        cx.notify();
    }

    /// Once every environment answered, the summary replaces the progress.
    fn finish_run(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = self.setup_run.take_if(|run| run.ended()) {
            self.show_run(Some(&run), cx);
        }
    }

    /// A running "Set up all" (`None`) or what an ended one did: on the open page, else in the notice bar. What needs
    /// nothing from the user goes from there by itself.
    fn show_run(&mut self, ended: Option<&Run>, cx: &mut Context<Self>) {
        if let Some(view) = self.skills.clone() {
            view.update(cx, |view, cx| view.ran(ended, cx));
            // The bar may still say that it runs, from before the page opened.
            if self.notice.as_ref().is_some_and(|notice| notice.text == RUNNING) {
                self.notice = None;
            }
            return;
        }
        self.notice = Some(match ended {
            None => Notice::new(NoticeKind::Progress, RUNNING.to_owned()),
            Some(run) if run.has_failed() => Notice::new(NoticeKind::Error, run.summary()),
            Some(run) if run.all_done() => Notice::new(NoticeKind::Done, run.summary()),
            Some(run) => Notice::new(NoticeKind::Info, run.summary()),
        });
        self.passing = None;
    }

    /// The timer of a notice that goes by itself, before each frame: it runs from the first one that shows the notice
    /// to its end, and goes with it.
    pub(super) fn time_notice(&mut self, cx: &mut Context<Self>) {
        let passing = self
            .notice
            .as_ref()
            .and_then(|notice| Some((notice, notice.stays_ms()?)));
        let Some((notice, stays)) = passing else {
            self.passing = None;
            return;
        };
        if self.passing.as_ref().is_some_and(|(timed, _)| timed == notice) {
            return;
        }
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(stays)).await;
            released(cx).await;
            // The root may be gone, and the notice with it.
            let _ = this.update(cx, |this, cx| {
                // Another one may have come while no frame was drawn (a minimized window).
                if let Some((timed, _)) = this.passing.take()
                    && this.notice.as_ref() == Some(&timed)
                {
                    this.notice = None;
                    cx.notify();
                }
            });
        });
        self.passing = Some((notice.clone(), timer));
    }

    /// Whether a "Set up all" runs.
    pub(super) fn setup_runs(&self) -> bool {
        self.setup_run.is_some()
    }

    /// The bar that offers what appeared after the first answer (`term.setup`).
    pub(super) fn setup_bar(&self, s: &Session, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Offer::Bar(text)) = setup::offer(&asking(s, envs_of(s, cx)), NATIVE_ID) else {
            return None;
        };
        let actions = Reply::ALL.map(|reply| {
            bar_action(
                format!("term.setup.action:{}", reply.label()),
                reply.label().to_owned(),
                cx.listener(move |this, _, window, cx| {
                    let plan = Plan::Offered(setup::offered(&this.asking_envs(cx)));
                    this.setup_reply(reply, plan, window, cx);
                }),
            )
        });
        let whole = text.clone();
        let line = div()
            .id("term.setup.text")
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(theme::FG)
            .child(text)
            .tooltip(move |_, cx| tabs::tooltip(&whole, cx));
        Some(ui_id(bar(window).child(line).children(actions), "term.setup").into_any_element())
    }

    /// What is offered and whether a "Set up all" runs, for tests and the e2e control channel.
    pub fn setup_offer(&self, cx: &gpui::App) -> Option<Offer> {
        setup::offer(&self.asking_envs(cx), NATIVE_ID)
    }
}
