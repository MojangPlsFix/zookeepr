//! What the user pinned, on top of the panel (AC-PANEL-59): a section that is there only while something is. One row for an
//! agent or a plain terminal of any environment: its sign, its name, the pin. A click goes there; dragging a row, or
//! `Ctrl+Shift+↑`/`↓` on it, moves it.

use gpui::{AppContext as _, DragMoveEvent};

use super::*;
use crate::ui::actions::chord_from_keystroke;
use crate::ui::files::Ghost;
use crate::ui::own_icon::tab_icon;
use crate::vm::keymap::{Chord, Key};
use crate::vm::pinned::{landing, moved, pinned};

/// `copy.section_pinned`.
pub const PINNED_TITLE: &str = "Pinned";

/// What is dragged, for GPUI: the view knows which row.
struct DraggedPin;

pub struct PinnedView {
    model: Entity<PanelAgents>,
    rows: Rows,
    scroll: ScrollHandle,
    /// The tab on its way to another place, and the pointer's distance from the top of the rows on screen once it moved
    /// over them.
    dragging: Option<(String, Option<f32>)>,
}

impl PinnedView {
    pub fn new(model: Entity<PanelAgents>, cx: &mut Context<Self>) -> Self {
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        Self {
            model,
            rows: Rows::default(),
            scroll: ScrollHandle::new(),
            dragging: None,
        }
    }

    /// The tab of the row that has the keyboard focus.
    pub fn focused_tab(&self, window: &Window) -> Option<&str> {
        self.rows.focused(window)
    }

    /// Where the dragged row lands: above which row, and its place then.
    fn landing(&self, items: &[&Session], cx: &App) -> Option<(usize, usize)> {
        let (tab, y) = self.dragging.as_ref()?;
        let at = items.iter().position(|s| s.tab == *tab)?;
        let y = (*y)? - f32::from(self.scroll.offset().y);
        landing(items.len(), at, y / UiZoom::get(cx).scaled(ROW_HEIGHT))
    }

    /// Puts row `tab` at the place `to` gives for where it stands.
    fn arrange(&self, tab: &str, to: impl FnOnce(usize) -> Option<usize>, cx: &mut App) {
        let model = self.model.read(cx);
        let items = pinned(&model.sessions, &model.pinned_order);
        let at = items.iter().position(|s| s.tab == tab);
        let order = at.and_then(|at| moved(&model.sessions, &model.pinned_order, at, to(at)?));
        if let Some(order) = order {
            self.model.update(cx, |_, cx| cx.emit(PanelEvent::Arranged(order)));
        }
    }

    fn key_down(&mut self, s: &Session, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let open = PanelEvent::Open {
            env: s.env.clone(),
            tab: s.tab.clone(),
        };
        let down = Chord::ctrl_shift(Key::Down);
        match chord_from_keystroke(stroke) {
            _ if is_menu_key(stroke) => {
                menu::from(&format!("panel.pinned.row:{}", s.tab), cx);
                self.model.update(cx, |_, cx| cx.emit(menu_of(s)));
            }
            Some(chord) if [Key::Enter, Key::Space].map(Chord::bare).contains(&chord) => {
                self.model.update(cx, |_, cx| cx.emit(open));
            }
            Some(chord) if chord == down || chord == Chord::ctrl_shift(Key::Up) => {
                let step = |at: usize| if chord == down { Some(at + 1) } else { at.checked_sub(1) };
                self.arrange(&s.tab, step, cx);
            }
            _ => {
                if self.rows.rove(&s.tab, event, window, cx) {
                    cx.notify();
                }
                return;
            }
        }
        cx.stop_propagation();
    }

    fn row(
        &mut self,
        s: &Session,
        stop: bool,
        selected_env: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = UiZoom::get(cx);
        let id = format!("panel.pinned.row:{}", s.tab);
        let focus = self.rows.handle(&s.tab, stop, cx);
        let focused = focus.is_focused(window);
        let open = PanelEvent::Open {
            env: s.env.clone(),
            tab: s.tab.clone(),
        };
        let (menu, name, owner) = (menu_of(s), s.agent_tooltip(), id.clone());
        let cursor = focused && window.last_input_was_keyboard();
        let more = more(&id, ROW_HEIGHT, cursor, menu.clone(), &self.model, zoom);
        let (model, menu_model, view) = (self.model.clone(), self.model.clone(), cx.weak_entity());
        let tip = Tooltip {
            title: name.clone(),
            note: s.msg.clone(),
        };
        let pressed_id = id.clone();
        let (keyed, dragged, shown) = (s.clone(), s.tab.clone(), SharedString::from(s.row_label().0.to_owned()));
        let body = div()
            .id(SharedString::from(id.clone()))
            .role(Role::Button)
            .aria_label(name)
            .when_some(s.msg.clone(), |d, msg| d.aria_description(msg))
            .track_focus(&focus)
            .relative()
            .flex_none()
            .h(px(zoom.scaled(ROW_HEIGHT)))
            .px(px(SIDE_PADDING))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .text_color(if s.stale { theme::MUTED } else { theme::FG })
            .child(past(s).mr(px(LEAD_MARGIN)).child(glyph_slot(s, "panel.pinned.row", cx)))
            .child(
                past(s)
                    .mr(px(HARNESS_MARGIN))
                    .child(tab_icon(s.harness.icon(), &s.style, theme::MUTED)),
            )
            .child(label_cell(s, zoom).flex_1())
            .children(env_tag(s, selected_env, zoom))
            .child(pin_mark(&s.tab))
            .group(SharedString::from(id.clone()))
            .child(more)
            .when(cursor, |d| d.child(outline(window)))
            .hover(|d| d.bg(theme::FILL_HOVER))
            .when(menu::held(&id, cx), |d| d.bg(theme::FILL_HOVER))
            .children(menu::stand(&id, cx))
            .tooltip(move |_, cx| note_tooltip(tip.clone(), cx))
            .on_click(move |event: &ClickEvent, _, cx| {
                // Enter acts on key down; GPUI's key-up click for it is ignored.
                if !event.is_keyboard() && press::means(&pressed_id, event.click_count(), cx) {
                    model.update(cx, |_, cx| cx.emit(open.clone()));
                }
            })
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                menu::from(&owner, cx);
                menu_model.update(cx, |_, cx| cx.emit(menu.clone()));
            })
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                this.key_down(&keyed, event, window, cx);
            }))
            .on_drag(DraggedPin, move |_, pressed, _, cx| {
                // The list may be gone; then nothing moves.
                let _ = view.update(cx, |this, cx| {
                    this.dragging = Some((dragged.clone(), None));
                    cx.notify();
                });
                let name = shown.clone();
                cx.new(|_| Ghost { name, pressed })
            });
        ui_focus_id(body, id, focused).into_any_element()
    }
}

impl Render for PinnedView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let zoom = UiZoom::get(cx);
        let model = self.model.read(cx);
        let (layout, selected_env) = (model.layout(), model.selected_env.clone());
        let items: Vec<Session> = pinned(&model.sessions, &model.pinned_order)
            .into_iter()
            .cloned()
            .collect();
        if items.is_empty() || layout.pinned <= 0.0 {
            self.rows.clear();
            return div().into_any_element();
        }
        let stop = self.rows.draw(&items, items.len(), false, window);
        let rows: Vec<AnyElement> = items
            .iter()
            .map(|s| self.row(s, stop.as_deref() == Some(s.tab.as_str()), &selected_env, window, cx))
            .collect();
        let line = self.landing(&items.iter().collect::<Vec<_>>(), cx).map(|(above, _)| {
            let y = above as f32 * zoom.scaled(ROW_HEIGHT);
            // Below the last row it stands on that one's end.
            let y = if above == items.len() { y - theme::HAIRLINE } else { y };
            ui_id(landing_line(y, window), "panel.pinned.landing")
        });
        let list = div()
            .id("panel.pinned.list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_drag_move::<DraggedPin>(cx.listener(|this, event: &DragMoveEvent<DraggedPin>, _, cx| {
                if let Some((_, y)) = &mut this.dragging {
                    *y = Some(f32::from(event.event.position.y - event.bounds.origin.y));
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, _: &DraggedPin, _, cx| {
                if let Some((tab, _)) = this.dragging.clone() {
                    let model = this.model.read(cx);
                    let landing = this.landing(&pinned(&model.sessions, &model.pinned_order), cx);
                    this.arrange(&tab, |_| landing.map(|(_, to)| to), cx);
                }
                this.dragging = None;
                cx.notify();
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(div().relative().flex().flex_col().children(rows).children(line));
        let section = div()
            .relative()
            .flex_none()
            .h(px(layout.pinned))
            .mb(px(SECTION_GAP))
            .flex()
            .flex_col()
            .font(ui_font(400))
            .text_size(px(zoom.scaled(ROW_TEXT_SIZE)))
            .child(ui_id(header(PINNED_TITLE, items.len(), zoom), "panel.pinned.header"))
            .child(list)
            .child(scrollbar("panel.pinned.scrollbar", &self.scroll));
        ui_id(section, "panel.pinned").into_any_element()
    }
}
