//! The boxed tab strip (M1.U13, R7, PLAN §Tab strip) and, with custom chrome, the window caption (M1.U5).
//!
//! Layout follows `docs/mockups/layout-c3.html` (`.strip`, `.tab`, `.add`, `.drag`, `.ctl`): every length and
//! decision comes from `vm::tabs`, every colour from `ui::theme`. This file measures title text, positions what
//! [`StripLayout`] says once the strip's width is known (a container query, so overflow scrolling is exact in the
//! same frame) and forwards input. It emits [`TabsEvent`]s; order and title changes go out through the
//! [`TabRequests`] it was built with.
//!
//! Paint order inside the strip: drag gap, `+`, caption buttons, the bottom hairline, then the tabs, so the
//! active tab's `bg` covers the hairline and opens into the terminal (AC-TABS-03).
//!
//! The strip height and the title and tooltip text follow the UI zoom ([`UiZoom`]); titles are measured at the
//! zoomed size, so the tab widths follow within their limits. Icons and spacing stay.
//!
//! Keyboard (AC-A11Y-04, FIXTURES §7.2.1): the tabs are one Tab stop with roving focus (←/→, `Home`, `End`;
//! `Enter`/`Space` activates), then `+`, the terminal zoom label (while the zoom is not 100 %) and the caption
//! buttons, each with the 1 px ring while focused. Only the keyboard focuses them: a press leaves focus where it
//! was ([`keep_focus`]).

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, DragMoveEvent, Entity, EventEmitter, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Render, Role, ScrollEvent,
    SharedString, StatefulInteractiveElement as _, Styled as _, TextRun, Window, container_query, div,
    prelude::FluentBuilder as _, px,
};

use crate::{
    icons::Icon,
    ui::{
        actions::is_menu_key,
        fonts::ui_font,
        icons::icon,
        menu,
        root::UiZoom,
        test_ids::{ui_focus_id, ui_id},
        theme::{self, Color},
        titlebar::{self, CaptionDrag},
    },
    vm::{
        a11y::{Name, Rove, activates, rove_to, roving_stop},
        metrics::ZoomStep,
        rail::Tone,
        tabs::{
            ADD_BUTTON, CAPTION_NAMES, HEIGHT, Hit, ICON_SMALL, Move, NAV_WIDTH, Peek, RenamePrompt, Scroll, Span,
            StripInput, StripLayout, TITLE_SIZE, TOOLTIP_NEW_TAB, TabRequests, TabStrip, label_width,
        },
        zoom_indicator,
    },
};

use crate::vm::tabs::DragEnd;
pub use crate::vm::tabs::TabsEvent;
pub use files::FilesStrip;
pub use nav::{Arrow, Nav};
use tooltip::{below, peek_tooltip, tab_tooltip};
pub(crate) use tooltip::{cover, is_covered, link_tooltip, note_tooltip, said_tooltip, tooltip};

mod files;
mod label;
mod more;
mod nav;
mod signs;
mod tab;
mod tooltip;
mod zoom_label;

/// The tab index of `+` and the caption buttons. The strip paints them before the tabs (AC-TABS-03); this index
/// puts them after every other chrome stop, so Tab goes tabs → `+` → min → max → close (FIXTURES §7.2.1).
const AFTER_TABS: isize = 1;

/// A press on `el`, or on anything in it, leaves keyboard focus where it was (GPUI would focus a pressed `track_focus`
/// element): a click on a tab, `+` or a caption button never takes the terminal's keys, and an overlay it opens returns
/// focus to the terminal when cancelled (AC-TERM-08, AC-KEY-17). What focuses by itself, as a text field does, still can.
pub(crate) fn keep_focus<E: gpui::InteractiveElement>(el: E) -> E {
    // On the way down to what was pressed, before that is focused.
    el.capture_any_mouse_down(|_, window, _| window.prevent_default())
}

fn tone_color(tone: Tone) -> Color {
    match tone {
        Tone::FgStrong => theme::FG_STRONG,
        Tone::Fg => theme::FG,
        Tone::Muted => theme::MUTED,
        Tone::Faint => theme::FAINT,
        Tone::Blocked => theme::BLOCKED.color,
        Tone::Error => theme::ERROR.color,
    }
}

/// Width of `text` in the tab title style (Geist regular at `size`, 13 at 100 %), logical px.
pub(in crate::ui) fn text_width(window: &Window, text: &str, size: f32) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let run = TextRun {
        len: text.len(),
        font: ui_font(400),
        color: theme::FG.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(SharedString::from(text.to_string()), px(size), &[run], None);
    f32::from(line.width)
}

/// The tab `×`'s hover group: its glyph turns `fg_strong` under the pointer.
const CLOSE_GROUP: &str = "tabs.tab.close";

/// `icon` centred in a `size` box.
fn glyph(asset: Icon, size: f32, color: Color) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .child(icon(asset, size, color))
}

/// The ring of a focused strip button (`+`, the caption buttons): the R3 inset `muted` loop, ending above the
/// strip's bottom hairline, which paints over the buttons (AC-A11Y-04).
fn strip_ring(window: &Window) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom(theme::hairline(window))
        .border(theme::hairline(window))
        .border_color(theme::MUTED)
}

/// The GPUI drag payload of a tab; the strip keeps the drag itself in `vm::tabs`.
struct DraggedTab;

/// GPUI draws a view at the pointer while dragging; the strip previews the drop in place instead.
struct DragGhost;

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// What the last laid-out frame left for input handlers: the scroll and the regions.
#[derive(Default)]
struct Frame {
    scroll: Scroll,
    layout: Option<StripLayout>,
}

/// The tab strip view. The root owns the data and calls [`Tabs::set_input`].
pub struct Tabs {
    model: TabStrip,
    requests: Box<dyn TabRequests>,
    frame: Rc<RefCell<Frame>>,
    caption: CaptionDrag,
    /// One keyboard handle per tab, by id; only the roving one is a Tab stop.
    focus: HashMap<String, FocusHandle>,
    /// `tabs.add`, `tabs.show_panel` and the caption buttons (min, max, close).
    add_focus: FocusHandle,
    show_panel_focus: FocusHandle,
    caption_focus: [FocusHandle; 3],
    /// The terminal zoom level; the label shows while it is not 100 % (`vm::zoom_indicator`).
    zoom: ZoomStep,
    zoom_focus: FocusHandle,
    /// The numbers of the tabs out of sight, left and right.
    more_focus: [FocusHandle; 2],
    /// "Files and changes": its tab, which the model has too, and its button with its keyboard focus.
    files: FilesStrip,
    files_focus: FocusHandle,
    /// Where back and forward lead.
    nav: Nav,
    nav_focus: [FocusHandle; 2],
    /// The pointer is on a status glyph or a close button: the tab's own tooltip stays away from theirs.
    over_control: bool,
    /// What the tooltip of a tab shows of its terminal.
    peek: Entity<Peek>,
}

impl EventEmitter<TabsEvent> for Tabs {}

impl Tabs {
    pub fn new(input: StripInput, requests: Box<dyn TabRequests>, cx: &mut Context<Self>) -> Tabs {
        let after = |cx: &mut Context<Self>| cx.focus_handle().tab_index(AFTER_TABS).tab_stop(true);
        let stop = |cx: &mut Context<Self>| cx.focus_handle().tab_stop(true);
        Tabs {
            model: TabStrip::new(input),
            requests,
            frame: Rc::default(),
            caption: CaptionDrag::default(),
            focus: HashMap::new(),
            add_focus: after(cx),
            show_panel_focus: stop(cx),
            caption_focus: [after(cx), after(cx), after(cx)],
            zoom: ZoomStep::DEFAULT,
            zoom_focus: after(cx),
            more_focus: [stop(cx), stop(cx)],
            nav: Nav::default(),
            nav_focus: [stop(cx), stop(cx)],
            files: FilesStrip::default(),
            files_focus: after(cx),
            over_control: false,
            peek: cx.new(|_| Peek::default()),
        }
    }

    /// The last lines of a terminal came, for the tooltip that asked.
    pub fn set_peek(&mut self, peek: Peek, cx: &mut Context<Self>) {
        self.peek.update(cx, |now, cx| {
            if *now != peek {
                *now = peek;
                cx.notify();
            }
        });
    }

    /// The terminal zoom level changed (or is first known): the label follows it.
    pub fn set_zoom(&mut self, zoom: ZoomStep, cx: &mut Context<Self>) {
        if self.zoom != zoom {
            self.zoom = zoom;
            cx.notify();
        }
    }

    /// What the strip shows of the files.
    pub fn set_files(&mut self, files: FilesStrip, cx: &mut Context<Self>) {
        if self.files != files {
            self.model.set_page(files.page.clone());
            self.files = files;
            cx.notify();
        }
    }

    /// Whether the zoom label holds keyboard focus.
    pub fn zoom_focused(&self, window: &Window) -> bool {
        self.zoom_focus.is_focused(window)
    }

    /// The tab holding keyboard focus.
    fn focused_tab(&self, window: &Window) -> Option<String> {
        self.focus
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(id, _)| id.clone())
    }

    /// Tab ids left to right as drawn.
    fn drawn_ids(&self) -> Vec<String> {
        let tabs = self.model.tabs();
        self.model
            .display_order()
            .into_iter()
            .map(|i| tabs[i].id.clone())
            .collect()
    }

    fn hover_control(&mut self, over: &bool, _: &mut Window, cx: &mut Context<Self>) {
        self.over_control = *over;
        cx.notify();
    }

    /// A key on the focused tab `id`: arrows move the focus along the strip, `Enter`/`Space` activates it.
    fn tab_key(&mut self, id: &str, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let plain = !event.keystroke.modifiers.modified();
        let key = event.keystroke.key.as_str();
        if activates(key, plain) {
            cx.stop_propagation();
            cx.emit(tab::activated(id));
            return;
        }
        if is_menu_key(&event.keystroke) {
            cx.stop_propagation();
            let tab = self.model.tabs().iter().find(|tab| tab.id == id);
            if let Some(tab) = tab {
                menu::from(&tab.element_id(), cx);
            }
            cx.emit(TabsEvent::Menu(id.to_string()));
            return;
        }
        let Some(step) = Rove::parse(key, true, plain) else {
            return;
        };
        cx.stop_propagation();
        let ids = self.drawn_ids();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        if let Some(handle) = rove_to(&refs, id, step).and_then(|next| self.focus.get(next)) {
            handle.focus(window, cx);
            cx.notify();
        }
    }

    pub fn model(&self) -> &TabStrip {
        &self.model
    }

    /// A new daemon snapshot of the current worktree's tabs, or a chrome change.
    pub fn set_input(&mut self, input: StripInput, cx: &mut Context<Self>) {
        if !self.model.set_input(input) {
            return;
        }
        let tabs = self.model.tabs();
        self.focus.retain(|id, _| tabs.iter().any(|t| t.id == *id));
        cx.notify();
    }

    /// `tab.new` (`Ctrl+Shift+T`) and `+`: a new tab of the only kind, or the chooser.
    pub fn new_tab(&mut self, cx: &mut Context<Self>) {
        if let Some(event) = self.model.new_tab() {
            cx.emit(event);
        }
    }

    /// `tab.rename`'s palette step for `id`.
    pub fn rename_prompt(&self, id: &str) -> Option<RenamePrompt> {
        self.model.rename_prompt(id)
    }

    /// Enter in the rename step; true when a `terminal.update {id, title}` went out.
    pub fn rename(&mut self, id: &str, name: &str, cx: &mut Context<Self>) -> bool {
        let sent = self.model.rename(id, name, &mut *self.requests);
        if sent {
            cx.notify();
        }
        sent
    }

    /// `tab.move_left` / `tab.move_right`; true when the tab went there (then [`TabsEvent::Moved`] follows).
    pub fn move_active(&mut self, direction: Move, cx: &mut Context<Self>) -> bool {
        let moved = self.model.move_active(direction, &mut *self.requests);
        if let Some(moved) = moved {
            cx.emit(TabsEvent::Moved(moved));
            cx.notify();
        }
        moved.is_some()
    }

    /// The button came up, `on_strip` or beside it. GPUI takes a press that travels a few px for a drag and drops its
    /// click, so one that ends on its own tab activates it like a click.
    fn finish_drag(&mut self, on_strip: bool, cx: &mut Context<Self>) {
        if self.model.dragging() {
            match self.model.end_drag(&mut *self.requests) {
                DragEnd::Moved(moved) => cx.emit(TabsEvent::Moved(moved)),
                DragEnd::OnItself(id) if on_strip => cx.emit(tab::activated(&id)),
                DragEnd::OnItself(_) | DragEnd::Back => {}
            }
            cx.notify();
        }
    }

    /// A focusable button of the strip: the accessible `name`, `ring` while focused, `Enter`/`Space` and clicks run
    /// `press`.
    #[allow(clippy::too_many_arguments)]
    fn button(
        el: gpui::Stateful<gpui::Div>,
        id: &'static str,
        name: Name<'_>,
        handle: &FocusHandle,
        ring: fn(&Window) -> gpui::Div,
        window: &Window,
        press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focused = handle.is_focused(window);
        let press = Rc::new(press);
        let click = press.clone();
        let el = el
            .role(Role::Button)
            .aria_label(name.label.to_string())
            .when_some(name.chord, |d, chord| d.aria_keyshortcuts(chord.to_string()))
            .track_focus(handle)
            .relative()
            .when(focused && window.last_input_was_keyboard(), |d| d.child(ring(window)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                    cx.stop_propagation();
                    press(this, window, cx);
                }
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !event.is_keyboard() {
                    click(this, window, cx);
                }
            }));
        ui_focus_id(keep_focus(el), id, focused).into_any_element()
    }
}

impl Render for Tabs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        let height = zoom.scaled(HEIGHT);
        let title_size = zoom.scaled(TITLE_SIZE);
        let widths = self
            .model
            .tabs()
            .iter()
            .map(|t| text_width(window, &t.title, title_size))
            .collect();
        self.model.set_title_widths(widths);
        let label_w = self
            .model
            .label()
            .map(|text| label_width(text_width(window, text, title_size), self.model.panel_toggle()));
        let zoom_text = zoom_indicator::label(self.zoom);
        let zoom_w = zoom_text
            .as_deref()
            .map(|text| zoom_indicator::label_width(text_width(window, text, title_size)));
        for tab in self.model.tabs() {
            if !self.focus.contains_key(&tab.id) {
                self.focus.insert(tab.id.clone(), cx.focus_handle());
            }
        }
        let focused = self.focused_tab(window);
        let mut input = match &focused {
            Some(id) => self.model.layout_input_revealing(label_w, id),
            None => self.model.layout_input(label_w),
        };
        input.zoom_width = zoom_w;
        input.files = self.files.widths(zoom, window);
        input.edges.width = self.more_width(title_size, window);
        let chrome = self.model.chrome();
        let ids = self.drawn_ids();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let stop =
            roving_stop(&refs, focused.as_deref(), self.model.active().map(|t| t.id.as_str())).map(str::to_owned);

        let mut pinned: Vec<(Span, AnyElement)> = Vec::new();
        let mut tabs: Vec<(Span, AnyElement)> = Vec::new();
        for (i, span) in self.model.spans() {
            let is_stop = stop.as_deref() == Some(self.model.tabs()[i].id.as_str());
            let still = self.model.tabs()[i].pinned;
            let tab = self.tab(i, zoom, is_stop, window, cx);
            if still { &mut pinned } else { &mut tabs }.push((span, tab));
        }
        let label = self
            .model
            .label()
            .map(str::to_string)
            .map(|text| self.label(&text, zoom, window, cx));
        let add = self.model.add().then(|| {
            Self::button(
                glyph(Icon::Add, ICON_SMALL, theme::MUTED)
                    .id("tabs.add")
                    .size(px(ADD_BUTTON))
                    .hover(|s| s.bg(theme::FILL_HOVER))
                    .when(menu::held("tabs.add", cx), |d| d.bg(theme::FILL_HOVER))
                    .children(menu::stand("tabs.add", cx))
                    .tooltip(|window, cx| below(tooltip(TOOLTIP_NEW_TAB, cx), window, cx)),
                "tabs.add",
                Name::of(TOOLTIP_NEW_TAB),
                &self.add_focus,
                strip_ring,
                window,
                |this, _, cx| this.new_tab(cx),
                cx,
            )
        });
        // With its numbers and without: which of them has room only the layout says.
        let files_button = self.files.button.map(|button| {
            [false, true].map(|numbers| self.files_button(&button, numbers, &self.files_focus, zoom, window, cx))
        });
        let nav = self.nav(height, window, cx);
        let zoom_label = zoom_text.map(|text| self.zoom_label(&text, height, title_size, window, cx));
        let drag = ui_id(self.caption.region(div().size_full(), chrome), "tabs.drag").into_any_element();
        let caption: Vec<AnyElement> = if chrome.caption_buttons() {
            [
                (Hit::Min, Icon::Minimize),
                (Hit::Max, Icon::Maximize),
                (Hit::Close, Icon::WindowClose),
            ]
            .into_iter()
            .zip(CAPTION_NAMES)
            .zip(self.caption_focus.clone())
            .map(|(((hit, glyph), name), handle)| {
                let weak = cx.entity().downgrade();
                let key = titlebar::caption_key(hit);
                let id = SharedString::from(format!("tabs.ctl:{key}"));
                let focused = handle.is_focused(window);
                let button = titlebar::caption_button(hit, glyph, chrome, height, move |_, cx| {
                    let _ = weak.update(cx, |_, cx| cx.emit(TabsEvent::CloseWindow));
                })
                .role(Role::Button)
                .aria_label(name)
                .track_focus(&handle)
                .relative()
                .when(focused && window.last_input_was_keyboard(), |d| {
                    d.child(strip_ring(window))
                })
                // The keyboard presses the button as the pointer does (Windows hit-tests the pointer, so the
                // element has no click of its own there).
                .on_key_down(cx.listener(move |_, event: &KeyDownEvent, window, cx| {
                    if !activates(&event.keystroke.key, !event.keystroke.modifiers.modified()) {
                        return;
                    }
                    cx.stop_propagation();
                    match hit {
                        Hit::Min => window.minimize_window(),
                        Hit::Max => window.zoom_window(),
                        _ => cx.emit(TabsEvent::CloseWindow),
                    }
                }));
                ui_focus_id(keep_focus(button), id, focused).into_any_element()
            })
            .collect()
        } else {
            Vec::new()
        };
        let wheel = cx.listener(|this, event: &ScrollEvent, _, cx| {
            let d = event.delta.pixel_delta(px(HEIGHT));
            let delta = if d.x != px(0.0) { d.x } else { d.y };
            this.frame.borrow_mut().scroll.scroll_by(-f32::from(delta));
            cx.notify();
        });

        let (frame, weak) = (self.frame.clone(), cx.entity().downgrade());
        let hairline = theme::hairline(window);
        let strip = container_query(move |size, window, cx| {
            let mut frame = frame.borrow_mut();
            let layout = input.layout(f32::from(size.width), &mut frame.scroll);
            let more = layout.more.iter().flatten().filter_map(|more| {
                let number = weak.update(cx, |this, cx| this.more(more, height, title_size, window, cx));
                Some((more.span, number.ok()??))
            });
            let more: Vec<(Span, AnyElement)> = more.collect();
            let place = |span: Span, el: AnyElement| {
                div()
                    .absolute()
                    .top_0()
                    .left(px(span.x))
                    .w(px(span.w))
                    .h(px(height))
                    .child(el)
            };
            let drawn = |tabs: Vec<(Span, AnyElement)>| {
                let tabs = tabs.into_iter();
                tabs.map(|(span, tab)| place(layout.squeeze.drawn(span), tab))
                    .collect::<Vec<_>>()
            };
            let (pinned, tabs) = (drawn(pinned), drawn(tabs));
            let (still, scrolled) = match layout.pinned {
                Some(span) => (Some((span, pinned)), tabs),
                None => (None, pinned.into_iter().chain(tabs).collect()),
            };
            let still = still.map(|(span, pinned)| {
                ui_id(
                    place(span, div().size_full().relative().children(pinned).into_any_element()),
                    "tabs.pinned",
                )
            });
            let viewport = ui_id(
                div()
                    .absolute()
                    .top_0()
                    .left(px(layout.viewport.x))
                    .w(px(layout.viewport.w))
                    .h(px(height))
                    .overflow_hidden()
                    .on_scroll(wheel)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(-layout.offset))
                            .w(px(layout.content))
                            .h(px(height))
                            .children(scrolled),
                    ),
                "tabs.viewport",
            );
            let root = div()
                .relative()
                .size_full()
                .child(place(layout.drag, drag))
                .child(place(Span { x: 0.0, w: NAV_WIDTH }, nav))
                .children(add.map(|add| place(layout.add, add)))
                .children(
                    layout
                        .button
                        .zip(files_button)
                        .map(|((span, numbers), [icon, full])| place(span, if numbers { full } else { icon })),
                )
                .children(layout.zoom.zip(zoom_label).map(|(span, el)| place(span, el)))
                // Between the button of the files and what minimizes and closes the window (AC-FILES-01), under the ring
                // of the one that has the focus.
                .children(layout.button.and(layout.caption).map(|[first, ..]| {
                    div()
                        .absolute()
                        .left(px(first.x))
                        .w(hairline)
                        .h(px(height))
                        .bg(theme::LINE)
                }))
                .children(
                    layout
                        .caption
                        .into_iter()
                        .flatten()
                        .zip(caption)
                        .map(|(span, el)| place(span, el)),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .bottom_0()
                        .w_full()
                        .h(hairline)
                        .bg(theme::LINE),
                )
                // The label (left of the tabs, clear of the hairline) before the tabs: Tab reaches its button
                // first.
                .children(layout.label.zip(label).map(|(span, el)| place(span, el)))
                .children(still)
                .child(viewport)
                .children(more.into_iter().map(|(span, el)| place(span, el)));
            frame.layout = Some(layout);
            root
        });

        ui_id(
            div()
                .id("tabs")
                .relative()
                .w_full()
                .h(px(height))
                .flex_none()
                .bg(theme::BG)
                .on_drag_move::<DraggedTab>(cx.listener(|this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    let layout = this.frame.borrow().layout.clone();
                    let Some(layout) = layout else {
                        return;
                    };
                    let x = f32::from(event.event.position.x - event.bounds.origin.x);
                    if this.model.drag_to(layout.content_x(x)) {
                        cx.notify();
                    }
                }))
                .on_drop(cx.listener(|this, _: &DraggedTab, _, cx| this.finish_drag(true, cx)))
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.finish_drag(false, cx)),
                )
                .child(strip),
            "tabs",
        )
    }
}
