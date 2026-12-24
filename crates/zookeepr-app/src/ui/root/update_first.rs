//! `Update agents before they resume?` on the root (User decisions 2026-12-22): asked once nothing else is open, following
//! what the cores tell while it is, and the notice about an update that failed. What it says is decided in
//! `vm/session_updates.rs`.

use std::time::Duration;

use gpui::{Context, Window};
use zookeepr_proto::update::SessionUpdateOp;

use super::setup::{may_ask, serving};
use super::{RootView, Session};
use crate::conn::env::EnvConn;
use crate::vm::close::Action;
use crate::vm::remove::{Notice, NoticeKind};
use crate::vm::session_updates::{self, Env, Named, SessionUpdates};

/// The rail's environments that may ask now ([`may_ask`]) with what each core told of its updates with sessions.
fn envs_of<'a>(s: &'a Session, none: &'a SessionUpdates, cx: &'a gpui::App) -> Vec<Env<'a>> {
    let rail = &s.rail.read(cx).model().envs;
    rail.iter()
        .filter(|env| may_ask(s, &env.id))
        .map(|env| {
            let conn = s.envs.iter().find(|conn| conn.spec.id == env.id);
            Env {
                id: &env.id,
                name: &env.name,
                state: serving(env.state, conn),
                sessions: conn.map_or(none, |conn| &conn.versions.sessions),
            }
        })
        .collect()
}

impl RootView {
    /// Asks when it is due, with a window and nothing else open. An open one follows the cores, and closes unanswered once
    /// nothing waits any more.
    pub(super) fn ask_update_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.asks_update_first(cx);
        if !asked && !self.has_unanswered() {
            self.update_first = None;
            return;
        }
        let now = self.now_ms(cx);
        let none = SessionUpdates::default();
        let (question, checking, at) = match &self.session {
            Some(s) => {
                let envs = envs_of(s, &none, cx);
                let question = session_updates::question(&envs);
                let since = self.update_first.map_or(now, |(since, _)| since);
                let checking = session_updates::checking(&envs);
                (question, checking, session_updates::asked_at(&envs, since, now))
            }
            None => (None, false, None),
        };
        let Some(question) = question else {
            self.update_first = None;
            if asked {
                self.withdraw_question(window, cx);
            }
            return;
        };
        if asked {
            if let Some(view) = self.dialog.clone().filter(|_| self.dialog(cx) != Some(&question)) {
                view.update(cx, |view, cx| view.update_dialog(question, cx));
            }
            return;
        }
        let (since, timed) = *self.update_first.get_or_insert((now, false));
        match at {
            // Every change asks again; only the time itself needs a timer.
            Some(at) if !timed => {
                self.update_first = Some((since, true));
                let wait = Duration::from_millis(at.saturating_sub(now));
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    crate::ui::press::released(cx).await;
                    // The window may be gone: another one asks when it opens.
                    let _ = this.update_in(cx, |this, window, cx| this.open_waiting(window, cx));
                })
                .detach();
            }
            Some(_) => {}
            // The core tells when it has read them.
            None if checking || self.covered() => {}
            None => self.open_dialog(question, window, cx),
        }
    }

    /// Whether sessions of any environment that may ask wait for the user's answer.
    pub(super) fn has_unanswered(&self) -> bool {
        self.session.as_ref().is_some_and(|s| {
            let mut asking = s.envs.iter().filter(|conn| conn.versions.sessions.asks());
            asking.any(|conn| may_ask(s, &conn.spec.id))
        })
    }

    pub(super) fn asks_update_first(&self, cx: &gpui::App) -> bool {
        let dialog = self.dialog(cx);
        dialog.is_some_and(|dialog| matches!(dialog.action, Action::UpdateFirst { .. }))
    }

    /// The user's answer, for what the question named.
    pub(super) fn update_first(&mut self, update: bool, named: Named, cx: &mut Context<Self>) {
        for (env, rounds) in named {
            if let Some(conn) = self.conn_at(&env) {
                conn.answer_sessions(rounds, update);
            }
        }
        self.refresh_tray(&self.sessions_now(cx), cx);
    }

    pub(super) fn conn_at(&mut self, env: &str) -> Option<&mut EnvConn> {
        let at = self.env_at(env)?;
        Some(&mut self.session.as_mut()?.envs[at])
    }

    /// The updates that failed are told once: on the open Agents page by its rows, else in the notice bar. Their cores
    /// need not keep them.
    pub(super) fn tell_failed_updates(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &mut self.session else { return };
        let many = s.rail.read(cx).model().envs.len() > 1;
        let mut told = Vec::new();
        for conn in &mut s.envs {
            for one in conn.versions.sessions.take_failed() {
                conn.session_update(SessionUpdateOp::Read, vec![session_updates::named(&one)]);
                told.push(session_updates::failed(&one, many.then_some(conn.spec.name.as_str())));
            }
        }
        if !told.is_empty() && self.skills.is_none() {
            self.notice = Some(Notice::new(NoticeKind::Error, told.join(" ")));
            cx.notify();
        }
    }

    /// Whether the question waits for an environment that is starting, for tests.
    pub fn holds_update_first(&self) -> bool {
        self.update_first.is_some()
    }
}
