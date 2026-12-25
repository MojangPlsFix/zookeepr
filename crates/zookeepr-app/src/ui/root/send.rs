//! Pasted pictures and pasted or dropped files for a terminal on a server (AC-SSH-58): read and encoded off the UI thread, sent part by part
//! over the server's connection (`terminal.put_part`), and their paths there pasted once all are. `vm/paste/send.rs`
//! decides what may go, how large the parts are and the words, `vm/paste/sends.rs` whose turn it is and how one ends.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, FocusHandle, InteractiveElement as _, IntoElement as _,
    KeyDownEvent, MouseButton, ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, Task, Window,
    div, prelude::FluentBuilder as _, px,
};

use super::render::banner_glyph;
use super::{RootView, Session, TERM_PADDING_X, UiZoom};
use crate::conn::env::EnvConn;
use crate::conn::local_files;
use crate::ui::fonts::ui_font;
use crate::ui::tabs;
use crate::ui::terminal_view::ClipImage;
use crate::ui::test_ids::{ui_focus_id, ui_id};
use crate::ui::theme::{self, Hairlines as _};
use crate::vm::a11y::activates;
use crate::vm::close::CANCEL;
use crate::vm::paste::send::{self, Outgoing, Pace, Part, Refusal};
use crate::vm::paste::sends::{self, Line, Next, Over};
use crate::vm::paste::{self, IMAGE_NAME, ImageError};
use crate::vm::remove::NoticeKind;

const NOT_CONNECTED: &str = "it is not connected";
const LINK_ENDED: &str = "the connection ended";
/// The line's height, most width, and the gaps in it (as the find line's).
const HEIGHT: f32 = 28.0;
const WIDTH: f32 = 460.0;
const GAP: f32 = 8.0;
const TEXT_SIZE: f32 = 12.0;

enum Load {
    Files(Vec<PathBuf>),
    Image(ClipImage),
}

impl Load {
    /// Opens the files, or makes the picture's PNG.
    fn open(self) -> Result<Outgoing, String> {
        match self {
            Load::Files(paths) => local_files::open(&paths).map_err(|refusal| refusal.to_string()),
            Load::Image(image) => {
                let png = paste::png_bytes(image.format, image.bytes, send::MAX_PICTURE).map_err(|err| match err {
                    ImageError::TooLarge(max) => format!("it is larger than {} MiB", max >> 20),
                    err => err.to_string(),
                })?;
                let len = png.len() as u64;
                Ok(Outgoing::new(vec![(
                    IMAGE_NAME.to_owned(),
                    len,
                    Box::new(std::io::Cursor::new(png)),
                )]))
            }
        }
    }
}

/// What one paste needs to be sent; dropped, it reads no further.
#[derive(Default)]
pub(super) struct Work {
    /// Until its turn.
    load: Option<Load>,
    /// Copied or dropped files rather than a picture.
    files: bool,
    /// Between two parts; a part being read has it.
    out: Option<Outgoing>,
    pace: Pace,
    /// When the part that waits for its answer went out.
    asked: Option<Instant>,
    /// Reads the next part.
    task: Option<Task<()>>,
}

/// The pastes on their way to servers.
pub(super) struct Sends {
    all: sends::Sends<Work>,
    /// Of the line's button.
    button: FocusHandle,
}

impl Sends {
    pub(super) fn new(cx: &gpui::App) -> Sends {
        Sends {
            all: sends::Sends::default(),
            button: cx.focus_handle().tab_stop(true),
        }
    }
}

impl RootView {
    /// Files of this computer for tab `tab`'s server.
    pub(super) fn send_files(&mut self, tab: &str, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let names: Vec<String> = paths.iter().map(|path| local_files::name(path)).collect();
        self.send(tab, names, Load::Files(paths), cx);
    }

    /// The clipboard's picture for tab `tab`'s server.
    pub(super) fn send_picture(&mut self, tab: &str, image: ClipImage, cx: &mut Context<Self>) {
        self.send(tab, vec!["the picture".to_owned()], Load::Image(image), cx);
    }

    fn send(&mut self, tab: &str, names: Vec<String>, load: Load, cx: &mut Context<Self>) {
        let found = self.session.as_ref().and_then(|s| {
            let lists = |conn: &&EnvConn| conn.terminals.iter().any(|t| t.id.as_str() == tab);
            // One that no environment lists yet is the selected one's.
            s.envs.iter().find(lists).or(Some(s.env()))
        });
        let Some(conn) = found else { return };
        let why = if !conn.state.accepts_input() {
            Some(NOT_CONNECTED)
        } else {
            // A tab whose terminal is still being made.
            let listed = conn.terminals.iter().any(|t| t.id.as_str() == tab);
            (!listed).then_some("the terminal is still starting")
        };
        if let Some(why) = why {
            let text = send::not_sent(&send::what(&names), &conn.spec.name, why);
            return self.paste_notice(NoticeKind::Error, text, cx);
        }
        let env = conn.spec.id.clone();
        let work = Work {
            files: matches!(load, Load::Files(_)),
            load: Some(load),
            ..Work::default()
        };
        let now = self.now_ms(cx);
        let next = self.sends.all.push(&env, tab, names, work, now);
        self.go_on(&env, next, cx);
        // Its line shows by itself, also while the first part takes long.
        cx.spawn(async move |this, cx| {
            let after = Duration::from_millis(sends::TELL_AFTER_MS);
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    /// Does what `next` says about the pastes to `env`.
    fn go_on(&mut self, env: &str, next: Next, cx: &mut Context<Self>) {
        cx.notify();
        match next {
            Next::Nothing => {}
            Next::Open(id) => self.open_sending(env, id, cx),
            Next::Read(id) => {
                let out = self.sends.all.reading(env, id).and_then(|(_, work)| work.out.take());
                if let Some(out) = out {
                    self.read_part(env, id, out, cx);
                }
            }
            Next::Drop { tab } => {
                let told = self.put_part(env, &tab, Part::give_up());
                let next = self.sends.all.dropping(env, told);
                self.go_on(env, next, cx);
            }
        }
    }

    fn open_sending(&mut self, env: &str, id: u64, cx: &mut Context<Self>) {
        let Some((_, work)) = self.sends.all.reading(env, id) else {
            return;
        };
        let Some(load) = work.load.take() else { return };
        let open = cx.background_spawn(async move { load.open() });
        let env = env.to_owned();
        work.task = Some(cx.spawn(async move |this, cx| {
            let opened = open.await;
            let _ = this.update(cx, |root, cx| match opened {
                Ok(out) => root.read_part(&env, id, out, cx),
                Err(why) => root.stop_sending(&env, id, why, cx),
            });
        }));
    }

    /// Reads the next part of `out`, which paste `id` sends to `env`.
    fn read_part(&mut self, env: &str, id: u64, mut out: Outgoing, cx: &mut Context<Self>) {
        let Some((_, work)) = self.sends.all.reading(env, id) else {
            return;
        };
        let size = work.pace.size();
        let read = cx.background_spawn(async move {
            let at = out.at();
            let part = out.next(size);
            (out, at, part)
        });
        let env = env.to_owned();
        work.task = Some(cx.spawn(async move |this, cx| {
            let (out, at, part) = read.await;
            let _ = this.update(cx, |root, cx| root.send_part(&env, id, (out, at), part, cx));
        }));
    }

    fn send_part(
        &mut self,
        env: &str,
        id: u64,
        (out, at): (Outgoing, usize),
        part: Result<Part, Refusal>,
        cx: &mut Context<Self>,
    ) {
        let part = match part {
            Ok(part) => part,
            Err(refusal) => return self.stop_sending(env, id, refusal.to_string(), cx),
        };
        let Some((tab, work)) = self.sends.all.reading(env, id) else {
            return;
        };
        let (tab, begun, last, percent) = (tab.to_owned(), part.total.is_none(), part.last, out.percent());
        work.out = Some(out);
        work.asked = Some(Instant::now());
        if !self.put_part(env, &tab, part) {
            // The link may have ended while the part was read.
            let why = if begun { LINK_ENDED } else { NOT_CONNECTED };
            return self.stop_sending(env, id, why.to_owned(), cx);
        }
        self.sends.all.asked(env, at, percent, last);
        cx.notify();
    }

    /// False (nothing sent) without a connection to `env`.
    fn put_part(&mut self, env: &str, tab: &str, part: Part) -> bool {
        let mut envs = self.session.iter_mut().flat_map(|s| s.envs.iter_mut());
        envs.find(|conn| conn.spec.id == env)
            .is_some_and(|conn| conn.put_part(tab, part))
    }

    /// The core of environment `env` answered a part for `terminal`: the next one goes, or the paths are pasted.
    pub(super) fn part_put(
        &mut self,
        env: usize,
        terminal: &str,
        result: Result<Vec<String>, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.session.as_ref().map(|s| s.envs[env].spec.id.clone()) else {
            return;
        };
        let (next, over) = self.sends.all.answered(&env, terminal, result);
        if let Next::Read(id) = next
            && let Some((_, work)) = self.sends.all.reading(&env, id)
            && let Some(asked) = work.asked.take()
        {
            work.pace.answered(asked.elapsed());
        }
        self.sending_over(&env, over, cx);
        self.go_on(&env, next, cx);
    }

    /// Paste `id` to `env` cannot go on for the reason `why`.
    fn stop_sending(&mut self, env: &str, id: u64, why: String, cx: &mut Context<Self>) {
        let (next, over) = self.sends.all.stopped(env, id, why);
        self.sending_over(env, over, cx);
        self.go_on(env, next, cx);
    }

    /// The connection to environment `env` ended.
    pub(super) fn sending_lost(&mut self, env: usize, cx: &mut Context<Self>) {
        let Some(env) = self.session.as_ref().map(|s| s.envs[env].spec.id.clone()) else {
            return;
        };
        let (next, over) = self.sends.all.lost(&env, LINK_ENDED);
        self.sending_over(&env, over, cx);
        self.go_on(&env, next, cx);
    }

    fn sending_over(&mut self, env: &str, over: Option<Over<Work>>, cx: &mut Context<Self>) {
        match over {
            None => {}
            Some(Over::Sent { tab, what, paths, work }) => {
                let view = self.session.as_ref().and_then(|s| s.mirrors.view(&tab));
                match (view, paths.as_slice()) {
                    (Some(view), [path]) if !work.files => view.update(cx, |v, cx| v.paste_image_path(path, cx)),
                    (Some(view), paths) => view.update(cx, |v, cx| v.paste_sent_files(paths, cx)),
                    (None, paths) => {
                        if let Some(server) = self.server_of(env, &tab) {
                            let text = send::sent_unseen(&what, &server, &send::shown(&paths.join(" ")));
                            self.paste_notice(NoticeKind::Info, text, cx);
                        }
                    }
                }
            }
            Some(Over::Failed { tab, what, why, begun }) => {
                // A tab the user closed meanwhile needs no word.
                let Some(server) = self.server_of(env, &tab) else {
                    return;
                };
                let text = send::not_sent(&what, &server, &send::shown(&why));
                if begun && self.active_tab() == Some(tab.as_str()) {
                    self.sends.all.fail(&tab, text);
                } else {
                    self.paste_notice(NoticeKind::Error, text, cx);
                }
            }
        }
    }

    /// The button of the line over tab `tab`: gives the paste up, or dismisses why it failed.
    fn cancel_sending(&mut self, tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        let had_keys = self.sends.button.is_focused(window);
        if let Some((env, next)) = self.sends.all.cancel(tab) {
            self.go_on(&env, next, cx);
        }
        if had_keys {
            self.focus_shown(window, cx);
        }
        cx.notify();
    }

    /// Gives up the pastes to terminals that are gone.
    pub(super) fn drop_orphan_sends(&mut self, cx: &mut Context<Self>) {
        while let Some(tab) = self.sends.all.orphan(|tab| {
            let mut envs = self.session.iter().flat_map(|s| s.envs.iter());
            envs.any(|conn| conn.terminals.iter().any(|t| t.id.as_str() == tab))
        }) {
            let Some((env, next)) = self.sends.all.cancel(&tab) else {
                return;
            };
            self.go_on(&env, next, cx);
        }
    }

    /// The name of environment `env` while it lists terminal `tab`.
    fn server_of(&self, env: &str, tab: &str) -> Option<String> {
        let conn = self.session.as_ref()?.envs.iter().find(|conn| conn.spec.id == env)?;
        let lists = conn.terminals.iter().any(|t| t.id.as_str() == tab);
        lists.then(|| conn.spec.name.clone())
    }

    /// The line over the visible terminal about its paste.
    pub fn sending_line(&self, cx: &gpui::App) -> Option<Line> {
        self.line_of(self.session.as_ref()?, cx)
    }

    fn line_of(&self, s: &Session, cx: &gpui::App) -> Option<Line> {
        let now = self.now_ms_at(s, cx);
        self.sends.all.line(s.active.as_deref()?, &s.env().spec.name, now)
    }

    /// Draws [`RootView::sending_line`] at the top right, below the find line: it covers as little as it can, and the
    /// program keeps its size and its keys.
    pub(super) fn sending_row(&self, s: &Session, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let line = self.line_of(s, cx)?;
        let tab = s.active.clone()?;
        let finds = s.mirrors.view(&tab).is_some_and(|view| view.read(cx).finds());
        let (text, percent, label, failed) = match line {
            Line::Sending { text, percent } => (text, percent, CANCEL, false),
            Line::Failed(text) => (text, None, send::DISMISS, true),
        };
        let height = UiZoom::get(cx).scaled(HEIGHT);
        let whole = text.clone();
        let focus = &self.sends.button;
        let focused = focus.is_focused(window);
        let (of_click, of_key) = (tab.clone(), tab);
        let button = tabs::keep_focus(div().id("term.sending.action"))
            .role(Role::Button)
            .aria_label(format!("{label}: {whole}"))
            .track_focus(focus)
            .relative()
            .flex_none()
            .px(px(2.0))
            .text_color(theme::FG)
            .hover(|s| s.text_color(theme::FG_STRONG))
            .child(label)
            .when(focused && window.last_input_was_keyboard(), |d| {
                d.child(theme::focus_ring(window))
            })
            // Enter and Space act on key down; GPUI's key-up click for them is ignored.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    this.cancel_sending(&of_click, window, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let plain = !event.keystroke.modifiers.modified();
                if activates(&event.keystroke.key, plain) || (plain && event.keystroke.key == "escape") {
                    cx.stop_propagation();
                    this.cancel_sending(&of_key, window, cx);
                }
            }));
        let row = div()
            .relative()
            .max_w(px(WIDTH))
            .h(px(height))
            .px(px(GAP))
            .flex()
            .items_center()
            .gap(px(GAP))
            .bg(theme::BG)
            .font(ui_font(400))
            .text_size(UiZoom::px(cx, TEXT_SIZE))
            .text_color(if failed { theme::FG } else { theme::MUTED })
            .occlude()
            // A press here is not one in the terminal behind it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(failed, |d| d.child(banner_glyph()))
            .child(
                div()
                    .id("term.sending.text")
                    .min_w_0()
                    .truncate()
                    .child(text)
                    .tooltip(move |_, cx| tabs::tooltip(&whole, cx)),
            )
            .children(percent.map(|percent| div().flex_none().child(format!("{percent} %"))))
            .child(ui_focus_id(button, "term.sending.action", focused))
            .hairline_frame(theme::LINE_STRONG, window);
        Some(
            div()
                .absolute()
                .top(px(if finds { height } else { 0.0 }))
                .left(px(TERM_PADDING_X))
                .right(px(TERM_PADDING_X))
                .flex()
                .justify_end()
                .child(ui_id(row, "term.sending"))
                .into_any_element(),
        )
    }
}
