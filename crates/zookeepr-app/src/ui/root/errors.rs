//! The kept errors in the root (AC-ERR-05 to 07): the app's own, read again whenever this process kept one, and each
//! core's, which its connection lists; the count at the rail's gear and the list it opens. A distro's core also gets a
//! copy of the app's, for an agent that works there.

use gpui::{AppContext as _, Context, Entity, Focusable as _, KeyDownEvent, Task, Window};
use zookeepr_proto::errors::KeptError;

use super::RootView;
use super::front::ByItself as _;
use crate::errors::{self, Files};
use crate::ui::actions;
use crate::ui::errors::ErrorsView;
use crate::vm::errors::{Command, Kept, Page, Row};
use crate::vm::rail::env_label;
use crate::vm::skills::PageKey;

/// The root's part of the kept errors.
#[derive(Default)]
pub(super) struct Errors {
    kept: Kept,
    /// The open list.
    view: Option<Entity<ErrorsView>>,
    /// Where the app's own are; `None` where nothing is kept (tests).
    files: Option<Files>,
    _watch: Option<Task<()>>,
}

impl Errors {
    /// Reads the app's own errors, now and whenever they change.
    pub(super) fn watch(cx: &mut Context<RootView>) -> Errors {
        let Some((files, changed)) = errors::kept() else {
            return Errors::default();
        };
        let mut kept = Kept::default();
        kept.set_app(files.read());
        let watch = cx.spawn(async move |this, cx| {
            loop {
                changed.next().await;
                crate::ui::press::released(cx).await;
                if this.by_itself(cx, |root, cx| root.read_app_errors(cx)).is_err() {
                    return;
                }
            }
        });
        Errors {
            kept,
            view: None,
            files: Some(files),
            _watch: Some(watch),
        }
    }

    /// The window is gone: what happens from now on is not seen.
    pub(super) fn close(&mut self) {
        self.view = None;
    }

    pub(super) fn is_open(&self) -> bool {
        self.view.is_some()
    }

    pub(super) fn view(&self) -> Option<&Entity<ErrorsView>> {
        self.view.as_ref()
    }

    /// How many the user has not seen.
    pub(super) fn unseen(&self) -> usize {
        self.kept.unseen()
    }
}

impl RootView {
    fn read_app_errors(&mut self, cx: &mut Context<Self>) {
        if let Some(files) = &self.errors.files {
            self.errors.kept.set_app(files.read());
        }
        self.send_app_errors(None);
        self.errors_changed(cx);
    }

    /// Hands the app's errors to the core of `env`, or to every one, that cannot read them itself.
    pub(super) fn send_app_errors(&mut self, env: Option<usize>) {
        let Some(s) = self.session.as_mut() else { return };
        for (at, conn) in s.envs.iter_mut().enumerate() {
            if env.is_none_or(|env| env == at) {
                conn.send_app_errors(self.errors.kept.app());
            }
        }
    }

    /// The core of `env` listed its errors.
    pub(super) fn env_errors(&mut self, env: usize, errors: Vec<KeptError>, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let spec = &s.envs[env].spec;
        self.errors
            .kept
            .set_env(&spec.id, &env_label(&spec.id, &spec.name), errors);
        self.errors_changed(cx);
    }

    /// The count and an open list follow; what an open list shows is seen.
    fn errors_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.errors.view.clone() {
            self.see_errors(cx);
            let rows = self.error_rows();
            view.update(cx, |view, cx| view.set_rows(rows, cx));
        }
        self.show_error_count(cx);
    }

    fn error_rows(&self) -> Vec<Row> {
        self.errors.kept.rows(self.clock.unix_ms())
    }

    fn show_error_count(&mut self, cx: &mut Context<Self>) {
        let count = self.errors.unseen();
        if let Some(s) = &self.session {
            s.rail.update(cx, |rail, cx| rail.set_errors(count, cx));
        }
        self.place_update_card(cx);
    }

    /// Changes the app's file off the UI thread.
    fn change_app_errors(
        &self,
        change: impl FnOnce(&Files) -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(files) = self.errors.files.clone() else { return };
        cx.background_executor()
            .spawn(async move {
                if let Err(why) = change(&files) {
                    tracing::warn!("cannot change the kept errors: {why}");
                }
            })
            .detach();
    }

    fn see_errors(&mut self, cx: &mut Context<Self>) {
        if let Some(seen) = self.errors.kept.see() {
            self.change_app_errors(move |files| files.change(|file| file.seen = seen), cx);
        }
    }

    /// The app's own errors go, here and in the file.
    pub(super) fn clear_app_errors(&mut self, cx: &mut Context<Self>) {
        self.errors.kept.set_env(crate::vm::errors::APP, "", Vec::new());
        self.change_app_errors(Files::clear, cx);
        self.send_app_errors(None);
        self.errors_changed(cx);
    }

    /// `errors.open`, and the count at the gear: the list, whose errors are seen from now on.
    pub(super) fn open_errors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.errors.is_open() {
            return;
        }
        self.see_errors(cx);
        let page = Page::new(self.error_rows());
        let view = cx.new(|cx| ErrorsView::new(page, cx));
        cx.subscribe_in(&view, window, |this, _, command: &Command, window, cx| {
            this.errors_command(command, window, cx);
        })
        .detach();
        self.note_invoker(window, cx);
        self.focus_opened(&view.focus_handle(cx), window, cx);
        self.replace_leaving(cx);
        self.errors.view = Some(view);
        self.show_error_count(cx);
        cx.notify();
    }

    fn errors_command(&mut self, command: &Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            // Only the address: what is sent, and whether, is decided in the browser.
            Command::Report(url) => cx.open_url(url),
            Command::Logs => self.open_logs(cx),
            Command::Clear => {
                if let Some(s) = self.session.as_mut() {
                    for conn in &mut s.envs {
                        conn.clear_errors();
                    }
                }
                self.errors.kept.clear();
                self.clear_app_errors(cx);
            }
            Command::Close => {
                if let Some(view) = self.errors.view.take() {
                    self.leave(view, cx);
                    self.restore_invoker(window, cx);
                    cx.notify();
                }
            }
        }
    }

    /// The open list takes its keys and swallows every other chord (it is modal). True when it is open.
    pub(super) fn errors_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.errors.view.clone() else {
            return false;
        };
        if let Some(key) = actions::chord_from_keystroke(&event.keystroke).and_then(PageKey::from_chord) {
            view.update(cx, |view, cx| view.handle_key(key, cx));
        }
        cx.stop_propagation();
        true
    }

    /// The open list's rows and the count at the gear, for tests and the e2e control channel.
    pub fn errors_shown(&self, cx: &gpui::App) -> (Option<Vec<Row>>, usize) {
        let rows = self
            .errors
            .view
            .as_ref()
            .map(|view| view.read(cx).page().rows().to_vec());
        (rows, self.errors.unseen())
    }
}
