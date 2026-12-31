//! Taking zookeepr off a server, and preparing a Windows PC as one: what the dialogs about servers do outside the list.

use gpui::{AppContext as _, Context, Window};

use super::RootView;
use super::front::ByItself as _;
use super::servers::id_of;
use crate::conn::Launch;
use crate::ssh_remove::Removal;
use crate::ui::window::AppConfig;
use crate::vm::clipboard::NOT_COPIED;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::server::{End, Server};
use crate::vm::settings::{PC_TOLD, Pc};
use crate::vm::{server_remove, ssh_remove};
use zookeepr_proto::model::ServerKey;

impl RootView {
    /// On the settings page: prepares a Windows PC as a server, this one once Windows asked, or another with a text to copy.
    pub(super) fn prepare_pc(&mut self, pc: Pc, cx: &mut Context<Self>) {
        let setup = AppConfig::get(cx).setup;
        let said = match pc {
            Pc::This => match (setup.here)() {
                Ok(()) => PC_TOLD[2].to_owned(),
                Err(err) => format!("PowerShell could not start: {err}."),
            },
            Pc::Other => {
                let (text, with_key) = (setup.text)();
                if crate::ui::clipboard::copy(text, cx) {
                    self.servers.setup_copied = Some(std::time::Instant::now());
                    PC_TOLD[usize::from(!with_key)].to_owned()
                } else {
                    NOT_COPIED.to_owned()
                }
            }
        };
        self.servers.pc_told[pc as usize] = Some(said);
        self.sync_settings(cx);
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
        if let Some((_, other)) = self.servers.removal.replace((server.clone(), removal.clone())) {
            other.cancel();
        }
        let launch = AppConfig::get(cx).server_launch(server, asking);
        let (cancelled, key) = (removal.clone(), key.clone());
        let server = server.clone();
        let run = move |_: &mut Self, launch: Launch, cx: &mut Context<Self>| {
            removal.begin();
            let run = cx.background_executor().spawn(async move { removal.run(&launch) });
            cx.spawn(async move |this, cx| {
                let result = run.await;
                crate::ui::press::released(cx).await;
                let _ = this.by_itself(cx, |this, cx| this.uninstalled(&server, result, cx));
            })
            .detach();
        };
        if asking {
            let cancelled = move |this: &mut Self, why: End, cx: &mut Context<Self>| {
                cancelled.cancel();
                // He gave up himself, or nothing can ask him.
                let why = if why == End::SignIn { End::Lost } else { why };
                this.removal_left(&key, why, cx);
            };
            self.with_questions(env, launch, cancelled, run, cx);
        } else {
            run(self, launch, cx);
        }
        cx.notify();
    }

    /// Nothing can ask for the server `key` any more: a removal that waited for that never begins.
    pub(super) fn removal_left(&mut self, key: &ServerKey, why: End, cx: &mut Context<Self>) {
        let removal = self.servers.removal.as_ref();
        if let Some((server, _)) = removal.filter(|(server, removal)| server.key == *key && !removal.begun()) {
            self.uninstalled(&server.clone(), Err(ssh_remove::Kept::NoLink(why)), cx);
        }
    }

    /// What became of it, also when `server` left `config.toml` by hand meanwhile.
    fn uninstalled(&mut self, server: &Server, result: Result<(), ssh_remove::Kept>, cx: &mut Context<Self>) {
        let key = &server.key;
        // Another removal took its place.
        if self
            .servers
            .removal
            .as_ref()
            .is_none_or(|(removing, _)| removing.key != *key)
        {
            return;
        }
        self.servers.removal = None;
        if let Some(env) = self.env_index(&id_of(key)) {
            self.end_questions(env, cx);
        }
        self.notice = Some(match &result {
            Ok(()) => Notice::new(NoticeKind::Done, server_remove::removed(server)),
            Err(kept) => {
                let text = ssh_remove::failure(server, kept);
                tracing::warn!("{text}");
                self.removal_failed(server, kept);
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
                    root.by_itself(cx, |root, cx| {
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
