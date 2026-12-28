//! Terminal view: focus, key/mouse encoding, selection, paste, IME preedit, paced painting (M1.U10).
//!
//! Derived from herdr-app src/terminal.rs (`TerminalView`: `ingest`/`output_turn`, `key_down`, `mouse`, `scroll`,
//! `select`, `copy`, `paste`, the `EntityInputHandler` impl), Apache-2.0; modified: the mirror is fed by a
//! [`ByteSource`] and input goes to an [`InputSink`] (the daemon attach stream arrives with M1.U12); links and find are
//! our own (`terminal_view/links.rs`, `find.rs`); no inline images, context menu or copy-on-select; every decision lives in `vm/terminal_input.rs` and, for paste,
//! image paste and dropped files (`terminal_view/paste.rs`), `vm/paste.rs`.
//!
//! The view owns a local `zookeepr_vt` mirror. Output is fed in turns of at most `motion.drain_pacing_ms` (6 ms),
//! after which the view yields to input and painting. Keys go through the root keymap: global chords stay the app's,
//! `edit.copy`/`edit.paste` act on this terminal, every other key is encoded against the mirror's modes (the zoom
//! chords are global and never reach the program, D29 exception). `Ctrl+wheel` never scrolls: it asks the host to
//! zoom the terminal ([`TerminalEvent::Zoom`]). Only a visible view paints; a hidden one keeps parsing (AC-TERM-09).
//!
//! Hidden views hold no paint resources (M5.T1, AC-PERF-12): a hide drops the grid's shaped rows at once, and a view
//! hidden longer than `vm::attach_plan::HIDDEN_RENDER_FREE` (10 s, on the scheduler's clock) frees its render state
//! too. Shown again, its first frame builds a fresh render state from the mirror, which never stopped parsing, so
//! the screen and scrollback come back as they are; the attach stream is untouched (D8). The glyph atlas is the
//! window's, shared by every tab, and goes with the window (AC-TRAY-01). Painting lives in `terminal_view/paint.rs`.
//!
//! Attach streams (M1.U12): [`TerminalView::begin_paint`] replaces the mirror with a fresh one at the paint's size
//! and holds typed input; [`TerminalView::end_paint`] parses the whole paint, then sends the held input encoded
//! against the new mirror's modes (D46, AC-PROTO-23). The mirror has no `write_pty` hook, so it never answers a
//! query (D8, AC-PROTO-24).

use std::{cell::RefCell, future::poll_fn, rc::Rc, task::Poll, time::Instant};

use std::path::PathBuf;

use gpui::{
    App, Context, ElementInputHandler, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton as GpuiButton,
    ParentElement as _, Pixels, Point, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    WeakEntity, Window, canvas, div, prelude::FluentBuilder as _,
};
use zookeepr_vt::{
    Error, Hooks, Terminal,
    input::{self, FOCUS_REPORTING, FocusEvent, KeyEncoder, KeyEvent, Mods, MouseEncoder},
    render::RenderState,
    text::{Scroll, Scrollbar},
};

use crate::{
    conn::mirror::{ByteSource, InputSink},
    ui::{
        actions,
        grid_paint::{GridMetrics, GridPainter},
        theme,
    },
    vm::{
        frame_rate::FrameRate,
        input_hold::{HeldInput, InputHold},
        keymap::Keymap,
        links::Placed,
        metrics::{CellMetrics, TerminalFont, WheelZoom, ZoomStep},
        scroll_step::ScrollStep,
        stray::Deaf,
        terminal_input::{self, Button, Drag, DrainTurn, KeyRoute, Press, Stroke},
    },
};

/// A key typed during a paint, replayed in order once the paint ends.
#[derive(Clone, Debug)]
enum HeldKey {
    Press(Keystroke),
    Release(Keystroke),
}

mod find;
mod ime;
mod links;
mod mouse;
mod paint;
mod paste;
mod pictures;

pub use paste::{ClipImage, TargetFn};

/// What the view tells its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// A paste the safety check refused (line breaks without bracketed paste); nothing was sent. The host may
    /// confirm it with [`TerminalView::paste_confirmed`].
    PasteRefused(String),
    /// A clipboard image to put on the terminal's machine; the host pastes the path it gets back with
    /// [`TerminalView::paste_image_path`].
    PasteImage(ClipImage),
    /// Copied or dropped files of this computer for a terminal on a server; the host sends them and pastes their paths
    /// there with [`TerminalView::paste_sent_files`].
    SendFiles(Vec<PathBuf>),
    /// What was asked for and does not happen, to show with its reason: a dropped file another distro holds, a link to the
    /// server the terminal is on.
    Refused(String),
    /// A click with Ctrl on this `http` or `https` address: the host opens it in the browser.
    OpenLink(String),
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
    /// Whether each fresh mirror is one behind a console host ([`mirror`]).
    console_host: bool,
    /// `None` once freed while hidden ([`TerminalView::free_render`]); the next paint builds a fresh one.
    render: Option<RenderState>,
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
    /// The cell in device pixels the mirror was last fitted with, 0 before the first paint.
    cell: (u32, u32),
    /// Where the pictures come from ([`TerminalView::set_pictures`]).
    pictures: Option<pictures::Source>,
    /// The top-left of cell (0, 0) at the last paint, window coordinates.
    origin: Point<Pixels>,
    visible: bool,
    paints: u64,
    /// The paint rate, logged at debug under `zookeepr::perf::frames` (M5.X5's frame trace).
    frame_rate: FrameRate,
    /// The left-button selection in progress.
    drag: Option<Drag>,
    /// Buttons pressed into a program that tracks the mouse.
    held: Vec<Button>,
    /// Touchpad lines not yet scrolled.
    wheel: f32,
    /// `Ctrl+wheel` notches not yet a zoom step.
    zoom_wheel: WheelZoom,
    /// The pointer and the link under it.
    pointer: Option<links::Pointer>,
    /// A press with Ctrl on a link: the link as the screen showed it, or `None` when the click opens nothing (the screen
    /// did not show it yet, or a double click goes on).
    link_press: Option<Option<Placed>>,
    /// The host paints something over this view ([`TerminalView::set_floated`]).
    floated: bool,
    /// The open find line, and how many of the top rows it covers.
    find: Option<find::FindLine>,
    find_covers: u64,
    /// Escape closed the find line and gave this view the focus: its repeats and its release are not the terminal's.
    find_escape: bool,
    /// IME preedit text.
    marked: Option<String>,
    /// The last press was a dead key ([`terminal_input::press_kind`]).
    dead: bool,
    /// A paste chord went to the program as its own key (the clipboard held no text); its release follows it.
    paste_key_down: bool,
    /// A `Ctrl+C` copied the selection ([`terminal_input::copy_key`]); its repeats and its release are swallowed too.
    copy_key_down: bool,
    /// A turn of output is queued behind input and painting.
    pump_queued: bool,
    /// When the last turn of output ended.
    fed: Option<Instant>,
    /// The render hold deadline a frame is scheduled for.
    hold: Option<(Instant, Task<()>)>,
    /// While hidden: the timer that frees the render state once `HIDDEN_RENDER_FREE` has passed.
    free_render: Option<Task<()>>,
    /// Typed input held while a paint is in progress.
    input_hold: InputHold<HeldKey>,
    /// The keyboard came here without the user.
    deaf: Deaf,
    /// The last byte typed was part of a word.
    in_word: bool,
    /// The terminal the host's text input belongs to, shared by the host's views ([`TerminalView::set_input_owner`]).
    owner: Option<InputOwner>,
    /// What a paste needs to know about this terminal ([`TerminalView::set_paste_target`]).
    paste_target: Option<TargetFn>,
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
        tracing::error!(error = %e, "a terminal's output was not taken");
    }
}

/// Resolves once, after letting every other ready task run.
pub(crate) async fn yield_now() {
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
    console_host: bool,
}

/// A mirror without a `write_pty` hook. Behind a `console_host` (ConPTY, a Windows core's terminals) it adds the rows
/// of a taller window below, as the core's VT does.
fn mirror(cols: u16, rows: u16, console_host: bool) -> Result<Terminal, Error> {
    let mut term = Terminal::new(cols, rows, Hooks::new())?;
    term.set_resize_pulls_scrollback(!console_host)?;
    term.enable_pictures()?;
    Ok(term)
}

impl Vt {
    /// A fresh 80×24 mirror with its render state and encoders; `console_host` as [`mirror`] takes it.
    pub fn new(console_host: bool) -> Result<Vt, Error> {
        Ok(Vt {
            term: mirror(80, 24, console_host)?,
            console_host,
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
        Ok(Self::with_vt(Vt::new(false)?, source, sink, keymap, window, cx))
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
            console_host,
        } = vt;
        Self {
            focus,
            term,
            console_host,
            render: Some(render),
            keys,
            mouse,
            source,
            sink,
            keymap,
            painter: GridPainter::default(),
            font: (TerminalFont::DEFAULT, ZoomStep::DEFAULT),
            cells: None,
            grid: (80, 24),
            cell: (0, 0),
            pictures: None,
            origin: Point::default(),
            visible: true,
            paints: 0,
            frame_rate: FrameRate::default(),
            drag: None,
            held: Vec::new(),
            wheel: 0.0,
            zoom_wheel: WheelZoom::default(),
            pointer: None,
            link_press: None,
            floated: false,
            find: None,
            find_covers: 0,
            find_escape: false,
            marked: None,
            dead: false,
            paste_key_down: false,
            copy_key_down: false,
            pump_queued: false,
            fed: None,
            hold: None,
            free_render: None,
            input_hold: InputHold::default(),
            deaf: Deaf::default(),
            in_word: false,
            owner: None,
            paste_target: None,
            _focus_subscriptions: [gained, lost],
        }
    }

    /// `PAINT_BEGIN`: a fresh mirror at the paint's `cols`×`rows` replaces the old one, and typed input is held
    /// until [`TerminalView::end_paint`]. Output still waiting in the source belongs to the old mirror; the caller
    /// drops it. A later fit to the view's bounds resizes the mirror and reports the size to the sink.
    pub fn begin_paint(&mut self, cols: u16, rows: u16, cx: &mut Context<Self>) -> Result<(), Error> {
        let mut term = mirror(cols, rows, self.console_host)?;
        if self.cell != (0, 0) {
            term.resize(cols, rows, self.cell.0, self.cell.1)?;
        }
        self.term = term;
        self.grid = (cols, rows);
        self.drag = None;
        self.held.clear();
        self.wheel = 0.0;
        self.link_press = None;
        self.invalidate_render();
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
                HeldInput::Paste { text, kind, confirmed } => self.paste_text(text, kind, confirmed, cx),
                HeldInput::Text(text) => report(self.send_typed(text.as_bytes(), cx)),
            }
        }
        self.find_text(cx);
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

    /// The keyboard came here without the user: what he types now was meant for something else ([`crate::vm::stray`]).
    pub fn drop_strays(&mut self, cx: &App) {
        self.deaf.begin(cx.background_executor().now());
    }

    pub fn hear(&mut self) {
        self.deaf.end();
    }

    /// Whether what is typed now would be dropped as meant for something else.
    pub fn is_deaf(&self, cx: &App) -> bool {
        self.deaf.lasts(cx.background_executor().now())
    }

    fn strays(&mut self, cx: &App) -> bool {
        self.deaf.drops(cx.background_executor().now())
    }

    /// The environment disconnected (`gated`) or connected again: while gated, typed input is dropped, and what
    /// waited for a paint goes with it (AC-STATE-08).
    pub fn set_input_gated(&mut self, gated: bool) {
        self.input_hold.set_gated(gated);
    }

    pub fn set_keymap(&mut self, keymap: Keymap) {
        self.keymap = keymap;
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

    /// Scrolls by keyboard or palette ([`ScrollStep`]): the viewport, which typing returns to the output, or on the
    /// alternate screen the program itself.
    pub fn scroll_step(&mut self, step: ScrollStep, cx: &mut Context<Self>) {
        report(self.try_scroll_step(step));
        cx.notify();
    }

    fn try_scroll_step(&mut self, step: ScrollStep) -> Result<(), Error> {
        if !self.any_mode(&terminal_input::ALT_SCREEN)? {
            return self.term.scroll_viewport(step.viewport(self.grid.1));
        }
        if let Some(key) = step.program_key()
            && !self.input_hold.is_held()
        {
            let mut out = Vec::new();
            self.encode_key(&key, &mut out)?;
            self.sink.send(&out);
        }
        Ok(())
    }

    /// Where the viewport sits in the scrollback.
    pub fn scrollbar(&self) -> Result<Scrollbar, Error> {
        self.term.scrollbar()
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
        if fed {
            self.fed = Some(Instant::now());
            if self.visible {
                cx.notify();
            }
        }
    }

    /// Output arrived in the source. Shown, the view parses it now when it was quiet before, so the frame that follows
    /// shows it; hidden, or in a flow of output, it waits for its turn ([`TerminalView::queue_pump`]).
    pub fn take_output(&mut self, cx: &mut Context<Self>) {
        let quiet = self.fed.map(|at| at.elapsed());
        if self.visible && !self.pump_queued && terminal_input::feeds_at_once(quiet) {
            self.pump(cx);
        } else {
            self.queue_pump(cx);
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
        if event == FocusEvent::Lost {
            // Another window may have it now, and Ctrl goes up there; or something opened over the terminal.
            self.leave_link(cx);
            self.find_escape = false;
        }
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

    /// Sends typed input: it follows the output again and ends the selection. A redraw is asked for only when that
    /// changes what is shown; else the program's echo is the next thing to see, and a frame before it would delay it.
    fn send_typed(&mut self, bytes: &[u8], cx: &mut Context<Self>) -> Result<(), Error> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.sink.send(bytes);
        self.in_word = crate::vm::paste::in_word(bytes, self.in_word);
        let at = self.term.scrollbar()?;
        if self.term.selection()?.is_some() || at.offset + at.len < at.total {
            cx.notify();
        }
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
                if !self.strays(cx) && self.input_hold.admit(HeldInput::Text(typed.clone())).is_some() {
                    report(self.send_typed(typed.as_bytes(), cx));
                }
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
        if std::mem::take(&mut self.copy_key_down) && stroke.key.eq_ignore_ascii_case("c") {
            return true;
        }
        if stroke.key == "escape" && std::mem::take(&mut self.find_escape) {
            return true;
        }
        let press = match terminal_input::route_key(&self.keymap, actions::chord_from_keystroke(k), stroke) {
            KeyRoute::Pty(press) => press,
            KeyRoute::Paste(Some(press)) if std::mem::take(&mut self.paste_key_down) => press,
            _ => return false,
        };
        if self
            .input_hold
            .admit(HeldInput::Key(HeldKey::Release(k.clone())))
            .is_some()
        {
            let mut out = Vec::new();
            report(self.encode_key(&press.release(), &mut out));
            // A release types nothing: the press did, or it went elsewhere (a palette it closed), so the view stays.
            if !out.is_empty() {
                self.sink.send(&out);
            }
        }
        true
    }

    /// Handles one key typed into this terminal; false when it is not the terminal's (a global chord, ignored).
    fn type_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        let stroke = stroke(k);
        if stroke.key == "escape" && self.find_escape {
            return true;
        }
        // The key that copied repeats while held (the copy cleared the selection): it stays the copy until released.
        if self.copy_key_down
            && stroke.ctrl
            && !(stroke.shift || stroke.alt || stroke.super_key)
            && stroke.key.eq_ignore_ascii_case("c")
        {
            return true;
        }
        let selected = matches!(self.term.selection(), Ok(Some(_)));
        if terminal_input::copy_key(&self.keymap, stroke, selected) {
            self.copy(cx);
            report(self.term.clear_selection());
            self.copy_key_down = true;
            cx.notify();
            return true;
        }
        match terminal_input::route_key(&self.keymap, actions::chord_from_keystroke(k), stroke) {
            KeyRoute::App(_) | KeyRoute::Ignore => return false,
            KeyRoute::Copy => self.copy(cx),
            KeyRoute::Paste(_) if self.strays(cx) => {}
            KeyRoute::Paste(key) => {
                if !self.paste(cx)
                    && let Some(press) = key
                {
                    self.paste_key_down = true;
                    self.press_key(k, stroke, &press, cx);
                }
            }
            KeyRoute::Pty(press) => self.press_key(k, stroke, &press, cx),
        }
        true
    }

    /// Sends the press of a key typed into this terminal, held during a paint like every typed input.
    fn press_key(
        &mut self,
        k: &Keystroke,
        stroke: Stroke<'_>,
        press: &terminal_input::KeyPress<'_>,
        cx: &mut Context<Self>,
    ) {
        if self.strays(cx) {
            return;
        }
        if self
            .input_hold
            .admit(HeldInput::Key(HeldKey::Press(k.clone())))
            .is_some()
        {
            let sent = self.key_bytes(stroke, press).and_then(|b| self.send_typed(&b, cx));
            report(sent);
        }
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let focus = self.focus.clone();
        self.refresh_find(cx);
        self.drop_left_pointer(window);
        let screen = div()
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
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over {
                    this.leave_link(cx);
                }
            }))
            .when(self.opens_link(), |d| d.cursor_pointer())
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                window.focus(&this.focus, cx);
                this.drop_paths(paths, cx);
            }))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                        entity.update(cx, |view, cx| view.paint(bounds, window, cx));
                    },
                )
                .size_full(),
            );
        // The find line is beside the screen, not in it: its keys never reach the terminal's.
        div()
            .relative()
            .size_full()
            .child(screen)
            .children(self.find_line(window, cx))
            .children(self.link_tip(window, cx))
    }
}
