//! The Edit modal (M2.U5; D31, R6, `layout-c3.html` c3-edit-project, c3-edit-worktree, c3-rename,
//! c3-edit-custom-icon, c3-edit-custom-color; AC-MODAL-01 – 25).
//!
//! Paints [`Edit`] over the scrim: `metrics.modal.width` wide at `metrics.modal.top` (higher in a window too short
//! for it, so its buttons stay inside), centred, `padding` inside a `line_strong` edge; the title
//! (`type.roles.dialog_title`), the name field (the tinted icon, then a [`TextInput`]) with
//! its error line directly under it (no space reserved, AC-MODAL-23), the info line, the Icon and Colour rows
//! (`ui/icon_picker.rs`), and right-aligned Cancel and the primary button. Keys come from the root dispatcher
//! ([`EditModal::handle_key`]); every decision is `vm/edit.rs`. The modal tells its host to close, send or open the
//! file chooser through [`ModalEvent`].

use gpui::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::icons::Icon;
use crate::ui::motion::{OverlaySlide, Slides};
use crate::ui::rail::env_icon;
use crate::ui::theme::Hairlines as _;
use crate::ui::{
    button::{self, Kind as ButtonKind, button},
    fonts::{mono_font, ui_font},
    icon_picker, icons,
    picture::picture,
    press,
    scrollbar::scrollbar,
    test_ids::{ui_focus_id, ui_id},
    text_input::{TextInput, TextInputEvent, TextInputStyle},
    theme::{self, Color},
};
use crate::vm::edit::{Edit, GLYPHS, Hsv, IconPick, Info, Kind, ModalKey, Outcome, Own, ProgramSave, Request, Stop};
use crate::vm::env_look::EnvEdit;
use crate::vm::keymap::{Chord, Key};
use crate::vm::server_dialog::{ADDRESS, ADDRESS_PLACEHOLDER};
use crate::vm::settings::sheet::steps::Write;

mod second;

/// `metrics.modal.*`.
const WIDTH: f32 = 420.0;
const TOP: f32 = 160.0;
pub const PADDING: f32 = 16.0;
const TITLE_SIZE: f32 = 15.0;
const TITLE_LINE: f32 = 20.0;
const TITLE_MARGIN_BOTTOM: f32 = 8.0;
pub const FIELD_HEIGHT: f32 = 28.0;
const FIELD_GAP: f32 = 8.0;
const INFO_HEIGHT: f32 = 24.0;
const INFO_MARGIN_TOP: f32 = 4.0;
const ERROR_PADDING_TOP: f32 = 4.0;
const ERROR_LINE: f32 = 16.0;
const STYLED_INDENT: f32 = 22.0;
/// The rows of the body before those of [`icon_picker::rows`]: the address, the name, its error, the info line and the second text.
const FIRST_ROW: usize = 5;
/// `metrics.icon_box`, `limits.custom_icon_px`.
pub const ICON_BOX: f32 = 14.0;
const CUSTOM_ICON: f32 = 16.0;
/// `type.roles.row` (the field text, the buttons) and the small roles (12 px).
pub const TEXT_SIZE: f32 = 13.0;
pub const SMALL_SIZE: f32 = 12.0;
/// `copy.modal_cancel`.
pub const CANCEL: &str = "Cancel";

/// What the modal asks of its host.
#[derive(Clone, Debug, PartialEq)]
pub enum ModalEvent {
    /// Closed without sending (Escape, Cancel, the scrim, a save that changed nothing).
    Closed,
    /// Closed; send this request.
    Save(Request),
    /// Change environment `id` so; the modal waits for [`EditModal::refuse`] or to be closed.
    SaveEnv(String, EnvEdit),
    /// Write this; likewise.
    Write(Box<Write>),
    /// Change the user's own programs so; likewise.
    SaveProgram(ProgramSave),
    /// Open the file chooser for a PNG or SVG; answer with [`EditModal::chosen`].
    ChooseImage,
}

/// The modal key a chord is: Tab, Shift+Tab and the unmodified arrows, Enter, Space and Escape.
pub fn modal_key(chord: Chord) -> Option<ModalKey> {
    let plain = chord == Chord::bare(chord.key);
    match chord.key {
        Key::Tab if plain => Some(ModalKey::Next),
        Key::Tab if chord.shift && !chord.ctrl && !chord.alt => Some(ModalKey::Prev),
        Key::Enter if chord == Chord::ctrl(Key::Enter) => Some(ModalKey::Save),
        _ if !plain => None,
        Key::Up => Some(ModalKey::Up),
        Key::Down => Some(ModalKey::Down),
        Key::Left => Some(ModalKey::Left),
        Key::Right => Some(ModalKey::Right),
        Key::Enter => Some(ModalKey::Enter),
        Key::Space => Some(ModalKey::Space),
        Key::Escape => Some(ModalKey::Escape),
        _ => None,
    }
}

/// A drag in the custom colour picker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    Sv,
    Hue,
}

pub struct EditModal {
    pub(crate) edit: Edit,
    address: Entity<TextInput>,
    name: Entity<TextInput>,
    second: Entity<TextInput>,
    second_scroll: ScrollHandle,
    /// The caret and the text's length as the second text was drawn last: another one is brought into view.
    caret: (usize, usize),
    query: Entity<TextInput>,
    hex: Entity<TextInput>,
    /// Keyboard focus for the grid, the colour row and the buttons.
    focus: FocusHandle,
    pub(crate) drag: Option<Drag>,
    /// Where the SV square and hue strip were painted.
    picker_bounds: icon_picker::PickerBounds,
    /// What is between the title and the buttons, in a window too low for all of it.
    scroll: ScrollHandle,
    /// The open and close slides.
    slides: OverlaySlide,
}

impl EventEmitter<ModalEvent> for EditModal {}

impl Slides for EditModal {
    fn slides(&mut self) -> &mut OverlaySlide {
        &mut self.slides
    }
}

impl EditModal {
    /// Builds the modal; the host focuses [`Focusable::focus_handle`] (the name) after [`EditModal::prefill`].
    pub fn new(edit: Edit, cx: &mut Context<Self>) -> Self {
        // Accessible names (AC-A11Y-08): the fields carry no visible label of their own.
        let address = cx.new(|cx| TextInput::new(ADDRESS_PLACEHOLDER, TextInputStyle::field(), cx).named(ADDRESS));
        // Without a name an environment has its own.
        let own = match edit.kind() {
            Kind::Env { own, .. } => own.clone(),
            _ => String::new(),
        };
        let name = cx.new(|cx| TextInput::new(own, TextInputStyle::field(), cx).named("Name"));
        let second = second::input(&edit, cx);
        cx.subscribe(&second, |this, input, _: &TextInputEvent, cx| {
            this.edit.set_second(input.read(cx).text());
            cx.notify();
        })
        .detach();
        let query = cx.new(|cx| TextInput::new("", TextInputStyle::field(), cx).named("Glyph name or codepoint"));
        let hex = cx.new(|cx| TextInput::new("", TextInputStyle::field(), cx).named("Hex colour"));
        cx.subscribe(&address, |this, input, _: &TextInputEvent, cx| {
            this.edit.set_address(input.read(cx).text());
            cx.notify();
        })
        .detach();
        cx.subscribe(&name, |this, input, _: &TextInputEvent, cx| {
            this.edit.set_name(input.read(cx).text());
            cx.notify();
        })
        .detach();
        cx.subscribe(&query, |this, input, _: &TextInputEvent, cx| {
            this.edit.set_query(GLYPHS.lines(), input.read(cx).text());
            cx.notify();
        })
        .detach();
        cx.subscribe(&hex, |this, input, _: &TextInputEvent, cx| {
            this.edit.set_hex(input.read(cx).text());
            cx.notify();
        })
        .detach();
        Self {
            edit,
            address,
            name,
            second,
            second_scroll: ScrollHandle::new(),
            caret: (0, 0),
            query,
            hex,
            focus: cx.focus_handle(),
            drag: None,
            picker_bounds: icon_picker::PickerBounds::default(),
            scroll: ScrollHandle::new(),
            slides: OverlaySlide::default(),
        }
    }

    /// The modal opened: it slides in.
    pub fn slide_in(&mut self, cx: &mut Context<Self>) {
        self.slides.open(cx);
    }

    pub fn edit(&self) -> &Edit {
        &self.edit
    }

    /// Puts the current name in the field, selected for a worktree or tab (AC-MODAL-20), and the colour in the hex field.
    pub fn prefill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(address) = self.edit.address().map(str::to_owned) {
            self.address
                .update(cx, |input, cx| input.set_text(&address, window, cx));
        }
        let text = self.edit.initial_name().to_owned();
        let select = self.edit.selects_name();
        self.name.update(cx, |input, cx| {
            input.set_text(&text, window, cx);
            if select {
                input.select_all_text(window, cx);
            }
        });
        let shown = self.name.read(cx).text().to_owned();
        self.edit.name_shown(&shown);
        self.sync_second(window, cx);
        self.sync_hex(window, cx);
    }

    /// Whether the open modal takes `key` (the focused field gets the others: typing, caret moves, Space).
    pub fn takes(&self, key: ModalKey) -> bool {
        match key {
            ModalKey::Next | ModalKey::Prev | ModalKey::Enter | ModalKey::Escape | ModalKey::Save => true,
            ModalKey::Up | ModalKey::Down => {
                !matches!(self.edit.focus(), Stop::Address | Stop::Name | Stop::Second | Stop::Hex)
            }
            ModalKey::Left | ModalKey::Right | ModalKey::Space => !matches!(
                self.edit.focus(),
                Stop::Address | Stop::Name | Stop::Second | Stop::Hex | Stop::Glyphs
            ),
        }
    }

    /// One key from the root dispatcher.
    pub fn handle_key(&mut self, key: ModalKey, window: &mut Window, cx: &mut Context<Self>) {
        let outcome = self.edit.handle(key);
        self.after(outcome, window, cx);
    }

    /// The file chooser's answer (already in the environment's namespace).
    pub fn chosen(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.set_image(path);
        self.sync_focus(window, cx);
        cx.notify();
    }

    /// The change was not saved.
    pub fn refuse(&mut self, why: String, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.refuse(why);
        self.after(Outcome::Stay, window, cx);
    }

    /// Applies an outcome: focus follows the stop; the host closes, sends or chooses.
    pub(crate) fn after(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        match outcome {
            Outcome::Stay => {
                self.sync_second(window, cx);
                self.sync_focus(window, cx);
                self.reveal_focus();
            }
            Outcome::Close => cx.emit(ModalEvent::Closed),
            Outcome::Save(request) => cx.emit(ModalEvent::Save(request)),
            Outcome::SaveEnv(id, change) => cx.emit(ModalEvent::SaveEnv(id, change)),
            Outcome::Write(write) => cx.emit(ModalEvent::Write(Box::new(write))),
            Outcome::SaveProgram(edit) => cx.emit(ModalEvent::SaveProgram(edit)),
            Outcome::ChooseImage => cx.emit(ModalEvent::ChooseImage),
        }
        cx.notify();
    }

    /// Moves GPUI focus to the stop the model has; a newly opened search starts empty, a newly opened picker
    /// shows its colour.
    fn sync_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.edit.focus() {
            Stop::Glyphs => {
                if self.edit.glyphs().is_some_and(|(hits, _)| hits.is_empty()) && !self.query.read(cx).text().is_empty()
                {
                    self.query.update(cx, |input, cx| input.set_text("", window, cx));
                }
            }
            Stop::Hex => self.sync_hex(window, cx),
            Stop::Address | Stop::Name | Stop::Second | Stop::Icons | Stop::Colors | Stop::Cancel | Stop::Primary => {}
        }
        let target = self.focus_handle(cx);
        if !target.is_focused(window) {
            window.focus(&target, cx);
        }
    }

    /// Scrolls the row that has the focus into view.
    fn reveal_focus(&self) {
        let row = match self.edit.focus() {
            Stop::Address => 0,
            Stop::Name => 1,
            Stop::Second => 4,
            Stop::Icons | Stop::Glyphs => FIRST_ROW + icon_picker::ICONS_ROW,
            Stop::Colors => FIRST_ROW + icon_picker::COLOURS_ROW,
            Stop::Hex => FIRST_ROW + icon_picker::PICKER_ROW,
            Stop::Cancel | Stop::Primary => return,
        };
        self.scroll.scroll_to_item(row);
    }

    /// The hex field shows the model's text when they differ (the picker opened, a drag).
    fn sync_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.edit.hex().to_owned();
        if self.hex.read(cx).text() != text {
            self.hex.update(cx, |input, cx| input.set_text(&text, window, cx));
        }
    }

    /// A press or move in the SV square or hue strip at fraction (`x`, `y`) of it.
    pub(crate) fn drag_to(&mut self, drag: Drag, x: f32, y: f32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hsv) = self.edit.picker() else { return };
        let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        let next = match drag {
            Drag::Sv => Hsv {
                s: x,
                v: 1.0 - y,
                ..hsv
            },
            Drag::Hue => Hsv { h: x * 360.0, ..hsv },
        };
        self.edit.set_hsv(next);
        self.drag = Some(drag);
        self.sync_hex(window, cx);
        cx.notify();
    }

    pub(crate) fn query_input(&self) -> Entity<TextInput> {
        self.query.clone()
    }

    pub(crate) fn hex_input(&self) -> Entity<TextInput> {
        self.hex.clone()
    }

    pub(crate) fn picker_bounds(&self) -> icon_picker::PickerBounds {
        self.picker_bounds.clone()
    }

    pub(crate) fn focus_handle_for_rows(&self) -> &FocusHandle {
        &self.focus
    }

    /// A click focused one of the text fields.
    fn field_clicked(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.set_focus(stop);
        self.sync_focus(window, cx);
        cx.notify();
    }

    fn name_field(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.edit.focus() == Stop::Name && self.name.focus_handle(cx).is_focused(window);
        let line = if self.edit.error().is_some() {
            theme::ERROR.color
        } else if focused {
            theme::FG
        } else {
            theme::LINE
        };
        let icon = self.edit.shows_icon().then(|| {
            ui_id(
                div()
                    .min_w(px(ICON_BOX))
                    .h(px(ICON_BOX))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(match (self.edit.icon(), self.edit.own_icon()) {
                        (IconPick::Folder, Some(own)) => {
                            let ink = self.edit.tint().map_or(theme::MUTED, Color::hex);
                            own_icon(own, ICON_BOX, ink, window)
                        }
                        (icon, _) => icon_element(icon, self.edit.tint()),
                    }),
                "modal.name.icon",
            )
        });
        let field = div()
            .id("modal.name")
            .relative()
            .h(px(FIELD_HEIGHT))
            .flex()
            .items_center()
            .gap(px(FIELD_GAP))
            .children(icon)
            .child(if self.edit.is_far() {
                second::read_only(div().flex_1().min_w_0(), self.edit.initial_name())
            } else {
                div().flex_1().min_w_0().child(self.name.clone())
            })
            .hairlines(theme::Sides::BOTTOM, line, window)
            .when(!self.edit.is_far(), |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.field_clicked(Stop::Name, window, cx)),
                )
            });
        ui_focus_id(field, "modal.name", focused)
    }

    /// A server's address, over its name.
    fn address_field(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        self.edit.address()?;
        let focused = self.edit.focus() == Stop::Address && self.address.focus_handle(cx).is_focused(window);
        let error = self.edit.address_error();
        let line = match (error, focused) {
            (Some(_), _) => theme::ERROR.color,
            (None, true) => theme::FG,
            (None, false) => theme::LINE,
        };
        let field = div()
            .id("modal.address")
            .relative()
            .h(px(FIELD_HEIGHT))
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().child(self.address.clone()))
            .hairlines(theme::Sides::BOTTOM, line, window)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.field_clicked(Stop::Address, window, cx)),
            );
        let error = error.map(|why| {
            ui_id(
                div()
                    .pt(px(ERROR_PADDING_TOP))
                    .text_size(px(SMALL_SIZE))
                    .line_height(px(ERROR_LINE))
                    .text_color(theme::ERROR.color)
                    .child(why.to_owned()),
                "modal.address.error",
            )
        });
        Some(
            div()
                .mb(px(FIELD_GAP))
                .child(ui_focus_id(field, "modal.address", focused))
                .children(error),
        )
    }

    /// Where what stands under the name begins: under it.
    fn indent(&self) -> f32 {
        if self.edit.shows_icon() { STYLED_INDENT } else { 0.0 }
    }

    fn error_line(&self) -> Option<impl IntoElement> {
        let error = self.edit.error()?;
        Some(ui_id(
            div()
                .pt(px(ERROR_PADDING_TOP))
                .pl(px(self.indent()))
                .text_size(px(SMALL_SIZE))
                .line_height(px(ERROR_LINE))
                .text_color(theme::ERROR.color)
                .child(error.to_owned()),
            "modal.error",
        ))
    }

    fn info_line(&self) -> Option<impl IntoElement> {
        let info = self.edit.info()?;
        let mono = |text: &str| {
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .font(mono_font(false))
                .text_size(px(SMALL_SIZE))
                .child(text.to_owned())
        };
        let row = div()
            .h(px(INFO_HEIGHT))
            .mt(px(INFO_MARGIN_TOP))
            // The branch's glyph stands where the icon does.
            .pl(px(if matches!(info, Info::Branch(_)) {
                0.0
            } else {
                self.indent()
            }))
            .flex()
            .items_center()
            .gap(px(FIELD_GAP))
            .text_color(theme::MUTED);
        let row = match info {
            Info::Path(path) => row.child(mono(path)),
            Info::Text(text) => row.text_size(px(SMALL_SIZE)).child(text.clone()),
            Info::Branch(branch) => row
                .child(icons::icon(Icon::Branch, ICON_BOX, theme::MUTED))
                .child(mono(branch)),
        };
        Some(ui_id(row, "modal.info"))
    }

    fn button(&self, stop: Stop, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, label, primary) = match stop {
            Stop::Primary => ("modal.btn:primary", self.edit.primary(), true),
            _ => ("modal.btn:cancel", CANCEL, false),
        };
        let focused = self.edit.focus() == stop && self.focus.is_focused(window);
        let kind = if primary { ButtonKind::Main } else { ButtonKind::Plain };
        let button = button(id, label, kind, focused, window).on_click(cx.listener(move |this, _, window, cx| {
            this.edit.set_focus(stop);
            let outcome = this.edit.handle(ModalKey::Enter);
            this.after(outcome, window, cx);
        }));
        ui_focus_id(button, id, focused)
    }
}

impl Focusable for EditModal {
    /// Of the stop the model has: the name in a new modal.
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        match self.edit.focus() {
            Stop::Address => self.address.focus_handle(cx),
            Stop::Name => self.name.focus_handle(cx),
            Stop::Second => self.second.focus_handle(cx),
            Stop::Glyphs => self.query.focus_handle(cx),
            Stop::Hex => self.hex.focus_handle(cx),
            Stop::Icons | Stop::Colors | Stop::Cancel | Stop::Primary => self.focus.clone(),
        }
    }
}

/// How a thing looks without an icon of the user's, `size` px; an environment's icon has a size of its own.
pub(super) fn own_icon(own: Own, size: f32, ink: Color, window: &Window) -> AnyElement {
    match own {
        Own::Env(icon) => env_icon(icon, ink, window),
        Own::Program(icon) => icons::icon(icon, size, ink).into_any_element(),
        Own::Nothing => icons::icon(Icon::NoneColor, size, ink).into_any_element(),
    }
}

/// The name field's icon (AC-MODAL-09, AC-MODAL-16): a glyph tinted by the colour (muted without one), the default
/// folder muted, an image untinted at `limits.custom_icon_px`.
pub fn icon_element(icon: &IconPick, tint: Option<u32>) -> AnyElement {
    let ink = tint.map_or(theme::MUTED, Color::hex);
    match icon {
        IconPick::Glyph(c) => icons::glyph(*c, ICON_BOX, ink).into_any_element(),
        IconPick::Folder => icons::icon(Icon::Folder, ICON_BOX, ink).into_any_element(),
        IconPick::Image(path) => picture(path, CUSTOM_ICON).into_any_element(),
    }
}

impl Render for EditModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = ui_id(
            div()
                .flex_none()
                .mb(px(TITLE_MARGIN_BOTTOM))
                .font(ui_font(600))
                .text_size(px(TITLE_SIZE))
                .line_height(px(TITLE_LINE))
                .text_color(theme::FG_STRONG)
                .child(SharedString::from(self.edit.title().to_owned())),
            "modal.title",
        );
        let pickers = if self.edit.styled() {
            icon_picker::rows(self, window, cx)
        } else {
            Vec::new()
        };
        // Out to the edges, so that the scrollbar stands beside the rows.
        let body = div()
            .id("modal.body")
            .mx(px(-PADDING))
            .px(px(PADDING))
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .children(self.address_field(window, cx))
                    .children(self.name_label()),
            )
            .child(self.name_field(window, cx))
            .child(div().children(self.error_line()))
            .child(div().children(self.info_line()))
            .child(div().children(self.second_field(window, cx)))
            .children(pickers);
        let buttons = div()
            .flex_none()
            .mt(px(button::MARGIN_TOP))
            .flex()
            .justify_end()
            .gap(px(button::GAP))
            .child(self.button(Stop::Cancel, window, cx))
            .child(self.button(Stop::Primary, window, cx));
        let modal = div()
            .id("modal")
            .relative()
            .role(Role::Dialog)
            .aria_label(SharedString::from(self.edit.title().to_owned()))
            .track_focus(&self.focus)
            .flex_none()
            .w(px(WIDTH))
            .max_w(window.viewport_size().width - px(2.0 * PADDING))
            .max_h(window.viewport_size().height - px(2.0 * PADDING))
            .flex()
            .flex_col()
            .p(px(PADDING))
            .bg(theme::BG)
            .rounded(px(theme::RADIUS_MAX))
            .font(ui_font(400))
            .text_size(px(TEXT_SIZE))
            .text_color(theme::FG)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.drag = None;
                    cx.notify();
                }),
            )
            .child(title)
            .child(body)
            .child(scrollbar("modal.scrollbar", &self.scroll))
            .child(buttons)
            .hairline_frame(theme::LINE_STRONG, window);
        let modal = self.slides.place(modal, window, cx);
        let scrim = div()
            .id("modal.scrim")
            .absolute()
            .inset_0()
            .bg(theme::SCRIM.alpha(theme::SCRIM_OPACITY))
            // Modal: nothing under the scrim sees the pointer, so a click there only closes the modal.
            .occlude()
            .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                // The first press of a double click may have opened the dialog.
                if !press::is_second(event.click_count()) {
                    this.after(Outcome::Close, window, cx);
                }
            }));
        // `TOP` from the top while the window has room; in a short window that gap gives way first and then the rows
        // scroll, so the buttons stay inside the window, `PADDING` clear of its edges.
        div()
            .absolute()
            .inset_0()
            .children(self.slides.scrim(ui_id(scrim, "modal.scrim")))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .pb(px(PADDING))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(div().h(px(TOP)).min_h(px(PADDING)))
                    .child(ui_id(modal, "modal")),
            )
    }
}
