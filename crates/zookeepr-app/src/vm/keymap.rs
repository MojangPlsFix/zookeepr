//! Keymap and root key dispatch (M1.U19, D29; PLAN §Keybindings, §Palette and action registry).
//!
//! [`DEFAULT_KEYS`] is the canonical table from PLAN §Keybindings (mirrored in ui-spec.toml `[keys]`). `[keys]`
//! in config.toml rebinds an action to another chord or disables it with `"none"`; rebinding is the only fix
//! for harness collisions such as Pi's `Ctrl+Shift+P`/`Ctrl+Shift+O` on Linux. Only `Ctrl+Shift+<key>` and
//! `Ctrl+Tab`/`Ctrl+Shift+Tab` may be global, plus the zoom chords [`ZOOM_CHORDS`] (the D29 exception); every
//! other chord belongs to the terminal (D29).
//!
//! [`dispatch`] is the one root matcher: palette → global → focused list → terminal.

use std::{collections::BTreeMap, fmt};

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

    /// The chord a `Ctrl+Shift+<digit>` press arrives as, back as that chord: GPUI drops Shift from shifted symbols
    /// and reports the symbol, so `Ctrl+Shift+1` comes in as `Ctrl+!`. The symbols are the US layout's digit row
    /// (`!@#$%^&*()`); every other chord is returned unchanged.
    pub fn unshift_digit(self) -> Chord {
        const SHIFTED: [char; 10] = [')', '!', '@', '#', '$', '%', '^', '&', '*', '('];
        match self.key {
            Key::Char(c) if self.ctrl && !self.shift => match SHIFTED.iter().position(|&s| s == c) {
                Some(digit) => Chord {
                    shift: true,
                    key: Key::Char(char::from(b'0' + digit as u8)),
                    ..self
                },
                None => self,
            },
            _ => self,
        }
    }

    /// D29: only `Ctrl+Shift+<key>` (never `Ctrl+Shift+-`, the `Ctrl+_` undo) and `Ctrl+Tab`/`Ctrl+Shift+Tab`,
    /// plus the zoom chords (the D29 exception).
    pub fn is_global(self) -> bool {
        ZOOM_CHORDS.contains(&self)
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

/// The zoom chords, app-global like in any app (D29 exception, user decision 2026-12-14): `Ctrl+=` and `Ctrl++`
/// zoom in (`Ctrl++` is how `Ctrl+Shift+=` arrives: GPUI drops Shift from shifted symbols), `Ctrl+-` out and
/// `Ctrl+0` reset. `[keys]` rebinds or unbinds them like any other chord.
pub const ZOOM_CHORDS: [Chord; 4] = [
    Chord::ctrl(Key::Char('=')),
    Chord::ctrl(Key::Char('+')),
    Chord::ctrl(Key::Char('-')),
    Chord::ctrl(Key::Char('0')),
];

/// The canonical default keymap (PLAN §Keybindings; ui-spec.toml `[keys]`): each action's chords, the first one
/// shown on its palette row. Empty = palette only.
pub const DEFAULT_KEYS: [(&str, &[&str]); 29] = [
    ("palette.open", &["Ctrl+Shift+P"]),
    ("tab.new", &["Ctrl+Shift+T"]),
    // Quick launch (user decision 2026-12-14): one chord per program, fixed whatever the chooser shows.
    ("tab.new_shell", &["Ctrl+Shift+1"]),
    ("tab.new_claude", &["Ctrl+Shift+2"]),
    ("tab.new_codex", &["Ctrl+Shift+3"]),
    ("tab.new_omp", &["Ctrl+Shift+4"]),
    ("tab.new_pi", &["Ctrl+Shift+5"]),
    ("tab.close", &["Ctrl+Shift+W"]),
    ("tab.next", &["Ctrl+Tab"]),
    ("tab.prev", &["Ctrl+Shift+Tab"]),
    ("worktree.next", &["Ctrl+Shift+]"]),
    ("worktree.prev", &["Ctrl+Shift+["]),
    ("worktree.create", &["Ctrl+Shift+N"]),
    ("panel.search", &["Ctrl+Shift+F"]),
    ("session.goto", &["Ctrl+Shift+O"]),
    ("sidebar.focus", &["Ctrl+Shift+E"]),
    ("agents.focus", &["Ctrl+Shift+A"]),
    ("sidebar.toggle", &["Ctrl+Shift+B"]),
    ("edit.copy", &["Ctrl+Shift+C"]),
    ("edit.paste", &["Ctrl+Shift+V"]),
    ("project.add", &[]),
    ("project.goto", &[]),
    ("tab.rename", &[]),
    ("tab.move_left", &[]),
    ("tab.move_right", &[]),
    ("config.reload", &[]),
    ("zoom.in", &["Ctrl+=", "Ctrl++"]),
    ("zoom.out", &["Ctrl+-"]),
    ("zoom.reset", &["Ctrl+0"]),
];

/// The config value that unbinds an action.
pub const NONE: &str = "none";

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

/// Chord ⇄ action bindings after applying `[keys]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keymap {
    by_chord: BTreeMap<Chord, &'static str>,
    by_action: BTreeMap<&'static str, Chord>,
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
        (keymap, warnings)
    }

    /// The action bound to `chord`.
    pub fn action_for(&self, chord: Chord) -> Option<&'static str> {
        self.by_chord.get(&chord).copied()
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
mod tests {
    use super::*;

    fn keys(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    fn c(text: &str) -> Chord {
        Chord::parse(text).unwrap_or_else(|| panic!("chord {text}"))
    }

    #[test]
    fn chord_parse_and_label_round_trip() {
        for text in [
            "Ctrl+Shift+P",
            "Ctrl+Tab",
            "Ctrl+Shift+Tab",
            "Ctrl+Shift+]",
            "Ctrl+Shift+[",
            "Alt+1",
            "Ctrl+Shift+-",
            "Ctrl+Shift+Up",
            "F5",
            "F24",
            "Escape",
            "Shift+Tab",
            "Ctrl+Shift+Alt+PageDown",
        ] {
            assert_eq!(c(text).to_string(), text);
        }
        assert_eq!(c("ctrl+shift+p"), c("Shift+Ctrl+P"));
        assert_eq!(c("Esc"), Chord::bare(Key::Escape));
        assert_eq!(c(" Ctrl+Shift+Y "), Chord::ctrl_shift(Key::Char('y')));
        assert_eq!(
            c("Ctrl++"),
            Chord {
                ctrl: true,
                ..Chord::bare(Key::Char('+'))
            }
        );
        // A key is neither whitespace (`Ctrl+ `, U+3000) nor a control char (U+0001), and `\t` is both.
        for bad in [
            "",
            "Ctrl+",
            "Hyper+P",
            "Ctrl+Ctrl+P",
            "F0",
            "F25",
            "F100",
            "Fx",
            "Ctrl+Shift+Bogus",
            "\t",
            "Ctrl+ ",
            "Ctrl+\u{3000}",
            "\u{1}",
        ] {
            assert_eq!(Chord::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn global_rule_is_d29() {
        for g in [
            "Ctrl+Shift+P",
            "Ctrl+Tab",
            "Ctrl+Shift+Tab",
            "Ctrl+Shift+]",
            "Ctrl+Shift+Up",
            "Ctrl+Shift+1",
        ] {
            assert!(c(g).is_global(), "{g}");
        }
        for t in [
            "Ctrl+P",
            "Ctrl+C",
            "Ctrl+1",
            "Alt+F",
            "Alt+1",
            "Escape",
            "Shift+Tab",
            "F5",
            "Ctrl+Shift+-",
            "Ctrl+Alt+Tab",
            "Ctrl+Shift+Alt+P",
            "Shift+P",
            "Tab",
        ] {
            assert!(!c(t).is_global(), "{t}");
        }
    }

    #[test]
    fn defaults_are_the_plan_table() {
        let map = Keymap::defaults();
        assert_eq!(map.action_for(c("Ctrl+Shift+P")), Some("palette.open"));
        assert_eq!(map.action_for(c("Ctrl+Tab")), Some("tab.next"));
        assert_eq!(map.action_for(c("Ctrl+Shift+Tab")), Some("tab.prev"));
        assert_eq!(map.chord_for("worktree.next"), Some(c("Ctrl+Shift+]")));
        assert_eq!(map.chord_for("project.add"), None);
        assert_eq!(map.action_for(c("Ctrl+Shift+1")), Some("tab.new_shell"));
        assert_eq!(map.action_for(c("Ctrl+Shift+5")), Some("tab.new_pi"));
        assert_eq!(map.bindings().count(), 24);
        assert_eq!(Keymap::default(), map);
        for (chord, _) in map.bindings() {
            assert!(chord.is_global(), "{chord}");
        }
    }

    #[test]
    fn zoom_chords_are_global_by_default() {
        let map = Keymap::defaults();
        for (chord, id) in [
            ("Ctrl+=", "zoom.in"),
            ("Ctrl++", "zoom.in"),
            ("Ctrl+-", "zoom.out"),
            ("Ctrl+0", "zoom.reset"),
        ] {
            assert!(c(chord).is_global(), "{chord}");
            for focus in [Focus::Terminal, Focus::List, Focus::Field] {
                assert_eq!(dispatch(&map, false, focus, c(chord)), Route::Global(id), "{chord}");
            }
        }
        // The palette row shows the first of zoom.in's two chords.
        assert_eq!(map.chord_for("zoom.in"), Some(c("Ctrl+=")));
        assert_eq!(map.chord_for("zoom.out"), Some(c("Ctrl+-")));
        assert_eq!(map.chord_for("zoom.reset"), Some(c("Ctrl+0")));
        // Only those exact chords: with Shift or Alt, or another digit, D29 still gives them to the terminal.
        for t in [
            "Ctrl+Shift+-",
            "Ctrl+_",
            "Ctrl+Alt+=",
            "Ctrl+Alt+0",
            "Ctrl+1",
            "Ctrl+9",
            "Alt+-",
            "Shift+=",
            "-",
            "=",
            "0",
        ] {
            assert!(!c(t).is_global(), "{t}");
            assert_eq!(dispatch(&map, false, Focus::Terminal, c(t)), Route::Terminal, "{t}");
        }
    }

    #[test]
    fn zoom_chords_rebind_and_unbind() {
        // "none" gives Ctrl+- back to the terminal; a rebind moves both of zoom.in's chords.
        let (map, warnings) = Keymap::from_config(&keys(&[("zoom.out", "none"), ("zoom.in", "Ctrl+Shift+=")]), []);
        assert!(warnings.is_empty(), "{warnings:?}");
        for freed in ["Ctrl+-", "Ctrl+=", "Ctrl++"] {
            assert_eq!(
                dispatch(&map, false, Focus::Terminal, c(freed)),
                Route::Terminal,
                "{freed}"
            );
        }
        assert_eq!(
            dispatch(&map, false, Focus::Terminal, c("Ctrl+Shift+=")),
            Route::Global("zoom.in")
        );
        assert_eq!(map.chord_for("zoom.out"), None);
        assert_eq!(map.action_for(c("Ctrl+0")), Some("zoom.reset"));

        // A zoom chord is global for any action; the user binding wins.
        let (map, warnings) = Keymap::from_config(&keys(&[("tab.new", "Ctrl+0")]), []);
        assert_eq!(map.action_for(c("Ctrl+0")), Some("tab.new"));
        assert_eq!(map.chord_for("zoom.reset"), None);
        assert_eq!(
            warnings,
            vec![KeymapWarning::Conflict {
                chord: c("Ctrl+0"),
                kept: "tab.new",
                dropped: "zoom.reset"
            }]
        );
        // Losing one of two chords keeps the other.
        let (map, warnings) = Keymap::from_config(&keys(&[("tab.new", "Ctrl++")]), []);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(map.chord_for("zoom.in"), Some(c("Ctrl+=")));
        assert_eq!(map.action_for(c("Ctrl+=")), Some("zoom.in"));
        assert_eq!(map.action_for(c("Ctrl++")), Some("tab.new"));
        let (map, _) = Keymap::from_config(&keys(&[("tab.new", "Ctrl+=")]), []);
        assert_eq!(map.chord_for("zoom.in"), Some(c("Ctrl++")));
    }

    #[test]
    fn rebind_none_and_collisions() {
        let known = ["palette.open", "worktree.rename"];
        // Harness collision (Pi on Linux): move the palette off Ctrl+Shift+P, unbind Go to session.
        let (map, warnings) = Keymap::from_config(
            &keys(&[("palette.open", "Ctrl+Shift+K"), ("session.goto", "none")]),
            known,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(map.action_for(c("Ctrl+Shift+K")), Some("palette.open"));
        assert_eq!(map.action_for(c("Ctrl+Shift+P")), None);
        assert_eq!(map.action_for(c("Ctrl+Shift+O")), None);
        assert_eq!(map.chord_for("session.goto"), None);
        assert_eq!(
            dispatch(&map, false, Focus::Terminal, c("Ctrl+Shift+P")),
            Route::Terminal
        );

        // A palette-only action gains a chord; "NONE" is case-insensitive.
        let (map, warnings) = Keymap::from_config(
            &keys(&[("worktree.rename", "Ctrl+Shift+Y"), ("tab.new", " NONE ")]),
            known,
        );
        assert!(warnings.is_empty());
        assert_eq!(map.chord_for("worktree.rename"), Some(c("Ctrl+Shift+Y")));
        assert_eq!(map.chord_for("tab.new"), None);

        // A user binding takes a default chord; the displaced action is unbound and reported.
        let (map, warnings) = Keymap::from_config(&keys(&[("worktree.rename", "Ctrl+Shift+N")]), known);
        assert_eq!(map.action_for(c("Ctrl+Shift+N")), Some("worktree.rename"));
        assert_eq!(map.chord_for("worktree.create"), None);
        assert_eq!(
            warnings,
            vec![KeymapWarning::Conflict {
                chord: c("Ctrl+Shift+N"),
                kept: "worktree.rename",
                dropped: "worktree.create"
            }]
        );

        // Bad entries are reported and leave the default in force.
        let (map, warnings) = Keymap::from_config(
            &keys(&[
                ("bogus.action", "Ctrl+Shift+Q"),
                ("tab.close", "Ctrl+W"),
                ("tab.new", "Ctrl+Shift+Nope"),
            ]),
            known,
        );
        assert_eq!(map, Keymap::defaults());
        assert_eq!(
            warnings,
            vec![
                KeymapWarning::UnknownAction("bogus.action".into()),
                KeymapWarning::NotGlobal {
                    action: "tab.close".into(),
                    chord: c("Ctrl+W")
                },
                KeymapWarning::BadChord {
                    action: "tab.new".into(),
                    value: "Ctrl+Shift+Nope".into()
                },
            ]
        );
    }

    #[test]
    fn dispatch_order() {
        let map = Keymap::defaults();
        let up = Chord::bare(Key::Up);
        // Palette first for its four keys, in any focus.
        for focus in [Focus::Terminal, Focus::List, Focus::Field] {
            assert_eq!(dispatch(&map, true, focus, up), Route::Palette(PaletteKey::Up));
            assert_eq!(dispatch(&map, true, focus, c("Down")), Route::Palette(PaletteKey::Down));
            assert_eq!(
                dispatch(&map, true, focus, c("Enter")),
                Route::Palette(PaletteKey::Enter)
            );
            assert_eq!(
                dispatch(&map, true, focus, c("Escape")),
                Route::Palette(PaletteKey::Escape)
            );
            assert_eq!(
                dispatch(&map, true, focus, c("Ctrl+Shift+N")),
                Route::Global("worktree.create")
            );
            assert_eq!(dispatch(&map, true, focus, c("W")), Route::PaletteQuery);
            assert_eq!(dispatch(&map, true, focus, c("Shift+Up")), Route::PaletteQuery);
            assert_eq!(
                dispatch(&map, false, focus, c("Ctrl+Shift+P")),
                Route::Global("palette.open")
            );
        }
        // Then the focused list.
        let list = |k: &str| dispatch(&map, false, Focus::List, c(k));
        assert_eq!(list("Up"), Route::List(ListKey::Up));
        assert_eq!(list("Down"), Route::List(ListKey::Down));
        assert_eq!(list("Left"), Route::List(ListKey::Left));
        assert_eq!(list("Right"), Route::List(ListKey::Right));
        assert_eq!(list("Enter"), Route::List(ListKey::Activate));
        assert_eq!(list("Escape"), Route::List(ListKey::Leave));
        assert_eq!(list("["), Route::List(ListKey::EnvPrev));
        assert_eq!(list("]"), Route::List(ListKey::EnvNext));
        assert_eq!(list("Delete"), Route::List(ListKey::Remove));
        assert_eq!(list("Ctrl+Shift+Up"), Route::List(ListKey::ReorderUp));
        assert_eq!(list("Ctrl+Shift+Down"), Route::List(ListKey::ReorderDown));
        assert_eq!(list("Shift+Up"), Route::Ignore);
        assert_eq!(list("Ctrl+Up"), Route::Ignore);
        assert_eq!(list("Ctrl+Shift+Left"), Route::Ignore);
        assert_eq!(list("X"), Route::Ignore);
        assert_eq!(dispatch(&map, false, Focus::Field, c("X")), Route::Field);
        // Then the terminal: AC-KEY-03 chords trigger no app action.
        for k in [
            "Ctrl+C",
            "Ctrl+P",
            "Alt+1",
            "Alt+F",
            "Escape",
            "Shift+Tab",
            "F5",
            "Ctrl+Shift+-",
            "Up",
        ] {
            assert_eq!(dispatch(&map, false, Focus::Terminal, c(k)), Route::Terminal, "{k}");
        }
    }
}
