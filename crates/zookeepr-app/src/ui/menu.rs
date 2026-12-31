//! The small menu of what the user pointed at (AC-MENU): the things that can be done with it, at the pointer or, for the
//! keyboard, at the thing itself. Nothing is typed in it; whatever has a field is a step of the palette or a dialog.
//!
//! The view that asks for a menu says with [`from`] or [`under`] what it belongs to, in the event that leads to it; the root
//! takes that with [`take`] and opens a [`MenuView`]. The thing draws itself as under the pointer while [`held`], and tells
//! with [`stand`] where it is: the menu of one that is gone goes too.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, Global, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render,
    Role, ScrollHandle, SharedString, Size, StatefulInteractiveElement as _, Styled as _, Window, canvas,
    container_query, div, prelude::FluentBuilder as _, px,
};

use crate::icons::Icon;
use crate::ui::files::ahead_behind;
use crate::ui::fonts::mono_font;
use crate::ui::icons::icon;
use crate::ui::own_icon::tab_icon;
use crate::ui::pick_list::{self, GAP, ICON, PADDING_X, ROW_HEIGHT, SMALL_TEXT, TEXT};
use crate::ui::tabs::text_width;
use crate::ui::test_ids::ui_id;
use crate::ui::theme;
use crate::vm::palette::{Lead, PaletteItem};
use crate::vm::pick_list::{Anchor, Press, place, press};

/// `metrics.menu.min_width` and `max_width`.
const MIN_WIDTH: f32 = 220.0;
const MAX_WIDTH: f32 = 440.0;
/// `metrics.menu.row_height_two_line`.
const TWO_LINES: f32 = 44.0;
/// Between a name and what stands at the end of its row, at least.
const END_GAP: f32 = 24.0;
/// How far the pointer goes with its button down until letting it go chooses.
const SLIDE: f32 = 4.0;

/// What a menu belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    /// The id of its element.
    id: SharedString,
    /// The menu hangs under it, wherever the pointer is.
    under: bool,
}

/// Where the thing stood in this frame, as it was drawn.
type Stood = Rc<Cell<Option<Bounds<Pixels>>>>;

#[derive(Default)]
struct Menus {
    /// What the event being handled asks a menu for.
    asked: Option<Owner>,
    open: Option<(SharedString, Stood)>,
}

impl Global for Menus {}

/// The menu asked for next is that of the element `id`: at the pointer, or at the element for the keyboard.
pub fn from(id: &str, cx: &mut App) {
    ask(id, false, cx);
}

/// The menu asked for next hangs under the element `id`, a button that opens it.
pub fn under(id: &str, cx: &mut App) {
    ask(id, true, cx);
}

fn ask(id: &str, under: bool, cx: &mut App) {
    let id = id.to_owned().into();
    cx.default_global::<Menus>().asked = Some(Owner { id, under });
}

/// Whether the event being handled asks for a menu.
pub fn asked(cx: &App) -> bool {
    cx.try_global::<Menus>().is_some_and(|menus| menus.asked.is_some())
}

/// What the event being handled asked a menu for.
pub fn take(cx: &mut App) -> Option<Owner> {
    cx.default_global::<Menus>().asked.take()
}

/// The same again, for a choice that a row of the menu leads to.
pub fn again(owner: Option<Owner>, cx: &mut App) {
    cx.default_global::<Menus>().asked = owner;
}

/// Whether the open menu is that of the element `id`.
pub fn held(id: &str, cx: &App) -> bool {
    let menus = cx.try_global::<Menus>();
    menus.is_some_and(|menus| menus.open.as_ref().is_some_and(|(open, _)| open == id))
}

/// Tells where the element `id` is, whose child it is, while the open menu is its own.
pub fn stand(id: &str, cx: &App) -> Option<AnyElement> {
    let (_, stood) = cx.try_global::<Menus>()?.open.as_ref().filter(|(open, _)| open == id)?;
    let stood = stood.clone();
    let tell = canvas(move |bounds, _, _| stood.set(Some(bounds)), |_, (), _, _| {});
    Some(tell.absolute().top_0().left_0().size_full().into_any_element())
}

/// What the root does with a menu.
#[derive(Clone, Debug)]
pub enum MenuEvent {
    /// The row with this id was chosen.
    Chosen(String),
    Closed,
    /// The right button went down beside it, where another menu may be.
    Elsewhere(MouseDownEvent),
}

/// The open menu.
pub struct MenuView {
    /// What it is a menu of, for who does not see it.
    name: SharedString,
    items: Vec<PaletteItem>,
    marked: usize,
    owner: Option<Owner>,
    /// Where the pointer opened it.
    at: Option<Point<Pixels>>,
    /// Where the right button that opened it went down, until it is let go.
    pressed: Option<Point<Pixels>>,
    /// Where the owner stood when it was last drawn, and whether it was drawn in this frame.
    stood: Stood,
    place: Option<Bounds<Pixels>>,
    window: Size<Pixels>,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

impl EventEmitter<MenuEvent> for MenuView {}

impl Focusable for MenuView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl MenuView {
    /// The menu `name` of `items`, with row `marked` marked, for `owner`.
    pub fn new(
        name: &str,
        items: Vec<PaletteItem>,
        marked: usize,
        owner: Option<Owner>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MenuView {
        let pointer = !window.last_input_was_keyboard() && !owner.as_ref().is_some_and(|owner| owner.under);
        let at = pointer.then(|| window.mouse_position());
        let stood = Stood::default();
        let open = owner.as_ref().map(|owner| (owner.id.clone(), stood.clone()));
        cx.default_global::<Menus>().open = open;
        cx.observe_window_activation(window, |_, window, cx| {
            if !window.is_window_active() {
                cx.emit(MenuEvent::Closed);
            }
        })
        .detach();
        MenuView {
            name: name.to_owned().into(),
            items,
            marked,
            owner,
            at,
            pressed: at,
            stood,
            place: None,
            window: window.viewport_size(),
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
        }
    }

    pub fn items(&self) -> &[PaletteItem] {
        &self.items
    }

    /// The row Enter takes.
    pub fn marked(&self) -> usize {
        self.marked
    }

    /// Whether it hangs under, or was asked for at, the element `id`.
    pub fn is_of(&self, id: &str) -> bool {
        self.owner.as_ref().is_some_and(|owner| owner.id == id)
    }

    pub fn owner(&self) -> Option<&Owner> {
        self.owner.as_ref()
    }

    /// The rows changed while it is open; the mark stays with its row.
    pub fn set_items(&mut self, items: Vec<PaletteItem>, cx: &mut Context<Self>) {
        let marked = self.items.get(self.marked).map(|item| item.id.clone());
        let at = marked.and_then(|id| items.iter().position(|item| item.id == id));
        self.marked = at.unwrap_or(0);
        self.items = items;
        cx.notify();
    }

    fn choose(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(item) = self.items.get(at) {
            cx.emit(MenuEvent::Chosen(item.id.to_string()));
        }
    }

    fn mark(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.marked != at {
            self.marked = at;
            cx.notify();
        }
    }

    /// A key while it is open: everything but a chord is the menu's. False for that.
    pub fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let stroke = &event.keystroke;
        let label = |at: usize| self.items[at].title.as_ref();
        let plain = !stroke.modifiers.modified();
        match press(self.items.len(), label, self.marked, &stroke.key, plain) {
            None => return false,
            Some(Press::To(at)) => {
                self.scroll.scroll_to_item(at);
                self.mark(at, cx);
            }
            // A held key is one press.
            Some(Press::Choose) if event.is_held => {}
            Some(Press::Choose) => self.choose(self.marked, cx),
            Some(Press::Close | Press::Leave) => cx.emit(MenuEvent::Closed),
            Some(Press::Stay) => {}
        }
        true
    }

    /// The right button is let go over row `at`: chosen if it went down elsewhere, or came here with it.
    fn released(&mut self, at: usize, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let far = |from: Point<Pixels>| {
            let by = event.position - from;
            f32::from(by.x).hypot(f32::from(by.y)) > SLIDE
        };
        if self.pressed.take().is_none_or(far) {
            self.choose(at, cx);
        }
    }

    fn row(&self, at: usize, item: &PaletteItem, cx: &mut Context<Self>) -> AnyElement {
        let id = format!("menu.row:{}", item.id);
        let marked = at == self.marked;
        let name = div().min_w_0().truncate().child(item.title.to_string());
        let second = item.second.as_ref().map(|line| {
            let line = div()
                .truncate()
                .text_size(px(SMALL_TEXT))
                .text_color(theme::MUTED)
                .font(mono_font(false))
                .child(line.text.to_string());
            ui_id(line, format!("menu.row.second:{}", item.id))
        });
        let described = item.second.as_ref().map(|line| line.text.to_string());
        let described = described.or_else(|| item.end.as_ref().map(ToString::to_string));
        let chord = item.chord.map(|chord| SharedString::from(chord.to_string()));
        let end = match (&chord, &item.end) {
            (Some(chord), _) => Some(chord.clone().into_any_element()),
            (None, Some(end)) if item.counted => Some(ahead_behind(end.to_string()).into_any_element()),
            (None, Some(end)) => Some(end.to_string().into_any_element()),
            (None, None) => None,
        };
        let end = end.map(|end| {
            let end = div()
                .flex_none()
                .text_size(px(SMALL_TEXT))
                .text_color(theme::MUTED)
                .child(end);
            ui_id(end, format!("menu.row.end:{}", item.id))
        });
        let lead = match &item.lead {
            Lead::Icon(asset) => Some(icon(*asset, ICON, theme::MUTED).into_any_element()),
            Lead::Own(asset, style) => Some(tab_icon(*asset, style, theme::MUTED).into_any_element()),
            Lead::Blank => Some(div().flex_none().size(px(ICON)).into_any_element()),
            Lead::None | Lead::Status(_) | Lead::Found { .. } => None,
        };
        let role = match item.checked {
            Some(_) => Role::MenuItemRadio,
            None => Role::MenuItem,
        };
        let check = (item.checked == Some(true)).then(|| {
            let check = icon(Icon::Check, ICON, theme::MUTED).into_any_element();
            ui_id(div().flex_none().child(check), format!("menu.row.check:{}", item.id))
        });
        let row = pick_list::row(&id, role, marked)
            .h(px(row_height(item)))
            .when(!item.muted.is_empty(), |d| d.text_color(theme::MUTED))
            .aria_label(SharedString::from(item.title.to_string()))
            .when_some(described, |d, more| d.aria_description(SharedString::from(more)))
            .when_some(chord, |d, chord| d.aria_keyshortcuts(chord))
            .children(lead)
            .child(div().flex_1().min_w_0().flex().flex_col().child(name).children(second))
            .children(end)
            .children(check)
            .when_some(item.checked, |d, checked| d.aria_toggled(checked.into()))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.mark(at, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.choose(at, cx);
            }))
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                    cx.stop_propagation();
                    this.released(at, event, cx);
                }),
            );
        ui_id(row, id).into_any_element()
    }

    /// How wide and high the frame around the rows wants to be.
    fn wants(&self, window: &Window) -> (f32, f32) {
        let width = |item: &PaletteItem| {
            let second = item
                .second
                .as_ref()
                .map_or(0.0, |line| text_width(window, &line.text, SMALL_TEXT));
            let lead = if item.lead == Lead::None { 0.0 } else { ICON + GAP };
            let chord = item.chord.map(|chord| chord.to_string());
            let end = chord.as_deref().or(item.end.as_deref());
            let end = end.map_or(0.0, |end| END_GAP + text_width(window, end, SMALL_TEXT));
            let check = if item.checked.is_some() { END_GAP + ICON } else { 0.0 };
            check + lead + text_width(window, &item.title, TEXT).max(second) + end
        };
        let widest = self.items.iter().map(width).fold(0.0, f32::max);
        let width = widest.ceil() + 2.0 * (PADDING_X + theme::HAIRLINE);
        let rows = self.items.iter().map(row_height).sum();
        (width.clamp(MIN_WIDTH, MAX_WIDTH), pick_list::height(rows))
    }
}

fn row_height(item: &PaletteItem) -> f32 {
    if item.second.is_some() { TWO_LINES } else { ROW_HEIGHT }
}

impl Render for MenuView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        if self.window != size {
            // It would stand elsewhere.
            cx.emit(MenuEvent::Closed);
        }
        let wanted = self.wants(window);
        let items = std::mem::take(&mut self.items);
        let rows: Vec<AnyElement> = items
            .iter()
            .enumerate()
            .map(|(at, item)| self.row(at, item, cx))
            .collect();
        self.items = items;
        let (at, stood, before) = (self.at, self.stood.clone(), self.place);
        let (scroll, name) = (self.scroll.clone(), self.name.clone());
        let (weak, owned) = (cx.weak_entity(), self.owner.is_some());
        let size = size.map(f32::from);
        // Drawn after everything else, so that the owner has said where it is.
        let list = container_query(move |_, window, cx| {
            let now = stood.take();
            if now != before {
                let gone = owned && now.is_none() && before.is_some();
                window.defer(cx, move |_, cx| {
                    // The menu may be gone by itself.
                    let _ = weak.update(cx, |this, cx| {
                        this.place = now;
                        if gone {
                            cx.emit(MenuEvent::Closed);
                        }
                    });
                });
            }
            let anchor = match (at, now.or(before)) {
                (Some(at), _) => Anchor::Point(at.x.into(), at.y.into()),
                (None, Some(of)) => Anchor::Below([of.left(), of.top(), of.right(), of.bottom()].map(f32::from)),
                // The keyboard asked for it, and what it belongs to is out of sight.
                (None, None) => Anchor::Point((size.width - wanted.0) / 2.0, (size.height - wanted.1) / 2.0),
            };
            let place = place(anchor, wanted, (size.width, size.height));
            pick_list::list("menu", (Role::Menu, name), rows, place, &scroll, window)
        });
        let away = cx.listener(|_, event: &MouseDownEvent, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
            cx.emit(match event.button {
                MouseButton::Right => MenuEvent::Elsewhere(event.clone()),
                _ => MenuEvent::Closed,
            });
        });
        let layer = pick_list::layer("menu.layer", size)
            .track_focus(&self.focus)
            .on_any_mouse_down(away)
            .on_mouse_up(MouseButton::Right, cx.listener(|this, _, _, _| this.pressed = None))
            .child(list);
        pick_list::over(ui_id(layer, "menu.layer"))
    }
}

/// The menu is gone: nothing is its own any more.
pub fn closed(cx: &mut App) {
    cx.default_global::<Menus>().open = None;
}
