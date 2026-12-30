//! A file that is shown as what its code is for: a Markdown text, a diagram, or the drawing of an SVG. The text is laid out and painted by
//! [`markdown`]; here is what the pointer and the keys do to it, and where its links lead.

use gpui::{Anchor, AnyView, HitboxBehavior, Modifiers, anchored, deferred, point};

use super::*;
use crate::svg::Fit;
use crate::ui::animation;
use crate::ui::files::pictures::Want;
use crate::ui::markdown::{self, Drawing, GROUND, Named, Scene, Shown, Sizes, Under};
use crate::ui::tabs::link_tooltip;
use crate::vm::files::compare::Of;
use crate::vm::files::goes::{self, Goes};
use crate::vm::links;
use crate::vm::markdown::view::View;
use crate::vm::metrics::TERMINAL_FONT_PX;

/// Device pixels a picture is made high at most.
const HIGH_MAX: u32 = 8_192;
/// Between a link and its tooltip, and the room one needs below.
const TIP_GAP: f32 = 4.0;
const TIP_ROOM: f32 = 64.0;

/// What the page keeps of a text between two frames.
#[derive(Default)]
pub(super) struct Reading {
    drawing: Drawing,
    /// What the last frame shows.
    scene: Rc<Scene>,
    /// The link under the pointer, and its tooltip.
    over: Option<(u32, Option<AnyView>)>,
    /// Ctrl is down, with which an address opens.
    ctrl: bool,
    /// The button went down on this link.
    pressed: Option<u32>,
    /// The name of the server the file is on.
    server: Option<String>,
}

impl Reading {
    pub(super) fn on_server(&self) -> bool {
        self.server.is_some()
    }
}

impl FilesPage {
    pub(super) fn look(&self, cx: &App) -> Look {
        self.hub.read(cx).files().look()
    }

    pub(super) fn turn_look(&self, cx: &mut Context<Self>) {
        self.hub.update(cx, |_, cx| cx.emit(HubEvent::Run(LOOK)));
    }

    /// The files are on the server of this name.
    pub fn set_server(&mut self, server: Option<String>) {
        self.reading.server = server;
    }

    fn path(&self, cx: &App) -> Option<String> {
        match self.hub.read(cx).files().page()? {
            Page::File(path) => Some(path.clone()),
            Page::Changes => None,
        }
    }

    pub(super) fn text(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut View)) {
        self.hub
            .update(cx, |hub, cx| hub.act(cx, |files, _| act(&mut files.shown.text)));
    }

    /// Up or down by `pages` views.
    pub(super) fn read_on(&self, pages: f32, cx: &mut Context<Self>) {
        let line = markdown::look::LINE * self.measure.map_or(1.0, |m| m.font / TERMINAL_FONT_PX);
        self.text(cx, |text| {
            let page = (text.height() - KEEP_LINES * line).max(line);
            text.scroll_by(pages * page);
        });
    }

    /// The line of the source under the pointer, else of the first block in sight.
    pub(super) fn text_line(&self, cx: &App) -> u32 {
        if self.look(cx) == Look::Table {
            return self.hub.read(cx).files().shown.table.line();
        }
        let text = &self.hub.read(cx).files().shown.text;
        let under = self.pointer.and_then(|at| self.under(at));
        let block = under.and_then(|under| text.page().blocks.get(under.pos.block));
        block.map_or(text.line(), |block| block.line)
    }

    fn under(&self, at: Point<Pixels>) -> Option<Under> {
        let origin = self.scroll.viewport().origin;
        self.reading
            .scene
            .under(f32::from(at.x - origin.x), f32::from(at.y - origin.y))
    }

    /// Where link `link` of the text leads.
    fn goes(&self, link: u32, cx: &App) -> Goes {
        let to = self
            .hub
            .read(cx)
            .files()
            .shown
            .text
            .page()
            .links
            .get(link as usize)
            .cloned();
        match (to, self.path(cx)) {
            (Some(to), Some(path)) => goes::link(&to, &path),
            _ => Goes::Nowhere,
        }
    }

    // What is drawn.

    pub(super) fn read_text(
        &mut self,
        (width, height): (f32, f32),
        cell: &CellMetrics,
        moved: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(path) = self.path(cx) else {
            return div().into_any_element();
        };
        let leading = (look::LEADING * cell.size_px / TERMINAL_FONT_PX * cell.scale).round();
        let sizes = Sizes {
            scale: cell.size_px / TERMINAL_FONT_PX,
            code: cell.size_px,
            advance: cell.cell_width(),
            code_line: (cell.height as f32 + leading) / cell.scale,
        };
        let hovered = self.reading.over.as_ref().map(|(link, _)| *link);
        let drawing = &mut self.reading.drawing;
        let (scene, most, offset) = held(&self.hub, cx, |hub, _| {
            hub.lay_out_text(|text, shown| {
                if let Some(to) = moved {
                    text.scroll_to(f64::from(to));
                }
                let picture = |picture: &crate::vm::markdown::Picture| {
                    goes::picture(&picture.src, &path).map_or(Shown::Missing, |path| shown(&Of::Path(path)).0)
                };
                let look = markdown::Look {
                    sizes,
                    picture: &picture,
                    diagram: &|number| shown(&Of::Diagram(number)),
                    ink: look::ink,
                    found: theme::INPUT_SELECTION,
                    hovered,
                };
                let scene = drawing.lay_out(text, (width, height), &look, window);
                (scene, text.furthest() as f32, text.position() as f32)
            })
        });
        self.scroll.0.set(Scrolling {
            viewport: self.scroll.viewport(),
            max: most,
            offset,
            to: None,
        });
        let device = window.scale_factor();
        let own = |least: f32| {
            Want::Own(Fit {
                scale: sizes.scale * device,
                least,
                width: (scene.width * device).ceil() as u32,
                height: HIGH_MAX,
            })
        };
        let want = |(named, wide): &(Named, Option<f32>)| {
            let width = wide.map(|wide| Want::Width((wide * device).round().max(1.0) as u32));
            let (of, least) = match named {
                Named::Picture(src) => (Of::Path(goes::picture(src, &path)?), 0.0),
                Named::Diagram(number) => (Of::Diagram(*number), markdown::look::DIAGRAM),
            };
            Some((of, width.unwrap_or(own(least))))
        };
        let wanted: Vec<(Of, Want)> = scene.wanted.iter().filter_map(want).collect();
        held(&self.hub, cx, |hub, cx| hub.want_pictures(wanted, cx));
        self.reading.scene = Rc::new(scene);
        let hand = hovered.is_some_and(|link| match self.goes(link, cx) {
            Goes::Web(_) => self.reading.ctrl,
            Goes::Nowhere => false,
            _ => true,
        });
        let area = div()
            .id("page.text")
            .size_full()
            .cursor(if hand {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_text))
            .on_modifiers_changed(cx.listener(|this, event: &gpui::ModifiersChangedEvent, _, cx| {
                this.hold(event.modifiers, cx);
            }))
            .child(self.text_canvas(cx));
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(ui_id(area, "page.text"))
            .children(self.link_tip(window, cx))
            .into_any_element()
    }

    fn text_canvas(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (scroll, scene, page) = (self.scroll.clone(), Rc::clone(&self.reading.scene), cx.entity());
        let hub = self.hub.clone();
        let movers = Rc::clone(&scene);
        canvas(
            move |bounds, window, _| {
                let now = scroll.0.get();
                scroll.0.set(Scrolling {
                    viewport: bounds,
                    ..now
                });
                // Where a click stops and starts a picture.
                let at = |(moving, place)| (moving, window.insert_hitbox(place, HitboxBehavior::Normal));
                movers.moving(bounds).map(at).collect::<Vec<_>>()
            },
            move |bounds, movers, window, cx| {
                guarded(&hub, window, cx, |window, cx| scene.paint(bounds, window, cx));
                for (moving, hitbox) in &movers {
                    animation::clicks(moving, hitbox, window, cx);
                }
                // Heard in the whole window: the pointer may leave the text with the button down.
                let (moved, up, left) = (page.clone(), page.clone(), page);
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let inside = bounds.contains(&event.position);
                        moved.update(cx, |page, cx| page.move_over_text(event, inside, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        up.update(cx, |page, cx| page.release_text(event, cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseExitEvent, _, _, cx| {
                    left.update(cx, |page, cx| {
                        page.pointer = None;
                        page.hover(None, cx);
                    });
                });
            },
        )
        .size_full()
    }

    /// The address under the pointer and how it opens, below it, or above it near the bottom of the window.
    fn link_tip(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (link, _) = self.reading.over.as_ref()?;
        let Goes::Web(address) = self.goes(*link, cx) else {
            return None;
        };
        if self.selecting || self.covered {
            return None;
        }
        let at = self.pointer?;
        let server = self.reading.server.as_deref();
        let (_, tip) = self.reading.over.as_mut()?;
        let tip = tip.get_or_insert_with(|| {
            let refused = server.and_then(|server| links::refused(&address, server));
            let hint = refused.unwrap_or_else(|| links::OPEN_HINT.to_owned());
            link_tooltip(Some(links::told(&address)), hint, cx)
        });
        let line = px(markdown::look::LINE / 2.0 + TIP_GAP);
        let above = window.viewport_size().height - at.y < px(TIP_ROOM);
        let (anchor, y) = if above {
            (Anchor::BottomLeft, at.y - line)
        } else {
            (Anchor::TopLeft, at.y + line)
        };
        let tip = anchored()
            .anchor(anchor)
            .position(point(at.x, y))
            .snap_to_window()
            .child(tip.clone());
        Some(deferred(tip).with_priority(1).into_any_element())
    }

    /// The drawing of an SVG, in its own size where there is room.
    pub(super) fn drawing(
        &mut self,
        (width, height): (f32, f32),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(path) = self.path(cx) else {
            return div().into_any_element();
        };
        let device = window.scale_factor();
        let room = |ground: bool| {
            let around = 2.0 * (look::PADDING + if ground { markdown::look::GROUND } else { 0.0 });
            ((width - around).max(1.0), (height - around).max(1.0))
        };
        let of = Of::Path(path);
        let shown = self.hub.read(cx).shown_picture(&of);
        let (want, drawn) = match shown {
            Shown::Ready {
                image, size, ground, ..
            } => {
                let (wide, high) = room(ground);
                let part = (wide / size.0).min(high / size.1).min(1.0);
                let (wide, high) = (size.0 * part, size.1 * part);
                let want = Want::Width((wide * device).round().max(1.0) as u32);
                (want, Some((image, wide, high, ground)))
            }
            _ => {
                let (wide, high) = room(false);
                let fit = Fit {
                    scale: device,
                    least: 0.0,
                    width: (wide * device) as u32,
                    height: (high * device) as u32,
                };
                (Want::Own(fit), None)
            }
        };
        held(&self.hub, cx, |hub, cx| hub.want_pictures(vec![(of, want)], cx));
        let drawn = drawn.map(|(image, wide, high, ground)| {
            let picture = ui_id(img(image).w(px(wide)).h(px(high)), "page.picture");
            let frame = div().when(ground, |d| {
                d.p(px(markdown::look::GROUND))
                    .bg(GROUND)
                    .rounded(px(theme::RADIUS_MAX))
            });
            ui_id(frame.child(picture), "page.drawing")
        });
        let page = div().size_full().flex().items_center().justify_center();
        page.children(drawn).into_any_element()
    }

    // The pointer.

    fn move_over_text(&mut self, event: &MouseMoveEvent, inside: bool, cx: &mut Context<Self>) {
        // Under a menu it stays where that was opened.
        if self.covered {
            return;
        }
        self.pointer = inside.then_some(event.position);
        self.reading.ctrl = event.modifiers.control;
        if self.selecting && event.pressed_button == Some(MouseButton::Left) {
            return self.select_text(event.position, cx);
        }
        self.selecting = false;
        let link = self.pointer.and_then(|at| self.under(at)?.link);
        self.hover(link, cx);
    }

    fn hover(&mut self, link: Option<u32>, cx: &mut Context<Self>) {
        if self.reading.over.as_ref().map(|(over, _)| *over) != link {
            self.reading.over = link.map(|link| (link, None));
            cx.notify();
        }
    }

    fn hold(&mut self, modifiers: Modifiers, cx: &mut Context<Self>) {
        if self.reading.ctrl != modifiers.control {
            self.reading.ctrl = modifiers.control;
            cx.notify();
        }
    }

    fn select_text(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let bounds = self.scroll.viewport();
        // Beyond an end the text comes after the pointer.
        let over = f32::from((at.y - bounds.bottom()).max(px(0.0)) + (at.y - bounds.top()).min(px(0.0)));
        let inside = at.y.clamp(bounds.top(), (bounds.bottom() - px(1.0)).max(bounds.top()));
        let to = self.under(Point::new(at.x, inside));
        self.text(cx, |text| {
            if over != 0.0 {
                text.scroll_by(over);
            }
            if let Some(to) = to {
                text.extend(to.pos);
            }
        });
    }

    fn press_text(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let m = event.modifiers;
        let under = self.under(event.position);
        self.reading.pressed = under
            .as_ref()
            .and_then(|under| under.link)
            .filter(|_| event.click_count == 1);
        // With Ctrl an address opens and nothing is selected.
        if links::wanted(m.control, m.shift, m.alt, m.platform) && self.reading.pressed.is_some() {
            return;
        }
        let clicks = event.click_count;
        self.selecting = under.is_some() && clicks == 1;
        self.text(cx, |text| match under {
            Some(under) if clicks == 1 && m.shift => text.extend(under.pos),
            Some(under) if clicks == 1 => text.press(under.pos),
            Some(Under {
                diagram: Some((from, to)),
                ..
            }) => text.select_between(from, to),
            Some(under) => text.select(under.pos, clicks > 2),
            None => text.deselect(),
        });
    }

    fn release_text(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let selected = std::mem::take(&mut self.selecting) && self.selection(cx).is_some();
        let Some(link) = self.reading.pressed.take().filter(|_| !selected) else {
            return;
        };
        if self.under(event.position).and_then(|under| under.link) != Some(link) {
            return;
        }
        let m = event.modifiers;
        let goes = self.goes(link, cx);
        let opens = match &goes {
            Goes::Web(_) => links::wanted(m.control, m.shift, m.alt, m.platform),
            Goes::Nowhere => false,
            _ => true,
        };
        if opens {
            self.hub.update(cx, |_, cx| cx.emit(HubEvent::Follow(goes)));
        }
    }

    pub(super) fn scroll_text(&mut self, x: f32, y: f32, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.look(cx) == Look::Table {
            return self.scroll_table(x, y, cx);
        }
        let wide = self.reading.scene.wide(f32::from(at.y - self.scroll.viewport().top()));
        self.text(cx, |text| {
            text.scroll_by(-y);
            if let Some((first, most)) = wide.filter(|_| x != 0.0) {
                text.scroll_left(first, -x, most);
            }
        });
    }

    // The keys.

    pub(super) fn reading_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.look(cx) == Look::Table {
            return self.table_key(event, window, cx);
        }
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let line = STEP_LINES * markdown::look::LINE * self.measure.map_or(1.0, |m| m.font / TERMINAL_FONT_PX);
        let aside = |by: f32, this: &Self, cx: &mut Context<Self>| {
            let all = this.reading.scene.all_wide();
            let by = by * STEP_COLUMNS * this.measure.map_or(1.0, |m| m.advance);
            this.text(cx, |text| {
                all.iter().for_each(|(first, most)| text.scroll_left(*first, by, *most))
            });
        };
        if m.control && !m.alt && !m.shift {
            match key {
                "a" => self.text(cx, View::select_all),
                "c" => {
                    self.copy(cx);
                }
                "home" => self.to_end(false, cx),
                "end" => self.to_end(true, cx),
                _ => return,
            }
        } else if m.control || m.alt || m.platform {
            return;
        } else {
            match key {
                "escape" => self.hub.update(cx, |_, cx| cx.emit(HubEvent::Back)),
                LOOK_KEY if !m.shift => self.turn_look(cx),
                "up" => self.text(cx, |text| text.scroll_by(-line)),
                "down" => self.text(cx, |text| text.scroll_by(line)),
                "left" => aside(-1.0, self, cx),
                "right" => aside(1.0, self, cx),
                "pageup" => self.page_by(-1.0, cx),
                "pagedown" => self.page_by(1.0, cx),
                "space" => self.page_by(if m.shift { -1.0 } else { 1.0 }, cx),
                "home" => self.to_end(false, cx),
                "end" => self.to_end(true, cx),
                // Its lines are commented on in the code.
                "c" | "n" => {
                    if !self.comment_key(event, window, cx) {
                        return;
                    }
                }
                _ => return,
            }
        }
        cx.stop_propagation();
    }
}
