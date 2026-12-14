//! Key, mouse, focus and paste encoders over libghostty-vt (M1.T3, PLAN §`zookeepr-vt` usage).
//!
//! The app encodes input against its mirror [`Terminal`]: the encoders read the mirror's modes, so the result is
//! what the program in the PTY asked for (DECCKM, kitty flags, modifyOtherKeys, mouse tracking and format,
//! bracketed paste, win32-input mode 9001). Each `encode` appends to a caller-owned `Vec<u8>` and returns the
//! number of bytes appended (0 when the event produces no output, e.g. a mouse motion inside the same cell).
#![cfg(any(target_os = "linux", target_os = "windows"))]
// bindgen names C enum values `<Enum>_<VARIANT>`; they are used as constants here.
#![allow(non_upper_case_globals)]

use crate::terminal::check;
use crate::{Error, Mode, Terminal};
use ghostty_vt_sys::*;
use std::fmt;
use std::mem::size_of;
use std::ops::BitOr;
use std::ptr;

/// Bracketed paste (DEC 2004): what [`encode_paste`]'s `bracketed` flag follows.
pub const BRACKETED_PASTE: Mode = Mode::dec(2004);
/// Focus reporting (DEC 1004): focus events are only sent to a program that turned this on.
pub const FOCUS_REPORTING: Mode = Mode::dec(1004);

/// Bytes tried on the stack before an encoder result falls back to the caller's buffer.
const STACK_BUF: usize = 128;

/// Runs `call(buf, len, &mut written)` and appends its output to `out`: into a stack buffer first, then, when
/// libghostty reports `OUT_OF_SPACE` with the size needed, straight into `out`'s spare capacity.
fn append(
    op: &'static str,
    out: &mut Vec<u8>,
    mut call: impl FnMut(*mut u8, usize, &mut usize) -> GhosttyResult,
) -> Result<usize, Error> {
    let mut stack = [0u8; STACK_BUF];
    let mut written = 0usize;
    let rc = call(stack.as_mut_ptr(), stack.len(), &mut written);
    if rc == GhosttyResult_GHOSTTY_SUCCESS {
        out.extend_from_slice(&stack[..written]);
        return Ok(written);
    }
    if rc != GhosttyResult_GHOSTTY_OUT_OF_SPACE {
        check(op, rc)?;
    }
    out.reserve(written);
    let spare = out.spare_capacity_mut();
    let mut written = 0usize;
    check(op, call(spare.as_mut_ptr().cast(), spare.len(), &mut written))?;
    // SAFETY: libghostty initialised `written` bytes at the start of the spare capacity, and `written` is at most
    // the `spare.len()` it was given.
    unsafe { out.set_len(out.len() + written) };
    Ok(written)
}

/// Keyboard modifier bitmask (`GhosttyMods`). Combine with `|`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods(pub u16);

impl Mods {
    pub const NONE: Mods = Mods(0);
    pub const SHIFT: Mods = Mods(GHOSTTY_MODS_SHIFT as u16);
    pub const CTRL: Mods = Mods(GHOSTTY_MODS_CTRL as u16);
    pub const ALT: Mods = Mods(GHOSTTY_MODS_ALT as u16);
    pub const SUPER: Mods = Mods(GHOSTTY_MODS_SUPER as u16);
    pub const CAPS_LOCK: Mods = Mods(GHOSTTY_MODS_CAPS_LOCK as u16);
    pub const NUM_LOCK: Mods = Mods(GHOSTTY_MODS_NUM_LOCK as u16);
    /// Set together with the modifier when it is the right-hand key.
    pub const SHIFT_RIGHT: Mods = Mods(GHOSTTY_MODS_SHIFT_SIDE as u16);
    pub const CTRL_RIGHT: Mods = Mods(GHOSTTY_MODS_CTRL_SIDE as u16);
    pub const ALT_RIGHT: Mods = Mods(GHOSTTY_MODS_ALT_SIDE as u16);
    pub const SUPER_RIGHT: Mods = Mods(GHOSTTY_MODS_SUPER_SIDE as u16);

    pub const fn contains(self, other: Mods) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for Mods {
    type Output = Mods;

    fn bitor(self, rhs: Mods) -> Mods {
        Mods(self.0 | rhs.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Release,
    Press,
    Repeat,
}

impl KeyAction {
    fn raw(self) -> GhosttyKeyAction {
        match self {
            KeyAction::Release => GhosttyKeyAction_GHOSTTY_KEY_ACTION_RELEASE,
            KeyAction::Press => GhosttyKeyAction_GHOSTTY_KEY_ACTION_PRESS,
            KeyAction::Repeat => GhosttyKeyAction_GHOSTTY_KEY_ACTION_REPEAT,
        }
    }
}

/// A physical key (W3C `KeyboardEvent.code` naming), independent of layout and modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// `GhosttyKey` is `u32` on Linux and `i32` on MSVC (C enums are `int` there).
#[cfg_attr(target_os = "windows", repr(i32))]
#[cfg_attr(not(target_os = "windows"), repr(u32))]
pub enum Key {
    Unidentified = GhosttyKey_GHOSTTY_KEY_UNIDENTIFIED,
    Backquote = GhosttyKey_GHOSTTY_KEY_BACKQUOTE,
    Backslash = GhosttyKey_GHOSTTY_KEY_BACKSLASH,
    BracketLeft = GhosttyKey_GHOSTTY_KEY_BRACKET_LEFT,
    BracketRight = GhosttyKey_GHOSTTY_KEY_BRACKET_RIGHT,
    Comma = GhosttyKey_GHOSTTY_KEY_COMMA,
    Digit0 = GhosttyKey_GHOSTTY_KEY_DIGIT_0,
    Digit1 = GhosttyKey_GHOSTTY_KEY_DIGIT_1,
    Digit2 = GhosttyKey_GHOSTTY_KEY_DIGIT_2,
    Digit3 = GhosttyKey_GHOSTTY_KEY_DIGIT_3,
    Digit4 = GhosttyKey_GHOSTTY_KEY_DIGIT_4,
    Digit5 = GhosttyKey_GHOSTTY_KEY_DIGIT_5,
    Digit6 = GhosttyKey_GHOSTTY_KEY_DIGIT_6,
    Digit7 = GhosttyKey_GHOSTTY_KEY_DIGIT_7,
    Digit8 = GhosttyKey_GHOSTTY_KEY_DIGIT_8,
    Digit9 = GhosttyKey_GHOSTTY_KEY_DIGIT_9,
    Equal = GhosttyKey_GHOSTTY_KEY_EQUAL,
    IntlBackslash = GhosttyKey_GHOSTTY_KEY_INTL_BACKSLASH,
    IntlRo = GhosttyKey_GHOSTTY_KEY_INTL_RO,
    IntlYen = GhosttyKey_GHOSTTY_KEY_INTL_YEN,
    A = GhosttyKey_GHOSTTY_KEY_A,
    B = GhosttyKey_GHOSTTY_KEY_B,
    C = GhosttyKey_GHOSTTY_KEY_C,
    D = GhosttyKey_GHOSTTY_KEY_D,
    E = GhosttyKey_GHOSTTY_KEY_E,
    F = GhosttyKey_GHOSTTY_KEY_F,
    G = GhosttyKey_GHOSTTY_KEY_G,
    H = GhosttyKey_GHOSTTY_KEY_H,
    I = GhosttyKey_GHOSTTY_KEY_I,
    J = GhosttyKey_GHOSTTY_KEY_J,
    K = GhosttyKey_GHOSTTY_KEY_K,
    L = GhosttyKey_GHOSTTY_KEY_L,
    M = GhosttyKey_GHOSTTY_KEY_M,
    N = GhosttyKey_GHOSTTY_KEY_N,
    O = GhosttyKey_GHOSTTY_KEY_O,
    P = GhosttyKey_GHOSTTY_KEY_P,
    Q = GhosttyKey_GHOSTTY_KEY_Q,
    R = GhosttyKey_GHOSTTY_KEY_R,
    S = GhosttyKey_GHOSTTY_KEY_S,
    T = GhosttyKey_GHOSTTY_KEY_T,
    U = GhosttyKey_GHOSTTY_KEY_U,
    V = GhosttyKey_GHOSTTY_KEY_V,
    W = GhosttyKey_GHOSTTY_KEY_W,
    X = GhosttyKey_GHOSTTY_KEY_X,
    Y = GhosttyKey_GHOSTTY_KEY_Y,
    Z = GhosttyKey_GHOSTTY_KEY_Z,
    Minus = GhosttyKey_GHOSTTY_KEY_MINUS,
    Period = GhosttyKey_GHOSTTY_KEY_PERIOD,
    Quote = GhosttyKey_GHOSTTY_KEY_QUOTE,
    Semicolon = GhosttyKey_GHOSTTY_KEY_SEMICOLON,
    Slash = GhosttyKey_GHOSTTY_KEY_SLASH,
    AltLeft = GhosttyKey_GHOSTTY_KEY_ALT_LEFT,
    AltRight = GhosttyKey_GHOSTTY_KEY_ALT_RIGHT,
    Backspace = GhosttyKey_GHOSTTY_KEY_BACKSPACE,
    CapsLock = GhosttyKey_GHOSTTY_KEY_CAPS_LOCK,
    ContextMenu = GhosttyKey_GHOSTTY_KEY_CONTEXT_MENU,
    ControlLeft = GhosttyKey_GHOSTTY_KEY_CONTROL_LEFT,
    ControlRight = GhosttyKey_GHOSTTY_KEY_CONTROL_RIGHT,
    Enter = GhosttyKey_GHOSTTY_KEY_ENTER,
    MetaLeft = GhosttyKey_GHOSTTY_KEY_META_LEFT,
    MetaRight = GhosttyKey_GHOSTTY_KEY_META_RIGHT,
    ShiftLeft = GhosttyKey_GHOSTTY_KEY_SHIFT_LEFT,
    ShiftRight = GhosttyKey_GHOSTTY_KEY_SHIFT_RIGHT,
    Space = GhosttyKey_GHOSTTY_KEY_SPACE,
    Tab = GhosttyKey_GHOSTTY_KEY_TAB,
    Convert = GhosttyKey_GHOSTTY_KEY_CONVERT,
    KanaMode = GhosttyKey_GHOSTTY_KEY_KANA_MODE,
    NonConvert = GhosttyKey_GHOSTTY_KEY_NON_CONVERT,
    Delete = GhosttyKey_GHOSTTY_KEY_DELETE,
    End = GhosttyKey_GHOSTTY_KEY_END,
    Help = GhosttyKey_GHOSTTY_KEY_HELP,
    Home = GhosttyKey_GHOSTTY_KEY_HOME,
    Insert = GhosttyKey_GHOSTTY_KEY_INSERT,
    PageDown = GhosttyKey_GHOSTTY_KEY_PAGE_DOWN,
    PageUp = GhosttyKey_GHOSTTY_KEY_PAGE_UP,
    ArrowDown = GhosttyKey_GHOSTTY_KEY_ARROW_DOWN,
    ArrowLeft = GhosttyKey_GHOSTTY_KEY_ARROW_LEFT,
    ArrowRight = GhosttyKey_GHOSTTY_KEY_ARROW_RIGHT,
    ArrowUp = GhosttyKey_GHOSTTY_KEY_ARROW_UP,
    NumLock = GhosttyKey_GHOSTTY_KEY_NUM_LOCK,
    Numpad0 = GhosttyKey_GHOSTTY_KEY_NUMPAD_0,
    Numpad1 = GhosttyKey_GHOSTTY_KEY_NUMPAD_1,
    Numpad2 = GhosttyKey_GHOSTTY_KEY_NUMPAD_2,
    Numpad3 = GhosttyKey_GHOSTTY_KEY_NUMPAD_3,
    Numpad4 = GhosttyKey_GHOSTTY_KEY_NUMPAD_4,
    Numpad5 = GhosttyKey_GHOSTTY_KEY_NUMPAD_5,
    Numpad6 = GhosttyKey_GHOSTTY_KEY_NUMPAD_6,
    Numpad7 = GhosttyKey_GHOSTTY_KEY_NUMPAD_7,
    Numpad8 = GhosttyKey_GHOSTTY_KEY_NUMPAD_8,
    Numpad9 = GhosttyKey_GHOSTTY_KEY_NUMPAD_9,
    NumpadAdd = GhosttyKey_GHOSTTY_KEY_NUMPAD_ADD,
    NumpadBackspace = GhosttyKey_GHOSTTY_KEY_NUMPAD_BACKSPACE,
    NumpadClear = GhosttyKey_GHOSTTY_KEY_NUMPAD_CLEAR,
    NumpadClearEntry = GhosttyKey_GHOSTTY_KEY_NUMPAD_CLEAR_ENTRY,
    NumpadComma = GhosttyKey_GHOSTTY_KEY_NUMPAD_COMMA,
    NumpadDecimal = GhosttyKey_GHOSTTY_KEY_NUMPAD_DECIMAL,
    NumpadDivide = GhosttyKey_GHOSTTY_KEY_NUMPAD_DIVIDE,
    NumpadEnter = GhosttyKey_GHOSTTY_KEY_NUMPAD_ENTER,
    NumpadEqual = GhosttyKey_GHOSTTY_KEY_NUMPAD_EQUAL,
    NumpadMemoryAdd = GhosttyKey_GHOSTTY_KEY_NUMPAD_MEMORY_ADD,
    NumpadMemoryClear = GhosttyKey_GHOSTTY_KEY_NUMPAD_MEMORY_CLEAR,
    NumpadMemoryRecall = GhosttyKey_GHOSTTY_KEY_NUMPAD_MEMORY_RECALL,
    NumpadMemoryStore = GhosttyKey_GHOSTTY_KEY_NUMPAD_MEMORY_STORE,
    NumpadMemorySubtract = GhosttyKey_GHOSTTY_KEY_NUMPAD_MEMORY_SUBTRACT,
    NumpadMultiply = GhosttyKey_GHOSTTY_KEY_NUMPAD_MULTIPLY,
    NumpadParenLeft = GhosttyKey_GHOSTTY_KEY_NUMPAD_PAREN_LEFT,
    NumpadParenRight = GhosttyKey_GHOSTTY_KEY_NUMPAD_PAREN_RIGHT,
    NumpadSubtract = GhosttyKey_GHOSTTY_KEY_NUMPAD_SUBTRACT,
    NumpadSeparator = GhosttyKey_GHOSTTY_KEY_NUMPAD_SEPARATOR,
    NumpadUp = GhosttyKey_GHOSTTY_KEY_NUMPAD_UP,
    NumpadDown = GhosttyKey_GHOSTTY_KEY_NUMPAD_DOWN,
    NumpadRight = GhosttyKey_GHOSTTY_KEY_NUMPAD_RIGHT,
    NumpadLeft = GhosttyKey_GHOSTTY_KEY_NUMPAD_LEFT,
    NumpadBegin = GhosttyKey_GHOSTTY_KEY_NUMPAD_BEGIN,
    NumpadHome = GhosttyKey_GHOSTTY_KEY_NUMPAD_HOME,
    NumpadEnd = GhosttyKey_GHOSTTY_KEY_NUMPAD_END,
    NumpadInsert = GhosttyKey_GHOSTTY_KEY_NUMPAD_INSERT,
    NumpadDelete = GhosttyKey_GHOSTTY_KEY_NUMPAD_DELETE,
    NumpadPageUp = GhosttyKey_GHOSTTY_KEY_NUMPAD_PAGE_UP,
    NumpadPageDown = GhosttyKey_GHOSTTY_KEY_NUMPAD_PAGE_DOWN,
    Escape = GhosttyKey_GHOSTTY_KEY_ESCAPE,
    F1 = GhosttyKey_GHOSTTY_KEY_F1,
    F2 = GhosttyKey_GHOSTTY_KEY_F2,
    F3 = GhosttyKey_GHOSTTY_KEY_F3,
    F4 = GhosttyKey_GHOSTTY_KEY_F4,
    F5 = GhosttyKey_GHOSTTY_KEY_F5,
    F6 = GhosttyKey_GHOSTTY_KEY_F6,
    F7 = GhosttyKey_GHOSTTY_KEY_F7,
    F8 = GhosttyKey_GHOSTTY_KEY_F8,
    F9 = GhosttyKey_GHOSTTY_KEY_F9,
    F10 = GhosttyKey_GHOSTTY_KEY_F10,
    F11 = GhosttyKey_GHOSTTY_KEY_F11,
    F12 = GhosttyKey_GHOSTTY_KEY_F12,
    F13 = GhosttyKey_GHOSTTY_KEY_F13,
    F14 = GhosttyKey_GHOSTTY_KEY_F14,
    F15 = GhosttyKey_GHOSTTY_KEY_F15,
    F16 = GhosttyKey_GHOSTTY_KEY_F16,
    F17 = GhosttyKey_GHOSTTY_KEY_F17,
    F18 = GhosttyKey_GHOSTTY_KEY_F18,
    F19 = GhosttyKey_GHOSTTY_KEY_F19,
    F20 = GhosttyKey_GHOSTTY_KEY_F20,
    F21 = GhosttyKey_GHOSTTY_KEY_F21,
    F22 = GhosttyKey_GHOSTTY_KEY_F22,
    F23 = GhosttyKey_GHOSTTY_KEY_F23,
    F24 = GhosttyKey_GHOSTTY_KEY_F24,
    F25 = GhosttyKey_GHOSTTY_KEY_F25,
    Fn = GhosttyKey_GHOSTTY_KEY_FN,
    FnLock = GhosttyKey_GHOSTTY_KEY_FN_LOCK,
    PrintScreen = GhosttyKey_GHOSTTY_KEY_PRINT_SCREEN,
    ScrollLock = GhosttyKey_GHOSTTY_KEY_SCROLL_LOCK,
    Pause = GhosttyKey_GHOSTTY_KEY_PAUSE,
    BrowserBack = GhosttyKey_GHOSTTY_KEY_BROWSER_BACK,
    BrowserFavorites = GhosttyKey_GHOSTTY_KEY_BROWSER_FAVORITES,
    BrowserForward = GhosttyKey_GHOSTTY_KEY_BROWSER_FORWARD,
    BrowserHome = GhosttyKey_GHOSTTY_KEY_BROWSER_HOME,
    BrowserRefresh = GhosttyKey_GHOSTTY_KEY_BROWSER_REFRESH,
    BrowserSearch = GhosttyKey_GHOSTTY_KEY_BROWSER_SEARCH,
    BrowserStop = GhosttyKey_GHOSTTY_KEY_BROWSER_STOP,
    Eject = GhosttyKey_GHOSTTY_KEY_EJECT,
    LaunchApp1 = GhosttyKey_GHOSTTY_KEY_LAUNCH_APP_1,
    LaunchApp2 = GhosttyKey_GHOSTTY_KEY_LAUNCH_APP_2,
    LaunchMail = GhosttyKey_GHOSTTY_KEY_LAUNCH_MAIL,
    MediaPlayPause = GhosttyKey_GHOSTTY_KEY_MEDIA_PLAY_PAUSE,
    MediaSelect = GhosttyKey_GHOSTTY_KEY_MEDIA_SELECT,
    MediaStop = GhosttyKey_GHOSTTY_KEY_MEDIA_STOP,
    MediaTrackNext = GhosttyKey_GHOSTTY_KEY_MEDIA_TRACK_NEXT,
    MediaTrackPrevious = GhosttyKey_GHOSTTY_KEY_MEDIA_TRACK_PREVIOUS,
    Power = GhosttyKey_GHOSTTY_KEY_POWER,
    Sleep = GhosttyKey_GHOSTTY_KEY_SLEEP,
    AudioVolumeDown = GhosttyKey_GHOSTTY_KEY_AUDIO_VOLUME_DOWN,
    AudioVolumeMute = GhosttyKey_GHOSTTY_KEY_AUDIO_VOLUME_MUTE,
    AudioVolumeUp = GhosttyKey_GHOSTTY_KEY_AUDIO_VOLUME_UP,
    WakeUp = GhosttyKey_GHOSTTY_KEY_WAKE_UP,
    Copy = GhosttyKey_GHOSTTY_KEY_COPY,
    Cut = GhosttyKey_GHOSTTY_KEY_CUT,
    Paste = GhosttyKey_GHOSTTY_KEY_PASTE,
}

/// What Windows reported for a key, for win32-input mode (`GhosttyKeyEventWin32`). Every field is optional: zero
/// or `None` lets the encoder work the value out as if this were not given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Win32Key {
    /// The `VK_*` code (at most 0xFF).
    pub virtual_key: u16,
    /// The hardware scan code (at most 0xFF).
    pub scan_code: u16,
    /// Whether the key is an extended key.
    pub extended: bool,
    /// The UTF-16 unit of the key's character message; `Some(0)` says the key typed nothing.
    pub unicode_char: Option<u16>,
}

/// One key transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent<'a> {
    pub action: KeyAction,
    pub key: Key,
    pub mods: Mods,
    /// Modifiers the platform already used to produce `text` (e.g. Shift for an uppercase letter).
    pub consumed_mods: Mods,
    /// Part of an IME composition: encodes to nothing.
    pub composing: bool,
    /// The text the key produced, empty for none. Never control characters.
    pub text: &'a str,
    /// The codepoint the key produces with no modifiers.
    pub unshifted: Option<char>,
    pub win32: Option<Win32Key>,
}

impl<'a> KeyEvent<'a> {
    /// A key press with no modifiers and no text.
    pub const fn press(key: Key) -> KeyEvent<'a> {
        KeyEvent {
            action: KeyAction::Press,
            key,
            mods: Mods::NONE,
            consumed_mods: Mods::NONE,
            composing: false,
            text: "",
            unshifted: None,
            win32: None,
        }
    }
}

/// Encodes [`KeyEvent`]s per the options of the terminal it was last synced with.
pub struct KeyEncoder {
    raw: GhosttyKeyEncoder,
    /// Reused for every encode; every field is rewritten before use.
    event: GhosttyKeyEvent,
}

// SAFETY: libghostty keeps no thread-affine state in an encoder or event; `&mut self` serialises every call.
unsafe impl Send for KeyEncoder {}

impl KeyEncoder {
    pub fn new() -> Result<KeyEncoder, Error> {
        let mut raw = ptr::null_mut();
        // SAFETY: NULL selects the default allocator and `raw` is a valid out pointer.
        check("ghostty_key_encoder_new", unsafe {
            ghostty_key_encoder_new(ptr::null(), &mut raw)
        })?;
        let mut event = ptr::null_mut();
        // SAFETY: as above.
        let rc = unsafe { ghostty_key_event_new(ptr::null(), &mut event) };
        if let Err(e) = check("ghostty_key_event_new", rc) {
            // SAFETY: `raw` was just created and is freed exactly once.
            unsafe { ghostty_key_encoder_free(raw) };
            return Err(e);
        }
        Ok(KeyEncoder { raw, event })
    }

    /// Takes the cursor-key, keypad, alt-prefix, backarrow, modifyOtherKeys and kitty options from `terminal`, then
    /// sets win32-input from its mode 9001. `ghostty_key_encoder_set_from_terminal` resets the win32 option and
    /// never enables it, so it is reapplied here on every call (D46, RA-F24); kitty flags still take precedence
    /// inside libghostty. Call it before encoding whenever the mirror may have changed.
    pub fn set_from_terminal(&mut self, terminal: &Terminal) -> Result<(), Error> {
        // SAFETY: both handles are live; the call only reads the terminal.
        check("ghostty_key_encoder_set_from_terminal", unsafe {
            ghostty_key_encoder_set_from_terminal(self.raw, terminal.raw_terminal())
        })?;
        self.set_win32_input(terminal.mode(Mode::WIN32_INPUT)?)
    }

    /// Turns win32-input mode on or off for subsequent encodes.
    pub fn set_win32_input(&mut self, on: bool) -> Result<(), Error> {
        // SAFETY: `raw` is live; WIN32_INPUT takes a bool pointer to a local.
        check("ghostty_key_encoder_set(WIN32_INPUT)", unsafe {
            ghostty_key_encoder_set(
                self.raw,
                GhosttyKeyEncoderOption_GHOSTTY_KEY_ENCODER_OPT_WIN32_INPUT,
                (&raw const on).cast(),
            )
        })
    }

    /// Appends the encoding of `key` to `out` and returns the bytes appended (0 for a release in legacy mode,
    /// a composing key or a pure modifier).
    pub fn encode(&mut self, key: &KeyEvent<'_>, out: &mut Vec<u8>) -> Result<usize, Error> {
        let result = self.load(key).and_then(|()| {
            append("ghostty_key_encoder_encode", out, |buf, len, written| {
                // SAFETY: handles are live; `buf` is writable for `len` bytes and `written` is a valid out pointer.
                unsafe { ghostty_key_encoder_encode(self.raw, self.event, buf, len, written) }
            })
        });
        // The event must not keep a pointer into `key.text` past this call.
        // SAFETY: `event` is live; an empty string borrows nothing.
        unsafe {
            ghostty_key_event_set_utf8(
                self.event,
                GhosttyString {
                    ptr: ptr::null(),
                    len: 0,
                },
            )
        };
        result
    }

    fn load(&mut self, key: &KeyEvent<'_>) -> Result<(), Error> {
        let e = self.event;
        let win32 = key.win32.unwrap_or_default();
        let text = GhosttyString {
            ptr: key.text.as_ptr(),
            len: key.text.len(),
        };
        // SAFETY: every call below is on the live event `e`; `text` borrows `key.text`, which outlives the encode
        // that follows, and `encode` clears the pointer afterwards.
        unsafe {
            check(
                "ghostty_key_event_set_action",
                ghostty_key_event_set_action(e, key.action.raw()),
            )?;
            check(
                "ghostty_key_event_set_key",
                ghostty_key_event_set_key(e, key.key as GhosttyKey),
            )?;
            check("ghostty_key_event_set_mods", ghostty_key_event_set_mods(e, key.mods.0))?;
            check(
                "ghostty_key_event_set_consumed_mods",
                ghostty_key_event_set_consumed_mods(e, key.consumed_mods.0),
            )?;
            check(
                "ghostty_key_event_set_composing",
                ghostty_key_event_set_composing(e, key.composing),
            )?;
            check("ghostty_key_event_set_utf8", ghostty_key_event_set_utf8(e, text))?;
            check(
                "ghostty_key_event_set_unshifted_codepoint",
                ghostty_key_event_set_unshifted_codepoint(e, key.unshifted.map_or(0, u32::from)),
            )?;
            check(
                "ghostty_key_event_set_win32",
                ghostty_key_event_set_win32(
                    e,
                    GhosttyKeyEventWin32 {
                        virtual_key: win32.virtual_key,
                        scan_code: win32.scan_code,
                        extended: win32.extended,
                        has_unicode_char: win32.unicode_char.is_some(),
                        unicode_char: win32.unicode_char.unwrap_or(0),
                    },
                ),
            )?;
        }
        Ok(())
    }
}

impl Drop for KeyEncoder {
    fn drop(&mut self) {
        // SAFETY: both handles are live and freed exactly once, here.
        unsafe {
            ghostty_key_event_free(self.event);
            ghostty_key_encoder_free(self.raw);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
}

impl MouseAction {
    fn raw(self) -> GhosttyMouseAction {
        match self {
            MouseAction::Press => GhosttyMouseAction_GHOSTTY_MOUSE_ACTION_PRESS,
            MouseAction::Release => GhosttyMouseAction_GHOSTTY_MOUSE_ACTION_RELEASE,
            MouseAction::Motion => GhosttyMouseAction_GHOSTTY_MOUSE_ACTION_MOTION,
        }
    }
}

/// A mouse button. Wheel ticks are buttons 4 to 7 (up, down, left, right).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Four,
    Five,
    Six,
    Seven,
    Eight,
    Nine,
    Ten,
    Eleven,
}

impl MouseButton {
    fn raw(self) -> GhosttyMouseButton {
        match self {
            MouseButton::Left => GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_LEFT,
            MouseButton::Right => GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_RIGHT,
            MouseButton::Middle => GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_MIDDLE,
            MouseButton::Four => GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_FOUR,
            MouseButton::Five => GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_FIVE,
            MouseButton::Six => GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_SIX,
            MouseButton::Seven => GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_SEVEN,
            MouseButton::Eight => GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_EIGHT,
            MouseButton::Nine => GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_NINE,
            MouseButton::Ten => GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_TEN,
            MouseButton::Eleven => GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_ELEVEN,
        }
    }
}

/// One mouse event at a position in surface pixels, measured from the top-left of the surface (padding included).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouseEvent {
    pub action: MouseAction,
    /// `None` for motion with no button held.
    pub button: Option<MouseButton>,
    pub mods: Mods,
    pub x: f32,
    pub y: f32,
}

/// The rendered geometry that turns a pixel position into a cell (or, in SGR-pixels, a pixel report). All values
/// are pixels; the cell size must be non-zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseGeometry {
    pub screen_width: u32,
    pub screen_height: u32,
    pub cell_width: u32,
    pub cell_height: u32,
    pub padding_top: u32,
    pub padding_bottom: u32,
    pub padding_left: u32,
    pub padding_right: u32,
}

/// Encodes [`MouseEvent`]s per the tracking mode and format of the terminal it was last synced with.
pub struct MouseEncoder {
    raw: GhosttyMouseEncoder,
    event: GhosttyMouseEvent,
}

// SAFETY: as for `KeyEncoder`: no thread-affine state, calls serialised by `&mut self`.
unsafe impl Send for MouseEncoder {}

impl MouseEncoder {
    /// An encoder that reports a motion only when the pointer enters a different cell.
    pub fn new() -> Result<MouseEncoder, Error> {
        let mut raw = ptr::null_mut();
        // SAFETY: NULL selects the default allocator and `raw` is a valid out pointer.
        check("ghostty_mouse_encoder_new", unsafe {
            ghostty_mouse_encoder_new(ptr::null(), &mut raw)
        })?;
        let mut event = ptr::null_mut();
        // SAFETY: as above.
        let rc = unsafe { ghostty_mouse_event_new(ptr::null(), &mut event) };
        if let Err(e) = check("ghostty_mouse_event_new", rc) {
            // SAFETY: `raw` was just created and is freed exactly once.
            unsafe { ghostty_mouse_encoder_free(raw) };
            return Err(e);
        }
        let mut encoder = MouseEncoder { raw, event };
        encoder.set_option(
            "ghostty_mouse_encoder_set(TRACK_LAST_CELL)",
            GhosttyMouseEncoderOption_GHOSTTY_MOUSE_ENCODER_OPT_TRACK_LAST_CELL,
            &true,
        )?;
        Ok(encoder)
    }

    fn set_option<T>(&mut self, op: &'static str, option: GhosttyMouseEncoderOption, value: &T) -> Result<(), Error> {
        // SAFETY: `raw` is live and `option` takes a pointer to a `T` (callers pass the option's documented type).
        check(op, unsafe {
            ghostty_mouse_encoder_set(self.raw, option, ptr::from_ref(value).cast())
        })
    }

    /// Takes the tracking mode and output format (X10, UTF-8, SGR, URxvt, SGR-pixels) from `terminal`. Safe to call
    /// before every event: it keeps the remembered cell unless the mode or format changed.
    pub fn set_from_terminal(&mut self, terminal: &Terminal) -> Result<(), Error> {
        // SAFETY: both handles are live; the call only reads the terminal.
        check("ghostty_mouse_encoder_set_from_terminal", unsafe {
            ghostty_mouse_encoder_set_from_terminal(self.raw, terminal.raw_terminal())
        })
    }

    /// Sets the pixel geometry. Setting the geometry it already has changes nothing, so this may precede every
    /// event. A zero cell size is rejected.
    pub fn set_geometry(&mut self, g: &MouseGeometry) -> Result<(), Error> {
        let size = GhosttyMouseEncoderSize {
            size: size_of::<GhosttyMouseEncoderSize>(),
            screen_width: g.screen_width,
            screen_height: g.screen_height,
            cell_width: g.cell_width,
            cell_height: g.cell_height,
            padding_top: g.padding_top,
            padding_bottom: g.padding_bottom,
            padding_right: g.padding_right,
            padding_left: g.padding_left,
        };
        self.set_option(
            "ghostty_mouse_encoder_set(SIZE)",
            GhosttyMouseEncoderOption_GHOSTTY_MOUSE_ENCODER_OPT_SIZE,
            &size,
        )
    }

    /// Whether any button is held; decides whether a motion event is a drag (button tracking) or a bare move.
    pub fn set_any_button_pressed(&mut self, pressed: bool) -> Result<(), Error> {
        self.set_option(
            "ghostty_mouse_encoder_set(ANY_BUTTON_PRESSED)",
            GhosttyMouseEncoderOption_GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED,
            &pressed,
        )
    }

    /// Forgets the remembered cell, so the next motion is written.
    pub fn reset(&mut self) -> Result<(), Error> {
        // SAFETY: `raw` is live.
        check("ghostty_mouse_encoder_reset", unsafe {
            ghostty_mouse_encoder_reset(self.raw)
        })
    }

    /// Appends the report for `mouse` to `out` and returns the bytes appended; 0 when the terminal's tracking mode
    /// does not report this event.
    pub fn encode(&mut self, mouse: &MouseEvent, out: &mut Vec<u8>) -> Result<usize, Error> {
        let e = self.event;
        // SAFETY: every call below is on the live event `e`.
        unsafe {
            check(
                "ghostty_mouse_event_set_action",
                ghostty_mouse_event_set_action(e, mouse.action.raw()),
            )?;
            match mouse.button {
                Some(b) => check(
                    "ghostty_mouse_event_set_button",
                    ghostty_mouse_event_set_button(e, b.raw()),
                )?,
                None => check("ghostty_mouse_event_clear_button", ghostty_mouse_event_clear_button(e))?,
            }
            check(
                "ghostty_mouse_event_set_mods",
                ghostty_mouse_event_set_mods(e, mouse.mods.0),
            )?;
            check(
                "ghostty_mouse_event_set_position",
                ghostty_mouse_event_set_position(e, GhosttyMousePosition { x: mouse.x, y: mouse.y }),
            )?;
        }
        append("ghostty_mouse_encoder_encode", out, |buf, len, written| {
            // SAFETY: handles are live; `buf` is writable for `len` bytes and `written` is a valid out pointer.
            unsafe { ghostty_mouse_encoder_encode(self.raw, self.event, buf, len, written) }
        })
    }
}

impl Drop for MouseEncoder {
    fn drop(&mut self) {
        // SAFETY: both handles are live and freed exactly once, here.
        unsafe {
            ghostty_mouse_event_free(self.event);
            ghostty_mouse_encoder_free(self.raw);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusEvent {
    Gained,
    Lost,
}

/// Appends `CSI I` (gained) or `CSI O` (lost) to `out` and returns the bytes appended. Send it only to a program
/// that enabled [`FOCUS_REPORTING`]; the encoding itself needs no terminal.
pub fn encode_focus(event: FocusEvent, out: &mut Vec<u8>) -> Result<usize, Error> {
    let raw = match event {
        FocusEvent::Gained => GhosttyFocusEvent_GHOSTTY_FOCUS_GAINED,
        FocusEvent::Lost => GhosttyFocusEvent_GHOSTTY_FOCUS_LOST,
    };
    append("ghostty_focus_encode", out, |buf, len, written| {
        // SAFETY: `buf` is writable for `len` bytes and `written` is a valid out pointer.
        unsafe { ghostty_focus_encode(raw, buf, len, written) }
    })
}

/// A paste that was not encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteError {
    /// The text could inject commands ([`paste_is_safe`]) and the caller did not allow unsafe pastes. Nothing was
    /// written; ask the user, then call again with `allow_unsafe`.
    Unsafe,
    Vt(Error),
}

impl fmt::Display for PasteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PasteError::Unsafe => f.write_str("paste refused: the text could inject commands"),
            PasteError::Vt(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for PasteError {}

impl From<Error> for PasteError {
    fn from(e: Error) -> PasteError {
        PasteError::Vt(e)
    }
}

/// The bracketed-paste terminator: a paste containing it could end the bracket early and type the rest.
const PASTE_END: &[u8] = b"\x1b[201~";

fn contains_paste_end(data: &[u8]) -> bool {
    let mut rest = data;
    while let Some(i) = rest.iter().position(|&b| b == 0x1b) {
        rest = &rest[i..];
        if rest.starts_with(PASTE_END) {
            return true;
        }
        rest = &rest[1..];
    }
    false
}

/// Whether pasting `data` cannot inject commands, by the rule libghostty's own `ghostty_terminal_paste` applies.
/// Inside a bracketed paste (`bracketed`), line terminators are harmless and only the bracket terminator
/// `ESC[201~` is unsafe; unbracketed, any `\r` or `\n` runs as a command, so those and the terminator are unsafe.
pub fn paste_is_safe(data: &[u8], bracketed: bool) -> bool {
    if bracketed {
        !contains_paste_end(data)
    } else {
        // SAFETY: `data` is readable for `len` bytes.
        unsafe { ghostty_paste_is_safe(data.as_ptr().cast(), data.len()) }
    }
}

/// Appends the bytes to write for a paste of `data` to `out` and returns how many were appended.
///
/// The text is first checked with [`paste_is_safe`]: unsafe text is refused with [`PasteError::Unsafe`] and
/// nothing is written, unless `allow_unsafe`. It is then encoded as libghostty does: control bytes (NUL, ESC, DEL,
/// …) become spaces, and the text is wrapped in `ESC[200~ … ESC[201~` when `bracketed`, otherwise `\n` becomes
/// `\r`. `data` is modified in place by that sanitising.
pub fn encode_paste(
    data: &mut [u8],
    bracketed: bool,
    allow_unsafe: bool,
    out: &mut Vec<u8>,
) -> Result<usize, PasteError> {
    if !allow_unsafe && !paste_is_safe(data, bracketed) {
        return Err(PasteError::Unsafe);
    }
    let (data_ptr, data_len) = (data.as_mut_ptr(), data.len());
    Ok(append("ghostty_paste_encode", out, |buf, len, written| {
        // SAFETY: `data` is writable for `data_len` bytes (libghostty edits it in place, and re-encoding the edited
        // text gives the same result, so the retry after OUT_OF_SPACE is sound); `buf` is writable for `len` bytes
        // and `written` is a valid out pointer.
        unsafe { ghostty_paste_encode(data_ptr.cast(), data_len, bracketed, buf, len, written) }
    })?)
}
