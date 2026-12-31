//! The Attention strip of `ui::agents`: what asks for the user, above the Projects header, and the button that marks
//! every result as read (AC-PANEL-20, AC-PANEL-61).

use super::*;
use crate::ui::button;
use crate::vm::agents::unread;

/// `metrics.attention`: padding, lead column, column gap, who gap, message padding.
const ATT_PADDING_Y: f32 = 4.0;
const ATT_LEAD: f32 = 16.0;
const ATT_COLUMN_GAP: f32 = 4.0;
const ATT_WHO_GAP: f32 = 8.0;
const ATT_MSG_PADDING_TOP: f32 = 4.0;
/// One text line of an Attention item (13 px label, 12 px message).
const ATT_LINE: f32 = 16.0;
/// Hovered as one: its button shows then.
const HEADER_GROUP: &str = "panel.attention.header";
/// `copy.action_mark_read`: the button's name and the palette's action.
pub const MARK_READ: &str = "Mark everything as read";

/// An Attention item's height: padding, the label line and, with a message, its line below.
pub(super) fn attention_item_height(zoom: ZoomStep, msg: bool) -> f32 {
    let line = zoom.scaled(ATT_LINE);
    let second = if msg { ATT_MSG_PADDING_TOP + line } else { 0.0 };
    2.0 * ATT_PADDING_Y + line + second
}

/// The Attention strip.
pub struct AttentionView {
    model: Entity<PanelAgents>,
    rows: Rows,
}

impl AttentionView {
    pub fn new(model: Entity<PanelAgents>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        Self {
            model,
            rows: Rows::default(),
        }
    }

    /// The tab of the row that has the keyboard focus.
    pub fn focused_tab(&self, window: &Window) -> Option<&str> {
        self.rows.focused(window)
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
        let focus = self.rows.handle(&s.tab, stop, cx);
        let focused = focus.is_focused(window);
        let rove_tab = s.tab.clone();
        let open = PanelEvent::Open {
            env: s.env.clone(),
            tab: s.tab.clone(),
        };
        let (click, key) = (open.clone(), open);
        let menu = menu_of(s);
        let (press, menu_model) = (menu.clone(), self.model.clone());
        let (owner, key_owner) = (id.clone(), id.clone());
        let cursor = focused && window.last_input_was_keyboard();
        let first_line = ATT_LINE + 2.0 * ATT_PADDING_Y;
        let more = more(&id, first_line, cursor, menu.clone(), &self.model, zoom);
        let tip = Tooltip {
            title: s.agent_tooltip(),
            note: s.msg.clone(),
        };
        let who = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(ATT_WHO_GAP))
            .child(past(s).child(icon(s.harness.icon())))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(if s.stale { theme::MUTED } else { theme::FG })
                    .child(s.label.clone()),
            );
        let line = div()
            .h(px(zoom.scaled(ATT_LINE)))
            .flex()
            .items_center()
            .gap(px(ATT_COLUMN_GAP))
            .child(past(s).child(glyph_slot(s, "panel.attention.row", cx)))
            .child(who)
            .children(time_cell(s, &id, cursor, now, zoom));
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
        let (name, pressed) = (tip.title.clone(), id.clone());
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
            .when(menu::held(&id, cx), |d| d.bg(theme::FILL_HOVER))
            .children(menu::stand(&id, cx))
            .group(SharedString::from(id.clone()))
            .child(more)
            .when(cursor, |d| d.child(outline(window)))
            .tooltip(move |_, cx| note_tooltip(tip.clone(), cx))
            .on_click(move |event: &ClickEvent, _, cx| {
                // It leaves the list once it is seen, and the next one takes its place.
                if press::means(&pressed, event.click_count(), cx) {
                    model.update(cx, |_, cx| cx.emit(click.clone()));
                }
            })
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                menu::from(&owner, cx);
                menu_model.update(cx, |_, cx| cx.emit(press.clone()));
            })
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let stroke = &event.keystroke;
                if is_menu_key(stroke) {
                    cx.stop_propagation();
                    menu::from(&key_owner, cx);
                    keyed.update(cx, |_, cx| cx.emit(menu.clone()));
                    return;
                }
                if activates(&stroke.key, !stroke.modifiers.modified()) {
                    cx.stop_propagation();
                    keyed.update(cx, |_, cx| cx.emit(key.clone()));
                    return;
                }
                if this.rows.rove(&rove_tab, event, window, cx) {
                    cx.notify();
                }
            }));
        ui_focus_id(body, id, focused).into_any_element()
    }
}

impl AttentionView {
    /// The header, with the button at its end while a result waits to be read: drawn while the pointer is on the header, as
    /// the Projects header's are; the keyboard has the palette's action.
    fn header(&self, count: usize, unread: bool, zoom: ZoomStep) -> impl IntoElement {
        let model = self.model.clone();
        let button = unread.then(|| {
            let button = button::glyph("panel.attention.read", MARK_READ, Icon::CheckAll)
                // The sign itself ends where the times of the rows do.
                .mr(px((ATT_LEAD - button::GLYPH_SIZE) / 2.0))
                .opacity(0.0)
                .group_hover(HEADER_GROUP, |d| d.opacity(1.0))
                .tooltip(|_, cx| tooltip(MARK_READ, cx))
                .on_click(move |_: &ClickEvent, _, cx| model.update(cx, |_, cx| cx.emit(PanelEvent::MarkRead)));
            ui_id(button, "panel.attention.read")
        });
        let header = header(ATTENTION_TITLE, count, zoom)
            .group(HEADER_GROUP)
            .child(div().flex_1())
            .children(button);
        ui_id(header, "panel.attention.header")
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

impl Render for AttentionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        let model = self.model.read(cx);
        let layout = model.layout();
        let now = model.now_ms();
        let items: Vec<Session> = attention(model.sessions()).into_iter().cloned().collect();
        if items.is_empty() || layout.attention <= 0.0 {
            self.rows.clear();
            return div().into_any_element();
        }
        let shown = layout.attention_rows.min(items.len());
        let overflows = layout.attention_more > 0;
        let stop = self.rows.draw(&items, shown, overflows, window);
        let rows: Vec<AnyElement> = items[..shown]
            .iter()
            .map(|s| self.row(s, stop.as_deref() == Some(s.tab.as_str()), zoom, now, window, cx))
            .collect();
        let more = overflows.then(|| {
            let (model, keyed) = (self.model.clone(), self.model.clone());
            let focus = self.rows.handle(MORE_ROW, stop.as_deref() == Some(MORE_ROW), cx);
            let focused = focus.is_focused(window);
            let ring = focused && window.last_input_was_keyboard();
            ui_focus_id(
                div()
                    .id("panel.attention.more")
                    .role(Role::Button)
                    .aria_label(more_label(layout.attention_more))
                    .track_focus(&focus)
                    .relative()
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
                    .when(ring, |d| d.child(outline(window)))
                    .on_click(move |event: &ClickEvent, _, cx| {
                        // Enter and Space act on key down; GPUI's key-up click for them is ignored.
                        if !event.is_keyboard() && press::means("panel.attention.more", event.click_count(), cx) {
                            model.update(cx, |_, cx| cx.emit(PanelEvent::MoreAttention));
                        }
                    })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        let stroke = &event.keystroke;
                        if activates(&stroke.key, !stroke.modifiers.modified()) {
                            cx.stop_propagation();
                            keyed.update(cx, |_, cx| cx.emit(PanelEvent::MoreAttention));
                        } else if this.rows.rove(MORE_ROW, event, window, cx) {
                            cx.notify();
                        }
                    })),
                "panel.attention.more",
                focused,
            )
        });
        let section = div()
            .relative()
            .flex_none()
            .h(px(layout.attention))
            .mb(px(SECTION_GAP))
            .flex()
            .flex_col()
            .child(self.header(items.len(), !unread(&items).is_empty(), zoom))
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
