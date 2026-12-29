//! The Attention strip and the Agents list (M3.U1, M3.U2, M3.U13; D26, D30; R9, R12; `layout-c3.html` c3:64-91,
//! c3:318-338).
//!
//! [`PanelAgents`] holds every environment's sessions (`vm::agents`), the sections' layout of the last frame
//! (`vm::sections`) and the running splitter drag; the root view fills it, lays it out each frame and persists the
//! caps. [`AttentionView`] paints the strip above the Projects header (absent without items, AC-PANEL-18);
//! [`AgentsView`] paints the list at the bottom of the panel under a `line` hairline. Rows jump to their tab; the
//! splitters are pointer bands, not focus stops (AC-PANEL-43). Paints only: every decision is in `vm/`.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Render, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::ui::projects::dim_branch;
use crate::ui::scrollbar::scrollbar;
use crate::ui::theme::Hairlines as _;
use crate::{
    icons::Icon,
    ui::{
        actions::is_menu_key,
        fonts::{tabular_font, ui_font},
        icons,
        root::UiZoom,
        status,
        tabs::tooltip,
        test_ids::{ui_focus_id, ui_id},
        theme,
    },
    vm::{
        a11y::{Rove, rove_to, roving_stop},
        agents::{
            AgentRow, Cursor, PINNED, Session, agent_rows, agents, attention, cursor_rows, cursor_step, drawn_alike,
            first_idle, folded_count, idle_label, more_label,
        },
        metrics::ZoomStep,
        sections::{self, Caps, Content, Drag, Layout, Metrics, Press, RESIZE_HIT, SECTION_GAP, Split},
    },
};

/// `metrics.row_height` and `metrics.panel.section_header_height`.
const ROW_HEIGHT: f32 = 24.0;
const HEADER_HEIGHT: f32 = 24.0;
/// `metrics.panel_side_padding`, `metrics.panel.section_header_gap`.
const SIDE_PADDING: f32 = 12.0;
const HEADER_GAP: f32 = 4.0;
/// `type.roles.section_header`, `type.roles.row`, `type.roles.time` / `type.roles.secondary` sizes.
const HEADER_SIZE: f32 = 12.0;
const HEADER_WEIGHT: u16 = 500;
const ROW_TEXT_SIZE: f32 = 13.0;
const SMALL_TEXT_SIZE: f32 = 12.0;
/// `metrics.attention`: padding, lead column, column gap, who gap, message padding.
const ATT_PADDING_Y: f32 = 4.0;
const ATT_LEAD: f32 = 16.0;
const ATT_COLUMN_GAP: f32 = 4.0;
const ATT_WHO_GAP: f32 = 8.0;
const ATT_MSG_PADDING_TOP: f32 = 4.0;
/// One text line of an Attention item (13 px label, 12 px message).
const ATT_LINE: f32 = 16.0;
/// `metrics.tree.lead_margin`, `metrics.tree.harness_icon_margin`, `metrics.tree.time_padding`, `metrics.icon_box`.
const LEAD_MARGIN: f32 = 4.0;
const HARNESS_MARGIN: f32 = 8.0;
const TIME_PADDING: f32 = 8.0;
const ICON_BOX: f32 = 14.0;
/// `metrics.icon_small`.
const PIN_SIZE: f32 = 12.0;
/// `metrics.panel.agents_padding_top`, `agents_padding_bottom` (`vm::sections` lays out with the same values).
const AGENTS_PADDING_TOP: f32 = 4.0;
const AGENTS_PADDING_BOTTOM: f32 = 8.0;
/// `copy.section_attention`, `copy.section_agents`.
pub const ATTENTION_TITLE: &str = "Attention";
pub const AGENTS_TITLE: &str = "Agents";

/// What the panel lists ask of the root view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelEvent {
    /// A row was clicked or activated: show its tab (`session:` key of `vm::session`).
    Open { env: String, tab: String },
    /// Right-click on a row, or the menu key: what can be done with its tab.
    Menu { env: String, tab: String },
    /// The Attention `+N` entry: the palette over the items the strip does not show (AC-PANEL-21).
    MoreAttention,
    /// Escape in the focused Agents list.
    Leave,
    /// A splitter was double-clicked: that section's cap goes back to its default (AC-PANEL-43).
    Reset(Split),
}

/// The sessions, the sections' last layout and the splitter drag.
#[derive(Default)]
pub struct PanelAgents {
    sessions: Vec<Session>,
    selected_env: String,
    /// Wall time the ages are drawn at (the root ticks it every 60 s while focused).
    now_ms: u64,
    metrics: Option<Metrics>,
    content: Option<Content>,
    layout: Layout,
    drag: Drag,
}

impl EventEmitter<PanelEvent> for PanelAgents {}

impl PanelAgents {
    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }

    /// New lists: `sessions` in the stable order, drawn for the selected environment `selected_env`, their ages at
    /// `now_ms`. What draws nothing new redraws nothing.
    pub fn set(&mut self, sessions: Vec<Session>, selected_env: &str, now_ms: u64, cx: &mut Context<Self>) {
        if self.selected_env != selected_env || !drawn_alike((&self.sessions, self.now_ms), (&sessions, now_ms)) {
            cx.notify();
        }
        self.sessions = sessions;
        selected_env.clone_into(&mut self.selected_env);
        self.now_ms = now_ms;
    }

    /// The minute tick: ages move on. A tick that changes no drawn age redraws nothing (AC-BUD-02: a frame costs
    /// every rasterizer thread a wakeup on llvmpipe).
    pub fn tick(&mut self, now_ms: u64, cx: &mut Context<Self>) {
        if !drawn_alike((&self.sessions, self.now_ms), (&self.sessions, now_ms)) {
            cx.notify();
        }
        self.now_ms = now_ms;
    }

    /// Lays the sections out for a panel body `height` px tall below the filter, in a panel `panel` px tall, with
    /// the stored `caps` (a running drag's cap replaces its section's). Called by the root each frame, before the
    /// lists paint.
    pub fn compute(&mut self, zoom: ZoomStep, height: f32, panel: f32, caps: Caps) -> Layout {
        let m = Metrics {
            header: zoom.scaled(HEADER_HEIGHT),
            row: zoom.scaled(ROW_HEIGHT),
        };
        let listed = agents(&self.sessions);
        let content = Content {
            height,
            panel,
            attention: attention(&self.sessions)
                .iter()
                .map(|s| attention_item_height(zoom, s.msg.is_some()))
                .collect(),
            agents: listed.len(),
            agents_folded: folded_count(&listed),
        };
        self.layout = sections::layout(m, &content, self.drag.caps(caps));
        self.metrics = Some(m);
        self.content = Some(content);
        self.layout
    }

    /// A left press on `split`'s band at window y `y`.
    fn press(&mut self, split: Split, click_count: usize, y: f32, cx: &mut Context<Self>) {
        let (Some(m), Some(content)) = (self.metrics, self.content.as_ref()) else {
            return;
        };
        if self.drag.press(split, click_count, y, m, content, &self.layout) == Press::Reset {
            cx.emit(PanelEvent::Reset(split));
        }
        cx.notify();
    }

    pub fn dragging(&self) -> bool {
        self.drag.active()
    }

    /// The pointer moved during a drag.
    pub fn drag_to(&mut self, y: f32, cx: &mut Context<Self>) {
        if self.drag.moved(y) {
            cx.notify();
        }
    }

    /// The drag ended: the section and the cap to store.
    pub fn release(&mut self, cx: &mut Context<Self>) -> Option<(Split, u32)> {
        let done = self.drag.release();
        cx.notify();
        done
    }

    pub fn cancel_drag(&mut self) {
        self.drag.cancel();
    }
}

/// An Attention item's height: padding, the label line and, with a message, its line below.
fn attention_item_height(zoom: ZoomStep, msg: bool) -> f32 {
    let line = zoom.scaled(ATT_LINE);
    let second = if msg { ATT_MSG_PADDING_TOP + line } else { 0.0 };
    2.0 * ATT_PADDING_Y + line + second
}

/// A section header (`Attention 4`, `Agents 14`).
fn header(title: &'static str, count: usize, id: &'static str, zoom: ZoomStep) -> impl IntoElement {
    ui_id(
        div()
            .h(px(zoom.scaled(HEADER_HEIGHT)))
            .flex_none()
            .px(px(SIDE_PADDING))
            .flex()
            .items_center()
            .gap(px(HEADER_GAP))
            .font(ui_font(HEADER_WEIGHT))
            .text_size(px(zoom.scaled(HEADER_SIZE)))
            .text_color(theme::MUTED)
            .child(title)
            .child(count.to_string()),
        id,
    )
}

/// A `colors.muted` icon in a `metrics.icon_box` box.
fn icon(asset: Icon) -> impl IntoElement {
    icons::icon(asset, ICON_BOX, theme::MUTED)
}

/// The status glyph slot of row `row` (`panel.attention.row`, `panel.agents.row`): the glyph, or empty so labels
/// align. The slot is `<row>.lead:<tab>` and the glyph's box `<row>.glyph:<tab>`.
fn glyph_slot(session: &Session, row: &str, cx: &App) -> impl IntoElement {
    let slot = div()
        .flex_none()
        .size(px(theme::STATUS_LEAD_SLOT))
        .flex()
        .items_center()
        .justify_center();
    let glyph = session.status.map(|state| {
        let id = format!("{row}.glyph:{}", session.tab);
        ui_id(status::glyph(state, SharedString::from(id.clone()), cx), id)
    });
    ui_id(slot.children(glyph), format!("{row}.lead:{}", session.tab))
}

/// A splitter band: absolutely placed `top` px from its section's top, row-resize cursor, nothing drawn.
fn band(split: Split, top: f32, model: &Entity<PanelAgents>) -> impl IntoElement {
    let model = model.clone();
    ui_id(
        div()
            .id(split.id())
            .absolute()
            .left_0()
            .right_0()
            .top(px(top))
            .h(px(2.0 * RESIZE_HIT + 1.0))
            .cursor_row_resize()
            .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let y = f32::from(event.position.y);
                model.update(cx, |m, cx| m.press(split, event.click_count, y, cx));
            }),
        split.id(),
    )
}

/// The Attention strip.
pub struct AttentionView {
    model: Entity<PanelAgents>,
    /// One keyboard handle per row, by tab id; the rows are one Tab stop with roving focus (↑/↓, `Home`, `End`).
    focus: HashMap<String, FocusHandle>,
    /// The drawn rows' tab ids, top to bottom (the last frame's).
    drawn: Vec<String>,
    /// The row that had focus last: Tab and Shift+Tab come back to it.
    last: Option<String>,
}

impl AttentionView {
    pub fn new(model: Entity<PanelAgents>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        Self {
            model,
            focus: HashMap::new(),
            drawn: Vec::new(),
            last: None,
        }
    }

    /// The tab of the row that has the keyboard focus.
    pub fn focused_tab(&self, window: &Window) -> Option<&str> {
        self.focus
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(tab, _)| tab.as_str())
    }

    /// An arrow, `Home` or `End` on the focused row `tab` moves the focus along the drawn rows.
    fn rove(&mut self, tab: &str, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let Some(step) = Rove::parse(&stroke.key, false, !stroke.modifiers.modified()) else {
            return;
        };
        cx.stop_propagation();
        let drawn: Vec<&str> = self.drawn.iter().map(String::as_str).collect();
        if let Some(handle) = rove_to(&drawn, tab, step).and_then(|next| self.focus.get(next)) {
            handle.focus(window, cx);
            cx.notify();
        }
    }

    fn row(
        &mut self,
        s: &Session,
        stop: bool,
        zoom: ZoomStep,
        now: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!("panel.attention.row:{}", s.tab);
        let focus = self
            .focus
            .entry(s.tab.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone()
            .tab_stop(stop);
        let focused = focus.is_focused(window);
        let rove_tab = s.tab.clone();
        let open = PanelEvent::Open {
            env: s.env.clone(),
            tab: s.tab.clone(),
        };
        let (click, key) = (open.clone(), open);
        let menu = menu_of(s);
        let (press, menu_model) = (menu.clone(), self.model.clone());
        let tip = s.attention_tooltip();
        let who = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(ATT_WHO_GAP))
            .child(icon(s.harness.icon()))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(theme::FG)
                    .child(s.label.clone()),
            );
        let line = div()
            .h(px(zoom.scaled(ATT_LINE)))
            .flex()
            .items_center()
            .gap(px(ATT_COLUMN_GAP))
            .child(glyph_slot(s, "panel.attention.row", cx))
            .child(who)
            .children(s.age(now).map(|age| {
                ui_id(
                    div()
                        .flex_none()
                        .pl(px(TIME_PADDING))
                        .font(tabular_font(400))
                        .text_size(px(zoom.scaled(SMALL_TEXT_SIZE)))
                        .text_color(theme::MUTED)
                        .child(age),
                    format!("panel.attention.row.time:{}", s.tab),
                )
            }));
        let msg = s.msg.clone().map(|msg| {
            div()
                .h(px(zoom.scaled(ATT_LINE)))
                .mt(px(ATT_MSG_PADDING_TOP))
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(zoom.scaled(SMALL_TEXT_SIZE)))
                .text_color(theme::MUTED)
                .child(msg)
        });
        let model = self.model.clone();
        let keyed = self.model.clone();
        let name = tip.clone();
        let body = div()
            .id(SharedString::from(id.clone()))
            .role(Role::Button)
            .aria_label(name)
            .when_some(s.msg.clone(), |d, msg| d.aria_description(msg))
            .track_focus(&focus)
            .relative()
            .flex_none()
            .py(px(ATT_PADDING_Y))
            .px(px(SIDE_PADDING))
            .flex()
            .flex_col()
            .font(ui_font(400))
            .text_size(px(zoom.scaled(ROW_TEXT_SIZE)))
            .child(line)
            .children(msg.map(|msg| under_lead(ATT_LEAD).child(msg)))
            .hover(|d| d.bg(theme::FILL_HOVER))
            .when(focused && window.last_input_was_keyboard(), |d| {
                d.child(outline(window))
            })
            .tooltip(move |_, cx| tooltip(&tip, cx))
            .on_click(move |_: &ClickEvent, _, cx| model.update(cx, |_, cx| cx.emit(click.clone())))
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                menu_model.update(cx, |_, cx| cx.emit(press.clone()));
            })
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let stroke = &event.keystroke;
                if is_menu_key(stroke) {
                    cx.stop_propagation();
                    keyed.update(cx, |_, cx| cx.emit(menu.clone()));
                    return;
                }
                if stroke.key == "enter" && !stroke.modifiers.modified() {
                    cx.stop_propagation();
                    keyed.update(cx, |_, cx| cx.emit(key.clone()));
                    return;
                }
                this.rove(&rove_tab, event, window, cx);
            }));
        ui_focus_id(body, id, focused).into_any_element()
    }
}

/// A row whose content starts after an empty `lead` px column and its gap (a message under its label).
fn under_lead(lead: f32) -> gpui::Div {
    div()
        .flex()
        .gap(px(ATT_COLUMN_GAP))
        .min_w_0()
        .child(div().flex_none().w(px(lead)))
}

/// The 1 px inset `muted` keyboard outline (R3).
fn outline(window: &Window) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .border(theme::hairline(window))
        .border_color(theme::MUTED)
}

impl Render for AttentionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        let model = self.model.read(cx);
        let layout = model.layout();
        let now = model.now_ms();
        let items: Vec<Session> = attention(model.sessions()).into_iter().cloned().collect();
        if items.is_empty() || layout.attention <= 0.0 {
            self.focus.clear();
            return div().into_any_element();
        }
        self.focus.retain(|tab, _| items.iter().any(|s| &s.tab == tab));
        let shown = &items[..layout.attention_rows.min(items.len())];
        self.drawn = shown.iter().map(|s| s.tab.clone()).collect();
        let focused = self
            .focus
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(tab, _)| tab.clone());
        if focused.is_some() {
            self.last.clone_from(&focused);
        }
        let drawn: Vec<&str> = self.drawn.iter().map(String::as_str).collect();
        let stop = roving_stop(&drawn, focused.as_deref(), self.last.as_deref()).map(str::to_owned);
        let rows: Vec<AnyElement> = shown
            .iter()
            .map(|s| self.row(s, stop.as_deref() == Some(s.tab.as_str()), zoom, now, window, cx))
            .collect();
        let more = (layout.attention_more > 0).then(|| {
            let model = self.model.clone();
            ui_id(
                div()
                    .id("panel.attention.more")
                    .h(px(zoom.scaled(ROW_HEIGHT)))
                    .flex_none()
                    .px(px(SIDE_PADDING))
                    .flex()
                    .items_center()
                    .gap(px(ATT_COLUMN_GAP))
                    .child(div().flex_none().w(px(ATT_LEAD)))
                    .text_size(px(zoom.scaled(SMALL_TEXT_SIZE)))
                    .text_color(theme::MUTED)
                    .hover(|d| d.bg(theme::FILL_HOVER))
                    .child(more_label(layout.attention_more))
                    .on_click(move |_: &ClickEvent, _, cx| {
                        model.update(cx, |_, cx| cx.emit(PanelEvent::MoreAttention))
                    }),
                "panel.attention.more",
            )
        });
        let section = div()
            .relative()
            .flex_none()
            .h(px(layout.attention))
            .mb(px(SECTION_GAP))
            .flex()
            .flex_col()
            .child(header(ATTENTION_TITLE, items.len(), "panel.attention.header", zoom))
            .children(rows)
            .children(more)
            // The band straddles the gap's centre line below the section.
            .child(band(
                Split::Attention,
                layout.attention + SECTION_GAP / 2.0 - RESIZE_HIT,
                &self.model,
            ));
        ui_id(section, "panel.attention").into_any_element()
    }
}

/// The Agents list.
pub struct AgentsView {
    model: Entity<PanelAgents>,
    focus: FocusHandle,
    /// The keyboard cursor: a rendered row.
    cursor: Option<Cursor>,
    scroll: ScrollHandle,
    /// The `+n idle` row was opened: every idle agent is listed (scrolling).
    unfolded: bool,
}

impl AgentsView {
    pub fn new(model: Entity<PanelAgents>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        Self {
            model,
            focus: cx.focus_handle().tab_stop(true),
            cursor: None,
            scroll: ScrollHandle::new(),
            unfolded: false,
        }
    }

    /// `agents.focus` (AC-PANEL-27): keyboard focus on the list, the cursor on its first row.
    pub fn focus_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let model = self.model.read(cx);
        let listed = agents(model.sessions());
        let rows = agent_rows(&listed, model.layout().folded && !self.unfolded);
        let Some(first) = cursor_step(&cursor_rows(&listed, &rows), None, true) else {
            return false;
        };
        self.cursor = Some(first);
        window.focus(&self.focus, cx);
        cx.notify();
        true
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// The tab of the cursor row while the list has the keyboard focus.
    pub fn focused_tab(&self, window: &Window) -> Option<&str> {
        match &self.cursor {
            Some(Cursor::Agent(tab)) if self.is_focused(window) => Some(tab),
            _ => None,
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let model = self.model.read(cx);
        let listed = agents(model.sessions());
        if is_menu_key(stroke) {
            let at = listed
                .iter()
                .find(|s| self.cursor == Some(Cursor::Agent(s.tab.clone())));
            if let Some(menu) = at.map(|s| menu_of(s)) {
                cx.stop_propagation();
                self.model.update(cx, |_, cx| cx.emit(menu));
            }
            return;
        }
        if stroke.modifiers.modified() {
            return;
        }
        // The rows the last frame drew, folded the way it folded them.
        let stops = cursor_rows(&listed, &agent_rows(&listed, model.layout().folded && !self.unfolded));
        let event = match stroke.key.as_str() {
            "down" | "up" => {
                self.cursor = cursor_step(&stops, self.cursor.as_ref(), stroke.key == "down");
                cx.stop_propagation();
                cx.notify();
                return;
            }
            "enter" => match self.cursor.as_ref().filter(|c| stops.contains(c)) {
                Some(Cursor::Agent(tab)) => listed.iter().find(|s| &s.tab == tab).map(|s| PanelEvent::Open {
                    env: s.env.clone(),
                    tab: s.tab.clone(),
                }),
                // `+n idle` opens: the cursor lands on the first agent it revealed.
                Some(Cursor::Idle) => {
                    self.cursor = first_idle(&listed).map(|s| Cursor::Agent(s.tab.clone()));
                    self.unfolded = true;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                None => None,
            },
            "escape" => Some(PanelEvent::Leave),
            _ => None,
        };
        if let Some(event) = event {
            cx.stop_propagation();
            self.model.update(cx, |_, cx| cx.emit(event));
        }
    }

    /// One agent row; `(cursor, focused)`: the ring is drawn, the row holds the list's keyboard focus.
    fn row(
        &self,
        s: &Session,
        selected_env: &str,
        (cursor, focused): (bool, bool),
        now: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = UiZoom::get(cx);
        let id = format!("panel.agents.row:{}", s.tab);
        let open = PanelEvent::Open {
            env: s.env.clone(),
            tab: s.tab.clone(),
        };
        let (model, menu_model) = (self.model.clone(), self.model.clone());
        let menu = menu_of(s);
        let tip = s.agent_tooltip();
        let tag = (s.env != selected_env).then(|| {
            div()
                .flex_none()
                .pl(px(TIME_PADDING))
                .text_size(px(zoom.scaled(SMALL_TEXT_SIZE)))
                .text_color(theme::MUTED)
                .child(s.env_label.clone())
        });
        let time = s.age(now).map(|age| {
            ui_id(
                div()
                    .flex_none()
                    .pl(px(TIME_PADDING))
                    .font(tabular_font(400))
                    .text_size(px(zoom.scaled(SMALL_TEXT_SIZE)))
                    .text_color(theme::MUTED)
                    .child(age),
                format!("panel.agents.row.time:{}", s.tab),
            )
        });
        let body = div()
            .id(SharedString::from(id.clone()))
            .role(Role::ListItem)
            .aria_label(tip.clone())
            .when_some(s.msg.clone(), |d, msg| d.aria_description(msg))
            .relative()
            .flex_none()
            .h(px(zoom.scaled(ROW_HEIGHT)))
            .pl(px(SIDE_PADDING))
            .pr(px(SIDE_PADDING))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .text_color(if s.stale { theme::MUTED } else { theme::FG })
            .child(past(s).mr(px(LEAD_MARGIN)).child(glyph_slot(s, "panel.agents.row", cx)))
            .child(past(s).mr(px(HARNESS_MARGIN)).child(icon(s.harness.icon())))
            .child(label_cell(s, zoom).flex_1())
            .children(tag)
            .children(s.pinned.then(|| pin_mark(&s.tab)))
            .children(time)
            .when(cursor, |d| d.child(outline(window)))
            .hover(|d| d.bg(theme::FILL_HOVER))
            .tooltip(move |_, cx| tooltip(&tip, cx))
            .on_click(move |_: &ClickEvent, _, cx| model.update(cx, |_, cx| cx.emit(open.clone())))
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                menu_model.update(cx, |_, cx| cx.emit(menu.clone()));
            });
        ui_focus_id(body, id, focused).into_any_element()
    }
}

impl Render for AgentsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        let model = self.model.read(cx);
        let layout = model.layout();
        let now = model.now_ms();
        let selected_env = model.selected_env.clone();
        let listed: Vec<Session> = agents(model.sessions()).into_iter().cloned().collect();
        if listed.is_empty() || layout.agents <= 0.0 {
            return div().into_any_element();
        }
        if !layout.folded {
            self.unfolded = false;
        }
        let refs: Vec<&Session> = listed.iter().collect();
        let rows = agent_rows(&refs, layout.folded && !self.unfolded);
        let focused = self.focus.is_focused(window);
        // Tab enters the list on its first row when the cursor is on no drawn row.
        let stops = cursor_rows(&refs, &rows);
        if focused && self.cursor.as_ref().is_none_or(|c| !stops.contains(c)) {
            self.cursor = cursor_step(&stops, None, true);
        }
        let at = self.cursor.clone().filter(|_| focused);
        let cursor = at.clone().filter(|_| window.last_input_was_keyboard());
        let on_idle = cursor == Some(Cursor::Idle);
        let pinned = listed.iter().take_while(|s| s.pinned).count();
        let stay = model_pins(self.model.read(cx), pinned, rows.len());
        let mut on_top = div().flex_none().flex().flex_col();
        let mut list = div()
            .id("panel.agents.list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col();
        for (at_row, row) in rows.into_iter().enumerate() {
            let row = match row {
                AgentRow::Agent(i) => {
                    let s = &listed[i];
                    let on = |c: &Option<Cursor>| matches!(c, Some(Cursor::Agent(tab)) if *tab == s.tab);
                    let marks = (on(&cursor), on(&at));
                    self.row(s, &selected_env, marks, now, window, cx)
                }
                AgentRow::Idle(n) => ui_focus_id(
                    div()
                        .id("panel.agents.more")
                        .relative()
                        .flex_none()
                        .h(px(zoom.scaled(ROW_HEIGHT)))
                        .pl(px(SIDE_PADDING))
                        .flex()
                        .items_center()
                        .gap(px(LEAD_MARGIN))
                        .child(div().flex_none().w(px(theme::STATUS_LEAD_SLOT)))
                        .text_size(px(zoom.scaled(SMALL_TEXT_SIZE)))
                        .text_color(theme::MUTED)
                        .hover(|d| d.bg(theme::FILL_HOVER))
                        .child(idle_label(n))
                        .when(on_idle, |d| d.child(outline(window)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.unfolded = true;
                            cx.notify();
                        })),
                    "panel.agents.more",
                    at == Some(Cursor::Idle),
                )
                .into_any_element(),
            };
            if stay && at_row < pinned {
                on_top = on_top.child(row);
            } else {
                list = list.child(row);
            }
        }
        let section = div()
            .id("panel.agents")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .relative()
            .flex_none()
            .h(px(layout.agents))
            .pt(px(AGENTS_PADDING_TOP))
            .pb(px(AGENTS_PADDING_BOTTOM))
            .flex()
            .flex_col()
            .font(ui_font(400))
            .text_size(px(zoom.scaled(ROW_TEXT_SIZE)))
            .child(header(AGENTS_TITLE, listed.len(), "panel.agents.header", zoom))
            .when(stay, |d| d.child(ui_id(on_top, "panel.agents.pinned")))
            .child(list)
            .child(scrollbar("panel.agents.scrollbar", &self.scroll))
            .hairlines(theme::Sides::TOP, theme::LINE, window)
            // The band straddles the top hairline.
            .child(band(Split::Agents, -RESIZE_HIT - theme::HAIRLINE, &self.model));
        ui_id(section, "panel.agents").into_any_element()
    }
}

/// What a right-click on the row of `s` asks for.
fn menu_of(s: &Session) -> PanelEvent {
    PanelEvent::Menu {
        env: s.env.clone(),
        tab: s.tab.clone(),
    }
}

/// Whether the `pinned` rows on top of `rows` stay while the list below them scrolls.
fn model_pins(model: &PanelAgents, pinned: usize, rows: usize) -> bool {
    let height = model.layout.agents;
    model
        .metrics
        .is_some_and(|m| sections::pins_stay(m, height, pinned, rows))
}

/// The mark of the pinned tab `tab`, left of its time; the row names it.
fn pin_mark(tab: &str) -> impl IntoElement {
    let mark = div()
        .id(SharedString::from(format!("panel.agents.row.pin:{tab}")))
        .role(Role::Image)
        .aria_label(PINNED)
        .flex_none()
        .pl(px(TIME_PADDING))
        .child(icons::icon(Icon::Pinned, PIN_SIZE, theme::MUTED));
    ui_id(mark, format!("panel.agents.row.pin:{tab}"))
}

/// The slot of a row's glyph or icon: weaker, as the row's text is, where the agent's environment is not connected.
fn past(s: &Session) -> gpui::Div {
    div()
        .flex_none()
        .when(s.stale, |d| d.opacity(1.0 - theme::DISCONNECTED_DIM_OPACITY))
}

/// A row's label, with the branch of the worktree it names dim behind it where there is room.
fn label_cell(s: &Session, zoom: ZoomStep) -> gpui::Div {
    let (label, beside) = s.row_label();
    let label = div()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .child(label.to_owned());
    let branch = beside.map(|beside| {
        let dim = dim_branch(beside.to_owned(), zoom);
        // Beside a plain terminal stands its worktree, which is no branch.
        if s.agent { dim } else { dim.font(ui_font(400)) }
    });
    div()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .items_center()
        .child(label)
        .children(branch)
}
