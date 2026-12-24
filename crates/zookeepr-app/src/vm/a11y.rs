//! Accessibility decisions (D30a, M5.U3): accessible names from the visible copy, the keys that walk the chrome
//! focus stops (FIXTURES §7.2.1) and the roving focus inside a one-stop list (the tab strip, Attention).

use crate::vm::keymap::{Chord, Key};

/// What a screen reader announces for a control: its label and the chord that runs it (`aria-keyshortcuts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name<'a> {
    pub label: &'a str,
    pub chord: Option<&'a str>,
}

impl<'a> Name<'a> {
    /// The name of a control from its tooltip. R15 tooltips put the chord after two spaces
    /// (`Filter projects  Ctrl+Shift+S`): the label is the text before them, the chord the text after.
    pub fn of(tooltip: &'a str) -> Name<'a> {
        match tooltip.split_once("  ") {
            Some((label, chord)) if !chord.trim().is_empty() => Name {
                label: label.trim_end(),
                chord: Some(chord.trim()),
            },
            _ => Name {
                label: tooltip,
                chord: None,
            },
        }
    }
}

/// The R15 tooltip [`Name::of`] reads back: `label`, and its action's `chord` after two spaces when it has one.
pub fn tooltip(label: &str, chord: Option<Chord>) -> String {
    match chord {
        Some(chord) => format!("{label}  {chord}"),
        None => label.to_owned(),
    }
}

/// `Tab` and `Shift+Tab` outside the terminal: the next or previous chrome focus stop. The terminal keeps both
/// (they reach the PTY), and so do the overlays that walk their own stops (palette, Edit modal, dialog).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Traverse {
    Next,
    Prev,
}

impl Traverse {
    pub fn from_chord(chord: Chord) -> Option<Traverse> {
        if chord.key != Key::Tab || chord.ctrl || chord.alt {
            return None;
        }
        Some(if chord.shift { Traverse::Prev } else { Traverse::Next })
    }
}

/// A key inside a one-stop list with roving focus: arrows along the list's axis, `Home`, `End`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rove {
    Back,
    Forward,
    First,
    Last,
}

impl Rove {
    /// The key named by a GPUI keystroke; `horizontal` lists (the tab strip) take ←/→, vertical ones ↑/↓.
    /// Chords with modifiers belong to the keymap (`plain = false`).
    pub fn parse(key: &str, horizontal: bool, plain: bool) -> Option<Rove> {
        if !plain {
            return None;
        }
        match (key, horizontal) {
            ("left", true) | ("up", false) => Some(Rove::Back),
            ("right", true) | ("down", false) => Some(Rove::Forward),
            ("home", _) => Some(Rove::First),
            ("end", _) => Some(Rove::Last),
            _ => None,
        }
    }

    /// The item focus moves to from `at` in a list of `len` (> 0); it stops at both ends, as the rail does.
    pub fn from(self, at: usize, len: usize) -> usize {
        let last = len.saturating_sub(1);
        match self {
            Rove::Back => at.saturating_sub(1),
            Rove::Forward => (at + 1).min(last),
            Rove::First => 0,
            Rove::Last => last,
        }
    }
}

/// The one tab stop of a roving list (`items` in order): the focused item, else the `current` one (the active
/// tab), else the first. `Tab` enters the list there and leaves it from wherever arrows moved the focus.
pub fn roving_stop<'a>(items: &[&'a str], focused: Option<&str>, current: Option<&str>) -> Option<&'a str> {
    let find = |id: Option<&str>| id.and_then(|id| items.iter().copied().find(|item| *item == id));
    find(focused)
        .or_else(|| find(current))
        .or_else(|| items.first().copied())
}

/// The item `step` moves focus to from `from` in `items`; `None` when `from` is not listed.
pub fn rove_to<'a>(items: &[&'a str], from: &str, step: Rove) -> Option<&'a str> {
    let at = items.iter().position(|item| *item == from)?;
    items.get(step.from(at, items.len())).copied()
}

/// `Enter` and `Space` press the focused button (one action per key down).
pub fn activates(key: &str, plain: bool) -> bool {
    plain && matches!(key, "enter" | "space")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tooltip_reads_back_as_its_name_and_chord() {
        let tip = tooltip("Search everything", Chord::parse("Ctrl+Shift+O"));
        assert_eq!(tip, "Search everything  Ctrl+Shift+O");
        assert_eq!(Name::of(&tip).chord, Some("Ctrl+Shift+O"));
        assert_eq!(tooltip("Search everything", None), "Search everything");
    }

    #[test]
    fn a_tooltip_chord_is_split_from_the_name() {
        assert_eq!(
            Name::of("Filter projects  Ctrl+Shift+S"),
            Name {
                label: "Filter projects",
                chord: Some("Ctrl+Shift+S")
            }
        );
        assert_eq!(
            Name::of("Settings"),
            Name {
                label: "Settings",
                chord: None
            }
        );
        // One space is part of the name; a trailing double space carries no chord.
        assert_eq!(Name::of("WSL · Arch (stopped)").label, "WSL · Arch (stopped)");
        assert_eq!(
            Name::of("Close  "),
            Name {
                label: "Close  ",
                chord: None
            }
        );
    }

    #[test]
    fn only_plain_and_shift_tab_walk_the_chrome() {
        let tab = Chord::bare(Key::Tab);
        assert_eq!(Traverse::from_chord(tab), Some(Traverse::Next));
        assert_eq!(Traverse::from_chord(Chord { shift: true, ..tab }), Some(Traverse::Prev));
        // Ctrl+Tab is tab.next; Alt+Tab belongs to the OS; other keys never walk.
        assert_eq!(Traverse::from_chord(Chord::ctrl(Key::Tab)), None);
        assert_eq!(Traverse::from_chord(Chord { alt: true, ..tab }), None);
        assert_eq!(Traverse::from_chord(Chord::bare(Key::Enter)), None);
    }

    #[test]
    fn roving_keys_follow_the_list_axis() {
        assert_eq!(Rove::parse("left", true, true), Some(Rove::Back));
        assert_eq!(Rove::parse("right", true, true), Some(Rove::Forward));
        assert_eq!(Rove::parse("up", false, true), Some(Rove::Back));
        assert_eq!(Rove::parse("down", false, true), Some(Rove::Forward));
        assert_eq!(Rove::parse("up", true, true), None);
        assert_eq!(Rove::parse("right", false, true), None);
        assert_eq!(Rove::parse("home", false, true), Some(Rove::First));
        assert_eq!(Rove::parse("end", true, true), Some(Rove::Last));
        assert_eq!(Rove::parse("left", true, false), None);
        assert_eq!(Rove::parse("enter", true, true), None);
    }

    #[test]
    fn roving_stops_at_both_ends() {
        assert_eq!(Rove::Forward.from(0, 3), 1);
        assert_eq!(Rove::Forward.from(2, 3), 2);
        assert_eq!(Rove::Back.from(2, 3), 1);
        assert_eq!(Rove::Back.from(0, 3), 0);
        assert_eq!(Rove::First.from(2, 3), 0);
        assert_eq!(Rove::Last.from(0, 3), 2);
        assert_eq!(Rove::Last.from(0, 1), 0);
    }

    #[test]
    fn a_roving_list_has_one_stop() {
        let items = ["a", "b", "c"];
        assert_eq!(roving_stop(&items, Some("c"), Some("b")), Some("c"));
        assert_eq!(roving_stop(&items, None, Some("b")), Some("b"));
        assert_eq!(roving_stop(&items, Some("gone"), Some("b")), Some("b"));
        assert_eq!(roving_stop(&items, None, Some("gone")), Some("a"));
        assert_eq!(roving_stop(&items, None, None), Some("a"));
        assert_eq!(roving_stop(&[], Some("a"), Some("a")), None);
    }

    #[test]
    fn roving_moves_by_position() {
        let items = ["a", "b", "c"];
        assert_eq!(rove_to(&items, "a", Rove::Forward), Some("b"));
        assert_eq!(rove_to(&items, "c", Rove::Forward), Some("c"));
        assert_eq!(rove_to(&items, "b", Rove::Back), Some("a"));
        assert_eq!(rove_to(&items, "a", Rove::Last), Some("c"));
        assert_eq!(rove_to(&items, "c", Rove::First), Some("a"));
        assert_eq!(rove_to(&items, "x", Rove::Forward), None);
    }

    #[test]
    fn enter_and_space_press_a_button() {
        assert!(activates("enter", true));
        assert!(activates("space", true));
        assert!(!activates("enter", false));
        assert!(!activates("a", true));
    }
}
