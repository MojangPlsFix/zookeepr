//! The Attention strip and the Agents list (M3.U1, M3.U2, M3.U13; D26, D30; R9, R12; `layout-c3.html` c3:64-91,
//! c3:318-338).
//!
//! [`PanelAgents`] holds every environment's sessions (`vm::agents`), the sections' layout of the last frame
//! (`vm::sections`) and the running splitter drag; the root view fills it, lays it out each frame and persists the
//! caps. [`AttentionView`] (`agents/attention.rs`) paints the strip above the Projects header (absent without items, AC-PANEL-18);
//! [`AgentsView`] paints the list at the bottom of the panel under a `line` hairline. Rows jump to their tab; the
//! splitters are pointer bands, not focus stops (AC-PANEL-43). Paints only: every decision is in `vm/`.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Render, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::ui::projects::{dim_branch, landing_line};
use crate::ui::scrollbar::scrollbar;
use crate::ui::theme::Hairlines as _;
use crate::ui::{menu, press};
use crate::{
    icons::Icon,
    ui::{
        actions::is_menu_key,
        button::MORE,
        fonts::{tabular_font, ui_font},
        icons,
        root::UiZoom,
        status,
        tabs::{note_tooltip, tooltip},
        test_ids::{ui_focus_id, ui_id},
        theme,
    },
    vm::{
        a11y::{Rove, activates, rove_to, roving_stop},
        agents::{
            AgentRow, Cursor, PINNED, Session, agent_rows, agents, attention, cursor_rows, cursor_step, drawn_alike,
            first_idle, folded_count, idle_label, more_label,
        },
        metrics::ZoomStep,
        rail::Tooltip,
        sections::{self, Caps, Content, Drag, Layout, Metrics, Press, RESIZE_HIT, SECTION_GAP, Split},
    },
};

mod attention;
mod pinned;
mod roving;

use attention::attention_item_height;
pub use attention::{AttentionView, MARK_READ};
pub use pinned::{PINNED_TITLE, PinnedView};
use roving::{MORE_ROW, Rows};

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
/// `metrics.tree.lead_margin`, `metrics.tree.harness_icon_margin`, `metrics.tree.time_padding`, `metrics.icon_box`.
const LEAD_MARGIN: f32 = 4.0;
const HARNESS_MARGIN: f32 = 8.0;
const TIME_PADDING: f32 = 8.0;
const ICON_BOX: f32 = 14.0;
/// `metrics.panel.agent_words_line`: what an agent said last, under its name; it starts below its icon, as an Attention
/// item's message does.
const WORDS_LINE: f32 = 16.0;
/// `metrics.icon_small`.
const PIN_SIZE: f32 = 12.0;
/// The click area of a row's `⋯`: to the row's end, as the tree's.
const MORE_WIDTH: f32 = 30.0;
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
    /// The pinned rows stand in this order now (`vm/pinned.rs`).
    Arranged(Vec<String>),
    /// The Attention header's button: every result counts as read.
    MarkRead,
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
    /// How the user put his pins (`ui.json` `pinned_order`).
    pinned_order: Vec<String>,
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

    /// The user's order of the pinned rows.
    pub fn set_pinned_order(&mut self, order: &[String], cx: &mut Context<Self>) {
        if self.pinned_order != order {
            order.clone_into(&mut self.pinned_order);
            cx.notify();
        }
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
        let speaking = listed.iter().filter(|s| s.last_words().is_some()).count();
        let content = Content {
            height,
            panel,
            pinned: self.sessions.iter().filter(|s| s.pinned).count(),
            attention: attention(&self.sessions)
                .iter()
                .map(|s| attention_item_height(zoom, s.msg.is_some()))
                .collect(),
            agents: listed.len(),
            agents_folded: folded_count(&listed),
            words: speaking as f32 * zoom.scaled(WORDS_LINE),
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

/// A section header (`Attention 4`, `Agents 14`).
fn header(title: &'static str, count: usize, zoom: ZoomStep) -> gpui::Div {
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
        .child(count.to_string())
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

/// The 1 px inset `muted` keyboard outline (R3).
fn outline(window: &Window) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .border(theme::hairline(window))
        .border_color(theme::MUTED)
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

    /// Keeps the row with the cursor in sight.
    fn reveal(&self, stops: &[Cursor]) {
        if let Some(at) = stops.iter().position(|stop| Some(stop) == self.cursor.as_ref()) {
            self.scroll.scroll_to_item(at);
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
            let at = at.map(|s| (menu_of(s), format!("panel.agents.row:{}", s.tab)));
            if let Some((menu, row)) = at {
                cx.stop_propagation();
                menu::from(&row, cx);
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
            key @ ("down" | "up" | "home" | "end") => {
                self.cursor = match key {
                    "home" => stops.first().cloned(),
                    "end" => stops.last().cloned(),
                    _ => cursor_step(&stops, self.cursor.as_ref(), key == "down"),
                };
                self.reveal(&stops);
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

    /// One agent row; `(cursor, focused)`: the ring is drawn, the row holds the list's keyboard focus. Its last words stand
    /// under its name while the list draws them.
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
        let (model, menu_model, owner) = (self.model.clone(), self.model.clone(), id.clone());
        let menu = menu_of(s);
        let more = more(&id, ROW_HEIGHT, cursor, menu.clone(), &self.model, zoom);
        let name = s.agent_tooltip();
        let tip = Tooltip {
            title: name.clone(),
            note: s.msg.clone(),
        };
        let words = s
            .last_words()
            .filter(|_| self.model.read(cx).layout().words)
            .map(|words| {
                let line = div()
                    .h(px(zoom.scaled(WORDS_LINE)))
                    .ml(px(LEAD_MARGIN))
                    .pl(px(theme::STATUS_LEAD_SLOT))
                    .truncate()
                    .text_size(px(zoom.scaled(SMALL_TEXT_SIZE)))
                    .text_color(theme::MUTED)
                    .child(words.to_owned());
                ui_id(line, format!("panel.agents.row.words:{}", s.tab))
            });
        let time = time_cell(s, &id, cursor, now, zoom);
        let pressed = id.clone();
        let line = div()
            .h(px(zoom.scaled(ROW_HEIGHT)))
            .flex()
            .items_center()
            .text_color(if s.stale { theme::MUTED } else { theme::FG })
            .child(past(s).mr(px(LEAD_MARGIN)).child(glyph_slot(s, "panel.agents.row", cx)))
            .child(past(s).mr(px(HARNESS_MARGIN)).child(icon(s.harness.icon())))
            .child(label_cell(s, zoom).flex_1())
            .children(env_tag(s, selected_env, zoom))
            .children(time);
        let body = div()
            .id(SharedString::from(id.clone()))
            .role(Role::ListItem)
            .aria_label(name)
            .when(focused, |d| d.aria_active_descendant())
            .when_some(s.msg.clone(), |d, msg| d.aria_description(msg))
            .relative()
            .flex_none()
            .px(px(SIDE_PADDING))
            .whitespace_nowrap()
            .group(SharedString::from(id.clone()))
            .child(line)
            .children(words)
            .child(more)
            .when(cursor, |d| d.child(outline(window)))
            .hover(|d| d.bg(theme::FILL_HOVER))
            .when(menu::held(&id, cx), |d| d.bg(theme::FILL_HOVER))
            .children(menu::stand(&id, cx))
            .tooltip(move |_, cx| note_tooltip(tip.clone(), cx))
            .on_click(move |event: &ClickEvent, _, cx| {
                if press::means(&pressed, event.click_count(), cx) {
                    model.update(cx, |_, cx| cx.emit(open.clone()));
                }
            })
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                menu::from(&owner, cx);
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
        let mut list = div()
            .id("panel.agents.list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col();
        for row in rows {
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
                        .role(Role::Button)
                        .aria_label(idle_label(n))
                        .when(at == Some(Cursor::Idle), |d| d.aria_active_descendant())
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
                        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                            this.unfolded |= press::means("panel.agents.more", event.click_count(), cx);
                            cx.notify();
                        })),
                    "panel.agents.more",
                    at == Some(Cursor::Idle),
                )
                .into_any_element(),
            };
            list = list.child(row);
        }
        let section = div()
            .id("panel.agents")
            .role(Role::List)
            .aria_label(AGENTS_TITLE)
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
            .child(ui_id(header(AGENTS_TITLE, listed.len(), zoom), "panel.agents.header"))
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

/// The `⋯` over the end of the first line, `height` high, of row `row`, which is the hover group of that name: there with
/// the pointer on the row, or its keyboard `cursor`.
fn more(
    row: &str,
    height: f32,
    cursor: bool,
    menu: PanelEvent,
    model: &Entity<PanelAgents>,
    zoom: ZoomStep,
) -> impl IntoElement + use<> {
    // `panel.agents.row.more:<tab>`, as the row's other parts.
    let id = row.replacen(':', ".more:", 1);
    let model = model.clone();
    let button = div()
        .id(SharedString::from(id.clone()))
        .role(Role::Button)
        .aria_label(MORE)
        .absolute()
        .top_0()
        .right_0()
        .h(px(zoom.scaled(height)))
        .w(px(MORE_WIDTH))
        .flex()
        .items_center()
        .justify_center()
        .bg(if cursor { theme::BG } else { theme::FILL_HOVER })
        .opacity(if cursor { 1.0 } else { 0.0 })
        .group_hover(SharedString::from(row.to_owned()), |d| {
            d.opacity(1.0).bg(theme::FILL_HOVER)
        })
        .child(icons::icon(Icon::More, PIN_SIZE, theme::MUTED))
        .tooltip(|_, cx| tooltip(MORE, cx))
        .on_click(move |_: &ClickEvent, _, cx| {
            cx.stop_propagation();
            model.update(cx, |_, cx| cx.emit(menu.clone()));
        });
    ui_id(button, id)
}

/// The environment of `s`, where it is not the selected one.
fn env_tag(s: &Session, selected_env: &str, zoom: ZoomStep) -> Option<gpui::Div> {
    (s.env != selected_env).then(|| {
        div()
            .flex_none()
            .pl(px(TIME_PADDING))
            .text_size(px(zoom.scaled(SMALL_TEXT_SIZE)))
            .text_color(theme::MUTED)
            .child(s.env_label.clone())
    })
}

/// How long the agent of the row `row` is in its state. All of it gives way to the row's [`more`], which may be narrower.
fn time_cell(s: &Session, row: &str, cursor: bool, now: u64, zoom: ZoomStep) -> Option<impl IntoElement + use<>> {
    let age = s.age(now)?;
    let time = div()
        .flex_none()
        .pl(px(TIME_PADDING))
        .font(tabular_font(400))
        .text_size(px(zoom.scaled(SMALL_TEXT_SIZE)))
        .text_color(theme::MUTED)
        .when(cursor, |d| d.invisible())
        .group_hover(SharedString::from(row.to_owned()), |d| d.invisible())
        .child(age);
    Some(ui_id(time, row.replacen(':', ".time:", 1)))
}

/// The mark at the end of pinned tab `tab`'s row.
fn pin_mark(tab: &str) -> impl IntoElement {
    let mark = div()
        .id(SharedString::from(format!("panel.pinned.row.pin:{tab}")))
        .role(Role::Image)
        .aria_label(PINNED)
        .flex_none()
        .pl(px(TIME_PADDING))
        .child(icons::icon(Icon::Pinned, PIN_SIZE, theme::MUTED));
    ui_id(mark, format!("panel.pinned.row.pin:{tab}"))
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
