//! The pages of a PDF, one below the other: white on the black page, as sharp as the screen.

use super::*;
use crate::vm::files::pages::Pages;
use crate::vm::metrics::WHEEL_LINES_PER_NOTCH;

const OPEN: &str = "file.open_editor";
const OPEN_LABEL: &str = "Open it in its own program";
/// Of a view one page of the keys goes on.
const PAGE_KEEPS: f32 = 48.0;
const STEP: f32 = 60.0;

impl FilesPage {
    /// Whether the pages of a PDF are what stands here.
    pub fn has_pages(&self, cx: &App) -> bool {
        self.look(cx) == Look::Pages
    }

    pub(super) fn pages(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut Pages)) {
        self.hub
            .update(cx, |hub, cx| hub.act(cx, |files, _| files.pages_mut().map(act)));
    }

    /// Up or down by `pages` views.
    pub(super) fn leaf(&self, pages: f32, cx: &mut Context<Self>) {
        self.pages(cx, |all| {
            all.scroll_by(pages * (all.height() - PAGE_KEEPS).max(PAGE_KEEPS))
        });
    }

    /// Larger by `steps`, or as wide as fits, about the pointer or the top of the view.
    pub fn zoom_pages(&mut self, steps: Option<i32>, pointed: bool, cx: &mut Context<Self>) {
        let bounds = self.scroll.viewport();
        let middle = f32::from(bounds.size.width) / 2.0;
        let at = self.pointer.filter(|_| pointed).map_or((middle, 0.0), |at| {
            (f32::from(at.x - bounds.left()), f32::from(at.y - bounds.top()))
        });
        self.pages(cx, |pages| match steps {
            Some(steps) => pages.zoom_by(steps, at),
            None => pages.zoom_whole(at),
        });
    }

    pub(super) fn wheel_pages(&mut self, x: f32, y: f32, event: &ScrollEvent, cx: &mut Context<Self>) {
        if event.modifiers.control {
            self.pointer = Some(event.position);
            let steps = self
                .zooming
                .push(y / self.measure.map_or(1.0, |m| m.line * WHEEL_LINES_PER_NOTCH));
            if steps != 0 {
                self.zoom_pages(Some(steps), true, cx);
            }
            return;
        }
        self.pages(cx, |pages| {
            pages.scroll_by(-y);
            pages.scroll_left(-x);
        });
    }

    /// True when the key means something here.
    pub(super) fn pages_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        if m.alt || m.platform || (m.control && !matches!(key, "home" | "end")) {
            return false;
        }
        match key {
            "escape" => self.hub.update(cx, |_, cx| cx.emit(HubEvent::Back)),
            "up" => self.pages(cx, |pages| pages.scroll_by(-STEP)),
            "down" => self.pages(cx, |pages| pages.scroll_by(STEP)),
            "left" => self.pages(cx, |pages| pages.scroll_left(-STEP)),
            "right" => self.pages(cx, |pages| pages.scroll_left(STEP)),
            "pageup" => self.leaf(-1.0, cx),
            "pagedown" => self.leaf(1.0, cx),
            "space" => self.leaf(if m.shift { -1.0 } else { 1.0 }, cx),
            "home" => self.to_end(false, cx),
            "end" => self.to_end(true, cx),
            _ => return false,
        }
        true
    }

    pub(super) fn papers(
        &mut self,
        (width, height): (f32, f32),
        moved: Option<f32>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let device = window.scale_factor();
        let pixels = |length: f32| (length * device).round();
        let laid = self.hub.update(cx, |hub, cx| {
            let pages = hub.lay_out_pages()?;
            pages.set_room(width, height);
            if let Some(to) = moved {
                pages.scroll_to(f64::from(to));
            }
            let seen = pages.seen();
            let next = seen.last().map_or(0, |last| last.page + 1);
            let next = pages.width(next).map(|width| (next, width));
            let wanted = seen.iter().map(|seen| (seen.page, seen.width)).chain(next);
            let wanted = wanted
                .map(|(page, width)| (page, pixels(width).max(1.0) as u32))
                .collect();
            let place = (pages.furthest() as f32, pages.position() as f32);
            hub.want_sheets(wanted, cx);
            Some((seen, place))
        });
        let Some((seen, (max, offset))) = laid else {
            return div().into_any_element();
        };
        self.scroll.0.set(Scrolling {
            viewport: self.scroll.viewport(),
            max,
            offset,
            to: None,
        });
        let hub = self.hub.read(cx);
        let sheets = seen.into_iter().map(|seen| {
            // On whole pixels of the screen, else the text is blurred.
            let on = |length: f32| px(pixels(length) / device);
            let sheet = div()
                .absolute()
                .left(on(seen.x))
                .top(on(seen.y))
                .w(on(seen.width))
                .h(on(seen.height))
                .bg(look::PAPER);
            let sheet = match hub.sheet(seen.page) {
                Some(Ok(image)) => sheet.child(img(image).size_full()),
                Some(Err(why)) => sheet
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(look::ROW_TEXT))
                    .text_color(theme::BG)
                    .child(format!("Page {} is not shown: {why}", seen.page + 1)),
                None => sheet,
            };
            ui_id(sheet, format!("page.sheet:{}", seen.page + 1))
        });
        let area = div()
            .id("page.sheets")
            .relative()
            .size_full()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                }),
            )
            .child(self.pages_canvas(cx))
            .children(sheets.collect::<Vec<_>>());
        ui_id(area, "page.sheets").into_any_element()
    }

    /// Where the pages are, and where the pointer is on them.
    fn pages_canvas(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (scroll, page) = (self.scroll.clone(), cx.entity());
        canvas(
            move |bounds, _, _| {
                let now = scroll.0.get();
                scroll.0.set(Scrolling {
                    viewport: bounds,
                    ..now
                });
            },
            move |bounds, (), window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let at = bounds.contains(&event.position).then_some(event.position);
                        page.update(cx, |page, _| page.pointer = at);
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }

    /// Below the line that says why a PDF is not shown: the way to the system's program for it, which a server does not have.
    pub(super) fn open_elsewhere(
        &self,
        m: &Measure,
        note: f32,
        zoom: ZoomStep,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.hub.read(cx).files().paper_failed() || self.reading.on_server() {
            return None;
        }
        let link = div()
            .id("page.open")
            .role(Role::Link)
            .aria_label(OPEN_LABEL)
            .absolute()
            .top(px(note))
            .left(px(m.code))
            .cursor(CursorStyle::PointingHand)
            .text_size(px(zoom.scaled(look::SMALL_TEXT)))
            .text_color(theme::FG)
            .underline()
            .hover(|d| d.text_color(theme::FG_STRONG))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.hub.update(cx, |_, cx| cx.emit(HubEvent::Run(OPEN)));
            }))
            .child(OPEN_LABEL);
        Some(ui_id(link, "page.open").into_any_element())
    }
}
