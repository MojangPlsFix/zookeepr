//! TERM area, M1.U10 terminal view and M1.U9 icon fitting (TEST-PLAN §11): a `TerminalView` over a fed byte source,
//! with its input captured from the sink, driven through the window by scripted keys, mouse, wheel and IME calls.
//! Mouse reports are SGR at cell positions; selection, copy and paste go through the platform clipboard; the font
//! fixture's icons are probed at every `a11y.scales` value.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    path::PathBuf,
    rc::Rc,
};

use gpui::{
    AppContext as _, ClipboardEntry, ClipboardItem, Context, Entity, EntityInputHandler as _, ExternalPaths,
    FocusHandle, Focusable as _, Image, ImageFormat, InteractiveElement as _, IntoElement, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, PlatformInput, Point, Render,
    ScrollDelta, ScrollEvent, Styled as _, Window, div, point, px,
};
use zookeepr_app::{
    conn::mirror::{ByteSource, InputSink},
    ui::{
        terminal_view::{TerminalEvent, TerminalView},
        theme,
    },
    vm::keymap::Keymap,
};

use crate::harness::{
    Backend, Spec, case,
    render::{Driver, Shot, new_context},
    scenario::Fixture,
    spec::Rgb,
};

mod bold;
mod files;
mod find;
mod glyphs;
mod links;
mod memory;
mod output;
mod paste;
mod pictures;
mod scrolling;
mod selecting;
mod server_links;
mod taller;

/// Output waiting for the mirror, shared with the test.
#[derive(Clone, Default)]
pub struct Feed(Rc<RefCell<VecDeque<Vec<u8>>>>);

impl ByteSource for Feed {
    fn next_chunk(&mut self) -> Option<Vec<u8>> {
        self.0.borrow_mut().pop_front()
    }
}

/// Every logical input and resize the view sent.
#[derive(Clone, Default)]
pub struct Capture {
    pub sent: Rc<RefCell<Vec<Vec<u8>>>>,
    /// Those of `sent` that were the wheel as arrow keys.
    pub wheeled: Rc<RefCell<Vec<Vec<u8>>>>,
    pub resizes: Rc<RefCell<Vec<(u16, u16)>>>,
}

impl InputSink for Capture {
    fn send(&mut self, bytes: &[u8]) {
        self.sent.borrow_mut().push(bytes.to_vec());
    }

    fn wheel(&mut self, bytes: &[u8]) {
        self.wheeled.borrow_mut().push(bytes.to_vec());
        self.send(bytes);
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        self.resizes.borrow_mut().push((cols, rows));
    }
}

/// The window root: terminals side by side; its own focus stop; records the keys the terminals let through.
struct Host {
    views: Vec<Entity<TerminalView>>,
    focus: FocusHandle,
    propagated: Rc<RefCell<Vec<String>>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let propagated = self.propagated.clone();
        div()
            .size_full()
            .bg(theme::BG)
            .flex()
            .flex_row()
            .track_focus(&self.focus)
            // As the root does it.
            .on_modifiers_changed(cx.listener(|this, event, window, cx| {
                this.views[0].update(cx, |v, cx| v.modifiers_changed(event, window, cx));
            }))
            .on_key_down(move |event, _, _| {
                propagated
                    .borrow_mut()
                    .push(event.keystroke.unparse(gpui::OperatingSystem::Linux))
            })
            .children(
                self.views
                    .iter()
                    .map(|v| div().flex_1().h_full().min_w_0().child(v.clone())),
            )
    }
}

/// One terminal view (plus an optional second, hidden one) in a window.
pub struct Term {
    pub driver: Driver,
    pub view: Entity<TerminalView>,
    pub hidden: Option<Entity<TerminalView>>,
    pub feeds: Vec<Feed>,
    pub capture: Capture,
    pub propagated: Rc<RefCell<Vec<String>>>,
    pub events: Rc<RefCell<Vec<TerminalEvent>>>,
    pub host_focus: FocusHandle,
    /// `cx.notify()` calls of each view.
    pub notifies: Vec<Rc<Cell<u64>>>,
}

impl Term {
    pub fn open(scale: f32, logical: (f32, f32), keymap: Keymap, with_hidden: bool) -> Term {
        let backend = Backend::selected();
        let (mut cx, missing) = new_context(backend);
        let capture = Capture::default();
        let feeds: Vec<Feed> = (0..1 + usize::from(with_hidden)).map(|_| Feed::default()).collect();
        let (propagated, events) = (Rc::default(), Rc::<RefCell<Vec<TerminalEvent>>>::default());
        let notifies: Vec<Rc<Cell<u64>>> = feeds.iter().map(|_| Rc::default()).collect();
        let mut opened = None;
        let root_notifies = Rc::new(Cell::new(0));
        let window = Driver::open_view(&mut cx, logical, root_notifies.clone(), |window, cx| {
            let views: Vec<Entity<TerminalView>> = feeds
                .iter()
                .zip(&notifies)
                .map(|(feed, count)| {
                    let (feed, sink, keymap) = (feed.clone(), capture.clone(), keymap.clone());
                    let view = cx.new(|cx| {
                        TerminalView::new(Box::new(feed), Box::new(sink), keymap, window, cx).expect("terminal view")
                    });
                    let count = count.clone();
                    cx.observe(&view, move |_, _| count.set(count.get() + 1)).detach();
                    let events = events.clone();
                    cx.subscribe(&view, move |_, event: &TerminalEvent, _| {
                        events.borrow_mut().push(event.clone())
                    })
                    .detach();
                    view
                })
                .collect();
            let host = cx.new(|cx| Host {
                views: views.clone(),
                focus: cx.focus_handle(),
                propagated: Rc::clone(&propagated),
            });
            let host_focus = host.read(cx).focus.clone();
            opened = Some((views, host_focus));
            host
        });
        let (views, host_focus) = opened.expect("window built");
        let fixture = Fixture {
            id: "term-view".into(),
            available: "M1".into(),
            base: None,
            scene: "term-view".into(),
            size: Some([logical.0, logical.1]),
            scales: vec![scale],
            clock: String::new(),
            config: String::new(),
            step: Vec::new(),
        };
        let driver = Driver::from_parts(cx, window, backend, &fixture, scale, logical, missing, root_notifies);
        let mut views = views.into_iter();
        let view = views.next().expect("view");
        let hidden = views.next();
        let mut term = Term {
            driver,
            view,
            hidden,
            feeds,
            capture,
            propagated,
            events,
            host_focus,
            notifies,
        };
        // Focus events fire only in the active window, as on the desktop.
        term.driver
            .cx
            .update_window(term.driver.window, |_, window, _| window.activate_window())
            .expect("activate");
        if let Some(hidden) = term.hidden.clone() {
            term.driver
                .cx
                .update(|cx| hidden.update(cx, |v, cx| v.set_visible(false, cx)));
        }
        term.focus_view();
        term.driver.capture();
        term
    }

    pub fn focus_view(&mut self) {
        let view = self.view.clone();
        self.driver
            .cx
            .update_window(self.driver.window, |_, window, cx| {
                let handle = view.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            })
            .expect("focus");
        // Focus listeners run when the next frame is drawn.
        self.driver.capture();
    }

    pub fn focus_host(&mut self) {
        let handle = self.host_focus.clone();
        self.driver
            .cx
            .update_window(self.driver.window, |_, window, cx| window.focus(&handle, cx))
            .expect("focus");
        self.driver.capture();
    }

    /// Feeds `bytes` to terminal `i` (0: the visible one) and lets it parse.
    pub fn feed_to(&mut self, i: usize, bytes: &[u8]) {
        self.feeds[i].0.borrow_mut().push_back(bytes.to_vec());
        let view = if i == 0 {
            self.view.clone()
        } else {
            self.hidden.clone().expect("hidden view")
        };
        self.driver.cx.update(|cx| view.update(cx, |v, cx| v.pump(cx)));
        self.driver.cx.run_until_parked();
    }

    pub fn feed(&mut self, bytes: &str) {
        self.feed_to(0, bytes.as_bytes());
    }

    /// Everything sent since the last call, one entry per logical input.
    pub fn take_sent(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut *self.capture.sent.borrow_mut())
    }

    pub fn take_propagated(&mut self) -> Vec<String> {
        std::mem::take(&mut *self.propagated.borrow_mut())
    }

    /// The logical grid origin and cell size of the last paint.
    pub fn geometry(&mut self) -> (Point<Pixels>, (f32, f32)) {
        let view = self.view.clone();
        self.driver.cx.update(|cx| {
            let v = view.read(cx);
            (v.grid_origin(), v.cell_size().expect("the view painted"))
        })
    }

    /// The centre of cell `(col, row)`, window coordinates.
    pub fn at(&mut self, col: usize, row: usize) -> Point<Pixels> {
        let (o, (w, h)) = self.geometry();
        point(o.x + px(w * (col as f32 + 0.5)), o.y + px(h * (row as f32 + 0.5)))
    }

    pub fn dispatch(&mut self, event: PlatformInput) {
        self.driver
            .cx
            .update_window(self.driver.window, |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .expect("dispatch");
        self.driver.cx.run_until_parked();
    }

    pub fn press(&mut self, button: MouseButton, at: Point<Pixels>, clicks: usize, modifiers: Modifiers) {
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers,
        }));
        self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: at,
            modifiers,
            click_count: clicks,
            first_mouse: false,
        }));
    }

    pub fn drag(&mut self, button: MouseButton, at: Point<Pixels>) {
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position: at,
            pressed_button: Some(button),
            modifiers: Modifiers::default(),
        }));
    }

    pub fn release(&mut self, button: MouseButton, at: Point<Pixels>, clicks: usize) {
        self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: at,
            modifiers: Modifiers::default(),
            click_count: clicks,
        }));
    }

    pub fn click(&mut self, button: MouseButton, col: usize, row: usize, clicks: usize) {
        let at = self.at(col, row);
        self.press(button, at, clicks, Modifiers::default());
        self.release(button, at, clicks);
    }

    pub fn wheel(&mut self, lines: f32) {
        self.wheel_with(lines, Modifiers::default());
    }

    pub fn wheel_with(&mut self, lines: f32, modifiers: Modifiers) {
        let at = self.at(2, 2);
        self.dispatch(PlatformInput::Scroll(ScrollEvent {
            position: at,
            delta: ScrollDelta::Lines(point(0.0, lines)),
            modifiers,
            ..Default::default()
        }));
    }

    /// Runs `f` on the view as the platform's IME would, inside the window.
    pub fn ime<R>(&mut self, f: impl FnOnce(&mut TerminalView, &mut Window, &mut Context<TerminalView>) -> R) -> R {
        let view = self.view.clone();
        let out = self
            .driver
            .cx
            .update_window(self.driver.window, |_, window, cx| {
                view.update(cx, |v, cx| f(v, window, cx))
            })
            .expect("update window");
        self.driver.cx.run_until_parked();
        out
    }

    pub fn clipboard(&mut self) -> Option<String> {
        self.driver
            .cx
            .update(|cx| cx.read_from_clipboard().and_then(|c| c.text()))
    }

    pub fn set_clipboard(&mut self, text: &str) {
        self.set_clipboard_item(ClipboardItem::new_string(text.to_string()));
    }

    pub fn set_clipboard_item(&mut self, item: ClipboardItem) {
        self.driver.cx.update(|cx| cx.write_to_clipboard(item));
    }

    pub fn update<R>(&mut self, f: impl FnOnce(&mut TerminalView, &mut Context<TerminalView>) -> R) -> R {
        let view = self.view.clone();
        let out = self.driver.cx.update(|cx| view.update(cx, f));
        self.driver.cx.run_until_parked();
        out
    }
}

/// A small window: a 40×10 grid fits at every scale.
pub const SMALL: (f32, f32) = (400.0, 200.0);

pub fn open() -> Term {
    Term::open(1.0, SMALL, Keymap::defaults(), false)
}

fn rgb(c: theme::Color) -> Rgb {
    Rgb(c.rgb())
}

fn is(shot: &Shot, x: u32, y: u32, want: Rgb) -> bool {
    shot.pixel(x, y).max_channel_delta(want) <= Spec::get().limits.probe_channel_tolerance
}

/// The device rect of cells `col0..col1` of `row` (exclusive end), from the view's geometry.
fn cells(t: &mut Term, shot: &Shot, (col0, col1): (usize, usize), row: usize) -> (u32, u32, u32, u32) {
    let (o, (w, h)) = t.geometry();
    let snap = |v: f32| (v * shot.scale).round() as u32;
    let (ox, oy) = (f32::from(o.x), f32::from(o.y));
    (
        snap(ox + w * col0 as f32),
        snap(oy + h * row as f32),
        snap(ox + w * col1 as f32),
        snap(oy + h * (row + 1) as f32),
    )
}

#[test]
fn ac_term_08_typed_keys_reach_the_focused_terminal() {
    case(
        "ac_term_08_typed_keys_reach_the_focused_terminal",
        Some("AC-TERM-08"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.driver.type_text("ls").keys("enter");
            assert_eq!(t.take_sent(), [b"l".to_vec(), b"s".to_vec(), b"\r".to_vec()]);
            assert!(t.take_propagated().is_empty());
            // Focus elsewhere: keys no longer reach the terminal; focusing it again restores them.
            t.focus_host();
            t.driver.keys("x");
            assert!(t.take_sent().is_empty());
            t.focus_view();
            t.driver.keys("y");
            assert_eq!(t.take_sent(), [b"y".to_vec()]);
            // The mirror was fitted to the window and the size reported.
            let (cols, rows) = t.driver.cx.update(|cx| t.view.read(cx).grid());
            assert_eq!(t.capture.resizes.borrow().last(), Some(&(cols, rows)));
            assert!(cols >= 40 && rows >= 10, "{cols}x{rows}");
        },
    );
}

#[test]
fn term_view_focus_reports_only_when_the_program_asked() {
    case(
        "term_view_focus_reports_only_when_the_program_asked",
        None,
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.focus_host();
            t.focus_view();
            assert!(t.take_sent().is_empty(), "focus events without DEC 1004");
            t.feed("\x1b[?1004h");
            t.focus_host();
            t.focus_view();
            assert_eq!(t.take_sent(), [b"\x1b[O".to_vec(), b"\x1b[I".to_vec()]);
        },
    );
}

#[test]
fn term_view_mouse_reports_sgr_at_cell_positions() {
    case(
        "term_view_mouse_reports_sgr_at_cell_positions",
        None,
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("\x1b[?1002h\x1b[?1006h");
            let a = t.at(3, 2);
            t.press(MouseButton::Left, a, 1, Modifiers::default());
            let b = t.at(5, 4);
            t.drag(MouseButton::Left, b);
            t.release(MouseButton::Left, b, 1);
            assert_eq!(
                t.take_sent(),
                [
                    b"\x1b[<0;4;3M".to_vec(),
                    b"\x1b[<32;6;5M".to_vec(),
                    b"\x1b[<0;6;5m".to_vec()
                ]
            );
            // Right-click goes to a program that tracks the mouse.
            t.click(MouseButton::Right, 0, 0, 1);
            assert_eq!(t.take_sent(), [b"\x1b[<2;1;1M".to_vec(), b"\x1b[<2;1;1m".to_vec()]);
            // The wheel is buttons 4/5 at the pointer's cell.
            t.wheel(1.0);
            t.wheel(-2.0);
            assert_eq!(
                t.take_sent(),
                [
                    b"\x1b[<64;3;3M".to_vec(),
                    b"\x1b[<65;3;3M".to_vec(),
                    b"\x1b[<65;3;3M".to_vec()
                ]
            );
            // Shift keeps the mouse for selecting: nothing is reported.
            let shift = Modifiers {
                shift: true,
                ..Modifiers::default()
            };
            let a = t.at(1, 1);
            t.press(MouseButton::Left, a, 1, shift);
            t.release(MouseButton::Left, a, 1);
            assert!(t.take_sent().is_empty());
        },
    );
}

#[test]
fn term_view_wheel_scrolls_history_or_sends_arrows_on_the_alternate_screen() {
    case(
        "term_view_wheel_scrolls_history_or_sends_arrows_on_the_alternate_screen",
        Some("AC-TERM-04"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            let lines: String = (0..60).map(|i| format!("line {i}\r\n")).collect();
            t.feed(&lines);
            let shot = t.driver.capture();
            let thumb = rgb(theme::SCROLL_THUMB);
            let thumb_at = |shot: &Shot| {
                let x = (SMALL.0 * shot.scale).round() as u32 - 1;
                (0..shot.pixels().height()).any(|y| is(shot, x, y, thumb))
            };
            if shot.backend.has_pixels() {
                assert!(!thumb_at(&shot), "thumb shows at the bottom");
            }
            t.wheel(3.0);
            assert!(t.take_sent().is_empty(), "history scrolling sends nothing");
            let shot = t.driver.capture();
            if shot.backend.has_pixels() {
                assert!(thumb_at(&shot), "no thumb while scrolled back");
            }
            // Typing follows the output again.
            t.driver.keys("a");
            let shot = t.driver.capture();
            if shot.backend.has_pixels() {
                assert!(!thumb_at(&shot), "typing did not return to the bottom");
            }
            t.take_sent();
            t.feed("\x1b[?1049h");
            t.wheel(2.0);
            t.wheel(-1.0);
            assert_eq!(
                t.take_sent(),
                [b"\x1b[A\x1b[A".to_vec(), b"\x1b[B".to_vec()],
                "alternate scroll sends arrows"
            );
            // Not as typing: a message of an agent's does not wait for a line the wheel made.
            assert_eq!(t.capture.wheeled.borrow().len(), 2);
        },
    );
}

/// Presses at `from`, drags to `to` and releases (cells).
fn select(t: &mut Term, from: (usize, usize), to: (usize, usize)) {
    let a = t.at(from.0, from.1);
    t.press(MouseButton::Left, a, 1, Modifiers::default());
    let b = t.at(to.0, to.1);
    t.drag(MouseButton::Left, b);
    t.release(MouseButton::Left, b, 1);
}

#[test]
fn ac_term_10_copy_and_paste_by_chord_never_by_right_click() {
    case(
        "ac_term_10_copy_and_paste_by_chord_never_by_right_click",
        Some("AC-TERM-10"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("\x1b[?25lhello world\r\nsecond line");
            t.set_clipboard("before");
            // A plain click selects nothing, so a copy keeps the clipboard.
            t.click(MouseButton::Left, 2, 0, 1);
            t.driver.keys("ctrl-shift-c");
            assert_eq!(t.clipboard().as_deref(), Some("before"));
            select(&mut t, (0, 0), (4, 0));
            t.driver.keys("ctrl-shift-c");
            assert_eq!(t.clipboard().as_deref(), Some("hello"));
            // Double-click selects a word, triple-click the line; across rows the copy joins them.
            t.click(MouseButton::Left, 8, 0, 2);
            t.driver.keys("ctrl-shift-c");
            assert_eq!(t.clipboard().as_deref(), Some("world"));
            t.click(MouseButton::Left, 3, 1, 3);
            t.driver.keys("ctrl-shift-c");
            assert_eq!(t.clipboard().as_deref(), Some("second line"));
            select(&mut t, (6, 0), (5, 1));
            t.driver.keys("ctrl-shift-c");
            assert_eq!(t.clipboard().as_deref(), Some("world\nsecond"));
            assert!(t.take_sent().is_empty(), "copy sends nothing");
            assert!(t.take_propagated().is_empty(), "copy is the terminal's");

            // Right-click neither copies nor pastes (a middle click pastes: `term_view::paste`).
            t.set_clipboard("from clipboard");
            t.click(MouseButton::Right, 1, 0, 1);
            assert!(t.take_sent().is_empty(), "right click pasted");
            assert_eq!(t.clipboard().as_deref(), Some("from clipboard"));
            t.driver.keys("ctrl-shift-v");
            assert_eq!(t.take_sent(), [b"from clipboard".to_vec()]);
            assert!(t.take_propagated().is_empty(), "paste is the terminal's");
        },
    );
}

#[test]
fn ac_term_10_shift_insert_pastes_and_ctrl_insert_copies() {
    case(
        "ac_term_10_shift_insert_pastes_and_ctrl_insert_copies",
        Some("AC-TERM-10"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("\x1b[?25l\x1b[?2004hhello world");
            t.set_clipboard("pasted");
            t.driver.keys("shift-insert");
            assert_eq!(t.take_sent(), [b"\x1b[200~pasted\x1b[201~".to_vec()]);
            select(&mut t, (0, 0), (4, 0));
            t.driver.keys("ctrl-insert");
            assert_eq!(t.clipboard().as_deref(), Some("hello"));
            assert!(t.take_sent().is_empty(), "copy sends nothing");
            // Insert itself still reaches the program.
            t.driver.keys("insert");
            assert_eq!(t.take_sent(), [b"\x1b[2~".to_vec()]);
        },
    );
}

/// Shift+Insert pasted `^[[200~https://…~` into zsh in a WSL tab where Ctrl+Shift+V worked: every paste chord (also
/// Ctrl+V, the D29 exception of 2026-12-18) is the one paste, wrapped in the markers exactly when the program enabled
/// bracketed paste (DECSET 2004), and nothing else (no key of their own, no second paste) reaches the program.
#[test]
fn ac_term_10_both_paste_chords_follow_the_programs_bracketed_paste_mode() {
    case(
        "ac_term_10_both_paste_chords_follow_the_programs_bracketed_paste_mode",
        Some("AC-TERM-10"),
        "term-view",
        "interact",
        || {
            const URL: &str = "https://i.imgur.com/GWKdbtn.png";
            let mut t = open();
            t.set_clipboard(URL);
            for chord in ["ctrl-shift-v", "shift-insert", "ctrl-v"] {
                t.feed("\x1b[?2004l");
                t.driver.keys(chord);
                assert_eq!(t.take_sent(), [URL.as_bytes().to_vec()], "{chord}, bracketed paste off");
                t.feed("\x1b[?2004h");
                t.driver.keys(chord);
                assert_eq!(
                    t.take_sent(),
                    [format!("\x1b[200~{URL}\x1b[201~").into_bytes()],
                    "{chord}, bracketed paste on"
                );
            }
        },
    );
}

/// Claude Code in WSL read nothing on Ctrl+V with a screenshot on the clipboard: the chord pasted the clipboard's
/// text, and there was none. Where the terminal's core cannot take the image (no paste target here: an older core),
/// a paste chord goes to the program as its own key, so the agent reads the image itself (`^V` on Linux and WSL);
/// Alt+V (its Windows image key) always does. Copied files paste their paths like a drop (DECISIONS 2026-12-19).
#[test]
fn ac_term_10_ctrl_v_with_an_image_only_clipboard_reaches_the_program() {
    case(
        "ac_term_10_ctrl_v_with_an_image_only_clipboard_reaches_the_program",
        Some("AC-TERM-10"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("\x1b[?2004h");
            t.set_clipboard_item(ClipboardItem::new_image(&Image::from_bytes(
                ImageFormat::Png,
                b"\x89PNG\r\n\x1a\n".to_vec(),
            )));
            t.driver.keys("ctrl-v");
            assert_eq!(t.take_sent(), [b"\x16".to_vec()], "image: Ctrl+V is the program's");
            t.driver.keys("alt-v");
            assert_eq!(t.take_sent(), [b"\x1bv".to_vec()], "Alt+V is the program's");
            t.driver.keys("shift-insert");
            assert!(t.take_sent().is_empty(), "the Shift+Insert alias sends nothing");
            assert!(t.take_propagated().is_empty(), "the keys are the terminal's");

            t.set_clipboard("text");
            t.driver.keys("ctrl-v");
            assert_eq!(
                t.take_sent(),
                [b"\x1b[200~text\x1b[201~".to_vec()],
                "text: Ctrl+V pastes"
            );

            t.driver.keys("enter");
            t.take_sent();
            t.set_target(paste::wsl(false));
            t.set_clipboard_item(ClipboardItem {
                entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(
                    [r"C:\shots\a.png", r"C:\My Shots\b.png"].map(PathBuf::from).into(),
                ))],
            });
            t.driver.keys("ctrl-v");
            assert_eq!(
                t.take_sent(),
                [format!("\x1b[200~{}\x1b[201~", r"/mnt/c/shots/a.png /mnt/c/My\ Shots/b.png ").into_bytes()],
                "files: their paths in the distro"
            );

            // A program that asked for key releases (kitty flags 3) gets the release of the Ctrl+V it got, and none
            // for a paste.
            t.feed("\x1b[>3u");
            t.set_clipboard_item(ClipboardItem::new_image(&Image::from_bytes(
                ImageFormat::Png,
                Vec::new(),
            )));
            t.driver.keys("ctrl-v");
            assert_eq!(t.take_sent(), [b"\x1b[118;5u".to_vec(), b"\x1b[118;5:3u".to_vec()]);
            t.set_clipboard("text");
            t.driver.keys("ctrl-v");
            assert_eq!(t.take_sent(), [b"\x1b[200~text\x1b[201~".to_vec()]);
        },
    );
}

#[test]
fn term_view_selection_fill_sits_under_the_glyphs() {
    case(
        "term_view_selection_fill_sits_under_the_glyphs",
        None,
        "term-view",
        "probe",
        || {
            for &scale in &Spec::get().a11y.scales {
                let mut t = Term::open(scale, SMALL, Keymap::defaults(), false);
                t.feed("\x1b[?25lHHHH HHHH");
                select(&mut t, (0, 0), (3, 0));
                let shot = t.driver.capture();
                if !shot.backend.has_pixels() {
                    return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
                }
                let (sel, bg) = (rgb(theme::INPUT_SELECTION), rgb(theme::BG));
                for col in 0..4 {
                    let (x0, y0, x1, y1) = cells(&mut t, &shot, (col, col + 1), 0);
                    // The fill covers the cell's corner, where no glyph ink is…
                    assert!(is(&shot, x0, y0, sel), "@{scale} col {col}: {}", shot.pixel(x0, y0));
                    assert!(is(&shot, x1 - 1, y1 - 1, sel), "@{scale} col {col}: corner");
                    // …and the glyph still shows over it: the brightest pixel is the foreground's.
                    let peak = (y0..y1)
                        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                        .map(|(x, y)| shot.pixel(x, y).0[1])
                        .max()
                        .unwrap_or(0);
                    assert!(
                        peak > 0xb0,
                        "@{scale} col {col}: glyph hidden under the selection ({peak:#x})"
                    );
                }
                let (x0, y0, _, _) = cells(&mut t, &shot, (5, 6), 0);
                assert!(is(&shot, x0, y0, bg), "@{scale}: unselected cell filled");
            }
        },
    );
}

#[test]
fn term_view_bracketed_paste_and_the_safety_check() {
    case(
        "term_view_bracketed_paste_and_the_safety_check",
        Some("AC-TERM-10"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            // Unbracketed, a line break would run a command: refused and reported, nothing sent.
            t.set_clipboard("rm -rf x\necho");
            t.driver.keys("ctrl-shift-v");
            assert!(t.take_sent().is_empty());
            assert_eq!(
                *t.events.borrow(),
                [TerminalEvent::PasteRefused("rm -rf x\recho".into())]
            );
            // Confirmed by the host, it goes as a paste with Enter as CR.
            t.update(|v, cx| v.paste_confirmed("rm -rf x\necho".into(), cx));
            assert_eq!(t.take_sent(), [b"rm -rf x\recho".to_vec()]);
            // Bracketed: one input, wrapped; ESC shows as U+241B and other control bytes go.
            t.feed("\x1b[?2004h");
            t.set_clipboard("a\nb\x1bc\x07");
            t.driver.keys("ctrl-shift-v");
            assert_eq!(t.take_sent(), ["\x1b[200~a\nb\u{241B}c\x1b[201~".as_bytes().to_vec()]);
            // The bracket terminator inside the text, nested or not, can no longer end the bracket.
            t.events.borrow_mut().clear();
            t.set_clipboard("x\x1b[20\x1b[201~1~y");
            t.driver.keys("ctrl-shift-v");
            assert_eq!(
                t.take_sent(),
                ["\x1b[200~x\u{241B}[20\u{241B}[201~1~y\x1b[201~".as_bytes().to_vec()]
            );
            assert!(t.events.borrow().is_empty());
        },
    );
}

#[test]
fn term_view_ime_preedit_shows_and_commit_types() {
    case(
        "term_view_ime_preedit_shows_and_commit_types",
        Some("AC-TERM-11"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("\x1b[?25l$ ");
            let before = t.driver.capture();
            t.ime(|v, w, cx| v.replace_and_mark_text_in_range(None, "ni", None, w, cx));
            assert!(t.take_sent().is_empty(), "preedit is not typed");
            assert_eq!(t.ime(|v, w, cx| v.marked_text_range(w, cx)), Some(0..2));
            let mut actual = None;
            assert_eq!(
                t.ime(|v, w, cx| v.text_for_range(0..1, &mut actual, w, cx)).as_deref(),
                Some("n")
            );
            assert_eq!(actual, Some(0..1));
            // The candidate window goes at the cursor cell.
            let (o, (w, h)) = t.geometry();
            let bounds = t
                .ime(|v, win, cx| v.bounds_for_range(0..0, gpui::Bounds::default(), win, cx))
                .expect("bounds");
            assert_eq!(bounds.origin, point(o.x + px(w * 2.0), o.y));
            assert_eq!((f32::from(bounds.size.width), f32::from(bounds.size.height)), (w, h));
            let shot = t.driver.capture();
            if shot.backend.has_pixels() {
                let (x0, y0, x1, y1) = cells(&mut t, &shot, (2, 4), 0);
                let changed = (y0..y1)
                    .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                    .filter(|&(x, y)| shot.pixel(x, y) != before.pixel(x, y))
                    .count();
                assert!(changed > 0, "the preedit is not painted at the cursor");
            }
            t.ime(|v, w, cx| v.replace_text_in_range(None, "日本", w, cx));
            assert_eq!(t.take_sent(), ["日本".as_bytes().to_vec()]);
            assert_eq!(t.ime(|v, w, cx| v.marked_text_range(w, cx)), None);
            t.ime(|v, w, cx| v.replace_and_mark_text_in_range(None, "x", None, w, cx));
            t.ime(|v, w, cx| v.unmark_text(w, cx));
            assert_eq!(t.ime(|v, w, cx| v.marked_text_range(w, cx)), None);
            assert!(t.take_sent().is_empty());
        },
    );
}
