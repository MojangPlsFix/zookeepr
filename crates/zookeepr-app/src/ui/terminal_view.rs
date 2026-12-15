//! Terminal view: focus, key/mouse encoding, selection, paste, IME preedit, paced painting (M1.U10).
//!
//! Derived from herdr-app src/terminal.rs (`TerminalView`: `ingest`/`output_turn`, `key_down`, `mouse`, `scroll`,
//! `select`, `copy`, `paste`, the `EntityInputHandler` impl), Apache-2.0; modified: the mirror is fed by a
//! [`ByteSource`] and input goes to an [`InputSink`] (the daemon attach stream arrives with M1.U12); no links, search,
//! drops, images, context menu or copy-on-select; every decision lives in `vm/terminal_input.rs`.
//!
//! The view owns a local `zookeepr_vt` mirror. Output is fed in turns of at most `motion.drain_pacing_ms` (6 ms),
//! after which the view yields to input and painting. Keys go through the root keymap: global chords stay the app's,
//! `edit.copy`/`edit.paste` act on this terminal, every other key is encoded against the mirror's modes (the zoom
//! chords are global and never reach the program, D29 exception). `Ctrl+wheel` never scrolls: it asks the host to
//! zoom the terminal ([`TerminalEvent::Zoom`]). Only a visible view paints; a hidden one keeps parsing (AC-TERM-09).
//!
//! Attach streams (M1.U12): [`TerminalView::begin_paint`] replaces the mirror with a fresh one at the paint's size
//! and holds typed input; [`TerminalView::end_paint`] parses the whole paint, then sends the held input encoded
//! against the new mirror's modes (D46, AC-PROTO-23). The mirror has no `write_pty` hook, so it never answers a
//! query (D8, AC-PROTO-24).

use std::{
    cell::RefCell,
    future::poll_fn,
    rc::Rc,
    task::Poll,
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton as GpuiButton,
    ParentElement as _, Pixels, Point, Render, Styled as _, Subscription, Task, TextAlign, TextRun, UnderlineStyle,
    WeakEntity, Window, canvas, div, fill, point, px, size,
};
use zookeepr_vt::{
    Error, Hooks, Terminal,
    input::{self, BRACKETED_PASTE, FOCUS_REPORTING, FocusEvent, KeyEncoder, KeyEvent, Mods, MouseEncoder, PasteError},
    render::RenderState,
    text::Scroll,
};

use crate::{
    ui::{
        actions, fonts,
        grid_paint::{self, GridMetrics, GridPainter, GridView},
        theme,
    },
    vm::{
        grid_ops::Scrollback,
        keymap::Keymap,
        metrics::{CellMetrics, TerminalFont, WheelZoom, ZoomStep},
        terminal_input::{self, Button, Drag, DrainTurn, HeldInput, InputHold, KeyRoute, Press, Stroke},
    },
};

/// A key typed during a paint, replayed in order once the paint ends.
#[derive(Clone, Debug)]
enum HeldKey {
    Press(Keystroke),
    Release(Keystroke),
}

mod ime;
mod mouse;

/// Where the mirror's output comes from: the attach stream's DATA (M1.U12), or bytes a test feeds.
pub trait ByteSource: 'static {
    /// The next waiting chunk of output, without blocking; `None` once nothing is waiting.
    fn next_chunk(&mut self) -> Option<Vec<u8>>;
}

/// Where the terminal's input goes: the attach stream's app→daemon DATA (M1.U12), or a test's capture.
pub trait InputSink: 'static {
    /// One logical input (PLAN §Protocol): a key, mouse or focus encoding, an IME commit, or a whole paste.
    fn send(&mut self, bytes: &[u8]);
    /// The grid the view now fits, in cells; the mirror has already been resized to it.
    fn resize(&mut self, cols: u16, rows: u16);
}

/// What the view tells its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// A paste the safety check refused (line breaks without bracketed paste, or the bracket terminator); nothing
    /// was sent. The host may confirm it with [`TerminalView::paste_confirmed`].
    PasteRefused(String),
    /// `Ctrl+wheel`: this many terminal zoom steps (positive zooms in); the host owns the level.
    Zoom(i32),
}

/// Cell geometry at one scale and font size.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cells {
    /// The scale, font and zoom these were computed for.
    key: (f32, TerminalFont, ZoomStep),
    metrics: CellMetrics,
    grid: GridMetrics,
}

pub struct TerminalView {
    focus: FocusHandle,
    term: Terminal,
    render: RenderState,
    keys: KeyEncoder,
    mouse: MouseEncoder,
    source: Box<dyn ByteSource>,
    sink: Box<dyn InputSink>,
    keymap: Keymap,
    painter: GridPainter,
    font: (TerminalFont, ZoomStep),
    cells: Option<Cells>,
    /// The grid the mirror was last fitted to.
    grid: (u16, u16),
    /// The top-left of cell (0, 0) at the last paint, window coordinates.
    origin: Point<Pixels>,
    visible: bool,
    paints: u64,
    /// The left-button selection in progress.
    drag: Option<Drag>,
    /// Buttons pressed into a program that tracks the mouse.
    held: Vec<Button>,
    /// Touchpad lines not yet scrolled.
    wheel: f32,
    /// `Ctrl+wheel` notches not yet a zoom step.
    zoom_wheel: WheelZoom,
    /// IME preedit text.
    marked: Option<String>,
    /// The last press was a dead key ([`terminal_input::press_kind`]).
    dead: bool,
    /// A turn of output is queued behind input and painting.
    pump_queued: bool,
    /// The render hold deadline a frame is scheduled for.
    hold: Option<(Instant, Task<()>)>,
    /// Typed input held while a paint is in progress.
    input_hold: InputHold<HeldKey>,
    /// The terminal the host's text input belongs to, shared by the host's views ([`TerminalView::set_input_owner`]).
    owner: Option<InputOwner>,
    _focus_subscriptions: [Subscription; 2],
}

/// The view that owns text input among a host's terminals: set synchronously when the focus moves to a tab. The
/// platform keeps the input handler of the last drawn frame until the next one, so text it delivers to a view that
/// lost the focus meanwhile (a tab switch) is passed to the owner, never typed into the program left behind.
pub type InputOwner = Rc<RefCell<Option<WeakEntity<TerminalView>>>>;

impl EventEmitter<TerminalEvent> for TerminalView {}

fn button(b: GpuiButton) -> Option<Button> {
    match b {
        GpuiButton::Left => Some(Button::Left),
        GpuiButton::Right => Some(Button::Right),
        GpuiButton::Middle => Some(Button::Middle),
        GpuiButton::Navigate(_) => None,
    }
}

fn mods(m: Modifiers) -> Mods {
    let mut out = Mods::NONE;
    for (on, flag) in [(m.shift, Mods::SHIFT), (m.control, Mods::CTRL), (m.alt, Mods::ALT)] {
        if on {
            out = out | flag;
        }
    }
    out
}

/// A GPUI keystroke as the terminal's [`Stroke`].
fn stroke(k: &Keystroke) -> Stroke<'_> {
    Stroke {
        key: &k.key,
        key_char: k.key_char.as_deref(),
        ctrl: k.modifiers.control,
        shift: k.modifiers.shift,
        alt: k.modifiers.alt,
        super_key: k.modifiers.platform,
    }
}

fn hsla(c: zookeepr_vt::Rgb) -> gpui::Hsla {
    theme::Color::hex(u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b)).into()
}

fn report(result: Result<(), Error>) {
    if let Err(e) = result {
        eprintln!("zookeepr-app: terminal: {e}");
    }
}

/// Resolves once, after letting every other ready task run.
async fn yield_now() {
    let mut yielded = false;
    poll_fn(|cx| {
        if std::mem::replace(&mut yielded, true) {
            Poll::Ready(())
        } else {
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await;
}

/// The VT objects a view owns, created before the view so that creating the view cannot fail.
pub struct Vt {
    term: Terminal,
    render: RenderState,
    keys: KeyEncoder,
    mouse: MouseEncoder,
}

impl Vt {
    /// A fresh 80×24 mirror (no `write_pty` hook) with its render state and encoders.
    pub fn new() -> Result<Vt, Error> {
        Ok(Vt {
            term: Terminal::new(80, 24, Hooks::new())?,
            render: RenderState::new()?,
            keys: KeyEncoder::new()?,
            mouse: MouseEncoder::new()?,
        })
    }
}

impl TerminalView {
    /// A view over a fresh mirror fed by `source`, sending input to `sink`, routing keys with `keymap`.
    pub fn new(
        source: Box<dyn ByteSource>,
        sink: Box<dyn InputSink>,
        keymap: Keymap,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Self, Error> {
        Ok(Self::with_vt(Vt::new()?, source, sink, keymap, window, cx))
    }

    /// [`TerminalView::new`] over VT objects created beforehand.
    pub fn with_vt(
        vt: Vt,
        source: Box<dyn ByteSource>,
        sink: Box<dyn InputSink>,
        keymap: Keymap,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let gained = cx.on_focus(&focus, window, |this, _, cx| this.focus_changed(FocusEvent::Gained, cx));
        let lost = cx.on_blur(&focus, window, |this, _, cx| this.focus_changed(FocusEvent::Lost, cx));
        let Vt {
            term,
            render,
            keys,
            mouse,
        } = vt;
        Self {
            focus,
            term,
            render,
            keys,
            mouse,
            source,
            sink,
            keymap,
            painter: GridPainter::default(),
            font: (TerminalFont::DEFAULT, ZoomStep::DEFAULT),
            cells: None,
            grid: (80, 24),
            origin: Point::default(),
            visible: true,
            paints: 0,
            drag: None,
            held: Vec::new(),
            wheel: 0.0,
            zoom_wheel: WheelZoom::default(),
            marked: None,
            dead: false,
            pump_queued: false,
            hold: None,
            input_hold: InputHold::default(),
            owner: None,
            _focus_subscriptions: [gained, lost],
        }
    }

    /// `PAINT_BEGIN`: a fresh mirror at the paint's `cols`×`rows` replaces the old one, and typed input is held
    /// until [`TerminalView::end_paint`]. Output still waiting in the source belongs to the old mirror; the caller
    /// drops it. A later fit to the view's bounds resizes the mirror and reports the size to the sink.
    pub fn begin_paint(&mut self, cols: u16, rows: u16, cx: &mut Context<Self>) -> Result<(), Error> {
        let mut term = Terminal::new(cols, rows, Hooks::new())?;
        if let Some(c) = self.cells {
            term.resize(cols, rows, c.metrics.advance, c.metrics.height)?;
        }
        self.term = term;
        self.grid = (cols, rows);
        self.drag = None;
        self.held.clear();
        self.wheel = 0.0;
        self.render.invalidate();
        self.input_hold.hold();
        cx.notify();
        Ok(())
    }

    /// `PAINT_END`: parses everything the source holds (the paint), then sends the input typed meanwhile, keys
    /// and pastes encoded against the new mirror.
    pub fn end_paint(&mut self, cx: &mut Context<Self>) {
        while let Some(chunk) = self.source.next_chunk() {
            self.term.write(&chunk);
        }
        for input in self.input_hold.release() {
            match input {
                HeldInput::Key(HeldKey::Press(keystroke)) => {
                    self.type_key(&keystroke, cx);
                }
                HeldInput::Key(HeldKey::Release(keystroke)) => {
                    self.release_key(&keystroke);
                }
                HeldInput::Paste { text, confirmed } => self.paste_text(text, confirmed, cx),
                HeldInput::Text(text) => report(self.send_typed(text.as_bytes())),
            }
        }
        cx.notify();
    }

    /// Whether typed input is held for an attach or a paint in progress.
    pub fn input_held(&self) -> bool {
        self.input_hold.is_held()
    }

    /// The host's [`InputOwner`]: text the platform delivers here while another view has the focus goes there.
    pub fn set_input_owner(&mut self, owner: InputOwner) {
        self.owner = Some(owner);
    }

    /// Where text delivered to this view belongs: `None` for this view (it has the focus), else the owner when it
    /// has the focus, else nowhere (`Some(None)`): the focus is outside the terminals (a palette, a dialog).
    fn text_target(&self, window: &Window, cx: &App) -> Option<Option<Entity<TerminalView>>> {
        if self.focus.is_focused(window) {
            return None;
        }
        let owner = self
            .owner
            .as_ref()
            .and_then(|o| o.borrow().as_ref().and_then(WeakEntity::upgrade));
        Some(owner.filter(|o| o.read(cx).focus.is_focused(window)))
    }

    /// An attach is on its way: typed input waits for its paint, then goes out encoded against it.
    pub fn hold_input(&mut self) {
        self.input_hold.hold();
    }

    /// The environment disconnected (`gated`) or connected again: while gated, typed input is dropped, and what
    /// waited for a paint goes with it (AC-STATE-08).
    pub fn set_input_gated(&mut self, gated: bool) {
        self.input_hold.set_gated(gated);
    }

    pub fn set_keymap(&mut self, keymap: Keymap) {
        self.keymap = keymap;
    }

    /// The visible tab paints; LRU-attached tabs keep parsing without painting (D8, PLAN §Rendering pipeline 4).
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.render.invalidate();
            cx.notify();
        }
    }

    /// The terminal font: `font` (`config [terminal] font_size` and `line_height`) at terminal zoom `zoom` (M1.U8).
    pub fn set_font(&mut self, font: TerminalFont, zoom: ZoomStep, cx: &mut Context<Self>) {
        if self.font != (font, zoom) {
            self.font = (font, zoom);
            cx.notify();
        }
    }

    /// Grid paints so far.
    pub fn paints(&self) -> u64 {
        self.paints
    }

    /// The grid the mirror is fitted to, in cells.
    pub fn grid(&self) -> (u16, u16) {
        self.grid
    }

    /// The logical cell size the view paints with, once it has painted.
    pub fn cell_size(&self) -> Option<(f32, f32)> {
        self.cells
            .map(|c| (f32::from(c.grid.cell.width), f32::from(c.grid.cell.height)))
    }

    /// The top-left of cell (0, 0) at the last paint, window coordinates.
    pub fn grid_origin(&self) -> Point<Pixels> {
        self.origin
    }

    /// The mirror's last `last_n` lines as plain text.
    pub fn text(&self, last_n: usize) -> Result<String, Error> {
        self.term.read_text(last_n)
    }

    /// The selection as a copy puts it on the clipboard.
    pub fn selection_text(&self) -> Result<Option<String>, Error> {
        self.term.selection_format_alloc()
    }

    /// Feeds waiting output into the mirror for one turn of [`terminal_input::DRAIN_PACING`]; more output waits for
    /// the next turn, after input and painting.
    pub fn pump(&mut self, cx: &mut Context<Self>) {
        self.pump_queued = false;
        let turn = DrainTurn::start(Instant::now());
        let mut fed = false;
        while let Some(chunk) = self.source.next_chunk() {
            self.term.write(&chunk);
            fed = true;
            if !turn.more(Instant::now()) {
                self.queue_pump(cx);
                break;
            }
        }
        if fed && self.visible {
            cx.notify();
        }
    }

    /// Output arrived in the source: one [`TerminalView::pump`] turn runs as its own task, so a whole batch of
    /// stream frames delivered at once still parses in paced turns with input and painting between them. The
    /// source's owner calls this; one turn is queued at a time.
    pub fn queue_pump(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.pump_queued, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            yield_now().await;
            // The view may be gone; its output went with it.
            let _ = this.update(cx, |this, cx| this.pump(cx));
        })
        .detach();
    }

    fn focus_changed(&mut self, event: FocusEvent, cx: &mut Context<Self>) {
        report(self.send_focus(event));
        cx.notify();
    }

    fn send_focus(&mut self, event: FocusEvent) -> Result<(), Error> {
        // A focus report during a paint describes a window state that is stale once the paint ends.
        if !self.input_hold.is_held() && self.term.mode(FOCUS_REPORTING)? {
            let mut out = Vec::new();
            input::encode_focus(event, &mut out)?;
            self.sink.send(&out);
        }
        Ok(())
    }

    fn any_mode(&self, modes: &[zookeepr_vt::Mode]) -> Result<bool, Error> {
        for m in modes {
            if self.term.mode(*m)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Sends typed input: it follows the output again and ends the selection.
    fn send_typed(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.sink.send(bytes);
        self.term.clear_selection()?;
        self.term.scroll_viewport(Scroll::Bottom)
    }

    fn encode_key(&mut self, event: &KeyEvent<'_>, out: &mut Vec<u8>) -> Result<(), Error> {
        self.keys.set_from_terminal(&self.term)?;
        self.keys.encode(event, out).map(drop)
    }

    fn key_bytes(&mut self, stroke: Stroke<'_>, press: &terminal_input::KeyPress<'_>) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        self.encode_key(&press.event(), &mut out)?;
        if out.is_empty()
            && let Some(alias) = terminal_input::control_alias(stroke)
        {
            self.encode_key(&alias.probe.event(), &mut out)?;
            out = terminal_input::alias_bytes(&out, &alias).to_vec();
        }
        Ok(out)
    }

    /// What `event` is, after the press before it ([`terminal_input::press_kind`]).
    fn press(&self, event: &KeyDownEvent) -> Press {
        terminal_input::press_kind(stroke(&event.keystroke), event.prefer_character_input, self.dead)
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let press = self.press(event);
        self.dead = press == Press::Dead;
        // AltGr, dead keys and the text they compose: the platform passes it to the input handler.
        if press == Press::Key && self.type_key(&event.keystroke, cx) {
            cx.stop_propagation();
        }
    }

    /// A key the host routes here while this view has the focus, whether or not a frame drew it yet (a new tab
    /// gets keys before its first frame, and they must never reach the input handler of the tab drawn before). A
    /// text key (AltGr, composition) is taken as its text only when `text` is set, else left to the input handler;
    /// a dead key is always left to the platform. False when the key is not the terminal's: then it goes on to
    /// [`TerminalView::key_down`], which records the press.
    pub fn host_key(&mut self, event: &KeyDownEvent, text: bool, cx: &mut Context<Self>) -> bool {
        let taken = match self.press(event) {
            Press::Key => self.type_key(&event.keystroke, cx),
            Press::Dead => false,
            Press::Text => {
                let Some(typed) = event.keystroke.key_char.clone().filter(|_| text) else {
                    return false;
                };
                if self.input_hold.admit(HeldInput::Text(typed.clone())).is_some() {
                    report(self.send_typed(typed.as_bytes()));
                }
                cx.notify();
                true
            }
        };
        if taken {
            self.dead = false;
        }
        taken
    }

    fn key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.release_key(&event.keystroke) {
            cx.stop_propagation();
        }
    }

    /// A key release the host routes here while this view has the focus, as [`TerminalView::host_key`] does its
    /// press; false when the key is not the terminal's.
    pub fn host_key_up(&mut self, event: &KeyUpEvent) -> bool {
        self.release_key(&event.keystroke)
    }

    /// Sends the release of a key typed into this terminal ([`terminal_input::KeyPress::release`]); false when the
    /// key is not the terminal's. Held during a paint like its press, so the two stay in order.
    fn release_key(&mut self, k: &Keystroke) -> bool {
        let stroke = stroke(k);
        let KeyRoute::Pty(press) = terminal_input::route_key(&self.keymap, actions::chord_from_keystroke(k), stroke)
        else {
            return false;
        };
        if self
            .input_hold
            .admit(HeldInput::Key(HeldKey::Release(k.clone())))
            .is_some()
        {
            let mut out = Vec::new();
            let sent = self
                .encode_key(&press.release(), &mut out)
                .and_then(|()| self.send_typed(&out));
            report(sent);
        }
        true
    }

    /// Handles one key typed into this terminal; false when it is not the terminal's (a global chord, ignored).
    fn type_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        let stroke = stroke(k);
        match terminal_input::route_key(&self.keymap, actions::chord_from_keystroke(k), stroke) {
            KeyRoute::App(_) | KeyRoute::Ignore => return false,
            KeyRoute::Copy => self.copy(cx),
            KeyRoute::Paste => self.paste(cx),
            KeyRoute::Pty(press) => {
                if self
                    .input_hold
                    .admit(HeldInput::Key(HeldKey::Press(k.clone())))
                    .is_some()
                {
                    let sent = self.key_bytes(stroke, &press).and_then(|b| self.send_typed(&b));
                    report(sent);
                }
                cx.notify();
            }
        }
        true
    }

    /// `edit.copy`: the selection's text to the clipboard (and, on Linux, the primary selection).
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        match self.term.selection_format_alloc() {
            Ok(Some(text)) => {
                // GPUI has a primary selection on Linux only.
                #[cfg(target_os = "linux")]
                cx.write_to_primary(ClipboardItem::new_string(text.clone()));
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            Ok(None) => {}
            Err(e) => report(Err(e)),
        }
    }

    /// `edit.paste`: the clipboard's text as one paste.
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.paste_text(text, false, cx);
        }
    }

    /// Sends `text` the safety check refused, after the user confirmed it.
    pub fn paste_confirmed(&mut self, text: String, cx: &mut Context<Self>) {
        self.paste_text(text, true, cx);
    }

    fn paste_text(&mut self, text: String, allow_unsafe: bool, cx: &mut Context<Self>) {
        let Some(HeldInput::Paste { text, confirmed }) = self.input_hold.admit(HeldInput::Paste {
            text,
            confirmed: allow_unsafe,
        }) else {
            return;
        };
        let allow_unsafe = confirmed;
        let bracketed = match self.term.mode(BRACKETED_PASTE) {
            Ok(on) => on,
            Err(e) => return report(Err(e)),
        };
        let mut data = text.clone().into_bytes();
        let mut out = Vec::new();
        match input::encode_paste(&mut data, bracketed, allow_unsafe, &mut out) {
            Ok(_) => report(self.send_typed(&out)),
            Err(PasteError::Unsafe) => cx.emit(TerminalEvent::PasteRefused(text)),
            Err(PasteError::Vt(e)) => report(Err(e)),
        }
        cx.notify();
    }

    /// The cell geometry at `scale`, recomputed when the scale or font changed.
    fn cells_at(&mut self, scale: f32) -> Option<Cells> {
        let key = (scale, self.font.0, self.font.1);
        if let Some(c) = self.cells
            && c.key == key
        {
            return Some(c);
        }
        let metrics = CellMetrics::terminal(self.font.0, self.font.1, scale)?;
        let (strike, strike_thickness) = terminal_input::strike_line(&metrics)?;
        let l = |d: u32| px(d as f32 / scale);
        let cells = Cells {
            key,
            metrics,
            grid: GridMetrics {
                cell: size(l(metrics.advance), l(metrics.height)),
                font_size: px(metrics.size_px),
                glyph_x: px(0.0),
                baseline: l(metrics.baseline),
                underline: l(metrics.underline_top),
                underline_thickness: l(metrics.underline_thickness),
                strike: l(strike),
                strike_thickness: l(strike_thickness),
            },
        };
        self.cells = Some(cells);
        self.render.invalidate();
        Some(cells)
    }

    /// Fits the mirror to `bounds` and, when visible, paints it.
    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let scale = window.scale_factor();
        let Some(c) = self.cells_at(scale) else { return };
        let grid = terminal_input::grid_size(
            (f32::from(bounds.size.width), f32::from(bounds.size.height)),
            (grid_paint::PADDING_X, grid_paint::PADDING_Y),
            (f32::from(c.grid.cell.width), f32::from(c.grid.cell.height)),
        );
        if grid != self.grid {
            report(self.term.resize(grid.0, grid.1, c.metrics.advance, c.metrics.height));
            self.grid = grid;
            self.sink.resize(grid.0, grid.1);
        }
        self.origin = grid_paint::grid_origin(bounds, scale);
        if !self.visible {
            return;
        }
        let now = Instant::now();
        let frame = match self.render.render(&mut self.term, now) {
            Ok(frame) => frame,
            Err(e) => return report(Err(e)),
        };
        self.schedule_hold(cx);
        let (selection, scrollbar) = match (self.term.selection(), self.term.scrollbar()) {
            (Ok(sel), Ok(sb)) => (sel, sb),
            (Err(e), _) | (_, Err(e)) => return report(Err(e)),
        };
        self.painter.set_selection(
            selection
                .map(|sel| terminal_input::selection_spans(&sel, scrollbar.offset, self.grid))
                .unwrap_or_default(),
        );
        let view = GridView {
            focused: self.focus.is_focused(window),
            scroll: Some(Scrollback {
                total: scrollbar.total,
                offset: scrollbar.offset,
                len: scrollbar.len,
            }),
        };
        self.painter.paint_grid(bounds, &frame, &c.grid, view, window, cx);
        if let (Some(text), Some((x, y))) = (self.marked.as_deref(), frame.cursor.position) {
            let at = self.origin + point(c.grid.cell.width * f32::from(x), c.grid.cell.height * f32::from(y));
            let (fg, bg) = (hsla(frame.colors.foreground), hsla(frame.colors.background));
            paint_preedit(text, at, &c.grid, fg, bg, window, cx);
        }
        self.paints += 1;
    }

    /// A frame at the end of a render hold, so held output shows without more bytes (PLAN §Rendering pipeline 2).
    fn schedule_hold(&mut self, cx: &mut Context<Self>) {
        let deadline = self.render.hold_deadline();
        if self.hold.as_ref().map(|(d, _)| *d) == deadline {
            return;
        }
        self.hold = deadline.map(|deadline| {
            let wait = deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(1);
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    this.hold = None;
                    cx.notify();
                });
            });
            (deadline, task)
        });
    }
}

/// IME preedit over the cursor: the composition on the terminal background, underlined.
fn paint_preedit(
    text: &str,
    at: Point<Pixels>,
    m: &GridMetrics,
    fg: gpui::Hsla,
    bg: gpui::Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let run = TextRun {
        len: text.len(),
        font: fonts::mono_font(false),
        color: fg,
        background_color: None,
        underline: Some(UnderlineStyle {
            thickness: m.underline_thickness,
            color: Some(fg),
            wavy: false,
        }),
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text.to_owned().into(), m.font_size, &[run], None);
    let cells = (f32::from(line.width) / f32::from(m.cell.width)).ceil().max(1.0);
    window.paint_quad(fill(Bounds::new(at, size(m.cell.width * cells, m.cell.height)), bg));
    let gpui_baseline = (m.cell.height - line.ascent - line.descent) / 2.0 + line.ascent;
    let origin = at + point(m.glyph_x, m.baseline - gpui_baseline);
    // A paint error only means the glyphs could not be rasterised this frame; the next frame tries again.
    let _ = line.paint(origin, m.cell.height, TextAlign::Left, None, window, cx);
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let focus = self.focus.clone();
        div()
            .id("term.view")
            .key_context("Terminal")
            .track_focus(&self.focus)
            .size_full()
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .on_mouse_down(GpuiButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(GpuiButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_down(GpuiButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_up(GpuiButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(GpuiButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(GpuiButton::Right, cx.listener(Self::mouse_up))
            .on_mouse_up(GpuiButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll(cx.listener(Self::scroll))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                        entity.update(cx, |view, cx| view.paint(bounds, window, cx));
                    },
                )
                .size_full(),
            )
    }
}
