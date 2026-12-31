//! One tab of the strip: its icon, title and signs, and at its end the close button, or the pin of a pinned one.

use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    MouseButton, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::{
    CLOSE_GROUP, DragGhost, DraggedTab, Tabs, below, keep_focus, peek_tooltip, tab_tooltip, tone_color, tooltip,
};
use crate::icons::Icon;
use crate::ui::press;
use crate::ui::theme::{self, Hairlines as _};
use crate::ui::{
    fonts::ui_font,
    icons::icon_hovered,
    menu,
    own_icon::tab_icon,
    test_ids::{ui_focus_id, ui_id},
};
use crate::vm::metrics::ZoomStep;
use crate::vm::tabs::{ICON_SMALL, PAGE, TAB_GAP, TAB_PADDING_X, TITLE_SIZE, TOOLTIP_CLOSE_TAB, TabsEvent, end_width};

/// `copy.tooltip_unpin_tab`.
const TOOLTIP_UNPIN: &str = "Unpin tab";

/// What choosing the tab `id` asks for.
pub(super) fn activated(id: &str) -> TabsEvent {
    match id {
        PAGE => TabsEvent::Page,
        id => TabsEvent::Activate(id.to_owned()),
    }
}

/// What closing it asks for.
fn closed(id: &str) -> TabsEvent {
    match id {
        PAGE => TabsEvent::ClosePage,
        id => TabsEvent::Close(id.to_owned()),
    }
}

impl Tabs {
    /// The button at the end of `tab`: it closes the tab, or takes the pin away. It lies over the tab, so that nothing in it
    /// moves when the button comes with the pointer.
    fn end_button(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let tab = &self.model.tabs()[index];
        let (icon, tip, element) = match (tab.pinned, tab.page) {
            (true, _) => (Icon::Pinned, TOOLTIP_UNPIN, format!("tabs.tab.pin:{}", tab.id)),
            (_, Some(_)) => (Icon::Close, TOOLTIP_CLOSE_TAB, "tabs.page.close".to_owned()),
            _ => (Icon::Close, TOOLTIP_CLOSE_TAB, format!("tabs.tab.close:{}", tab.id)),
        };
        let (id, pinned) = (tab.id.clone(), tab.pinned);
        let sign = icon_hovered(icon, ICON_SMALL, theme::MUTED, CLOSE_GROUP, theme::FG_STRONG);
        let sign = div().flex().flex_none().size(px(ICON_SMALL)).child(sign);
        let hit = match tab.page {
            Some(_) => format!("{element}.hit"),
            None => element.replacen(':', ".hit:", 1),
        };
        let button = div()
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .flex()
            .items_center()
            .map(|d| match self.model.end_fits(index) {
                true => d.w(px(end_width(true))).justify_end().pr(px(TAB_PADDING_X)),
                false => d.w(px(end_width(false))).justify_center(),
            })
            .group(CLOSE_GROUP)
            .child(ui_id(sign, element))
            .id(SharedString::from(hit.clone()))
            .role(Role::Button)
            .aria_label(tip.split("  ").next().unwrap_or(tip))
            // A press here is none on the tab: it neither drags nor activates it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                cx.stop_propagation();
                // Every cross takes every press, so that clicking on closes tab after tab; but not the one a pin gives way to.
                let kind = if pinned { "tabs.pin" } else { "tabs.close" };
                if !press::means(kind, event.click_count(), cx) {
                    return;
                }
                cx.emit(match pinned {
                    true => TabsEvent::Unpin(id.clone()),
                    false => closed(&id),
                });
            }))
            .tooltip(move |window, cx| below(tooltip(tip, cx), window, cx))
            .on_hover(cx.listener(Self::hover_control));
        ui_id(button, hit).into_any_element()
    }

    pub(super) fn tab(
        &self,
        index: usize,
        zoom: ZoomStep,
        stop: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = &self.model.tabs()[index];
        let ink = tone_color(self.model.tone(tab));
        let id = tab.id.clone();
        let element_id = tab.element_id();
        let owner = element_id.clone();
        let handle = self
            .focus
            .get(&id)
            .cloned()
            .unwrap_or_else(|| cx.focus_handle())
            .tab_stop(stop);
        let focused = handle.is_focused(window);
        let ring = focused && window.last_input_was_keyboard();
        let key_id = id.clone();
        let keeps_end = self.model.keeps_end(tab);
        let close = self.model.shows_close(tab).then(|| self.end_button(index, cx));
        let status = self.sign(tab, cx);
        let (click_id, aux_id, menu_id) = (id.clone(), id.clone(), id.clone());
        let (hover_id, drag_id) = (id.clone(), id.clone());
        let weak = cx.entity().downgrade();
        let (tip, tip_id) = (self.model.tooltip(tab), id.clone());
        let peek = self.model.peeks(tab).then(|| (weak.clone(), self.peek.clone()));
        let el = div()
            .id(SharedString::from(element_id.clone()))
            .role(Role::Tab)
            .aria_label(tab.title.clone())
            .aria_selected(tab.active)
            .track_focus(&handle)
            .when(!self.over_control, |d| {
                d.tooltip(move |window, cx| {
                    let view = match &peek {
                        Some((tabs, peek)) => {
                            let _ = tabs.update(cx, |_, cx| cx.emit(TabsEvent::Peek(tip_id.clone())));
                            peek_tooltip(tip.clone(), &tip_id, peek, cx)
                        }
                        None => tab_tooltip(tip.clone(), cx),
                    };
                    below(view, window, cx)
                })
            })
            .relative()
            .size_full()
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
                tab_icon(tab.icon(), &tab.style, ink),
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
            // The right padding, and the room of the button where the tab always has one.
            .child(div().flex_none().w(px(end_width(keeps_end))))
            .children(close)
            .children(menu::stand(&element_id, cx))
            // The ring's right side is the tab's own right hairline turned `muted`, so the focused tab shows one loop
            // and no hairline beside it (AC-A11Y-05).
            .when(ring, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right(theme::hairline(window))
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
                    cx.emit(activated(&click_id));
                }
            }))
            .on_aux_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                if event.is_middle_click() {
                    cx.emit(closed(&aux_id));
                }
            }))
            // On the press, as every menu.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, _, _, cx| {
                    menu::from(&owner, cx);
                    cx.emit(TabsEvent::Menu(menu_id.clone()));
                }),
            )
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                // A close button that goes away with the hover reports no leave of its own.
                if !*hovered {
                    this.over_control = false;
                }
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
}
