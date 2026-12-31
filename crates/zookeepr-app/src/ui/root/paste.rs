//! The root's side of paste (`vm/paste.rs` decides): each terminal's paste target from its environment and tab,
//! the image paste (PNG off the UI thread, `terminal.put_file` to the terminal's core, "Sending image…" after a
//! second, the path pasted back), the refusal notices, and the multi-line paste confirmation.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{AppContext as _, Context, Task, Window};
use zookeepr_proto::terminal::PUT_FILE_MAX;

use super::front::ByItself as _;
use super::status::tab_harness;
use super::{RootView, Session};
use crate::conn::env::EnvConn;
use crate::ui::terminal_view::{ClipImage, TerminalEvent};
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::paste::{self, PasteTarget, uploads::Uploads};
use crate::vm::tabs::Harness;

/// The notice an image paste shows while its put takes longer than [`SENDING_AFTER`].
pub(super) const SENDING: &str = "Sending image…";
/// How long an image paste runs before [`SENDING`] shows (Herdr's toast delay).
const SENDING_AFTER: Duration = Duration::from_secs(1);

/// The image pastes in flight, each with the task that encodes, sends and shows [`SENDING`] for it.
pub(super) type ImagePaste = Uploads<Task<()>>;

/// Every listed terminal's paste target ([`PasteTarget::new`] over its core's `welcome` and the tab's harness).
fn targets(s: &Session) -> HashMap<String, PasteTarget> {
    let mut out = HashMap::new();
    for (env, conn) in s.envs.iter().enumerate() {
        let welcome = conn.welcome.as_ref();
        let shell = welcome.map_or("", |w| w.env.shell.as_str());
        let root = automount_root(conn);
        let takes_files = conn.takes_files();
        for t in &conn.terminals {
            let harness = Some(tab_harness(t)).filter(|h| *h != Harness::Shell);
            let shell = paste::reader(t.file.as_deref(), shell);
            let mut target = PasteTarget::new(&t.env, shell, conn.on_windows(), root, harness, takes_files);
            target.marks = t.command.is_some();
            name_server(&mut target, conn);
            out.insert(t.id.as_str().to_owned(), target);
        }
        // A tab of a server whose terminal is still being made must not take this computer's paths either.
        for tab in s.pending.of_env(env) {
            let mut target = PasteTarget::new(&conn.spec.id, shell, conn.on_windows(), root, None, false);
            if name_server(&mut target, conn) {
                out.insert(tab.key.clone(), target);
            }
        }
    }
    out
}

/// Gives a server's target the name the user gave it; false for any other environment's.
fn name_server(target: &mut PasteTarget, conn: &EnvConn) -> bool {
    target
        .server
        .as_mut()
        .map(|name| name.clone_from(&conn.spec.name))
        .is_some()
}

/// The automount root `conn`'s core reported (`welcome`); `None` before that and outside a distro.
pub(super) fn automount_root(conn: &EnvConn) -> Option<&str> {
    conn.welcome.as_ref()?.env.automount_root.as_deref()
}

impl RootView {
    /// The views' paste targets follow the cores' lists (called after each batch that may have changed one).
    pub(super) fn refresh_paste_targets(&self) {
        if let Some(s) = &self.session {
            s.mirrors.set_targets(targets(s));
        }
    }

    pub(super) fn paste_notice(&mut self, kind: NoticeKind, text: String, cx: &mut Context<Self>) {
        self.notice = Some(Notice::new(kind, text));
        cx.notify();
    }

    /// A paste event of tab `tab`'s view.
    pub(super) fn terminal_event(
        &mut self,
        tab: &str,
        event: &TerminalEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TerminalEvent::Zoom(steps) => self.zoom_terminal_by(*steps, cx),
            TerminalEvent::OpenLink(url) => cx.open_url(url),
            TerminalEvent::OpenFile { path, line } => self.open_file(path, *line, true, window, cx),
            TerminalEvent::LinkMenu(opens) => self.open_link_menu(opens, window, cx),
            TerminalEvent::Locate(names) => self.locate(tab, names.clone()),
            TerminalEvent::Copied(done) => self.tell_copied(*done, cx),
            TerminalEvent::SendFiles(paths) => self.send_files(tab, paths.clone(), cx),
            TerminalEvent::PasteRefused(text) => {
                self.ask_paste(tab, text, window, cx);
            }
            TerminalEvent::DropFile(path) => self.file_dropped(tab, path, cx),
            TerminalEvent::Refused(text) => self.paste_notice(NoticeKind::Error, text.clone(), cx),
            TerminalEvent::PasteImage(image) => {
                let target = self.session.as_ref().and_then(|s| s.mirrors.target(tab));
                if target.is_some_and(|target| target.server.is_some()) {
                    self.send_picture(tab, image.clone(), cx);
                } else {
                    self.put_image(tab, image.clone(), cx);
                }
            }
        }
    }

    /// Asks whether the lines `text` go into tab `tab`, which would run each of them; where he is at something else by now, a
    /// notice says that they did not.
    fn ask_paste(&mut self, tab: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_ref() else { return };
        let env = s.mirrors.env_of(tab).unwrap_or(s.selected);
        let in_front = env == s.selected && s.active.as_deref() == Some(tab);
        if !(in_front && self.open_dialog(paste::confirm_dialog(tab, text.to_owned()), window, cx)) {
            self.tell_of(env, Notice::new(NoticeKind::Info, paste::NOT_ASKED.to_owned()), cx);
        }
    }

    /// Makes the PNG and its base64 off the UI thread, then sends `terminal.put_file` to the tab's core.
    fn put_image(&mut self, tab: &str, image: ClipImage, cx: &mut Context<Self>) {
        let id = self.image_paste.start(tab);
        let encode = cx.background_spawn(async move {
            paste::png_bytes(image.format, image.bytes, PUT_FILE_MAX).map(|png| zookeepr_proto::base64::encode(&png))
        });
        let task = cx.spawn(async move |this, cx| {
            let data = encode.await;
            let sent = this.by_itself(cx, |root, cx| root.send_image(id, data, cx));
            if !matches!(sent, Ok(true)) {
                return;
            }
            cx.background_executor().timer(SENDING_AFTER).await;
            let _ = this.by_itself(cx, |root, cx| {
                if root.image_paste.waiting(id) {
                    root.paste_notice(NoticeKind::Progress, SENDING.to_owned(), cx);
                }
            });
        });
        self.image_paste.hold(id, task);
    }

    /// Sends the encoded image of upload `id` (or shows why not); true when the put went out.
    fn send_image(&mut self, id: u64, data: Result<String, paste::ImageError>, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.image_paste.tab(id).map(str::to_owned) else {
            return false;
        };
        let text = match data {
            Ok(data) => {
                let sent = self.session.as_mut().is_some_and(|s| {
                    s.envs
                        .iter_mut()
                        .find(|conn| conn.terminals.iter().any(|t| t.id.as_str() == tab))
                        .is_some_and(|conn| conn.put_file(&tab, paste::IMAGE_NAME, data))
                });
                if sent {
                    self.image_paste.sent(id);
                    return true;
                }
                "Cannot paste the image: the terminal's core is not connected.".to_owned()
            }
            Err(err) => err.to_string(),
        };
        // This runs inside the upload's own task, which returns once told: it finishes rather than being dropped.
        if let Some(task) = self.image_paste.failed(id) {
            task.detach();
        }
        self.paste_notice(NoticeKind::Error, text, cx);
        false
    }

    /// The core answered tab `terminal`'s image paste: its path is pasted, or the notice says why not.
    pub(super) fn file_put(
        &mut self,
        env: usize,
        terminal: &str,
        result: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        self.image_paste.answered(terminal);
        if !self.image_paste.any_waiting()
            && self
                .notice
                .as_ref()
                .is_some_and(|n| n.kind == NoticeKind::Progress && n.text == SENDING)
        {
            self.notice = None;
        }
        match result {
            Ok(path) => {
                if let Some(view) = self.session.as_ref().and_then(|s| s.mirrors.view(terminal)) {
                    view.update(cx, |v, cx| v.paste_image_path(&path, cx));
                } else {
                    let text = format!("The image was not pasted, because its tab is not shown. It is here: {path}");
                    self.tell_of(env, Notice::new(NoticeKind::Info, text), cx);
                }
            }
            Err(err) => {
                let notice = Notice::new(NoticeKind::Error, format!("Cannot paste the image: {err}"));
                self.tell_of(env, notice, cx);
            }
        }
        cx.notify();
    }
}
