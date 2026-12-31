//! zookeepr's own notifications: one small window at the lower right of the screen, that comes with the first and goes with
//! the last (AC-NOTIF-27 to 29), on the display he works on when a new one comes. It never takes the focus. What stands, how long and how large it is decides `vm/notices.rs`;
//! what one looks like is the panel's (`ui/agents/attention.rs`).
//!
//! [`Notices`] lives as long as the app, without a window most of the time. The app's owner opens the window
//! ([`NoticesEvent::Open`], `ui/tray.rs`): from the tray the app has no connection to the display before.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, ClickEvent, Context, Entity, EventEmitter, Global,
    InteractiveElement as _, IntoElement, LineFragment, MouseDownEvent, ParentElement as _, Pixels, PlatformDisplay,
    Render, Role, SharedString, Size, StatefulInteractiveElement as _, Styled as _, Task, Window,
    WindowBackgroundAppearance, WindowBounds, WindowId, WindowKind, WindowOptions, div, point,
    prelude::FluentBuilder as _, px, size,
};

use crate::icons::Icon;
use crate::tray_sys::{Sink, TrayEvent};
use crate::ui::clock::WallClock;
use crate::ui::root::Toasts;
use crate::ui::test_ids::ui_id;
use crate::ui::theme::Hairlines as _;
use crate::ui::{button, fonts, own_icon, press, status, tabs, theme};
use crate::vm::attention::Toast;
use crate::vm::display::{Desktop, Display};
use crate::vm::new_worktree::age;
use crate::vm::notices::{self, Notice, Stack};

const TEXT_SIZE: f32 = 13.0;
const SMALL_SIZE: f32 = 12.0;
const TITLE_WEIGHT: u16 = 500;
/// How much of a line the counting of a message's lines leaves free: it does not know kerning.
const SLACK: f32 = 2.0;
/// `copy.notice_close`.
const CLOSE: &str = "Close";

/// What the computer says, asked off the UI thread, and who is told of a click.
#[derive(Clone)]
pub struct Desk {
    /// Whether the user may be told something now ([`crate::sound_sys::free`]).
    pub free: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Whether nobody sits at the computer ([`crate::sound_sys::away`]).
    pub away: Arc<dyn Fn() -> bool + Send + Sync>,
    /// On what he works, where the system says it ([`crate::display_sys::desktop`]).
    pub desktop: Arc<dyn Fn() -> Option<Desktop> + Send + Sync>,
    pub click: Sink,
}

pub enum NoticesEvent {
    /// Asks for the window.
    Open,
    /// None came of it.
    NoWindow,
}

#[derive(Default)]
enum Place {
    #[default]
    None,
    Opening,
    /// Since when.
    Open(AnyWindowHandle, u64),
    /// The system took it while some stand: a display that is gone took it along.
    Lost,
}

/// A window that the system takes sooner than that says that there is no place for one; after so many the desktop shows them.
const SHORT_MS: u64 = 5_000;
const TRIES: u8 = 3;
/// How long after its window was taken the next one is tried, and after which what the system says of its displays is final.
const SETTLED: Duration = Duration::from_secs(1);

pub struct Notices {
    stack: Stack,
    place: Place,
    /// Where he worked when the last one came, and where the window is.
    here: Option<Display>,
    opened: Option<Display>,
    /// The work area's width where the window is.
    room: f32,
    desk: Desk,
    /// This desktop has no place for the window.
    refused: bool,
    /// The window was the one under the pointer when it was drawn last.
    under: bool,
    /// How many windows in a row the system took at once.
    taken: u8,
    /// Waits to open the next one.
    again: Option<Task<()>>,
    /// Runs while the time of one passes.
    clock: Option<Task<()>>,
}

impl EventEmitter<NoticesEvent> for Notices {}

struct Installed(Entity<Notices>);

impl Global for Installed {}

/// The app's notifications, where it has its own.
pub fn get(cx: &App) -> Option<Entity<Notices>> {
    cx.try_global::<Installed>().map(|installed| installed.0.clone())
}

pub fn install(cx: &mut App, desk: Desk) {
    let notices = cx.new(|_| Notices {
        stack: Stack::default(),
        place: Place::None,
        here: None,
        opened: None,
        room: f32::MAX,
        desk,
        refused: false,
        under: false,
        taken: 0,
        again: None,
        clock: None,
    });
    let weak = notices.downgrade();
    cx.on_window_closed(move |cx, id| {
        let _ = weak.update(cx, |this, cx| this.closed(id, cx));
    })
    .detach();
    let weak = notices.downgrade();
    cx.observe_displays(move |_, cx| {
        let _ = weak.update(cx, |this, cx| this.displays_changed(cx));
    })
    .detach();
    cx.set_global(Installed(notices));
}

/// Whether this desktop has a place for them. GNOME on Wayland gives none to a program.
pub fn possible(cx: &App) -> bool {
    #[cfg(target_os = "linux")]
    if gpui_platform_linux::has_layer_shell() == Some(false) {
        return false;
    }
    get(cx).is_none_or(|notices| !notices.read(cx).refused)
}

/// The window's kind: above the others, without the focus, in no list of windows.
fn kind(cx: &App) -> WindowKind {
    #[cfg(target_os = "linux")]
    if cx.compositor_name() == "Wayland" {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        let edge = px(notices::MARGIN);
        return WindowKind::LayerShell(LayerShellOptions {
            // KDE knows a notification by it.
            namespace: "notification".to_owned(),
            // Below what fills the screen.
            layer: Layer::Top,
            anchor: Anchor::BOTTOM | Anchor::RIGHT,
            margin: Some((edge, edge, edge, edge)),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..LayerShellOptions::default()
        });
    }
    let _ = cx;
    WindowKind::PopUp
}

fn now_ms(cx: &App) -> u64 {
    WallClock::of(cx).unix_ms()
}

impl Notices {
    pub fn stack(&self) -> &Stack {
        &self.stack
    }

    /// Whether it has a window, or waits for one.
    pub fn has_window(&self) -> bool {
        !matches!(self.place, Place::None)
    }

    /// The window, while there is one.
    pub fn window(&self) -> Option<AnyWindowHandle> {
        match self.place {
            Place::Open(window, _) => Some(window),
            _ => None,
        }
    }

    /// Whether anything of it still runs.
    pub fn runs(&self) -> bool {
        self.clock.is_some() || self.has_window()
    }

    /// Shows `toast`, unless a game, a presentation or do not disturb says that now is no time for it.
    pub fn show(&mut self, toast: Toast, cx: &mut Context<Self>) {
        self.stack.ask(toast.id);
        let desk = self.desk.clone();
        let asked = cx.background_spawn(async move {
            let here = (desk.desktop)().and_then(|desktop| desktop.current().cloned());
            ((desk.free)(), (desk.away)(), here)
        });
        cx.spawn(async move |this, cx| {
            let (free, away, here) = asked.await;
            // The app may be gone by now.
            let _ = this.update(cx, |this, cx| {
                if !this.stack.answered(toast.id) || !free {
                    return;
                }
                if here.is_some() || this.stack.is_empty() {
                    this.here = here;
                }
                let now = now_ms(cx);
                this.stack.add(toast, now, now);
                this.stack.look(away, now);
                this.follow(cx);
            });
        })
        .detach();
    }

    /// The toasts `ids` go.
    pub fn take(&mut self, ids: &[u64], cx: &mut Context<Self>) {
        if self.stack.take(ids) {
            self.follow(cx);
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.stack.clear();
        self.follow(cx);
    }

    /// The window and the clock follow what stands.
    fn follow(&mut self, cx: &mut Context<Self>) {
        self.run_clock(cx);
        match self.place {
            Place::None if !self.stack.is_empty() => {
                self.place = Place::Opening;
                cx.emit(NoticesEvent::Open);
            }
            Place::Open(window, _) if !self.stack.is_empty() && self.here != self.opened => {
                // Opened anew there, it has that display's scale and work area from its first frame.
                cx.defer(move |cx| {
                    let _ = cx.update_window(window, |_, window, _| window.remove_window());
                });
                self.under = false;
                self.point(false, cx);
                self.place = Place::Opening;
                cx.emit(NoticesEvent::Open);
            }
            Place::Lost if self.stack.is_empty() => self.no_window(cx),
            Place::Open(window, _) => {
                let size = (!self.stack.is_empty()).then(|| self.size(cx));
                if size.is_none() {
                    self.taken = 0;
                    self.place = Place::None;
                }
                // A click in the window itself brought it here.
                cx.defer(move |cx| {
                    // It may have closed by itself.
                    let _ = cx.update_window(window, |_, window, _| match size {
                        Some(size) => window.resize(size),
                        None => window.remove_window(),
                    });
                });
            }
            _ => {}
        }
        cx.notify();
    }

    /// Window `id` closed. One of ours that still has some to show was taken by the system: they come back in another.
    fn closed(&mut self, id: WindowId, cx: &mut Context<Self>) {
        let now = now_ms(cx);
        let Place::Open(window, since) = self.place else { return };
        if window.window_id() != id {
            return;
        }
        self.place = Place::Lost;
        self.under = false;
        self.stack.hide(true, now);
        self.run_clock(cx);
        self.taken = if now.saturating_sub(since) < SHORT_MS {
            self.taken + 1
        } else {
            0
        };
        if self.taken == TRIES {
            self.give_up(cx);
        } else if !cx.displays().is_empty() {
            self.again = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SETTLED).await;
                let _ = this.update(cx, |this, cx| this.reopen(cx));
            }));
        }
        // Without a display the next one says when ([`Self::displays_changed`]).
    }

    fn reopen(&mut self, cx: &mut Context<Self>) {
        if matches!(self.place, Place::Lost) {
            self.place = Place::None;
            self.follow(cx);
        }
    }

    /// A display came, went or changed. Those that stand on one that is as it was stay there.
    pub fn displays_changed(&mut self, cx: &mut Context<Self>) {
        if !self.has_window() {
            return;
        }
        let desktop = self.desk.desktop.clone();
        self.again = Some(cx.spawn(async move |this, cx| {
            // Panels follow a moment later.
            for wait in [Duration::ZERO, SETTLED] {
                cx.background_executor().timer(wait).await;
                let desktop = desktop.clone();
                let now = cx.background_spawn(async move { desktop() }).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(now) = now
                        && !this.opened.as_ref().is_some_and(|opened| now.has(opened))
                    {
                        this.here = now.current().cloned();
                        if matches!(this.place, Place::Open(..)) {
                            this.follow(cx);
                        }
                    }
                    this.reopen(cx);
                });
            }
        }));
    }

    /// No window comes: nothing holds the display for one.
    fn no_window(&mut self, cx: &mut Context<Self>) {
        self.place = Place::None;
        self.again = None;
        self.stack.hide(false, now_ms(cx));
        cx.emit(NoticesEvent::NoWindow);
    }

    /// Looks again when the first is over; every second while the user is away. Nothing runs without one.
    fn run_clock(&mut self, cx: &mut Context<Self>) {
        let before = now_ms(cx);
        // Whatever sets the clock anew: what has passed is over.
        self.stack.count(before);
        self.clock = self.stack.next_look().map(|wait| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(wait)).await;
                let Ok(away) = this.read_with(cx, |this, _| this.desk.away.clone()) else {
                    return;
                };
                let away = cx.background_spawn(async move { away() }).await;
                let _ = this.update(cx, |this, cx| {
                    let now = now_ms(cx);
                    let gone = this.stack.look(away, now);
                    let aged = |notice: &Notice| age(now, notice.came_ms) != age(before, notice.came_ms);
                    if gone {
                        this.follow(cx);
                    } else {
                        if this.stack.notices().iter().any(aged) {
                            cx.notify();
                        }
                        this.run_clock(cx);
                    }
                });
            })
        });
    }

    /// What GPUI calls the display he works on, and its work area; none where the system chooses.
    fn screen(&self, cx: &App) -> Option<(Rc<dyn PlatformDisplay>, Bounds<Pixels>)> {
        let here = self.here.as_ref()?;
        let screen = cx.find_display(here.id.into()).or_else(|| cx.primary_display())?;
        let logical = f32::from(screen.bounds().size.width) / here.whole as f32;
        let [left, top, right, bottom] = here.work.map(|edge| px(edge as f32 * logical));
        Some((screen, Bounds::from_corners(point(left, top), point(right, bottom))))
    }

    /// Opens the window on the display he works on.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        if self.stack.is_empty() {
            self.no_window(cx);
            return;
        }
        self.opened = self.here.clone();
        let (screen, area) = self.screen(cx).unzip();
        let area = area
            .or_else(|| cx.primary_display().map(|screen| screen.visible_bounds()))
            .unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(720.0))));
        self.room = f32::from(area.size.width);
        let size = self.size(cx);
        let edges = [area.left(), area.top(), area.right(), area.bottom()].map(f32::from);
        let (x, y) = notices::origin(edges, (f32::from(size.width), f32::from(size.height)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(x), px(y)), size))),
            titlebar: None,
            focus: false,
            kind: kind(cx),
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            display_id: screen.map(|screen| screen.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some(crate::ui::window::WINDOW_TITLE.to_owned()),
            ..WindowOptions::default()
        };
        let this = cx.entity();
        let opening = cx.open_window(options, move |_, _| this);
        cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = this.update(cx, |this, cx| match opened {
                Ok(window) => {
                    let now = now_ms(cx);
                    this.place = Place::Open(window.into(), now);
                    this.stack.hide(false, now);
                    this.follow(cx);
                }
                Err(error) => {
                    tracing::warn!("the desktop shows the notifications: {error:#}");
                    #[cfg(target_os = "linux")]
                    if error.is::<gpui::layer_shell::LayerShellNotSupportedError>() {
                        this.refused = true;
                    }
                    this.give_up(cx);
                }
            });
        })
        .detach();
    }

    /// No window came: the desktop shows them.
    pub fn give_up(&mut self, cx: &mut Context<Self>) {
        self.taken = 0;
        for notice in self.stack.notices() {
            Toasts::by_desktop(notice.toast.clone(), cx);
        }
        // One that is still asked about opens the next window.
        self.stack.clear_standing();
        self.clock = None;
        self.no_window(cx);
    }

    /// The pointer is on the window, or left it.
    fn point(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.stack.point(on, now_ms(cx)) {
            self.run_clock(cx);
            cx.notify();
        }
    }

    fn click(&mut self, id: u64, cx: &mut Context<Self>) {
        (self.desk.click)(TrayEvent::Toast(id));
        self.take(&[id], cx);
    }

    /// The width of one, and how many lines the message of `notice` takes in it.
    fn lines(&self, notice: &Notice, width: f32, cx: &App) -> usize {
        let body = notice.toast.card.body.as_str();
        if body.is_empty() {
            return 0;
        }
        let mut wrapper = cx.text_system().line_wrapper(fonts::ui_font(400), px(TEXT_SIZE));
        let room = px(notices::message_width(width) - SLACK);
        let text = [LineFragment::text(body)];
        let breaks = wrapper.wrap_line(&text, room, Default::default());
        (1 + breaks.take(notices::MESSAGE_LINES).count()).min(notices::MESSAGE_LINES)
    }

    fn size(&self, cx: &App) -> Size<Pixels> {
        let (width, _) = notices::window_size(&[], self.room);
        let one = |notice: &Notice| {
            let lines = self.lines(notice, width, cx);
            notices::height(lines, notice.toast.card.place.is_some())
        };
        let heights: Vec<f32> = self.stack.notices().iter().map(one).collect();
        let (width, height) = notices::window_size(&heights, self.room);
        size(px(width), px(height))
    }

    fn notice(&self, notice: &Notice, width: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let card = &notice.toast.card;
        let id = notice.toast.id;
        let lines = self.lines(notice, width, cx);
        let line = || {
            div()
                .h(px(notices::LINE))
                .line_height(px(notices::LINE))
                .flex()
                .items_center()
        };
        let sign = card.sign.map(|sign| {
            let id = format!("notice.sign:{id}");
            ui_id(status::glyph(sign, SharedString::from(id.clone()), cx), id)
        });
        let close = button::glyph(format!("notice.close:{id}"), CLOSE, Icon::Close)
            // The cross itself ends where the texts do.
            .mr(px(-8.0))
            .tooltip(|_, cx| tabs::tooltip(CLOSE, cx))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                cx.stop_propagation();
                // Another one takes its place.
                if press::means(&format!("notice.close:{id}"), event.click_count(), cx) {
                    this.take(&[id], cx);
                }
            }));
        let title = line()
            .gap(px(notices::PART_GAP))
            .child(own_icon::tab_icon(card.program.icon(), &card.style, theme::FG_STRONG))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font(fonts::ui_font(TITLE_WEIGHT))
                    .text_color(theme::FG_STRONG)
                    .child(card.title.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .font(fonts::tabular_font(400))
                    .text_size(px(SMALL_SIZE))
                    .text_color(theme::MUTED)
                    .child(age(now_ms(cx), notice.came_ms)),
            )
            .child(ui_id(close, format!("notice.close:{id}")));
        let message = (lines > 0).then(|| {
            div()
                .mt(px(notices::LINE_GAP))
                .h(px(lines as f32 * notices::LINE))
                .line_height(px(notices::LINE))
                .line_clamp(lines)
                .text_ellipsis()
                .child(card.body.clone())
        });
        let place = card.place.clone().map(|place| {
            div()
                .mt(px(notices::LINE_GAP))
                .h(px(notices::LINE))
                .line_height(px(notices::LINE))
                .truncate()
                .text_size(px(SMALL_SIZE))
                .text_color(theme::MUTED)
                .child(place)
        });
        let whole = div()
            .id(SharedString::from(format!("notice:{id}")))
            // one-look: a small window with its text, which a press opens
            .role(Role::Button)
            .aria_label(card.title.clone())
            .when(!card.body.is_empty(), |d| d.aria_description(card.body.clone()))
            .relative()
            .flex_none()
            .w_full()
            .p(px(notices::PADDING))
            .flex()
            .gap(px(notices::PART_GAP))
            .rounded(px(theme::RADIUS_MAX))
            .bg(theme::BG)
            .when(self.stack.pointed(), |d| d.hover(|s| s.bg(theme::FILL_HOVER)))
            .child(line().flex_none().w(px(notices::SIGN)).justify_center().children(sign))
            .child(div().flex_1().min_w_0().child(title).children(message).children(place))
            .hairline_frame(theme::LINE_STRONG, window)
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if press::means(&format!("notice:{id}"), event.click_count(), cx) {
                    this.click(id, cx);
                }
            }));
        ui_id(whole, format!("notice:{id}")).into_any_element()
    }
}

impl Render for Notices {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Windows tells that it left the window alone, by drawing it again.
        let under = window.is_window_hovered();
        if std::mem::replace(&mut self.under, under) && !under {
            self.point(false, cx);
        }
        let width = f32::from(window.viewport_size().width);
        let notices: Vec<AnyElement> = self
            .stack
            .notices()
            .iter()
            .map(|notice| self.notice(notice, width, window, cx))
            .collect();
        div()
            .id("notices")
            .size_full()
            .flex()
            .flex_col()
            // While the window grows or shrinks the newest stays in its corner.
            .justify_end()
            .gap(px(notices::GAP))
            .font(fonts::ui_font(400))
            .text_size(px(TEXT_SIZE))
            .text_color(theme::FG)
            .capture_any_mouse_down(cx.listener(|_, event: &MouseDownEvent, _, cx| {
                press::went_down(event.click_count, None, cx);
            }))
            // Only a move brings the pointer: before one, some platforms say it is at the window's corner.
            .on_mouse_move(cx.listener(|this, _, window, cx| {
                // It may be gone again before the next frame.
                this.under = window.is_window_hovered();
                this.point(true, cx);
            }))
            .on_hover(cx.listener(|this, on: &bool, _, cx| {
                if !on {
                    this.point(false, cx);
                }
            }))
            .children(notices)
    }
}
