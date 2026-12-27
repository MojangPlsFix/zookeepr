//! Taking zookeepr off a server, and preparing a Windows PC as one: what the dialogs about servers do outside the list.

use gpui::{AppContext as _, Context, Window};

use super::RootView;
use super::servers::id_of;
use crate::conn::Launch;
use crate::ssh_remove::Removal;
use crate::ui::window::AppConfig;
use crate::vm::remove::{Notice, NoticeKind};
use crate::vm::server::Server;
use crate::vm::server_dialog::SETUP_TOLD;
use crate::vm::{server_remove, ssh_remove};
use zookeepr_proto::model::ServerKey;

impl RootView {
    /// Copies what prepares another Windows PC as a server; nothing runs here.
    pub(super) fn copy_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, with_key) = (AppConfig::get(cx).setup.text)();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.servers.setup_copied = Some(std::time::Instant::now());
        self.note_setup(SETUP_TOLD[usize::from(!with_key)].to_owned(), window, cx);
    }

    /// Prepares this PC as a server: Windows asks the user for the rights first.
    pub(super) fn setup_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let said = match (AppConfig::get(cx).setup.here)() {
            Ok(()) => SETUP_TOLD[2].to_owned(),
            Err(err) => format!("PowerShell could not start: {err}."),
        };
        self.note_setup(said, window, cx);
    }

    fn note_setup(&mut self, said: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.servers.dialog.clone() {
            view.update(cx, |view, cx| {
                view.update_dialog(|dialog| dialog.note(said), window, cx)
            });
        }
    }

    /// The confirmed removal of the server `key`; `uninstall`: zookeepr is taken off it first, and the entry stays when
    /// that fails.
    pub(super) fn remove_server(
        &mut self,
        key: &ServerKey,
        uninstall: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = id_of(key);
        if !uninstall {
            return self.drop_server(key, Some(window), cx);
        }
        let Some(server) = Self::server(&id, cx) else { return };
        self.uninstall_server(&server, true, Some(window), cx);
    }

    /// Takes zookeepr off `server`, then `server` out of the list. `asking`: the user did it, so `ssh` may ask
    /// him, over the settings page or over that server, which he then sees.
    pub(super) fn uninstall_server(
        &mut self,
        server: &Server,
        asking: bool,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let key = &server.key;
        let Some(env) = self.env_index(&id_of(key)) else {
            return;
        };
        // Left alone a link would put zookeepr back as soon as its core ends, also one of another entry for this server.
        for twin in self.twins(env) {
            if let Some(s) = self.session.as_mut() {
                s.envs[twin].state.forget_end();
                s.envs[twin].linked = false;
            }
        }
        self.disconnect_server(env, window.as_deref_mut(), cx);
        if let Some(window) = window.filter(|_| asking && self.settings.is_none()) {
            self.show_env_at(env, window, cx);
        }
        self.notice = Some(Notice::new(NoticeKind::Progress, server_remove::removing(server)));
        let removal = Removal::default();
        if let Some((_, other)) = self.servers.removal.replace((key.clone(), removal.clone())) {
            other.cancel();
        }
        let launch = AppConfig::get(cx).server_launch(server, asking);
        let cancelled = removal.clone();
        let key = key.clone();
        let run = move |_: &mut Self, launch: Launch, cx: &mut Context<Self>| {
            let run = cx.background_executor().spawn(async move { removal.run(&launch) });
            cx.spawn(async move |this, cx| {
                let result = run.await;
                crate::ui::press::released(cx).await;
                let _ = this.update(cx, |this, cx| this.uninstalled(&key, result, cx));
            })
            .detach();
        };
        if asking {
            self.with_questions(env, launch, move |_, _| cancelled.cancel(), run, cx);
        } else {
            run(self, launch, cx);
        }
        cx.notify();
    }

    pub(super) fn uninstalled(
        &mut self,
        key: &ServerKey,
        result: Result<(), ssh_remove::Kept>,
        cx: &mut Context<Self>,
    ) {
        // Another removal took its place.
        if self
            .servers
            .removal
            .as_ref()
            .is_none_or(|(removing, _)| removing != key)
        {
            return;
        }
        self.servers.removal = None;
        let id = id_of(key);
        if let Some(env) = self.env_index(&id) {
            self.end_questions(env, cx);
        }
        let Some(server) = Self::server(&id, cx) else { return };
        self.notice = Some(match &result {
            Ok(()) => Notice::new(NoticeKind::Done, server_remove::removed(&server)),
            Err(kept) => {
                let text = ssh_remove::failure(&server, kept);
                tracing::warn!("{text}");
                self.removal_failed(&server, kept);
                Notice::new(NoticeKind::Error, text)
            }
        });
        if result.is_ok() {
            let (notice, key) = (self.notice.clone(), key.clone());
            let root = cx.weak_entity();
            let Some(handle) = self.window else {
                self.drop_server(&key, None, cx);
                return self.settle_app_asks(cx);
            };
            cx.defer(move |cx| {
                // Closed meanwhile, the file's change is followed without the window.
                let _ = cx.update_window(handle, |_, window, cx| {
                    root.update(cx, |root, cx| {
                        root.drop_server(&key, Some(window), cx);
                        // Showing another environment clears the notice, and this one is about no environment any more.
                        if root.notice.is_none() {
                            root.notice = notice;
                        }
                    })
                });
            });
        }
        cx.notify();
    }
}
