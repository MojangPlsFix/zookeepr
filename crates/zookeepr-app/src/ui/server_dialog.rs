//! The dialog that adds a server (AC-SSH-40, AC-SSH-44), in the dress of the Edit modal: the address with
//! the hosts of `~/.ssh/config` below it, above it what adding writes there, the name, one line that explains, tells how the connection comes about or why it
//! failed, and the buttons. What a key or click does is decided in `vm/server_dialog.rs`; the root does it
//! ([`ServerEvent`]).

use gpui::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::ui::edit_modal::{CANCEL, FIELD_HEIGHT, PADDING, SMALL_SIZE, TEXT_SIZE};
use crate::ui::motion::{OverlaySlide, Slides};
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    fonts::ui_font,
    test_ids::{ui_focus_id, ui_id},
    text_input::{TextInput, TextInputEvent, TextInputStyle},
    theme,
};
use crate::vm::keymap::{Chord, Key};
use crate::vm::server_dialog::{
    ADD_TITLE, ADDRESS, ADDRESS_PLACEHOLDER, DialogKey, NAME, Outcome, PUTS, ServerDialog, Stop,
};

// The Edit modal's sizes (`metrics.modal.*`).
const WIDTH: f32 = 420.0;
const TOP: f32 = 160.0;
const TITLE_SIZE: f32 = 15.0;
const TITLE_LINE: f32 = 20.0;
const SMALL_LINE: f32 = 16.0;
const GAP: f32 = 8.0;
const FIELDS_GAP: f32 = 12.0;
const HOST_HEIGHT: f32 = 24.0;
const LINE_MARGIN_TOP: f32 = 12.0;
/// Two lines are always kept, so that the buttons stay where they are while the text changes.
const LINES_MIN: f32 = 2.0 * SMALL_LINE;
const BUTTONS_MARGIN_TOP: f32 = 16.0;
const BUTTON_HEIGHT: f32 = 28.0;
const BUTTON_PADDING_X: f32 = 12.0;

/// What the dialog asks of the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerEvent {
    /// Close, and undo what an attempt left.
    Cancel,
    /// Close: the server is there.
    Done,
    /// Save what the fields hold.
    Submit,
    /// Copy what prepares another Windows PC.
    SetupCopy,
    /// Prepare this PC, once Windows asked.
    SetupHere,
}

/// The key of the dialog that `chord` is.
pub fn dialog_key(chord: Chord) -> Option<DialogKey> {
    let plain = chord == Chord::bare(chord.key);
    match chord.key {
        Key::Tab if plain => Some(DialogKey::Next),
        Key::Tab if chord.shift && !chord.ctrl && !chord.alt => Some(DialogKey::Prev),
        _ if !plain => None,
        Key::Up => Some(DialogKey::Up),
        Key::Down => Some(DialogKey::Down),
        Key::Left => Some(DialogKey::Left),
        Key::Right => Some(DialogKey::Right),
        Key::Enter => Some(DialogKey::Enter),
        Key::Space => Some(DialogKey::Space),
        Key::Escape => Some(DialogKey::Escape),
        _ => None,
    }
}

pub struct ServerDialogView {
    dialog: ServerDialog,
    address: Entity<TextInput>,
    name: Entity<TextInput>,
    /// Keyboard focus for the buttons.
    focus: FocusHandle,
    slides: OverlaySlide,
}

impl EventEmitter<ServerEvent> for ServerDialogView {}

impl Slides for ServerDialogView {
    fn slides(&mut self) -> &mut OverlaySlide {
        &mut self.slides
    }
}

impl ServerDialogView {
    /// The dialog with its texts in the fields and the focus where it starts.
    pub fn new(dialog: ServerDialog, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field =
            |placeholder: &'static str, name: &'static str, text: &str, window: &mut Window, cx: &mut Context<Self>| {
                let input = cx.new(|cx| TextInput::new(placeholder, TextInputStyle::field(), cx).named(name));
                input.update(cx, |input, cx| input.set_text(text, window, cx));
                input
            };
        let address = field(ADDRESS_PLACEHOLDER, ADDRESS, dialog.address(), window, cx);
        let name = field("", NAME, dialog.name(), window, cx);
        cx.subscribe(&address, |this, input, _: &TextInputEvent, cx| {
            this.dialog.set_address(input.read(cx).text());
            cx.notify();
        })
        .detach();
        cx.subscribe(&name, |this, input, _: &TextInputEvent, cx| {
            this.dialog.set_name(input.read(cx).text());
            cx.notify();
        })
        .detach();
        let mut view = Self {
            dialog,
            address,
            name,
            focus: cx.focus_handle(),
            slides: OverlaySlide::default(),
        };
        view.slides.open(cx);
        view.sync_focus(window, cx);
        view
    }

    pub fn dialog(&self) -> &ServerDialog {
        &self.dialog
    }

    /// Changes what the dialog says; the focus follows.
    pub fn update_dialog(
        &mut self,
        change: impl FnOnce(&mut ServerDialog),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.dialog.focus();
        change(&mut self.dialog);
        // Another dialog may have the focus: only a moved stop takes it.
        if self.dialog.focus() != before {
            self.sync_focus(window, cx);
        }
        cx.notify();
    }

    /// The hosts of `~/.ssh/config` were read.
    pub fn set_hosts(&mut self, hosts: Vec<String>, cx: &mut Context<Self>) {
        self.dialog.set_hosts(hosts);
        cx.notify();
    }

    /// The handle of the stop that has the focus.
    fn handle(&self, cx: &gpui::App) -> FocusHandle {
        match self.dialog.focus() {
            Stop::Address => self.address.focus_handle(cx),
            Stop::Name => self.name.focus_handle(cx),
            Stop::SetupCopy | Stop::SetupHere | Stop::Cancel | Stop::Primary => self.focus.clone(),
        }
    }

    pub fn sync_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.handle(cx);
        if !handle.is_focused(window) {
            window.focus(&handle, cx);
        }
    }

    /// Whether the dialog takes `key`, and not the focused field.
    pub fn takes(&self, key: DialogKey) -> bool {
        self.dialog.takes(key)
    }

    pub fn handle_key(&mut self, key: DialogKey, window: &mut Window, cx: &mut Context<Self>) {
        let outcome = self.dialog.handle(key);
        self.after(outcome, window, cx);
    }

    fn after(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        match outcome {
            Outcome::Stay => {}
            Outcome::Cancel => cx.emit(ServerEvent::Cancel),
            Outcome::Done => cx.emit(ServerEvent::Done),
            Outcome::Submit => cx.emit(ServerEvent::Submit),
            Outcome::SetupCopy => cx.emit(ServerEvent::SetupCopy),
            Outcome::SetupHere => cx.emit(ServerEvent::SetupHere),
            Outcome::Fill(text) => self.address.update(cx, |input, cx| input.set_text(&text, window, cx)),
        }
        self.sync_focus(window, cx);
        cx.notify();
    }

    fn click(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog.set_focus(stop);
        self.sync_focus(window, cx);
        cx.notify();
    }

    fn field(&self, stop: Stop, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (id, label, input) = match stop {
            Stop::Address => ("server.address", ADDRESS, &self.address),
            _ => ("server.name", NAME, &self.name),
        };
        let focused = self.dialog.focus() == stop && input.focus_handle(cx).is_focused(window);
        let line = if stop == Stop::Address && self.dialog.error().is_some() {
            theme::ERROR.color
        } else if focused {
            theme::FG
        } else {
            theme::LINE
        };
        let live = self.dialog.typing();
        let text = self.dialog_text(stop);
        let field = div()
            .id(id)
            .relative()
            .h(px(FIELD_HEIGHT))
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().map(|d| {
                if live {
                    d.child(input.clone())
                } else {
                    // Nothing can be typed while it connects.
                    d.overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(theme::MUTED)
                        .child(text)
                }
            }))
            .hairlines(theme::Sides::BOTTOM, line, window)
            .when(live, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| this.click(stop, window, cx)),
                )
            });
        div()
            .flex_none()
            .child(small(label, theme::MUTED))
            .child(ui_focus_id(field, id, focused))
            .into_any_element()
    }

    fn dialog_text(&self, stop: Stop) -> SharedString {
        let text = if stop == Stop::Address {
            self.dialog.address()
        } else {
            self.dialog.name()
        };
        SharedString::from(text.to_owned())
    }

    /// The hosts of `~/.ssh/config` that fit, over what is below the address.
    fn hosts(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (hosts, cursor) = self.dialog.offered();
        if hosts.is_empty() {
            return None;
        }
        let rows = hosts.into_iter().enumerate().map(|(at, host)| {
            let chosen = cursor == Some(at);
            let id = format!("server.host:{host}");
            ui_id(
                div()
                    .id(SharedString::from(id.clone()))
                    .role(Role::ListBoxOption)
                    .aria_label(host.to_owned())
                    .when(chosen, |d| d.aria_selected(true))
                    .h(px(HOST_HEIGHT))
                    .px(px(GAP))
                    .flex()
                    .items_center()
                    .text_color(if chosen { theme::FG_STRONG } else { theme::FG })
                    .when(chosen, |d| d.bg(theme::FILL_SELECTED))
                    .when(!chosen, |d| d.hover(|s| s.bg(theme::FILL_HOVER)))
                    .child(host.to_owned())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            // The field keeps the focus.
                            window.prevent_default();
                            cx.stop_propagation();
                            let outcome = this.dialog.pick(at);
                            this.after(outcome, window, cx);
                        }),
                    ),
                id,
            )
        });
        let rows: Vec<_> = rows.collect();
        let list = div()
            .id("server.hosts")
            .role(Role::ListBox)
            .aria_label("Hosts in ~/.ssh/config")
            .absolute()
            .top_full()
            .left_0()
            .right_0()
            .occlude()
            .bg(theme::BG)
            .children(rows)
            .hairline_frame(theme::LINE_STRONG, window);
        Some(gpui::deferred(ui_id(list, "server.hosts")).into_any_element())
    }

    /// A quiet line that prepares a Windows PC.
    fn setup(&self, stop: Stop, label: &'static str, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let id = if stop == Stop::SetupCopy {
            "server.setup:copy"
        } else {
            "server.setup:here"
        };
        let focused = self.dialog.focus() == stop && self.focus.is_focused(window);
        let line = small(label, if focused { theme::FG_STRONG } else { theme::MUTED })
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .underline()
            .hover(|s| s.text_color(theme::FG_STRONG))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.dialog.set_focus(stop);
                let outcome = this.dialog.handle(DialogKey::Enter);
                this.after(outcome, window, cx);
            }));
        ui_focus_id(line, id, focused)
    }

    fn button(&self, stop: Stop, label: &'static str, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let primary = stop == Stop::Primary;
        let id = if primary {
            "server.btn:primary"
        } else {
            "server.btn:cancel"
        };
        let focused = self.dialog.focus() == stop && self.focus.is_focused(window);
        let button = div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .relative()
            .h(px(BUTTON_HEIGHT))
            .px(px(BUTTON_PADDING_X))
            .flex()
            .items_center()
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(if primary { 500 } else { 400 }))
            .text_color(if primary || focused {
                theme::FG_STRONG
            } else {
                theme::MUTED
            })
            .hover(|s| s.bg(theme::FILL_HOVER))
            .child(label)
            .hairline_frame(if focused { theme::FG_STRONG } else { theme::LINE_STRONG }, window)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.dialog.set_focus(stop);
                let outcome = this.dialog.handle(DialogKey::Enter);
                this.after(outcome, window, cx);
            }));
        ui_focus_id(button, id, focused)
    }
}

fn small(text: impl Into<SharedString>, color: theme::Color) -> gpui::Div {
    div()
        .text_size(px(SMALL_SIZE))
        .line_height(px(SMALL_LINE))
        .text_color(color)
        .child(text.into())
}

impl Focusable for ServerDialogView {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.handle(cx)
    }
}

impl Render for ServerDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = ADD_TITLE;
        let heading = ui_id(
            div()
                .flex_none()
                .font(ui_font(600))
                .text_size(px(TITLE_SIZE))
                .line_height(px(TITLE_LINE))
                .text_color(theme::FG_STRONG)
                .child(title),
            "server.title",
        );
        let line = match self.dialog.error() {
            Some(error) => ui_id(small(error.to_owned(), theme::ERROR.color), "server.error").into_any_element(),
            None => {
                let ink = if self.dialog.typing() { theme::MUTED } else { theme::FG };
                ui_id(small(self.dialog.line().to_owned(), ink), "server.line").into_any_element()
            }
        };
        let address = div()
            .relative()
            .child(self.field(Stop::Address, window, cx))
            .children(self.hosts(window, cx));
        let setups = self.dialog.setups();
        let setups = (!setups.is_empty()).then(|| {
            let lines: Vec<_> = setups
                .iter()
                .map(|&(stop, label)| self.setup(stop, label, window, cx).into_any_element())
                .collect();
            div().flex_none().mt(px(GAP)).flex().gap(px(PADDING)).children(lines)
        });
        let buttons = div()
            .flex_none()
            .mt(px(BUTTONS_MARGIN_TOP))
            .flex()
            .justify_end()
            .gap(px(GAP))
            .children(
                self.dialog
                    .cancels()
                    .then(|| self.button(Stop::Cancel, CANCEL, window, cx).into_any_element()),
            )
            .children(
                self.dialog
                    .primary()
                    .map(|label| self.button(Stop::Primary, label, window, cx)),
            );
        let modal = div()
            .id("server")
            .relative()
            .role(Role::Dialog)
            .aria_label(title)
            .track_focus(&self.focus)
            .flex_none()
            .w(px(WIDTH))
            .max_w(window.viewport_size().width - px(2.0 * PADDING))
            .flex()
            .flex_col()
            .p(px(PADDING))
            .bg(theme::BG)
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(400))
            .text_size(px(TEXT_SIZE))
            .text_color(theme::FG)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(heading)
            .child(div().mt(px(GAP)).child(ui_id(small(PUTS, theme::MUTED), "server.puts")))
            .child(div().mt(px(FIELDS_GAP)).child(address))
            .child(div().mt(px(FIELDS_GAP)).child(self.field(Stop::Name, window, cx)))
            .child(div().mt(px(LINE_MARGIN_TOP)).min_h(px(LINES_MIN)).child(line))
            .children(setups)
            .child(buttons)
            .hairline_frame(theme::LINE_STRONG, window);
        let modal = self.slides.place(modal, cx);
        let scrim = div()
            .id("server.scrim")
            .absolute()
            .inset_0()
            .bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY))
            .occlude()
            // A press beside it closes what is only being typed, never a connection on its way.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !this.dialog.connecting() {
                        this.handle_key(DialogKey::Escape, window, cx);
                    }
                }),
            );
        div()
            .absolute()
            .inset_0()
            .children(self.slides.scrim(ui_id(scrim, "server.scrim")))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .pb(px(PADDING))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(div().h(px(TOP)).min_h(px(PADDING)))
                    .child(ui_id(modal, "server")),
            )
    }
}
