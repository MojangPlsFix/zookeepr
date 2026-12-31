//! The questions of `ssh` in the window (DECISIONS "Questions of a server's ssh"): only a connection the user started asks
//! ([`RootView::connect_asking`]); its questions show while its server is the selected environment, or over the
//! settings page, and nothing else is open; they wait otherwise, without a window too. What is shown and where an answer goes is `vm/ask.rs`'s.

use std::collections::BTreeMap;

use gpui::{AppContext as _, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, Task, Window};
use zookeepr_proto::ssh_ask::{FromAsk, Secret};

use super::front::ByItself as _;
use super::{Incoming, RootView};
use crate::conn::ask::Asker;
use crate::conn::{Item, Launch};
use crate::ui::actions;
use crate::ui::ask_dialog::{AskEvent, AskView, ask_key};
use crate::ui::press::released;
use crate::vm::ask::{About, Asks, GivenUp, Sheet};
use crate::vm::conn_state::Phase;
use crate::vm::keymap::{self, Focus, Route};
use crate::vm::rail::NATIVE_ID;
use crate::vm::server::End;

type Then = Box<dyn FnOnce(&mut RootView, End, &mut Context<RootView>)>;

/// The sign-ins the user started, by environment id, and the open dialog.
#[derive(Default)]
pub(super) struct Asking {
    connections: BTreeMap<String, Connection>,
    open: Option<Open>,
    /// Counts the sign-ins, so that a listener that starts late knows whether it is still wanted.
    started: u64,
}

struct Connection {
    no: u64,
    asks: Asks,
    /// `None` before it runs, and once no question can come any more.
    asker: Option<Asker>,
    /// It is the environment's own link, and ends with it.
    link: bool,
    cancelled: Option<Then>,
    _pump: Task<()>,
}

struct Open {
    env: String,
    about: About,
    view: Entity<AskView>,
    /// The chrome focus stop that had focus when it opened (`None`: the terminal did).
    invoker: Option<FocusHandle>,
}

impl RootView {
    /// Why the selected server is not connected.
    #[cfg(feature = "ui-test")]
    pub fn end(&self) -> Option<&End> {
        self.session.as_ref()?.env().state.end()
    }

    /// Shows environment `id`, also one that the rail does not list.
    #[cfg(feature = "ui-test")]
    pub fn show_env(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // his-hand: a click in the rail does the same.
        self.by_hand(cx);
        self.rail_action(crate::vm::rail::RailAction::SelectEnv(id.to_owned()), window, cx);
    }

    /// Whether the user is signing in to environment `id`, or may be asked to any moment.
    pub(super) fn signing_in(&self, id: &str) -> bool {
        self.asking.connections.get(id).is_some_and(|c| c.cancelled.is_some())
    }

    /// The open question.
    pub fn ask_view(&self) -> Option<&Entity<AskView>> {
        self.asking.open.as_ref().map(|open| &open.view)
    }

    /// Connects environment `env` by `launch`, whose `ssh` may ask, for this one attempt: the environment keeps its own
    /// launch. Only for a click of the user.
    pub fn connect_asking(&mut self, env: usize, launch: Launch, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let connect = s.envs[env].spec.id.clone();
        let cancel = connect.clone();
        s.retry.remove(&env);
        s.envs[env].linked = true;
        s.envs[env].state.restart();
        self.with_questions(
            env,
            launch,
            move |root, why, cx| {
                root.give_up(&cancel, why, cx);
                cx.notify();
            },
            move |root, launch, cx| {
                let Some(env) = root.env_at(&connect) else { return };
                let spec = |root: &mut Self, launch| {
                    let conn = root.session.as_mut().map(|s| &mut s.envs[env]);
                    conn.and_then(|conn| std::mem::replace(&mut conn.spec.launch, launch))
                };
                let own = spec(root, Some(launch));
                root.spawn_link(env, cx);
                spec(root, own);
                if let Some(connection) = root.asking.connections.get_mut(&connect) {
                    connection.link = true;
                }
                root.settle_questions(cx);
                cx.notify();
            },
            cx,
        );
        cx.notify();
    }

    /// Gives `ready` the `launch` of one more `ssh` for environment `env`, whose questions show in the window from then on,
    /// until [`RootView::end_questions`]. `cancelled` runs instead of an answer, with the reason, when the user gives up,
    /// or when nothing can ask him.
    pub fn with_questions(
        &mut self,
        env: usize,
        launch: Launch,
        cancelled: impl FnOnce(&mut RootView, End, &mut Context<RootView>) + 'static,
        ready: impl FnOnce(&mut RootView, Launch, &mut Context<RootView>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.session.as_ref() else { return };
        let spec = &s.envs[env].spec;
        let (id, name) = (spec.id.clone(), spec.name.clone());
        // The `zookeepr` that is this computer's bridge.
        let native = s.envs.iter().find(|env| env.spec.id == NATIVE_ID);
        let native = native.and_then(|env| env.spec.launch.clone());
        self.end_questions(env, cx);
        self.asking.started += 1;
        let no = self.asking.started;
        let start = cx.background_executor().spawn(async move {
            let native = native.ok_or("zookeepr is not installed")?;
            Asker::start(&native).map_err(|err| err.to_string())
        });
        let of = id.clone();
        let pump = cx.spawn(async move |this, cx| {
            let started = start.await;
            released(cx).await;
            let Ok(Some(told)) = this.by_itself(cx, |root, cx| root.asker_started(&of, no, started, launch, ready, cx))
            else {
                return;
            };
            loop {
                let messages = told.next().await;
                released(cx).await;
                if this.by_itself(cx, |root, cx| root.told(&of, messages, cx)).is_err() {
                    return;
                }
            }
        });
        let connection = Connection {
            no,
            asks: Asks::new(&name),
            asker: None,
            link: false,
            cancelled: Some(Box::new(cancelled)),
            _pump: pump,
        };
        self.asking.connections.insert(id, connection);
    }

    /// The dialog about the changed identity of environment `env`, when that is why it is not connected.
    pub fn show_changed_host(&mut self, env: usize, cx: &mut Context<Self>) {
        let Some(conn) = self.session.as_ref().map(|s| &s.envs[env]) else {
            return;
        };
        // Its banner stands while a new attempt runs too, until that says otherwise.
        if let Some(End::ChangedHost(host)) = conn.state.reason() {
            let mut asks = Asks::new(&conn.spec.name);
            asks.host_changed(host.clone());
            let connection = Connection {
                no: 0,
                asks,
                asker: None,
                link: false,
                cancelled: None,
                _pump: Task::ready(()),
            };
            self.asking.connections.insert(conn.spec.id.clone(), connection);
            cx.notify();
        }
    }

    /// The listener of sign-in `no` runs, or not.
    fn asker_started(
        &mut self,
        id: &str,
        no: u64,
        started: Result<Asker, String>,
        launch: Launch,
        ready: impl FnOnce(&mut RootView, Launch, &mut Context<RootView>),
        cx: &mut Context<Self>,
    ) -> Option<crate::conn::ask::Told> {
        let connection = self.asking.connections.get_mut(id).filter(|c| c.no == no)?;
        match started {
            Ok(asker) => {
                let (launch, told) = (asker.serve(launch), asker.told());
                connection.asker = Some(asker);
                ready(self, launch, cx);
                Some(told)
            }
            Err(err) => {
                tracing::error!(error = %err, "ssh cannot ask");
                let cancelled = connection.cancelled.take();
                self.asking.connections.remove(id);
                if let Some(cancelled) = cancelled {
                    cancelled(self, End::CannotAsk(err), cx);
                }
                cx.notify();
                None
            }
        }
    }

    fn told(&mut self, id: &str, messages: Vec<FromAsk>, cx: &mut Context<Self>) {
        let Some(connection) = self.asking.connections.get_mut(id) else {
            return;
        };
        for message in messages {
            match message {
                FromAsk::Ask { id, prompt, hint } => {
                    let refusal = connection.asks.asked(id, &prompt, hint.as_deref());
                    if let (Some(refusal), Some(asker)) = (refusal, connection.asker.as_mut()) {
                        asker.send(&refusal);
                    }
                }
                FromAsk::Gone { id } => connection.asks.gone(id),
                FromAsk::Ready { .. } => {}
            }
        }
        // What it shows follows (`follow_question`).
        cx.notify();
    }

    /// No question of environment `env` can come or be answered any more. One the user has in front of him says so.
    pub fn end_questions(&mut self, env: usize, cx: &mut Context<Self>) {
        let Some(id) = self.session.as_ref().map(|s| s.envs[env].spec.id.clone()) else {
            return;
        };
        if let Some(connection) = self.asking.connections.get_mut(&id) {
            connection.asker = None;
            connection.cancelled = None;
            connection._pump = Task::ready(());
            connection.asks.ended();
            self.forget_answered(&id);
            cx.notify();
        }
    }

    /// A sign-in that is over goes once it has nothing more to say.
    fn forget_answered(&mut self, id: &str) {
        let over = |c: &Connection| c.cancelled.is_none() && c.asks.sheet().is_none();
        if self.asking.connections.get(id).is_some_and(over) {
            self.asking.connections.remove(id);
        }
    }

    /// After every batch: a link that ended, or whose core answered, asks nothing more.
    pub(super) fn settle_questions(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let settled: Vec<usize> = (0..s.envs.len())
            .filter(|&env| {
                let conn = &s.envs[env];
                let connection = self.asking.connections.get(&conn.spec.id);
                connection.is_some_and(|c| c.link && c.cancelled.is_some())
                    && (conn.wire().is_none() || matches!(conn.state.phase(), Phase::Connected | Phase::Refused { .. }))
            })
            .collect();
        for env in settled {
            let Some(conn) = self.session.as_ref().map(|s| &s.envs[env]) else {
                return;
            };
            if let Some(End::ChangedHost(host)) = conn.state.end()
                && let Some(connection) = self.asking.connections.get_mut(&conn.spec.id)
            {
                connection.asks.host_changed(host.clone());
            }
            self.end_questions(env, cx);
        }
    }

    /// Ends the link of environment `id` as if its `ssh` had ended by `end`; dropping it kills `ssh`.
    fn give_up(&mut self, id: &str, end: End, cx: &mut Context<Self>) {
        let now = self.now_ms(cx);
        let (Some(env), Some(s)) = (self.env_at(id), self.session.as_mut()) else {
            return;
        };
        let conn = &mut s.envs[env];
        if conn.wire().is_none() {
            conn.state.ended_by(end);
            // Its first attempt may not have begun.
            conn.state.lost(now);
            self.refresh_rail(cx);
            return;
        }
        if end == End::SignIn {
            // Then his answer is what is missing. The server refused nothing.
            conn.state.set_asked(false);
        }
        let link = conn.link_no();
        for item in [Item::Why(end), Item::Ended("given up".to_owned())] {
            s.inbox.push(Incoming { env, link, item });
        }
    }

    /// The server whose question is to be shown, and what it asks: the selected one; over the settings page, where the user
    /// connects servers without selecting them, the one that asks already, else any.
    pub(super) fn asks_now(&self) -> Option<(String, About, Sheet)> {
        let of = |id: &str| {
            let (about, sheet) = self.asking.connections.get(id)?.asks.sheet()?;
            Some((id.to_owned(), about, sheet))
        };
        let selected = self.session.as_ref().map(|s| s.env().spec.id.as_str());
        if self.settings.is_none() {
            return of(selected?);
        }
        let open = self.asking.open.as_ref().map(|open| open.env.as_str());
        let others = self.asking.connections.keys().map(String::as_str);
        open.into_iter().chain(selected).chain(others).find_map(of)
    }

    /// Whether something is asked, shown or not.
    #[cfg(feature = "ui-test")]
    pub fn is_asked(&self) -> bool {
        self.asks_now().is_some()
    }

    /// After every change of the root: the dialog shows what is asked now.
    pub(super) fn follow_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.asks_now();
        let shown = self.asking.open.as_ref().map(|open| (open.env.as_str(), open.about));
        if shown == wanted.as_ref().map(|(id, about, _)| (id.as_str(), *about)) {
            return;
        }
        let Some((env, about, sheet)) = wanted else {
            self.close_question(window, cx);
            return;
        };
        if self.covered_for_question() || (self.asking.open.is_none() && !self.may_question(window, cx)) {
            return;
        }
        // One dialog after another keeps its place and the focus to return to.
        let previous = self.asking.open.take();
        let invoker = match &previous {
            Some(open) => open.invoker.clone(),
            None => self.chrome_focus(window, cx),
        };
        let view = cx.new(|cx| {
            let mut view = AskView::new(sheet, cx);
            if previous.is_none() {
                view.slide_in(cx);
            }
            view
        });
        cx.subscribe_in(&view, window, |this, view, event: &AskEvent, window, cx| {
            // One that is not open any more answers nothing.
            if this.ask_view() == Some(view) {
                this.ask_event(event, window, cx);
            }
        })
        .detach();
        self.focus_opened(&view.focus_handle(cx), window, cx);
        self.replace_leaving(cx);
        if let Some(connection) = self.asking.connections.get_mut(&env) {
            connection.asks.shown();
        }
        self.asking.open = Some(Open {
            env,
            about,
            view,
            invoker,
        });
        self.push_views(window, cx);
        cx.notify();
    }

    fn close_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.asking.open.take() {
            self.leave(open.view, cx);
            self.refocus(open.invoker, window, cx);
            self.push_views(window, cx);
            cx.notify();
        }
    }

    /// Another environment is shown: its question waits until the user comes back. Focus is the caller's.
    pub(super) fn hide_question(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.asking.open.take();
        let was_open = open.is_some();
        if let Some(open) = open {
            self.leave(open.view, cx);
        }
        was_open
    }

    /// The window went; the question waits for the next one.
    pub(super) fn drop_question(&mut self) {
        self.asking.open = None;
    }

    fn ask_event(&mut self, event: &AskEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.asking.open else { return };
        let (id, about) = (open.env.clone(), open.about);
        match event {
            AskEvent::Copy(command) => self.copy_text(command.clone(), cx),
            AskEvent::Confirm(text) => {
                self.answer(&id, about, text);
                self.follow_question(window, cx);
            }
            AskEvent::Cancel => {
                let Some(connection) = self.asking.connections.get_mut(&id) else {
                    return;
                };
                match (connection.asks.dismiss(about), connection.link) {
                    (None, _) => {}
                    // The listener stays until the link is gone: without it `ssh` would send an empty password first.
                    (Some(GivenUp::Host), true) => self.give_up(&id, End::UnknownHost, cx),
                    (Some(GivenUp::SignIn), true) => self.give_up(&id, End::SignIn, cx),
                    (Some(_), false) => {
                        if let Some(cancelled) = connection.cancelled.take() {
                            cancelled(self, End::SignIn, cx);
                        }
                    }
                }
                self.forget_answered(&id);
                self.follow_question(window, cx);
            }
        }
    }

    fn answer(&mut self, id: &str, about: About, text: &Secret) {
        let About::Question(question) = about else { return };
        let Some(connection) = self.asking.connections.get_mut(id) else {
            return;
        };
        if let (Some(answer), Some(asker)) = (
            connection.asks.answer(question, text.clone()),
            connection.asker.as_mut(),
        ) {
            asker.send(&answer);
        }
    }

    /// While a question is open its keys go to it first and the global chords are swallowed; typing reaches the field.
    /// False when none is open.
    pub(super) fn ask_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.ask_view().cloned() else {
            return false;
        };
        let Some(chord) = actions::chord_from_keystroke(&event.keystroke) else {
            return true;
        };
        if let Some(key) = ask_key(chord)
            && view.read(cx).takes(key)
        {
            view.update(cx, |view, cx| view.handle_key(key, window, cx));
            cx.stop_propagation();
        } else if let Route::Global(_) = keymap::dispatch(&self.keymap, false, Focus::Field, chord) {
            cx.stop_propagation();
        }
        true
    }
}
