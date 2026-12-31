//! Repositories cloned from the add step (user, 2026-12-28): what the step asks the core and starts, the bar of a clone that
//! runs, and one that failed. The decisions are in `vm/palette/clone.rs` and `vm/clone.rs`.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use zookeepr_proto::clone::ClonePlan;

use super::bar::{bar, bar_action, sign};
use super::front::Wants;
use super::{RootView, Session};
use crate::ui::tabs;
use crate::ui::test_ids::ui_id;
use crate::ui::theme;
use crate::vm::clone::{self, Failed};
use crate::vm::conn_state::not_connected;
use crate::vm::palette::{Answer, Cloning, Palette, Step};
use crate::vm::sign::Sign;

impl RootView {
    /// The folder step asks where its address would go.
    pub(super) fn plan_clone(&mut self, question: &ClonePlan, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        if let Err(why) = s.envs[s.selected].plan_clone(question) {
            self.clone_planned(question, Err(why), window, cx);
        }
    }

    pub(super) fn clone_planned(
        &mut self,
        question: &ClonePlan,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.palette.clone() else { return };
        let mode = view.read(cx).palette().mode().clone();
        if let Some(outcome) = view.update(cx, |view, cx| view.answer_clone(question, answer, window, cx)) {
            // his-hand: his Enter in the step waited for this answer.
            self.as_his(|this| this.palette_outcome(&mode, outcome, window, cx));
        }
    }

    /// What Enter on a row of an address does, in the shown environment.
    pub(super) fn run_cloning(&mut self, cloning: &Cloning, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let conn = &mut s.envs[s.selected];
        let sent = match cloning {
            Cloning::Clone {
                address,
                name,
                folder,
                path,
            } => conn.clone_repository(address, name, folder, path),
            Cloning::Add { path } => conn.add_project(path),
        };
        if sent {
            // Of an earlier try.
            self.notice = None;
            self.note_asked(Wants::Front, window, cx);
        } else {
            let message = not_connected(&conn.spec.name);
            let again = match cloning {
                Cloning::Clone {
                    address, name, folder, ..
                } => Palette::clone_to(address, name, folder),
                Cloning::Add { path } => Palette::text(Step::AddProject, path),
            };
            self.open_text(again.refused(&message), false, window, cx);
        }
    }

    /// A clone in environment `env` made no project. Shown, the notice says why, and the step the fault is about opens
    /// again, the folder's or the address's, with what was entered, unless the user is at something else; then it does the
    /// next time. Any other environment says it when he
    /// comes back to it.
    pub(super) fn clone_failed(
        &mut self,
        env: usize,
        failed: Failed,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.session.as_mut() else { return };
        if env != s.selected {
            s.envs[env].keep_failed_clone(failed);
            return;
        }
        self.notice = Some(failed.notice());
        s.envs[env].clone_again(failed);
        cx.notify();
        if let Some(window) = window
            && self.may_step(window, cx)
        {
            self.open_add_project(window, cx);
        }
    }

    /// Environment `env` is the shown one now: a clone that failed there meanwhile is told.
    pub(super) fn tell_failed_clone(&mut self, env: usize, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        if let Some(failed) = s.envs[env].unseen_failed_clone() {
            self.clone_failed(env, failed, None, cx);
        }
    }

    /// The bar of the oldest clone that runs in the shown environment (`term.clone`).
    pub(super) fn clone_row(&self, s: &Session, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let clones = s.env().clones();
        let clone = clones.first()?;
        let text = clone::progress(clone);
        let whole = text.clone();
        let line = div()
            .id("term.clone.text")
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(theme::MUTED)
            .child(text)
            .tooltip(move |_, cx| tabs::tooltip(&whole, cx));
        let more = (clones.len() > 1).then(|| super::flows::more(clones.len() - 1, "term.clone.more"));
        let op = clone.op.clone();
        let cancel = bar_action(
            format!("term.clone.action:{}", clone::CANCEL),
            clone::CANCEL.to_owned(),
            window,
            cx.listener(move |this, _, _, _| {
                if let Some(s) = this.session.as_mut() {
                    s.envs[s.selected].cancel_clone(&op);
                }
            }),
        );
        let sign = sign(Sign::Works, "term.clone.sign", cx);
        let row = bar(window).child(sign).child(line).children(more).child(cancel);
        Some(ui_id(row, "term.clone").into_any_element())
    }
}
