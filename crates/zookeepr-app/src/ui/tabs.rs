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
    AnyElement, App, AppContext as _, ClickEvent, Context, DragMoveEvent, EventEmitter, FocusHandle, HighlightStyle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Render, Role, ScrollEvent,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, TextRun, Window, container_query, div,
    prelude::FluentBuilder as _, px,
};

use crate::ui::theme::Hairlines as _;
use crate::{
    icons::Icon,
    ui::{
        fonts::ui_font,
        icons::{icon, icon_hovered},
        root::UiZoom,
        status,
        test_ids::{ui_focus_id, ui_id},
        theme::{self, Color},
        titlebar::{self, CaptionDrag},
    },
    vm::{
        a11y::{Name, Rove, activates, rove_to, roving_stop},
        metrics::ZoomStep,
        rail::{Tone, Tooltip},
        status as status_vm,
        tabs::{
            ADD_BUTTON, COLLAPSED_LABEL_GAP, COLLAPSED_LABEL_PADDING_LEFT, COLLAPSED_LABEL_PADDING_RIGHT,
            COLLAPSED_TOGGLE_WIDTH, HAIRLINE, HARNESS_ICON, HEIGHT, Hit, ICON_SMALL, Move, RenamePrompt, Scroll, Span,
            StripInput, StripLayout, TAB_GAP, TAB_PADDING_X, TITLE_SIZE, TOOLTIP_CLOSE_TAB, TOOLTIP_NEW_TAB,
            TOOLTIP_SHOW_PANEL, TabRequests, TabStrip, label_width,
        },
        zoom_indicator,
    },
};

pub use crate::vm::tabs::TabsEvent;

mod zoom_label;

/// Tooltip text (`type.roles.secondary` size) and padding (spacing scale 4/8), as the rail's.
const TOOLTIP_SIZE: f32 = 12.0;
/// The least right padding of a hovered tab showing its close (`metrics.spacing` first step).
const HOVER_PADDING_MIN: f32 = 4.0;
/// Flex weight that makes the right padding shrink before the title.
const PADDING_SHRINK: f32 = 1000.0;
/// The tab index of `+` and the caption buttons. The strip paints them before the tabs (AC-TABS-03); this index
/// puts them after every other chrome stop, so Tab goes tabs → `+` → min → max → close (FIXTURES §7.2.1).
const AFTER_TABS: isize = 1;

/// A press on a strip stop leaves keyboard focus where it was (GPUI would focus a pressed `track_focus` element):
/// a click on a tab, `+` or a caption button never takes the terminal's keys, and an overlay it opens returns focus
/// to the terminal when cancelled (AC-TERM-08).
pub(crate) fn keep_focus<E: gpui::InteractiveElement>(el: E) -> E {
    el.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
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
fn text_width(window: &Window, text: &str, size: f32) -> f32 {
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
}

impl EventEmitter<TabsEvent> for Tabs {}

impl Tabs {
    pub fn new(input: StripInput, requests: Box<dyn TabRequests>, cx: &mut Context<Self>) -> Tabs {
        let after = |cx: &mut Context<Self>| cx.focus_handle().tab_index(AFTER_TABS).tab_stop(true);
        Tabs {
            model: TabStrip::new(input),
            requests,
            frame: Rc::default(),
            caption: CaptionDrag::default(),
            focus: HashMap::new(),
            add_focus: after(cx),
            show_panel_focus: cx.focus_handle().tab_stop(true),
            caption_focus: [after(cx), after(cx), after(cx)],
            zoom: ZoomStep::DEFAULT,
            zoom_focus: after(cx),
        }
    }

    /// The terminal zoom level changed (or is first known): the label follows it.
    pub fn set_zoom(&mut self, zoom: ZoomStep, cx: &mut Context<Self>) {
        if self.zoom != zoom {
            self.zoom = zoom;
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

    /// A key on the focused tab `id`: arrows move the focus along the strip, `Enter`/`Space` activates it.
    fn tab_key(&mut self, id: &str, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let plain = !event.keystroke.modifiers.modified();
        let key = event.keystroke.key.as_str();
        if activates(key, plain) {
            cx.stop_propagation();
            cx.emit(TabsEvent::Activate(id.to_string()));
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
        self.model.set_input(input);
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

    /// `tab.move_left` / `tab.move_right`; true when a `terminal.update {id, order}` went out (then
    /// [`TabsEvent::Moved`] follows).
    pub fn move_active(&mut self, direction: Move, cx: &mut Context<Self>) -> bool {
        let sent = self.model.move_active(direction, &mut *self.requests);
        if sent {
            cx.emit(TabsEvent::Moved);
            cx.notify();
        }
        sent
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        if self.model.dragging() {
            if self.model.end_drag(&mut *self.requests) {
                cx.emit(TabsEvent::Moved);
            }
            cx.notify();
        }
    }

    fn tab(
        &self,
        index: usize,
        span: Span,
        zoom: ZoomStep,
        stop: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = &self.model.tabs()[index];
        let ink = tone_color(self.model.tone(tab));
        let id = tab.id.clone();
        let element_id = tab.element_id();
        let handle = self
            .focus
            .get(&id)
            .cloned()
            .unwrap_or_else(|| cx.focus_handle())
            .tab_stop(stop);
        let focused = handle.is_focused(window);
        let ring = focused && window.last_input_was_keyboard();
        let key_id = id.clone();
        let shows_close = self.model.shows_close(tab);
        let close = shows_close.then(|| {
            let close_id = id.clone();
            ui_id(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(ICON_SMALL))
                    .group(CLOSE_GROUP)
                    .child(icon_hovered(
                        Icon::Close,
                        ICON_SMALL,
                        theme::MUTED,
                        CLOSE_GROUP,
                        theme::FG_STRONG,
                    ))
                    .id(SharedString::from(format!("tabs.tab.close:{id}")))
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(TabsEvent::Close(close_id.clone()));
                    }))
                    .tooltip(|_, cx| tooltip(TOOLTIP_CLOSE_TAB, cx)),
                format!("tabs.tab.close:{id}"),
            )
        });
        let status = tab.status.map(|status| {
            let tip = status_vm::tooltip(status, tab.msg.as_deref());
            ui_id(
                status::glyph(status, SharedString::from(format!("tabs.tab.glyph:{id}")), cx)
                    .ml(px(TAB_GAP))
                    .tooltip(move |_, cx| note_tooltip(tip.clone(), cx)),
                format!("tabs.tab.glyph:{id}"),
            )
        });
        let (click_id, aux_id, hover_id, drag_id) = (id.clone(), id.clone(), id.clone(), id.clone());
        let weak = cx.entity().downgrade();
        let el = div()
            .id(SharedString::from(element_id.clone()))
            .role(Role::Tab)
            .aria_label(tab.title.clone())
            .aria_selected(tab.active)
            .track_focus(&handle)
            .absolute()
            .top_0()
            .left(px(span.x))
            .w(px(span.w))
            .h(px(zoom.scaled(HEIGHT)))
            .flex()
            .flex_row()
            .items_center()
            .pl(px(TAB_PADDING_X))
            .when(tab.active, |d| {
                // The active tab is boxed: `bg` over the strip's bottom hairline and a left hairline over the
                // previous tab's right one (the mockup's `margin-left: -1px`).
                d.bg(theme::BG).child(
                    div()
                        .absolute()
                        .top_0()
                        .left(-theme::hairline(window))
                        .w(theme::hairline(window))
                        .h_full()
                        .bg(theme::LINE),
                )
            })
            .child(ui_id(
                glyph(tab.harness.icon(), HARNESS_ICON, ink),
                format!("tabs.tab.icon:{id}"),
            ))
            .child(ui_id(
                div()
                    .ml(px(TAB_GAP))
                    .flex_shrink(1.0)
                    .min_w_0()
                    .truncate()
                    .font(ui_font(400))
                    .text_size(px(zoom.scaled(TITLE_SIZE)))
                    .text_color(ink)
                    .child(tab.title.clone()),
                format!("tabs.tab.title:{id}"),
            ))
            .children(status)
            .child(div().flex_1().when(shows_close, |d| d.min_w(px(TAB_GAP))))
            .children(close)
            // The right padding. A hovered tab shows its close inside the width it has: the padding gives way
            // first, down to the smallest spacing step, and only then the title (ellipsis).
            .child(
                div()
                    .flex_shrink(PADDING_SHRINK)
                    .w(px(TAB_PADDING_X))
                    .min_w(px(HOVER_PADDING_MIN))
                    .h_full(),
            )
            // The ring's right side is the tab's own right hairline turned `muted`, so the focused tab shows one loop
            // and no hairline beside it (AC-A11Y-05).
            .when(ring, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(px(span.w) - theme::hairline(window))
                        .h_full()
                        .border_t(theme::hairline(window))
                        .border_l(theme::hairline(window))
                        .border_b(theme::hairline(window))
                        .border_color(theme::MUTED),
                )
            })
            .hairlines(
                theme::Sides::RIGHT,
                if ring { theme::MUTED } else { theme::LINE },
                window,
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                this.tab_key(&key_id, event, window, cx);
            }))
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                // Enter and Space activate on key down (`tab_key`); GPUI's key-up click for them is ignored.
                if event.standard_click() && !event.is_keyboard() {
                    cx.emit(TabsEvent::Activate(click_id.clone()));
                }
            }))
            .on_aux_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                if event.is_middle_click() {
                    cx.emit(TabsEvent::Close(aux_id.clone()));
                }
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if this.model.hover(&hover_id, *hovered) {
                    cx.notify();
                }
            }))
            .on_drag(DraggedTab, move |_, offset, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.model.begin_drag(&drag_id, f32::from(offset.x));
                    cx.notify();
                });
                cx.new(|_| DragGhost)
            });
        ui_focus_id(keep_focus(el), element_id, focused).into_any_element()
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

    /// `tabs.worktree`: the show-panel tool (`tabs.show_panel`) and the worktree name, while the panel is collapsed
    /// (AC-TABS-17); it ends above the strip's bottom hairline, as the disconnected root draws it. Without room for
    /// the panel there is no tool (AC-TABS-27), and in a narrow strip the name is cut at its span.
    fn label(&self, text: &str, zoom: ZoomStep, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let toggle = glyph(Icon::PanelToggle, HARNESS_ICON, theme::MUTED);
        let show_panel = self.model.panel_toggle().then(|| {
            Self::button(
                div()
                    .id("tabs.show_panel")
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(COLLAPSED_TOGGLE_WIDTH))
                    .h_full()
                    .hover(|s| s.bg(theme::FILL_HOVER))
                    .child(toggle)
                    .tooltip(|_, cx| tooltip(TOOLTIP_SHOW_PANEL, cx)),
                "tabs.show_panel",
                Name::of(TOOLTIP_SHOW_PANEL),
                &self.show_panel_focus,
                // The label already ends above the hairline.
                theme::focus_ring,
                window,
                |_, _, cx| cx.emit(TabsEvent::ShowPanel),
                cx,
            )
        });
        ui_id(
            div()
                .relative()
                .w_full()
                .h(px(zoom.scaled(HEIGHT) - HAIRLINE))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(COLLAPSED_LABEL_GAP))
                .pl(px(COLLAPSED_LABEL_PADDING_LEFT))
                .pr(px(COLLAPSED_LABEL_PADDING_RIGHT))
                .overflow_hidden()
                .children(show_panel)
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .font(ui_font(400))
                        .text_size(px(zoom.scaled(TITLE_SIZE)))
                        .text_color(theme::MUTED)
                        .child(text.to_string()),
                )
                .hairlines(theme::Sides::RIGHT, theme::LINE, window),
            "tabs.worktree",
        )
        .into_any_element()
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
        let chrome = self.model.chrome();
        let ids = self.drawn_ids();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let stop =
            roving_stop(&refs, focused.as_deref(), self.model.active().map(|t| t.id.as_str())).map(str::to_owned);

        let tabs: Vec<AnyElement> = self
            .model
            .spans()
            .into_iter()
            .map(|(i, span)| {
                let is_stop = stop.as_deref() == Some(self.model.tabs()[i].id.as_str());
                self.tab(i, span, zoom, is_stop, window, cx)
            })
            .collect();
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
                    .tooltip(|_, cx| tooltip(TOOLTIP_NEW_TAB, cx)),
                "tabs.add",
                Name::of(TOOLTIP_NEW_TAB),
                &self.add_focus,
                strip_ring,
                window,
                |this, _, cx| this.new_tab(cx),
                cx,
            )
        });
        let zoom_label = zoom_text.map(|text| self.zoom_label(&text, height, title_size, window, cx));
        let drag = ui_id(self.caption.region(div().size_full(), chrome), "tabs.drag").into_any_element();
        let caption: Vec<AnyElement> = if chrome.caption_buttons() {
            let tooltips = TabStrip::caption_tooltips();
            [
                (Hit::Min, Icon::Minimize),
                (Hit::Max, Icon::Maximize),
                (Hit::Close, Icon::WindowClose),
            ]
            .into_iter()
            .zip(tooltips)
            .zip(self.caption_focus.clone())
            .map(|(((hit, glyph), tip), handle)| {
                let weak = cx.entity().downgrade();
                let key = titlebar::caption_key(hit);
                let id = SharedString::from(format!("tabs.ctl:{key}"));
                let focused = handle.is_focused(window);
                let name = tip.title.clone();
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
                }))
                .tooltip(move |_, cx| cx.new(|_| StripTooltip(tip.clone())).into());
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

        let frame = self.frame.clone();
        let content = input.content;
        let hairline = theme::hairline(window);
        let strip = container_query(move |size, _, _| {
            let mut frame = frame.borrow_mut();
            let layout = input.layout(f32::from(size.width), &mut frame.scroll);
            let place = |span: Span, el: AnyElement| {
                div()
                    .absolute()
                    .top_0()
                    .left(px(span.x))
                    .w(px(span.w))
                    .h(px(height))
                    .child(el)
            };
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
                            .w(px(content))
                            .h(px(height))
                            .children(tabs),
                    ),
                "tabs.viewport",
            );
            let root = div()
                .relative()
                .size_full()
                .child(place(layout.drag, drag))
                .children(add.map(|add| place(layout.add, add)))
                .children(layout.zoom.zip(zoom_label).map(|(span, el)| place(span, el)))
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
                .child(viewport);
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
                .on_drop(cx.listener(|this, _: &DraggedTab, _, cx| this.finish_drag(cx)))
                .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.finish_drag(cx)))
                .child(strip),
            "tabs",
        )
    }
}

pub(crate) fn tooltip(text: &str, cx: &mut App) -> gpui::AnyView {
    let tip = Tooltip {
        title: text.to_string(),
        note: None,
    };
    note_tooltip(tip, cx)
}

/// A tooltip with an optional `muted` second line (a status glyph's message, AC-STAT-16).
pub(crate) fn note_tooltip(tip: Tooltip, cx: &mut App) -> gpui::AnyView {
    cx.new(|_| StripTooltip(tip)).into()
}

/// The hover surface (R12 edge, R15 chord), as the rail's: `#000`, a 1 px `line_strong` edge, 12 px text with the
/// chord and the optional note line in `muted`.
struct StripTooltip(Tooltip);

impl Render for StripTooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = StyledText::new(self.0.title.clone()).with_highlights(self.0.chord().map(|range| {
            (
                range,
                HighlightStyle {
                    color: Some(theme::MUTED.into()),
                    ..HighlightStyle::default()
                },
            )
        }));
        ui_id(
            div()
                .flex()
                .flex_col()
                .px(px(8.0))
                .py(px(4.0))
                .relative()
                .bg(theme::BG)
                .rounded(px(theme::RADIUS_MAX))
                .font(ui_font(400))
                .text_size(UiZoom::px(cx, TOOLTIP_SIZE))
                .text_color(theme::FG)
                .child(title)
                .children(
                    self.0
                        .note
                        .clone()
                        .map(|note| div().text_color(theme::MUTED).child(note)),
                )
                .hairline_frame(theme::LINE_STRONG, window),
            "tooltip",
        )
    }
}
