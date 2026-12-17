//! Terminal view decisions (M1.U10, M1.U9): which keys the terminal encodes and which the app keeps, the key event a
//! GPUI keystroke becomes, who owns a mouse press, selection gestures, wheel scrolling, the grid size, the 6 ms drain
//! budget, and the fitting of Nerd Font icons and fallback-font glyphs. `ui/terminal_view.rs` and `ui/grid_paint.rs`
//! only adapt GPUI events and paint.
//!
//! Derived from herdr-app src/terminal.rs (`key_bytes_with_alt_override`, `map_key`, `scroll_steps`,
//! `selection_scroll_lines`, `grid_size`, `output_turn`, the icon fit in `row_ops`), Apache-2.0; modified: no macOS
//! Option handling, win32 Enter/Escape records or links; keys route through the zookeepr keymap (D29); a fitted icon
//! keeps a 1-device-pixel inset inside its cells (docs/spikes/b-gpui.md §9.5 `icon_ink_inside_cells`).

use std::time::{Duration, Instant};

use zookeepr_vt::{
    CellWidth, Mode,
    input::{Key as VtKey, KeyAction, KeyEvent, Mods, MouseButton},
    render::Cell,
    text::{Gesture, Scroll, Selection},
};

use crate::font_files::{self, FontFile};
use crate::vm::keymap::{self, Chord, Focus, Keymap, Route};
use crate::vm::metrics::CellMetrics;

/// `motion.drain_pacing_ms`: how long one turn may feed output into the mirror before input and painting run.
pub const DRAIN_PACING: Duration = Duration::from_millis(6);

/// The `edit.copy` / `edit.paste` actions the focused terminal carries out itself (PLAN §Keybindings).
pub const COPY: &str = "edit.copy";
pub const PASTE: &str = "edit.paste";

/// A keystroke as the platform reported it, in GPUI's key names, without GPUI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stroke<'a> {
    /// `a`, `enter`, `f5`, `-`, `space`.
    pub key: &'a str,
    /// The text the key typed, if any.
    pub key_char: Option<&'a str>,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// The Super/Windows key (GPUI `platform`).
    pub super_key: bool,
}

/// Where a key pressed in the focused terminal goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyRoute<'a> {
    /// A global app action: the terminal leaves the key to the root dispatcher.
    App(&'static str),
    /// `edit.copy`: the selection to the clipboard.
    Copy,
    /// `edit.paste`: the clipboard into the terminal.
    Paste,
    /// Encoded and written to the PTY.
    Pty(KeyPress<'a>),
    /// Nothing to send (a key with no name and no text).
    Ignore,
}

/// Routes a key pressed in the focused terminal: the root dispatcher's global chords stay the app's (copy and paste
/// are the terminal's own), every other key is encoded for the PTY (D29). `chord` is the keymap chord of `stroke`,
/// `None` when it has none (Super, an unknown key name).
pub fn route_key<'a>(keymap: &Keymap, chord: Option<Chord>, stroke: Stroke<'a>) -> KeyRoute<'a> {
    if let Some(chord) = chord
        && let Route::Global(action) = keymap::dispatch(keymap, false, Focus::Terminal, chord)
    {
        return match action {
            COPY => KeyRoute::Copy,
            PASTE => KeyRoute::Paste,
            _ => KeyRoute::App(action),
        };
    }
    key_press(stroke).map_or(KeyRoute::Ignore, KeyRoute::Pty)
}

/// What a key press in the focused terminal is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// A global chord or a key for the PTY ([`route_key`]).
    Key,
    /// Text for the input handler: AltGr (Windows: Ctrl+Alt) or the key after a dead key.
    Text,
    /// A dead key (Windows); the platform composes it with the next key (`^` `e` is `ê`).
    Dead,
}

/// `prefer_text`: GPUI's `prefer_character_input`; `after_dead`: the last press was [`Press::Dead`]. Windows only
/// commits the composition when the next press reaches its input handler.
pub fn press_kind(stroke: Stroke<'_>, prefer_text: bool, after_dead: bool) -> Press {
    let modified = stroke.ctrl || stroke.alt || stroke.super_key;
    if prefer_text {
        return if modified { Press::Text } else { Press::Dead };
    }
    if after_dead && !modified && stroke.key_char.is_some() {
        Press::Text
    } else {
        Press::Key
    }
}

/// A key press described to libghostty's encoder, which encodes it once in the mode the program asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyPress<'a> {
    pub key: VtKey,
    pub mods: Mods,
    /// Modifiers already spent on `text` (Shift on an uppercase letter, AltGr-style Alt on non-ASCII text).
    pub consumed: Mods,
    pub text: &'a str,
    pub unshifted: Option<char>,
}

impl<'a> KeyPress<'a> {
    pub fn event(&self) -> KeyEvent<'a> {
        KeyEvent {
            mods: self.mods,
            consumed_mods: self.consumed,
            text: self.text,
            unshifted: self.unshifted,
            ..KeyEvent::press(self.key)
        }
    }

    /// The same key's release. Legacy modes encode it to nothing; win32-input mode (ConPTY's mode 9001) needs it,
    /// because the console host never makes up a key-up and reads a press after an unreleased press of the same
    /// key as more than one keystroke; the kitty protocol reports it when the program asks for key events.
    pub fn release(&self) -> KeyEvent<'a> {
        KeyEvent {
            action: KeyAction::Release,
            ..self.event()
        }
    }
}

/// Shifted US characters and the key that types them unshifted.
const SHIFTED: [(char, char); 21] = [
    ('~', '`'),
    ('!', '1'),
    ('@', '2'),
    ('#', '3'),
    ('$', '4'),
    ('%', '5'),
    ('^', '6'),
    ('&', '7'),
    ('*', '8'),
    ('(', '9'),
    (')', '0'),
    ('_', '-'),
    ('+', '='),
    ('{', '['),
    ('}', ']'),
    ('|', '\\'),
    (':', ';'),
    ('"', '\''),
    ('<', ','),
    ('>', '.'),
    ('?', '/'),
];

/// GPUI's names of the keys that type no character.
const NAMED: [(&str, VtKey); 14] = [
    ("enter", VtKey::Enter),
    ("tab", VtKey::Tab),
    ("escape", VtKey::Escape),
    ("backspace", VtKey::Backspace),
    ("delete", VtKey::Delete),
    ("insert", VtKey::Insert),
    ("home", VtKey::Home),
    ("end", VtKey::End),
    ("pageup", VtKey::PageUp),
    ("pagedown", VtKey::PageDown),
    ("up", VtKey::ArrowUp),
    ("down", VtKey::ArrowDown),
    ("left", VtKey::ArrowLeft),
    ("right", VtKey::ArrowRight),
];

const F_KEYS: [VtKey; 24] = [
    VtKey::F1,
    VtKey::F2,
    VtKey::F3,
    VtKey::F4,
    VtKey::F5,
    VtKey::F6,
    VtKey::F7,
    VtKey::F8,
    VtKey::F9,
    VtKey::F10,
    VtKey::F11,
    VtKey::F12,
    VtKey::F13,
    VtKey::F14,
    VtKey::F15,
    VtKey::F16,
    VtKey::F17,
    VtKey::F18,
    VtKey::F19,
    VtKey::F20,
    VtKey::F21,
    VtKey::F22,
    VtKey::F23,
    VtKey::F24,
];

const LETTERS: [VtKey; 26] = [
    VtKey::A,
    VtKey::B,
    VtKey::C,
    VtKey::D,
    VtKey::E,
    VtKey::F,
    VtKey::G,
    VtKey::H,
    VtKey::I,
    VtKey::J,
    VtKey::K,
    VtKey::L,
    VtKey::M,
    VtKey::N,
    VtKey::O,
    VtKey::P,
    VtKey::Q,
    VtKey::R,
    VtKey::S,
    VtKey::T,
    VtKey::U,
    VtKey::V,
    VtKey::W,
    VtKey::X,
    VtKey::Y,
    VtKey::Z,
];

const DIGITS: [VtKey; 10] = [
    VtKey::Digit0,
    VtKey::Digit1,
    VtKey::Digit2,
    VtKey::Digit3,
    VtKey::Digit4,
    VtKey::Digit5,
    VtKey::Digit6,
    VtKey::Digit7,
    VtKey::Digit8,
    VtKey::Digit9,
];

/// The physical key GPUI's key `name` stands for, whether the name is a shifted character, and the codepoint the key
/// types unshifted. A single character libghostty has no key for is `Unidentified` with its codepoint; `None` for
/// names that are neither.
pub fn vt_key(name: &str) -> Option<(VtKey, bool, Option<char>)> {
    if name == "space" {
        return Some((VtKey::Space, false, Some(' ')));
    }
    if let Some((_, key)) = NAMED.iter().find(|(n, _)| *n == name) {
        return Some((*key, false, None));
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<usize>().ok())
        && let Some(key) = n.checked_sub(1).and_then(|i| F_KEYS.get(i))
    {
        return Some((*key, false, None));
    }
    let mut chars = name.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    let (base, shifted) = SHIFTED
        .iter()
        .find(|(s, _)| *s == c)
        .map_or((c, false), |(_, b)| (*b, true));
    let key = match base {
        'a'..='z' => LETTERS[usize::from(base as u8 - b'a')],
        '0'..='9' => DIGITS[usize::from(base as u8 - b'0')],
        '`' => VtKey::Backquote,
        '\\' => VtKey::Backslash,
        '[' => VtKey::BracketLeft,
        ']' => VtKey::BracketRight,
        ',' => VtKey::Comma,
        '=' => VtKey::Equal,
        '-' => VtKey::Minus,
        '.' => VtKey::Period,
        '\'' => VtKey::Quote,
        ';' => VtKey::Semicolon,
        '/' => VtKey::Slash,
        _ => VtKey::Unidentified,
    };
    Some((key, shifted, Some(base)))
}

/// The key event a keystroke becomes, or `None` when it names no key and types nothing.
pub fn key_press(stroke: Stroke<'_>) -> Option<KeyPress<'_>> {
    // The encoder takes printable text only: Enter and Tab report their own codes.
    let text = match stroke.key {
        "space" => " ",
        _ => stroke
            .key_char
            .filter(|t| !t.chars().any(char::is_control))
            .unwrap_or(""),
    };
    let Some((key, shifted, unshifted)) = vt_key(stroke.key) else {
        return (!text.is_empty()).then_some(KeyPress {
            key: VtKey::Unidentified,
            mods: Mods::NONE,
            consumed: Mods::NONE,
            text,
            unshifted: None,
        });
    };
    let mut mods = Mods::NONE;
    for (on, m) in [
        (stroke.shift || shifted, Mods::SHIFT),
        (stroke.ctrl, Mods::CTRL),
        (stroke.alt, Mods::ALT),
        (stroke.super_key, Mods::SUPER),
    ] {
        if on {
            mods = mods | m;
        }
    }
    let mut consumed = Mods(mods.0 & Mods::SHIFT.0);
    // Alt that typed non-ASCII text (AltGr layouts) made a character, not a chord.
    if stroke.alt && !text.is_ascii() {
        consumed = consumed | Mods::ALT;
    }
    Some(KeyPress {
        key,
        mods,
        consumed,
        text,
        unshifted,
    })
}

/// A Ctrl chord the legacy encoder leaves empty (GPUI reports no control text for it): `Ctrl+[` (Escape),
/// `Ctrl+I` (Tab), `Ctrl+M` (Enter) and `Ctrl+-`/`Ctrl+_` (unit separator, readline undo).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlAlias {
    /// The chord with its printable base text, which modifyOtherKeys state 2 encodes as `CSI 27;…~`.
    pub probe: KeyPress<'static>,
    /// What the legacy encoding sends instead.
    pub legacy: &'static [u8],
}

/// The alias of a Ctrl chord whose own encoding came out empty, if it is one of the four.
pub fn control_alias(stroke: Stroke<'_>) -> Option<ControlAlias> {
    if !stroke.ctrl || stroke.alt || stroke.super_key {
        return None;
    }
    let (key, text, legacy): (VtKey, &'static str, &'static [u8]) = match stroke.key {
        "[" if !stroke.shift => (VtKey::BracketLeft, "[", b"\x1b"),
        "i" if !stroke.shift => (VtKey::I, "i", b"\t"),
        "m" if !stroke.shift => (VtKey::M, "m", b"\r"),
        "-" if !stroke.shift => (VtKey::Minus, "-", b"\x1f"),
        "-" | "_" => (VtKey::Minus, "_", b"\x1f"),
        _ => return None,
    };
    let shift = if text == "_" { Mods::SHIFT } else { Mods::NONE };
    Some(ControlAlias {
        probe: KeyPress {
            key,
            mods: Mods::CTRL | shift,
            consumed: Mods::NONE,
            text,
            unshifted: text.chars().next(),
        },
        legacy,
    })
}

/// The bytes an alias sends: the probe's when the program negotiated modifyOtherKeys (`CSI 27;`), else the legacy.
pub fn alias_bytes<'b>(probe: &'b [u8], alias: &ControlAlias) -> &'b [u8] {
    if probe.starts_with(b"\x1b[27;") {
        probe
    } else {
        alias.legacy
    }
}

/// Modes in which the program reports the mouse (X10, normal, button-event, any-event tracking).
pub const MOUSE_TRACKING: [Mode; 4] = [Mode::dec(9), Mode::dec(1000), Mode::dec(1002), Mode::dec(1003)];
/// Modes that show the alternate screen.
pub const ALT_SCREEN: [Mode; 3] = [Mode::dec(1049), Mode::dec(1047), Mode::dec(47)];
/// Alternate scroll (DEC 1007): on the alternate screen the wheel sends arrow keys.
pub const ALTERNATE_SCROLL: Mode = Mode::dec(1007);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    pub fn vt(self) -> MouseButton {
        match self {
            Button::Left => MouseButton::Left,
            Button::Right => MouseButton::Right,
            Button::Middle => MouseButton::Middle,
        }
    }
}

/// Who a mouse press belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressRoute {
    /// Encoded for the program, which tracks the mouse.
    Program,
    /// Starts a selection.
    Select,
    /// Nothing: right and middle clicks neither copy nor paste (D29 scope review).
    Ignore,
}

/// A program that tracks the mouse gets every press unless Shift is held; Shift (or no tracking) keeps the left
/// button for selecting.
pub fn press_route(tracking: bool, shift: bool, button: Button) -> PressRoute {
    if tracking && !shift {
        PressRoute::Program
    } else if button == Button::Left {
        PressRoute::Select
    } else {
        PressRoute::Ignore
    }
}

/// The cell under `(x, y)` px from the grid's top-left, clamped into a `grid` of `cell`-sized cells.
pub fn cell_at(x: f32, y: f32, cell: (f32, f32), grid: (u16, u16)) -> (u16, u16) {
    let at = |v: f32, size: f32, n: u16| {
        let i = (v / size).floor();
        if i >= 0.0 {
            (i as u32).min(u32::from(n.saturating_sub(1))) as u16
        } else {
            0
        }
    };
    (at(x, cell.0, grid.0), at(y, cell.1, grid.1))
}

/// A viewport row as a screen row (rows from the top of the scrollback), with the viewport `offset` rows down.
pub fn screen_row(offset: u64, y: u16) -> u32 {
    u32::try_from(offset.saturating_add(u64::from(y))).unwrap_or(u32::MAX)
}

/// One step of a selection gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectStep {
    /// Select from `anchor` to `to` (screen cells) as `gesture` says.
    Select {
        gesture: Gesture,
        anchor: (u16, u32),
        to: (u16, u32),
    },
    /// No selection: a single click, or a drag back onto the cell it started in.
    Clear,
}

/// A left-button press-and-drag selecting text; ends at release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drag {
    pub anchor: (u16, u32),
    pub gesture: Gesture,
}

impl Drag {
    /// A press on screen cell `at`, the `clicks`-th of a click sequence: one click selects cells, two words, three
    /// or more lines. A double or triple click selects at once; a single click clears until the pointer moves.
    pub fn press(at: (u16, u32), clicks: usize) -> (Drag, SelectStep) {
        let gesture = Gesture::for_click_count(u8::try_from(clicks).unwrap_or(u8::MAX));
        let drag = Drag { anchor: at, gesture };
        (drag, drag.to(at))
    }

    /// The pointer of the drag is over screen cell `to`.
    pub fn to(&self, to: (u16, u32)) -> SelectStep {
        if self.gesture == Gesture::Cell && to == self.anchor {
            SelectStep::Clear
        } else {
            SelectStep::Select {
                gesture: self.gesture,
                anchor: self.anchor,
                to,
            }
        }
    }
}

/// Rows a drag scrolls when the pointer is `y` px from the grid's top, outside a `rows`-row grid: one more per cell
/// beyond the edge, at most 5; negative scrolls up. 0 inside the grid.
pub fn drag_scroll_lines(y: f32, cell_height: f32, rows: u16) -> isize {
    let height = cell_height * f32::from(rows);
    let lines = |outside: f32| (outside / cell_height).ceil().clamp(1.0, 5.0) as isize;
    if y < 0.0 {
        -lines(-y)
    } else if y >= height {
        lines(y - height + 1.0)
    } else {
        0
    }
}

/// The phase of a wheel or touchpad gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Started,
    Moved,
    Ended,
}

/// Whole lines to scroll for one wheel event of `lines` (positive: up). A touchpad's small moves add up in
/// `scrolled` until they make a line; each gesture starts from nothing; the running sum stays under a screen.
pub fn wheel_lines(scrolled: &mut f32, phase: Phase, lines: f32, rows: u16) -> i32 {
    match phase {
        Phase::Started => {
            *scrolled = 0.0;
            0
        }
        Phase::Moved => {
            let before = scrolled.trunc() as i32;
            *scrolled += lines;
            let after = scrolled.trunc() as i32;
            *scrolled %= f32::from(rows.max(1));
            after - before
        }
        Phase::Ended => 0,
    }
}

/// Where wheel lines go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelRoute {
    /// Wheel buttons 4/5 to a program that tracks the mouse.
    Program,
    /// Arrow keys to the alternate screen in alternate scroll mode.
    Arrows,
    /// The mirror's own scrollback viewport.
    Viewport,
}

pub fn wheel_route(tracking: bool, alt_screen: bool, alternate_scroll: bool) -> WheelRoute {
    if tracking {
        WheelRoute::Program
    } else if alt_screen && alternate_scroll {
        WheelRoute::Arrows
    } else {
        WheelRoute::Viewport
    }
}

/// The wheel button for one line up (button 4) or down (button 5).
pub fn wheel_button(up: bool) -> MouseButton {
    if up { MouseButton::Four } else { MouseButton::Five }
}

/// The viewport scroll for `lines` wheel lines (positive: up, towards older output).
pub fn viewport_scroll(lines: i32) -> Scroll {
    Scroll::Delta(-(lines as isize))
}

/// Columns and rows of `cell`-sized cells that fit `size` less `padding` on each side: at least 2×1.
pub fn grid_size(size: (f32, f32), padding: (f32, f32), cell: (f32, f32)) -> (u16, u16) {
    let fit = |len: f32, pad: f32, cell: f32, min: f32| {
        ((len - 2.0 * pad) / cell).floor().clamp(min, f32::from(u16::MAX)) as u16
    };
    (fit(size.0, padding.0, cell.0, 2.0), fit(size.1, padding.1, cell.1, 1.0))
}

/// Top edge (from the cell's top) and thickness of the strikethrough in device px: the face's OS/2 strikeout at the
/// cell metrics' size, kept inside the cell. `None` when the face has no strikeout metrics.
pub fn strike_line(m: &CellMetrics) -> Option<(u32, u32)> {
    let face = FontFile::MonoRegular.face()?;
    let line = face.strikeout_metrics()?;
    let em = m.size_px * m.scale / f32::from(face.units_per_em());
    let thickness = ((f32::from(line.thickness) * em).ceil().max(1.0) as u32).min(m.height);
    let above = (f32::from(line.position) * em).round() as i64;
    let top = (i64::from(m.baseline) - above).clamp(0, i64::from(m.height - thickness)) as u32;
    Some((top, thickness))
}

/// One feed of mirror output: runs until [`DRAIN_PACING`] has passed since it started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrainTurn {
    deadline: Instant,
}

impl DrainTurn {
    pub fn start(now: Instant) -> DrainTurn {
        DrainTurn {
            deadline: now + DRAIN_PACING,
        }
    }

    /// Whether another chunk fits this turn; the first chunk always does (it is taken before asking).
    pub fn more(&self, now: Instant) -> bool {
        now < self.deadline
    }
}

/// Cells the Nerd Font icon in cell `x` of `row` is fitted into (PLAN §Rendering pipeline 3): `None` when the cell
/// holds no icon (not one Private Use codepoint of the bundled symbols font, or a sprite); 2 for a wide cell, or a
/// narrow one followed by a blank cell or the row's end; else 1.
pub fn icon_cells(row: &[Cell], x: usize, is_sprite: impl Fn(&str) -> bool) -> Option<usize> {
    let cell = row.get(x)?;
    let mut chars = cell.text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    if is_sprite(&cell.text) || font_files::pua_glyph(c).is_none() {
        return None;
    }
    let blank_after = row.get(x + 1).is_none_or(|d| d.text.trim().is_empty());
    Some(if cell.width == CellWidth::Wide || blank_after {
        2
    } else {
        1
    })
}

/// Cells the grapheme in cell `x` of `row` is fitted into when the terminal font (JetBrains Mono, `italic` or not)
/// has no glyph for it, so the platform draws it from a fallback font (emoji, dingbats, CJK): the width the VT
/// gave the cell, 2 for a wide cell, else 1, whatever the fallback glyph's advance. A grapheme asking for emoji
/// presentation (VS16) counts as lacking too. `None` for an empty cell, a sprite or a Nerd Font icon.
pub fn fallback_cells(row: &[Cell], x: usize, italic: bool, is_sprite: impl Fn(&str) -> bool) -> Option<usize> {
    let cell = row.get(x)?;
    let first = cell.text.chars().next()?;
    if is_sprite(&cell.text) || font_files::pua_glyph(first).is_some() {
        return None;
    }
    let face = if italic {
        FontFile::MonoItalic
    } else {
        FontFile::MonoRegular
    };
    let lacks = face.glyph(first).is_none() || cell.text.contains('\u{FE0F}');
    lacks.then_some(if cell.width == CellWidth::Wide { 2 } else { 1 })
}

/// How much a glyph from a fallback font shrinks to fit `cells` cells of `cell` device px whose baseline is
/// `baseline` device px down (Ghostty's `fit` constraint, the VT's cell width): its `advance` (side bearings
/// included) within the cells, its font's `ascent` above the baseline and `descent` below it; never grown. Lengths
/// in device px at the terminal font size.
pub fn fallback_shrink(advance: f32, ascent: f32, descent: f32, cells: usize, cell: (u32, u32), baseline: u32) -> f32 {
    let room = |space: f32, need: f32| if need > 0.0 { space / need } else { f32::INFINITY };
    let width = cell.0 as f32 * cells as f32;
    let below = cell.1.saturating_sub(baseline) as f32;
    1f32.min(room(width, advance))
        .min(room(baseline as f32, ascent))
        .min(room(below, descent))
}

/// A piece of a text run: plain text, an icon to fit, or a grapheme from a fallback font to fit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunPiece {
    /// Bytes `range` of the run's text, from cell `x`.
    Text { x: usize, range: std::ops::Range<usize> },
    /// Icon `c` in cell `x`, fitted into `cells` cells.
    Icon { x: usize, c: char, cells: usize },
    /// Bytes `range` of the run's text, the grapheme in cell `x`, fitted into `cells` cells ([`fallback_cells`]).
    Fallback {
        x: usize,
        range: std::ops::Range<usize>,
        cells: usize,
    },
}

/// Splits the text run `text` (`italic` or not) starting at cell `x` of `row` (one grapheme per cell, or one wide
/// character) around its icons ([`icon_cells`]) and the graphemes the terminal font lacks ([`fallback_cells`]).
/// An ASCII run stays one piece.
pub fn split_run(row: &[Cell], x: usize, text: &str, italic: bool, is_sprite: impl Fn(&str) -> bool) -> Vec<RunPiece> {
    let mut pieces = Vec::new();
    if text.is_ascii() {
        pieces.push(RunPiece::Text {
            x,
            range: 0..text.len(),
        });
        return pieces;
    }
    // The text piece in progress: its first cell and byte.
    let mut open: Option<(usize, usize)> = None;
    let (mut at, mut cell) = (0, x);
    while let Some(c) = row
        .get(cell)
        .filter(|c| !c.text.is_empty() && text[at..].starts_with(c.text.as_str()))
    {
        let piece = match (icon_cells(row, cell, &is_sprite), c.text.chars().next()) {
            (Some(cells), Some(ch)) => Some(RunPiece::Icon { x: cell, c: ch, cells }),
            _ => fallback_cells(row, cell, italic, &is_sprite).map(|cells| RunPiece::Fallback {
                x: cell,
                range: at..at + c.text.len(),
                cells,
            }),
        };
        match piece {
            Some(piece) => {
                if let Some((tx, from)) = open.take() {
                    pieces.push(RunPiece::Text { x: tx, range: from..at });
                }
                pieces.push(piece);
            }
            None => {
                open.get_or_insert((cell, at));
            }
        }
        at += c.text.len();
        cell += 1;
    }
    match open {
        Some((tx, from)) => pieces.push(RunPiece::Text {
            x: tx,
            range: from..text.len(),
        }),
        None if at < text.len() => pieces.push(RunPiece::Text {
            x: cell,
            range: at..text.len(),
        }),
        None => {}
    }
    pieces
}

/// Selected cells `from..to` of viewport row `row`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub row: usize,
    pub from: usize,
    pub to: usize,
}

/// The visible part of `sel` in a `grid` (cols, rows) viewport whose top is screen row `offset`: one span per row,
/// the first from the start cell to the row's end, the last up to and including the end cell, a block the same
/// columns on every row.
pub fn selection_spans(sel: &Selection, offset: u64, grid: (u16, u16)) -> Vec<Span> {
    let (a, b) = if (sel.start.1, sel.start.0) <= (sel.end.1, sel.end.0) {
        (sel.start, sel.end)
    } else {
        (sel.end, sel.start)
    };
    let cols = usize::from(grid.0);
    let (left, right) = (usize::from(a.0.min(b.0)), usize::from(a.0.max(b.0)) + 1);
    let top = u64::from(a.1).max(offset);
    let bottom = u64::from(b.1).min(offset + u64::from(grid.1).saturating_sub(1));
    (top..=bottom)
        .filter(|_| grid.1 > 0)
        .map(|y| {
            let (from, to) = if sel.rectangle {
                (left, right)
            } else {
                (
                    if y == u64::from(a.1) { usize::from(a.0) } else { 0 },
                    if y == u64::from(b.1) {
                        usize::from(b.0) + 1
                    } else {
                        cols
                    },
                )
            };
            Span {
                row: (y - offset) as usize,
                from: from.min(cols),
                to: to.min(cols),
            }
        })
        .filter(|s| s.from < s.to)
        .collect()
}

/// Where a fitted icon's glyph goes, in logical px from the top-left of its first cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconFit {
    /// The font size the glyph is drawn at.
    pub size: f32,
    /// The pen position: left edge of the advance and the baseline.
    pub x: f32,
    pub baseline: f32,
}

/// Device px kept clear on every side of a fitted icon, so antialiased ink never reaches a neighbouring cell.
pub const ICON_INSET: f32 = 1.0;
/// Herdr's proportions: at most this share of the box width (one cell, two cells) and of the cell height.
const ICON_WIDTH_SHARE: [f32; 2] = [0.9, 0.75];
const ICON_HEIGHT_SHARE: f32 = 0.72;

/// Fits the outline of icon `c` from the bundled symbols font into `cells` cells of `cell` device px at `scale`:
/// as large as Herdr's proportions and the inset allow, aspect kept, centred in the box. `None` when the font has
/// no outline for `c`.
pub fn fit_icon(c: char, cells: usize, cell: (u32, u32), scale: f32) -> Option<IconFit> {
    let face = FontFile::Icons.face()?;
    let b = face.glyph_bounding_box(font_files::pua_glyph(c)?)?;
    let (gw, gh) = (
        (f32::from(b.x_max) - f32::from(b.x_min)).max(1.0),
        (f32::from(b.y_max) - f32::from(b.y_min)).max(1.0),
    );
    let share = ICON_WIDTH_SHARE[usize::from(cells > 1)];
    let (bw, bh) = (cell.0 as f32 * cells as f32, cell.1 as f32);
    let w = (bw * share).min(bw - ICON_INSET - ICON_INSET);
    let h = (bh * ICON_HEIGHT_SHARE).min(bh - ICON_INSET - ICON_INSET);
    let s = (w / gw).min(h / gh).max(0.0);
    let x = (bw - gw * s) / 2.0 - f32::from(b.x_min) * s;
    let baseline = (bh - gh * s) / 2.0 + f32::from(b.y_max) * s;
    Some(IconFit {
        size: s * f32::from(face.units_per_em()) / scale,
        x: x / scale,
        baseline: baseline / scale,
    })
}

// Input gating during a paint (M1.U12; D46, PLAN §Attach "Input gating", AC-PROTO-23) and while disconnected
// (AC-STATE-08).

/// Most inputs held while a paint is in progress; later ones are dropped, so a stuck paint cannot grow the queue
/// without bound.
pub const MAX_HELD_INPUTS: usize = 1024;
/// Most text and paste bytes held at once: the daemon's PTY input queue (8 MiB, PLAN §Attach "Logical input is
/// all-or-nothing"), so a flush never sends more than the terminal could admit.
pub const MAX_HELD_BYTES: usize = 8 << 20;

/// One logical input typed while held. Keys and pastes are encoded only on release, against the mirror the paint
/// built, because the encoder modes (DECCKM, bracketed paste, kitty keys) come from that mirror. `K` is the
/// host's keystroke type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeldInput<K> {
    Key(K),
    /// A paste; `confirmed` when the user already accepted an unsafe one.
    Paste {
        text: String,
        confirmed: bool,
    },
    /// An IME commit: plain text, encoded the same in every mode.
    Text(String),
}

impl<K> HeldInput<K> {
    /// The text bytes this input holds (a key counts none).
    fn text_len(&self) -> usize {
        match self {
            HeldInput::Key(_) => 0,
            HeldInput::Paste { text, .. } | HeldInput::Text(text) => text.len(),
        }
    }
}

/// Where a terminal's typed input goes. Held from the moment its attach is requested (a new tab takes keys at
/// once) and from `PAINT_BEGIN`, until `PAINT_END`: the paint builds the mirror whose modes encode the keys. Gated
/// while the environment is disconnected (AC-STATE-08): nothing typed then is sent, now or later. Mouse and focus
/// reports are not held: they describe a pointer and a window state that are stale by the time the paint ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputHold<K> {
    held: bool,
    gated: bool,
    queue: Vec<HeldInput<K>>,
    /// Text bytes in `queue`.
    bytes: usize,
}

impl<K> Default for InputHold<K> {
    fn default() -> Self {
        Self {
            held: false,
            gated: false,
            queue: Vec::new(),
            bytes: 0,
        }
    }
}

impl<K> InputHold<K> {
    /// An attach was requested or a paint began: input is queued from now on.
    pub fn hold(&mut self) {
        self.held = true;
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    /// The environment disconnected (`gated`) or connected again. Gating drops what is queued: input typed
    /// before a disconnect is never sent after the reconnect.
    pub fn set_gated(&mut self, gated: bool) {
        self.gated = gated;
        if gated {
            self.queue.clear();
            self.bytes = 0;
        }
    }

    /// Drops `input` while gated; queues it while held (dropping it once [`MAX_HELD_INPUTS`] inputs or
    /// [`MAX_HELD_BYTES`] text bytes are waiting); gives it back to be sent now otherwise.
    pub fn admit(&mut self, input: HeldInput<K>) -> Option<HeldInput<K>> {
        if self.gated {
            return None;
        }
        if !self.held {
            return Some(input);
        }
        let bytes = self.bytes + input.text_len();
        if self.queue.len() < MAX_HELD_INPUTS && bytes <= MAX_HELD_BYTES {
            self.bytes = bytes;
            self.queue.push(input);
        }
        None
    }

    /// The paint ended: input flows again; returns what was typed meanwhile, oldest first.
    pub fn release(&mut self) -> Vec<HeldInput<K>> {
        self.held = false;
        self.bytes = 0;
        std::mem::take(&mut self.queue)
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;

    #[test]
    fn input_flows_until_held_and_is_replayed_in_order() {
        let mut hold = InputHold::<u8>::default();
        assert!(!hold.is_held());
        assert_eq!(hold.admit(HeldInput::Key(1)), Some(HeldInput::Key(1)));
        hold.hold();
        assert!(hold.is_held());
        assert_eq!(hold.admit(HeldInput::Key(2)), None);
        assert_eq!(hold.admit(HeldInput::Text("é".into())), None);
        let paste = HeldInput::Paste {
            text: "a\nb".into(),
            confirmed: true,
        };
        assert_eq!(hold.admit(paste.clone()), None);
        assert_eq!(
            hold.release(),
            vec![HeldInput::Key(2), HeldInput::Text("é".into()), paste]
        );
        assert!(!hold.is_held());
        assert!(hold.release().is_empty());
        assert_eq!(hold.admit(HeldInput::Key(3)), Some(HeldInput::Key(3)));
    }

    #[test]
    fn a_stuck_paint_holds_at_most_the_cap() {
        let mut hold = InputHold::<usize>::default();
        hold.hold();
        for i in 0..MAX_HELD_INPUTS + 5 {
            assert_eq!(hold.admit(HeldInput::Key(i)), None);
        }
        let held = hold.release();
        assert_eq!(held.len(), MAX_HELD_INPUTS);
        assert_eq!(held.last(), Some(&HeldInput::Key(MAX_HELD_INPUTS - 1)));
    }

    #[test]
    fn held_text_is_capped_at_the_pty_queue_size() {
        let mut hold = InputHold::<u8>::default();
        hold.hold();
        let half = "x".repeat(MAX_HELD_BYTES / 2);
        assert_eq!(hold.admit(HeldInput::Text(half.clone())), None);
        assert_eq!(hold.admit(HeldInput::Text(half.clone())), None);
        assert_eq!(hold.admit(HeldInput::Text("y".into())), None, "over the cap: dropped");
        assert_eq!(hold.admit(HeldInput::Key(1)), None, "a key holds no text bytes");
        let held = hold.release();
        assert_eq!(held.len(), 3);
        assert_eq!(held.last(), Some(&HeldInput::Key(1)));
        // The count restarts with the next hold.
        hold.hold();
        assert_eq!(hold.admit(HeldInput::Text(half.clone() + &half)), None);
        assert_eq!(hold.release().len(), 1);
    }

    /// AC-STATE-08: nothing typed while disconnected is sent, now or after the reconnect; a queue from before the
    /// disconnect is dropped with it.
    #[test]
    fn gated_input_is_dropped_and_clears_the_queue() {
        let mut hold = InputHold::<u8>::default();
        hold.hold();
        assert_eq!(hold.admit(HeldInput::Key(1)), None);
        hold.set_gated(true);
        assert_eq!(hold.admit(HeldInput::Key(2)), None);
        hold.set_gated(false);
        assert!(hold.is_held(), "the attach is still pending");
        assert_eq!(hold.admit(HeldInput::Key(3)), None);
        assert_eq!(hold.release(), vec![HeldInput::Key(3)]);
        hold.set_gated(true);
        assert_eq!(hold.admit(HeldInput::Key(4)), None, "gated without a hold: dropped too");
        assert!(hold.release().is_empty());
        hold.set_gated(false);
        assert_eq!(hold.admit(HeldInput::Key(5)), Some(HeldInput::Key(5)));
        // Gating clears the byte count with the queue.
        hold.hold();
        assert_eq!(hold.admit(HeldInput::Text("x".repeat(MAX_HELD_BYTES))), None);
        hold.set_gated(true);
        hold.set_gated(false);
        assert_eq!(hold.admit(HeldInput::Text("y".into())), None);
        assert_eq!(hold.release(), vec![HeldInput::Text("y".into())]);
    }
}
