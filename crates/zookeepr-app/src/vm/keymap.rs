//! Keymap and root key dispatch (M1.U19, D29; PLAN §Keybindings, §Palette and action registry).
//!
//! [`DEFAULT_KEYS`] is the canonical table from PLAN §Keybindings (mirrored in ui-spec.toml `[keys]`). `[keys]`
//! in config.toml rebinds an action to another chord or disables it with `"none"`; rebinding is the only fix
//! for harness collisions such as Pi's `Ctrl+Shift+P`/`Ctrl+Shift+O` on Linux. Only `Ctrl+Shift+<key>` and
//! `Ctrl+Tab`/`Ctrl+Shift+Tab` may be global, plus the zoom chords, `Ctrl+V` and `F11` ([`GLOBAL_EXCEPTIONS`], the D29
//! exceptions); every other chord belongs to the terminal (D29).
//!
//! Layout rule (PLAN §Keybindings): letters are matched by character and so are the zoom chords, while
//! `Ctrl+Shift+` a digit or punctuation key names the key at that place on a US keyboard, whatever the active layout
//! prints on it ([`POSITIONAL`], [`KeyLayout`]).
//!
//! [`dispatch`] is the one root matcher: palette → global → focused list → terminal.

use std::{collections::BTreeMap, fmt};

use crate::vm::tabs::{self, AGENTS, around};

/// A key without modifiers. Letters are stored lowercase; `Shift` is a separate flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Char(char),
    Tab,
    Up,
    Down,
    Left,
    Right,
    Enter,
    Escape,
    Delete,
    Backspace,
    Space,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    /// `F1`..=`F24`.
    F(u8),
}

/// Names shared by config strings and GPUI keystroke keys (compared case-insensitively).
const NAMED: [(&str, Key); 15] = [
    ("tab", Key::Tab),
    ("up", Key::Up),
    ("down", Key::Down),
    ("left", Key::Left),
    ("right", Key::Right),
    ("enter", Key::Enter),
    ("escape", Key::Escape),
    ("delete", Key::Delete),
    ("backspace", Key::Backspace),
    ("space", Key::Space),
    ("home", Key::Home),
    ("end", Key::End),
    ("pageup", Key::PageUp),
    ("pagedown", Key::PageDown),
    ("insert", Key::Insert),
];

/// Keypad operators as GPUI names them on Linux, and the character each types.
const KEYPAD: [(&str, char); 4] = [("add", '+'), ("subtract", '-'), ("multiply", '*'), ("divide", '/')];

/// Display names of [`NAMED`], in the same order.
const LABELS: [&str; 15] = [
    "Tab",
    "Up",
    "Down",
    "Left",
    "Right",
    "Enter",
    "Escape",
    "Delete",
    "Backspace",
    "Space",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Insert",
];

impl Key {
    /// Parses `P`, `]`, `Tab`, `up`, `Esc`, `F5`. Returns `None` for anything else.
    pub fn parse(name: &str) -> Option<Key> {
        let mut chars = name.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            return (!c.is_whitespace() && !c.is_control()).then(|| Key::Char(c.to_ascii_lowercase()));
        }
        if name.eq_ignore_ascii_case("esc") {
            return Some(Key::Escape);
        }
        if let Some((_, key)) = NAMED.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Some(*key);
        }
        let digits = name.strip_prefix(['f', 'F'])?;
        let n: u8 = digits.parse().ok()?;
        (digits.len() <= 2 && (1..=24).contains(&n)).then_some(Key::F(n))
    }

    /// The key a platform key name stands for, `text` being what it typed: [`Key::parse`], a keypad operator
    /// (`add`) as its character, or a key named by its keysym (Linux: `section` for German `Shift+3`) as the one
    /// character it typed.
    pub fn from_platform(name: &str, text: Option<&str>) -> Option<Key> {
        if let Some((_, c)) = KEYPAD.iter().find(|(n, _)| *n == name) {
            return Some(Key::Char(*c));
        }
        Key::parse(name).or_else(|| {
            let mut chars = text?.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Key::parse(c.encode_utf8(&mut [0; 4])),
                _ => None,
            }
        })
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Char(c) => write!(f, "{}", c.to_ascii_uppercase()),
            Key::F(n) => write!(f, "F{n}"),
            named => {
                let label = NAMED
                    .iter()
                    .position(|(_, k)| k == named)
                    .and_then(|i| LABELS.get(i))
                    .copied()
                    .unwrap_or_default();
                f.write_str(label)
            }
        }
    }
}

/// A key with modifiers. Labels use the R15 format `Ctrl+Shift+F` (plain text, `+` separated).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: Key,
}

impl Chord {
    /// A chord without modifiers.
    pub const fn bare(key: Key) -> Chord {
        Chord {
            ctrl: false,
            shift: false,
            alt: false,
            key,
        }
    }

    /// `Ctrl+Shift+<key>`.
    pub const fn ctrl_shift(key: Key) -> Chord {
        Chord {
            ctrl: true,
            shift: true,
            alt: false,
            key,
        }
    }

    /// `Ctrl+<key>`.
    pub const fn ctrl(key: Key) -> Chord {
        Chord {
            ctrl: true,
            shift: false,
            alt: false,
            key,
        }
    }

    /// Parses `Ctrl+Shift+P`, `ctrl+tab`, `Alt+1`, `Ctrl+Shift+-` (modifier names case-insensitive, any order).
    pub fn parse(text: &str) -> Option<Chord> {
        let mut chord = Chord::bare(Key::Space);
        let mut rest = text.trim();
        while let Some((head, tail)) = rest.split_once('+')
            && !tail.is_empty()
        {
            let flag = if head.eq_ignore_ascii_case("ctrl") {
                &mut chord.ctrl
            } else if head.eq_ignore_ascii_case("shift") {
                &mut chord.shift
            } else if head.eq_ignore_ascii_case("alt") {
                &mut chord.alt
            } else {
                return None;
            };
            if *flag {
                return None;
            }
            *flag = true;
            rest = tail;
        }
        chord.key = Key::parse(rest)?;
        Some(chord)
    }

    /// D29: only `Ctrl+Shift+<key>` (never `Ctrl+Shift+-`, the `Ctrl+_` undo) and `Ctrl+Tab`/`Ctrl+Shift+Tab`,
    /// plus [`GLOBAL_EXCEPTIONS`].
    pub fn is_global(self) -> bool {
        GLOBAL_EXCEPTIONS.contains(&self)
            || self.ctrl && !self.alt && ((self.shift && self.key != Key::Char('-')) || self.key == Key::Tab)
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        write!(f, "{}", self.key)
    }
}

/// The D29 exceptions, app-global like in any app although D29 leaves `Ctrl+<key>` and `F1`-`F24` to the program
/// (ui-spec.toml `keys.rules.global_exceptions`). `[keys]` rebinds or unbinds them like any other chord.
///
/// The zoom chords (user decision 2026-12-14): `Ctrl+=` and `Ctrl++` zoom in, `Ctrl+-` out and `Ctrl+0` reset. They
/// are matched by character: GPUI reports the character a key types and drops Shift from a symbol, so `Ctrl++` is US
/// `Ctrl+Shift+=`, the German `+` key and the keypad `+`, and German `Ctrl+=` is `Ctrl+Shift+0`.
///
/// `Ctrl+V` pastes like in Windows Terminal (user decision 2026-12-18); binding `edit.paste` to `"none"` or to one
/// chord gives it back to the program (`^V`).
///
/// `F11` is full screen, as in a browser and in Windows Terminal (user decision 2026-12-29); a program that wants it gets it
/// back the same way.
pub const GLOBAL_EXCEPTIONS: [Chord; 6] = [
    Chord::ctrl(Key::Char('=')),
    Chord::ctrl(Key::Char('+')),
    Chord::ctrl(Key::Char('-')),
    Chord::ctrl(Key::Char('0')),
    Chord::ctrl(Key::Char('v')),
    Chord::bare(Key::F(11)),
];

/// What D29 allows, as a reason after "… cannot be a shortcut".
pub const ALLOWED_CHORDS: &str = "only Ctrl+Shift with a key, Ctrl+Tab, F11 and the zoom keys can";

/// The canonical default keymap (PLAN §Keybindings; ui-spec.toml `[keys]`): each action's chords, the first one
/// shown on its palette row. Empty = palette only.
/// Quick launch (user decision 2026-12-14) has one chord per program, fixed whatever the chooser shows; the agents' are
/// in their table (`vm::tabs`).
pub const DEFAULT_KEYS: [(&str, &[&str]); KEYS_BEFORE.len() + AGENTS + KEYS_AFTER.len()] =
    around(&KEYS_BEFORE, &tabs::KEYS, &KEYS_AFTER);

const KEYS_BEFORE: [(&str, &[&str]); 3] = [
    ("palette.open", &["Ctrl+Shift+P"]),
    ("tab.new", &["Ctrl+Shift+T"]),
    ("tab.new_shell", &["Ctrl+Shift+1"]),
];

const KEYS_AFTER: [(&str, &[&str]); 39] = [
    ("tab.close", &["Ctrl+Shift+W"]),
    // A letter, so every layout has it where the letter is.
    ("tab.reopen", &["Ctrl+Shift+R"]),
    ("tab.closed", &[]),
    ("tab.next", &["Ctrl+Tab"]),
    ("tab.prev", &["Ctrl+Shift+Tab"]),
    // The side buttons of a mouse do both; `Alt+Left` belongs to the terminal's programs.
    ("nav.back", &[]),
    ("nav.forward", &[]),
    ("worktree.next", &["Ctrl+Shift+]"]),
    ("worktree.prev", &["Ctrl+Shift+["]),
    ("worktree.create", &["Ctrl+Shift+N"]),
    ("panel.search", &["Ctrl+Shift+S"]),
    ("session.goto", &["Ctrl+Shift+O"]),
    ("sidebar.focus", &["Ctrl+Shift+E"]),
    ("agents.focus", &["Ctrl+Shift+A"]),
    ("sidebar.toggle", &["Ctrl+Shift+B"]),
    ("files.toggle", &["Ctrl+Shift+G"]),
    ("change.next", &["Ctrl+Shift+."]),
    ("change.prev", &["Ctrl+Shift+,"]),
    ("edit.copy", &["Ctrl+Shift+C"]),
    ("edit.paste", &["Ctrl+Shift+V", "Ctrl+V"]),
    ("edit.find", &["Ctrl+Shift+F"]),
    ("terminal.clear", &["Ctrl+Shift+L"]),
    // Keyboard scrolling of the visible terminal (user decision 2026-12-22).
    ("scroll.page_up", &["Ctrl+Shift+PageUp"]),
    ("scroll.page_down", &["Ctrl+Shift+PageDown"]),
    ("scroll.top", &["Ctrl+Shift+Home"]),
    ("scroll.bottom", &["Ctrl+Shift+End"]),
    ("scroll.prompt_prev", &[]),
    ("scroll.prompt_next", &[]),
    ("project.add", &[]),
    ("tab.rename", &[]),
    ("agent.next_blocked", &["Ctrl+Shift+J"]),
    ("tab.move_left", &[]),
    ("tab.move_right", &[]),
    ("config.reload", &[]),
    ("update.check", &[]),
    ("zoom.in", &["Ctrl+=", "Ctrl++"]),
    ("zoom.out", &["Ctrl+-"]),
    ("zoom.reset", &["Ctrl+0"]),
    ("window.full_screen", &["F11"]),
];

/// The config value that unbinds an action.
pub const NONE: &str = "none";

/// The US keyboard's digit and punctuation keys: `Ctrl+Shift+` one of them names the key at that place on the
/// active layout, whatever it types there (PLAN §Keybindings, layout rule).
pub const POSITIONAL: [char; 21] = [
    '`', '1', '2', '3', '4', '5', '6', '7', '8', '9', '0', '-', '=', '[', ']', '\\', ';', '\'', ',', '.', '/',
];

/// How `Ctrl+Shift+` each [`POSITIONAL`] key arrives on the active keyboard layout. GPUI reports the character a key
/// types and drops Shift from a symbol, so `Ctrl+Shift+1` arrives as `Ctrl+!` on US and German, as `Ctrl+1` on
/// French and `Ctrl+Shift+3` as `Ctrl+§` on German. `ui::actions::key_layout` fills it from the platform's keyboard
/// mapper; the default (no keys) leaves every chord as written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyLayout {
    arrivals: BTreeMap<char, Chord>,
}

impl KeyLayout {
    /// `arrivals`: a [`POSITIONAL`] key and the chord `Ctrl+Shift+<key>` arrives as.
    pub fn new(arrivals: impl IntoIterator<Item = (char, Chord)>) -> KeyLayout {
        KeyLayout {
            arrivals: arrivals.into_iter().collect(),
        }
    }

    /// The chord `chord` arrives as: `Ctrl+Shift+<key>` as the layout delivers the key, anything else as written.
    pub fn arrival(&self, chord: Chord) -> Chord {
        match chord.key {
            Key::Char(c) if chord == Chord::ctrl_shift(chord.key) => self.arrivals.get(&c).copied().unwrap_or(chord),
            _ => chord,
        }
    }

    /// The chord to write for a key that arrived as `chord`: the inverse of [`KeyLayout::arrival`]. One of
    /// [`GLOBAL_EXCEPTIONS`] stays itself.
    pub fn written(&self, chord: Chord) -> Chord {
        let key = self
            .arrivals
            .iter()
            .find(|(_, arrival)| **arrival == chord)
            .map(|(key, _)| *key);
        match key {
            Some(key) if !GLOBAL_EXCEPTIONS.contains(&chord) => Chord::ctrl_shift(Key::Char(key)),
            _ => chord,
        }
    }
}

/// A `[keys]` entry that was ignored or changed another binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeymapWarning {
    /// The key is not an action id.
    UnknownAction(String),
    /// The value is neither a chord nor `"none"`.
    BadChord { action: String, value: String },
    /// The chord is not allowed as a global shortcut (D29); the action keeps its previous binding.
    NotGlobal { action: String, chord: Chord },
    /// Two actions asked for one chord; `dropped` does not get it.
    Conflict {
        chord: Chord,
        kept: &'static str,
        dropped: &'static str,
    },
}

/// Chord ⇄ action bindings after applying `[keys]`, matched as the keys arrive on a [`KeyLayout`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keymap {
    by_chord: BTreeMap<Chord, &'static str>,
    by_action: BTreeMap<&'static str, Chord>,
    layout: KeyLayout,
    /// `by_chord` by the chord each arrives as on `layout`.
    arrived: BTreeMap<Chord, &'static str>,
}

impl Default for Keymap {
    fn default() -> Self {
        Keymap::defaults()
    }
}

impl Keymap {
    /// [`DEFAULT_KEYS`] with nothing rebound.
    pub fn defaults() -> Keymap {
        Keymap::from_config(&BTreeMap::new(), DEFAULT_KEYS.iter().map(|(id, _)| *id)).0
    }

    /// Applies `[keys]` over the defaults. `known` lists every action id (the registry); ids outside it and
    /// outside [`DEFAULT_KEYS`] are reported. A user binding wins over a default one on the same chord.
    pub fn from_config(
        keys: &BTreeMap<String, String>,
        known: impl IntoIterator<Item = &'static str>,
    ) -> (Keymap, Vec<KeymapWarning>) {
        let mut known: Vec<&'static str> = known.into_iter().collect();
        known.extend(DEFAULT_KEYS.iter().map(|(id, _)| *id));
        let mut warnings = Vec::new();
        let mut wanted: BTreeMap<&'static str, Vec<Chord>> = DEFAULT_KEYS
            .iter()
            .map(|(id, chords)| (*id, chords.iter().filter_map(|c| Chord::parse(c)).collect()))
            .collect();
        let mut user: Vec<&'static str> = Vec::new();
        for (action, value) in keys {
            let Some(id) = known.iter().copied().find(|id| id == action) else {
                warnings.push(KeymapWarning::UnknownAction(action.clone()));
                continue;
            };
            if value.trim().eq_ignore_ascii_case(NONE) {
                wanted.insert(id, Vec::new());
                continue;
            }
            match Chord::parse(value) {
                None => warnings.push(KeymapWarning::BadChord {
                    action: action.clone(),
                    value: value.clone(),
                }),
                Some(chord) if !chord.is_global() => warnings.push(KeymapWarning::NotGlobal {
                    action: action.clone(),
                    chord,
                }),
                Some(chord) => {
                    wanted.insert(id, vec![chord]);
                    user.push(id);
                }
            }
        }
        let mut keymap = Keymap {
            by_chord: BTreeMap::new(),
            by_action: BTreeMap::new(),
            layout: KeyLayout::default(),
            arrived: BTreeMap::new(),
        };
        let defaults = wanted
            .keys()
            .copied()
            .filter(|id| !user.contains(id))
            .collect::<Vec<_>>();
        for id in user.into_iter().chain(defaults) {
            for &chord in &wanted[id] {
                match keymap.by_chord.get(&chord) {
                    Some(&kept) => warnings.push(KeymapWarning::Conflict {
                        chord,
                        kept,
                        dropped: id,
                    }),
                    None => {
                        keymap.by_chord.insert(chord, id);
                        keymap.by_action.entry(id).or_insert(chord);
                    }
                }
            }
        }
        keymap.arrived = keymap.by_chord.clone();
        (keymap, warnings)
    }

    /// The keymap matched as the keys arrive on `layout`. Where a positional chord arrives as another bound chord
    /// (German `Ctrl+Shift+0` arrives as zoom in's `Ctrl+=`), the positional one wins and the other is reported.
    pub fn with_layout(self, layout: KeyLayout) -> (Keymap, Vec<KeymapWarning>) {
        let (moved, kept): (Vec<_>, Vec<_>) = self
            .by_chord
            .iter()
            .map(|(&chord, &id)| (chord, layout.arrival(chord), id))
            .partition(|(chord, arrival, _)| chord != arrival);
        let mut arrived = BTreeMap::new();
        let mut warnings = Vec::new();
        for (chord, arrival, id) in moved.into_iter().chain(kept) {
            match arrived.get(&arrival) {
                Some(&kept) => warnings.push(KeymapWarning::Conflict {
                    chord,
                    kept,
                    dropped: id,
                }),
                None => {
                    arrived.insert(arrival, id);
                }
            }
        }
        (
            Keymap {
                layout,
                arrived,
                ..self
            },
            warnings,
        )
    }

    /// The layout the keys are matched on.
    pub fn layout(&self) -> &KeyLayout {
        &self.layout
    }

    /// The action bound to the key that arrived as `chord`.
    pub fn action_for(&self, chord: Chord) -> Option<&'static str> {
        self.arrived.get(&chord).copied()
    }

    /// The (first) chord bound to `action`, shown on its palette row (AC-PAL-07).
    pub fn chord_for(&self, action: &str) -> Option<Chord> {
        self.by_action.get(action).copied()
    }

    /// Every binding, in chord order.
    pub fn bindings(&self) -> impl Iterator<Item = (Chord, &'static str)> + '_ {
        self.by_chord.iter().map(|(chord, id)| (*chord, *id))
    }
}

/// Which element owns keyboard focus outside the palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Terminal,
    /// The PROJECTS tree or the AGENTS list.
    List,
    /// A text field (panel filter, Edit modal field) that handles its own keys.
    Field,
}

/// Keys the open palette consumes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteKey {
    Up,
    Down,
    Enter,
    Escape,
}

/// Keys a focused list consumes (ui-spec.toml `[keys.list]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKey {
    Up,
    Down,
    Left,
    Right,
    First,
    Last,
    Activate,
    Leave,
    EnvPrev,
    EnvNext,
    Remove,
    ReorderUp,
    ReorderDown,
}

/// Where one key goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Palette(PaletteKey),
    /// The palette's query field (typing, editing keys).
    PaletteQuery,
    Global(&'static str),
    List(ListKey),
    /// The focused text field.
    Field,
    /// Encoded and written to the focused terminal's PTY.
    Terminal,
    /// A focused list ignores the key.
    Ignore,
}

fn palette_key(chord: Chord) -> Option<PaletteKey> {
    if chord != Chord::bare(chord.key) {
        return None;
    }
    match chord.key {
        Key::Up => Some(PaletteKey::Up),
        Key::Down => Some(PaletteKey::Down),
        Key::Enter => Some(PaletteKey::Enter),
        Key::Escape => Some(PaletteKey::Escape),
        _ => None,
    }
}

fn list_key(chord: Chord) -> Option<ListKey> {
    if chord == Chord::ctrl_shift(Key::Up) {
        return Some(ListKey::ReorderUp);
    }
    if chord == Chord::ctrl_shift(Key::Down) {
        return Some(ListKey::ReorderDown);
    }
    if chord != Chord::bare(chord.key) {
        return None;
    }
    match chord.key {
        Key::Up => Some(ListKey::Up),
        Key::Down => Some(ListKey::Down),
        Key::Left => Some(ListKey::Left),
        Key::Right => Some(ListKey::Right),
        Key::Home => Some(ListKey::First),
        Key::End => Some(ListKey::Last),
        Key::Enter => Some(ListKey::Activate),
        Key::Escape => Some(ListKey::Leave),
        Key::Char('[') => Some(ListKey::EnvPrev),
        Key::Char(']') => Some(ListKey::EnvNext),
        Key::Delete => Some(ListKey::Remove),
        _ => None,
    }
}

/// The root dispatcher: palette → global → focused list → terminal (PLAN §Palette and action registry).
pub fn dispatch(keymap: &Keymap, palette_open: bool, focus: Focus, chord: Chord) -> Route {
    if palette_open && let Some(key) = palette_key(chord) {
        return Route::Palette(key);
    }
    if let Some(action) = keymap.action_for(chord) {
        return Route::Global(action);
    }
    if palette_open {
        return Route::PaletteQuery;
    }
    match focus {
        Focus::List => list_key(chord).map_or(Route::Ignore, Route::List),
        Focus::Field => Route::Field,
        Focus::Terminal => Route::Terminal,
    }
}

#[cfg(test)]
mod tests;
