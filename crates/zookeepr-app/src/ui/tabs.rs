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

use std::{cell::RefCell, rc::Rc};

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DragMoveEvent, EventEmitter, HighlightStyle,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, ScrollEvent, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, TextRun, Window, container_query, div,
    prelude::FluentBuilder as _, px,
};

use crate::{
    ui::{
        fonts::ui_font,
        root::UiZoom,
        status::{self, Spinner},
        test_ids::ui_id,
        theme::{self, Color},
        titlebar::{self, CaptionDrag},
    },
    vm::{
        metrics::ZoomStep,
        rail::{Tone, Tooltip},
        status as status_vm,
        tabs::{
            ADD_BUTTON, ADD_GLYPH, CLOSE_GLYPH, COLLAPSED_LABEL_GAP, COLLAPSED_LABEL_PADDING_LEFT,
            COLLAPSED_LABEL_PADDING_RIGHT, COLLAPSED_TOGGLE_WIDTH, HAIRLINE, HARNESS_ICON, HEIGHT, Hit, ICON_SMALL,
            MAXIMIZE_GLYPH, MINIMIZE_GLYPH, Move, PANEL_TOGGLE_GLYPH, RenamePrompt, Scroll, Span, StripInput,
            StripLayout, TAB_GAP, TAB_PADDING_X, TITLE_SIZE, TOOLTIP_CLOSE_TAB, TOOLTIP_NEW_TAB, TOOLTIP_SHOW_PANEL,
            TabRequests, TabStatus, TabStrip, WINDOW_CLOSE_GLYPH, label_width,
        },
    },
};

pub use crate::vm::tabs::TabsEvent;

/// Tooltip text (`type.roles.secondary` size) and padding (spacing scale 4/8), as the rail's.
const TOOLTIP_SIZE: f32 = 12.0;
/// The least right padding of a hovered tab showing its close (`metrics.spacing` first step).
const HOVER_PADDING_MIN: f32 = 4.0;
/// Flex weight that makes the right padding shrink before the title.
const PADDING_SHRINK: f32 = 1000.0;

fn tone_color(tone: Tone) -> Color {
    match tone {
        Tone::FgStrong => theme::FG_STRONG,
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

/// A glyph centred in a `size` box.
fn glyph(c: char, size: f32, color: Color) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .font(ui_font(400))
        .text_size(px(size))
        .line_height(px(size))
        .text_color(color)
        .child(c.to_string())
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
}

impl EventEmitter<TabsEvent> for Tabs {}

impl Tabs {
    pub fn new(input: StripInput, requests: Box<dyn TabRequests>, cx: &mut Context<Self>) -> Tabs {
        // The working arc turns with the spinner (M3.U10).
        cx.observe_global::<Spinner>(|this, cx| {
            if this.model.tabs().iter().any(|t| t.status == Some(TabStatus::Working)) {
                cx.notify();
            }
        })
        .detach();
        Tabs {
            model: TabStrip::new(input),
            requests,
            frame: Rc::default(),
            caption: CaptionDrag::default(),
        }
    }

    pub fn model(&self) -> &TabStrip {
        &self.model
    }

    /// A new daemon snapshot of the current worktree's tabs, or a chrome change.
    pub fn set_input(&mut self, input: StripInput, cx: &mut Context<Self>) {
        self.model.set_input(input);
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

    fn tab(&self, index: usize, span: Span, zoom: ZoomStep, cx: &mut Context<Self>) -> AnyElement {
        let tab = &self.model.tabs()[index];
        let ink = tone_color(tab.tone());
        let id = tab.id.clone();
        let element_id = tab.element_id();
        let shows_close = self.model.shows_close(tab);
        let close = shows_close.then(|| {
            let close_id = id.clone();
            ui_id(
                glyph(CLOSE_GLYPH, ICON_SMALL, theme::MUTED)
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
                status::glyph(status, cx)
                    .id(SharedString::from(format!("tabs.tab.glyph:{id}")))
                    .ml(px(TAB_GAP))
                    .tooltip(move |_, cx| note_tooltip(tip.clone(), cx)),
                format!("tabs.tab.glyph:{id}"),
            )
        });
        let (click_id, aux_id, hover_id, drag_id) = (id.clone(), id.clone(), id.clone(), id.clone());
        let weak = cx.entity().downgrade();
        let el = div()
            .id(SharedString::from(element_id.clone()))
            .absolute()
            .top_0()
            .left(px(span.x))
            .w(px(span.w))
            .h(px(zoom.scaled(HEIGHT)))
            .flex()
            .flex_row()
            .items_center()
            .pl(px(TAB_PADDING_X))
            .border_r_1()
            .border_color(theme::LINE)
            .when(tab.active, |d| {
                // The active tab is boxed: `bg` over the strip's bottom hairline and a left hairline over the
                // previous tab's right one (the mockup's `margin-left: -1px`).
                d.bg(theme::BG).child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(-HAIRLINE))
                        .w(px(HAIRLINE))
                        .h_full()
                        .bg(theme::LINE),
                )
            })
            .child(ui_id(
                glyph(tab.harness.glyph(), HARNESS_ICON, ink),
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
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                if event.standard_click() {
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
        ui_id(el, element_id).into_any_element()
    }

    /// `tabs.worktree`: the show-panel tool (`tabs.show_panel`) and the worktree name, while the panel is collapsed
    /// (AC-TABS-17); it ends above the strip's bottom hairline, as the disconnected root draws it.
    fn label(&self, text: &str, zoom: ZoomStep, cx: &mut Context<Self>) -> AnyElement {
        let toggle = glyph(PANEL_TOGGLE_GLYPH, HARNESS_ICON, theme::MUTED);
        ui_id(
            div()
                .w_full()
                .h(px(zoom.scaled(HEIGHT) - HAIRLINE))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(COLLAPSED_LABEL_GAP))
                .pl(px(COLLAPSED_LABEL_PADDING_LEFT))
                .pr(px(COLLAPSED_LABEL_PADDING_RIGHT))
                .border_r_1()
                .border_color(theme::LINE)
                .child(ui_id(
                    div()
                        .id("tabs.show_panel")
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .w(px(COLLAPSED_TOGGLE_WIDTH))
                        .h_full()
                        .child(toggle)
                        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(TabsEvent::ShowPanel)))
                        .tooltip(|_, cx| tooltip(TOOLTIP_SHOW_PANEL, cx)),
                    "tabs.show_panel",
                ))
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .font(ui_font(400))
                        .text_size(px(zoom.scaled(TITLE_SIZE)))
                        .text_color(theme::MUTED)
                        .child(text.to_string()),
                ),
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
            .map(|text| label_width(text_width(window, text, title_size)));
        let input = self.model.layout_input(label_w);
        let chrome = self.model.chrome();

        let tabs: Vec<AnyElement> = self
            .model
            .spans()
            .into_iter()
            .map(|(i, span)| self.tab(i, span, zoom, cx))
            .collect();
        let label = self
            .model
            .label()
            .map(str::to_string)
            .map(|text| self.label(&text, zoom, cx));
        let add = self.model.add().then(|| {
            ui_id(
                glyph(ADD_GLYPH, ICON_SMALL, theme::MUTED)
                    .id("tabs.add")
                    .size(px(ADD_BUTTON))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.new_tab(cx)))
                    .tooltip(|_, cx| tooltip(TOOLTIP_NEW_TAB, cx)),
                "tabs.add",
            )
            .into_any_element()
        });
        let drag = ui_id(self.caption.region(div().size_full(), chrome), "tabs.drag").into_any_element();
        let caption: Vec<AnyElement> = if chrome.caption_buttons() {
            let tooltips = TabStrip::caption_tooltips();
            [
                (Hit::Min, MINIMIZE_GLYPH),
                (Hit::Max, MAXIMIZE_GLYPH),
                (Hit::Close, WINDOW_CLOSE_GLYPH),
            ]
            .into_iter()
            .zip(tooltips)
            .map(|((hit, glyph), tip)| {
                let weak = cx.entity().downgrade();
                let key = titlebar::caption_key(hit);
                let button = titlebar::caption_button(hit, glyph, chrome, height, move |_, cx| {
                    let _ = weak.update(cx, |_, cx| cx.emit(TabsEvent::CloseWindow));
                })
                .tooltip(move |_, cx| cx.new(|_| StripTooltip(tip.clone())).into());
                ui_id(button, format!("tabs.ctl:{key}")).into_any_element()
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
                        .h(px(HAIRLINE))
                        .bg(theme::LINE),
                )
                .child(viewport)
                .children(layout.label.zip(label).map(|(span, el)| place(span, el)));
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                .bg(theme::BG)
                .border_1()
                .border_color(theme::LINE_STRONG)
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
                ),
            "tooltip",
        )
    }
}
