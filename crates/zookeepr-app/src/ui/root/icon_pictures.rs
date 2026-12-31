//! Loads the pictures that are icons in a distro or on a server ([`crate::vm::far_picture`]) over their connections, and gives
//! them to [`crate::ui::picture`] to draw.

use std::collections::HashMap;

use gpui::Context;
use serde_json::Value;
use zookeepr_proto::model::{Icon, Style};

use super::RootView;
use super::front::ByItself as _;
use crate::ui::guard::aside;
use crate::ui::picture;
use crate::vm::far_picture::{self, Came, Loads};
use crate::vm::files::ask::{Ask, Call};

/// By the id of the environment.
pub(super) type IconPictures = HashMap<String, Loads>;

fn image(icon: Option<&Icon>) -> Option<&str> {
    match icon {
        Some(Icon::Image(path)) => Some(path.as_str()),
        _ => None,
    }
}

fn of_style(style: &Style) -> Option<&str> {
    image(style.icon.as_ref())
}

impl RootView {
    /// Environment `env` is on another connection.
    pub(super) fn reload_icon_pictures(&mut self, env: usize, cx: &mut Context<Self>) {
        if let Some(s) = &self.session
            && let Some(loads) = self.icon_pictures.get_mut(&s.envs[env].spec.id)
        {
            loads.reconnected();
        }
        self.load_icon_pictures(env, cx);
    }

    /// Asks for what environment `env` shows as an icon and is not here; what it shows no more is dropped.
    pub(super) fn load_icon_pictures(&mut self, env: usize, cx: &mut Context<Self>) {
        let edited = self.edit_modal();
        let edited = edited.and_then(|modal| modal.read(cx).edit().picture().map(str::to_owned));
        let Some(s) = self.session.as_mut() else { return };
        let conn = &mut s.envs[env];
        if !conn.gives_icons() {
            return;
        }
        // Of the selected environment, which the mark tells.
        let edited = edited.filter(|picture| far_picture::parts(picture).is_some_and(|(of, _)| of == conn.spec.id));
        let projects = conn.projects().iter().map(|view| &view.project);
        let shown = projects
            .clone()
            .map(|p| image(p.icon.as_ref()))
            .chain(projects.flat_map(|p| &p.groups).map(|g| image(g.icon.as_ref())))
            .chain(conn.worktrees().iter().map(|w| of_style(&w.style)))
            .chain(conn.terminals.iter().map(|t| of_style(&t.style)))
            .flatten()
            .chain(edited.as_deref());
        let loads = self.icon_pictures.entry(conn.spec.id.clone()).or_default();
        loads.want(shown);
        picture::keep_far(&conn.spec.id, |picture| loads.wants(picture), cx);
        if let Some(part) = loads.begin() {
            conn.ask_files(Ask {
                worktree: String::new(),
                serial: 0,
                call: Call::Icon(part),
            });
        }
    }

    /// The core of environment `env` answered for a picture.
    pub(super) fn icon_picture_came(&mut self, env: usize, answer: Result<Value, String>, cx: &mut Context<Self>) {
        let Some(s) = self.session.as_mut() else { return };
        let conn = &mut s.envs[env];
        let Some(loads) = self.icon_pictures.get_mut(&conn.spec.id) else {
            return;
        };
        let answer = answer.and_then(|value| serde_json::from_value(value).map_err(|err| err.to_string()));
        match loads.came(answer) {
            Ok(Came::More(part)) => {
                conn.ask_files(Ask {
                    worktree: String::new(),
                    serial: 0,
                    call: Call::Icon(part),
                });
                return;
            }
            Ok(Came::Whole(name, file)) => {
                let make = move || picture::far(&name, &file).map(|made| (name, made));
                let made = aside(cx.background_executor(), "icon", make);
                cx.spawn(async move |root, cx| {
                    let Some((name, made)) = made.await.flatten() else {
                        return;
                    };
                    let _ = root.by_itself(cx, |root, cx| {
                        // It may be shown nowhere by now.
                        if root.icon_pictures.values().any(|loads| loads.wants(&name)) {
                            picture::hold_far(name, made, cx);
                            cx.refresh_windows();
                        }
                    });
                })
                .detach();
            }
            Err(why) => tracing::warn!("a picture chosen as an icon there cannot be shown: {why}"),
        }
        self.load_icon_pictures(env, cx);
    }
}
