//! The select box of the settings page (AC-CONFIG-25): one value of a fixed list, chosen from a small list at its field.
//! What the keys do in the open list, and where it stands.

use super::Act;

/// An entry of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    /// More about it, for a screen reader.
    pub about: Option<&'static str>,
    /// The value in force.
    pub chosen: bool,
    /// What choosing it asks for.
    pub act: Act,
}

/// The entry the open list starts at: the one in force.
pub fn start(choices: &[Choice]) -> usize {
    choices.iter().position(|choice| choice.chosen).unwrap_or(0)
}

/// What a key does in the open list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// To this entry; nothing is chosen yet.
    To(usize),
    Choose,
    /// The list goes, the focus stays with the field.
    Close,
    /// The list goes, and the key does what it does anywhere: the focus moves on.
    Leave,
    /// Nothing, here or below.
    Stay,
}

/// `key` (GPUI's name of it) pressed with entry `at` of `choices` marked; `None` for a chord, which is not the list's.
pub fn press(choices: &[Choice], at: usize, key: &str, plain: bool) -> Option<Press> {
    if key == "tab" {
        return Some(Press::Leave);
    }
    if !plain {
        return None;
    }
    let last = choices.len().saturating_sub(1);
    Some(match key {
        "up" => Press::To(at.saturating_sub(1)),
        "down" => Press::To((at + 1).min(last)),
        "home" => Press::To(0),
        "end" => Press::To(last),
        "enter" | "space" => Press::Choose,
        "escape" => Press::Close,
        // The next entry that begins so, from the marked one round.
        letter => {
            let begins = |i: &usize| choices[*i].label.to_lowercase().starts_with(letter);
            let round = (at + 1..choices.len()).chain(0..choices.len().min(at + 1));
            round.into_iter().find(begins).map_or(Press::Stay, Press::To)
        }
    })
}

/// The room kept between the list and the window's edge.
pub const EDGE: f32 = 8.0;
/// The highest list; a longer one scrolls.
pub const LIST_MAX: f32 = 320.0;

/// The top and the height of a list `wanted` px high at a field from `top` to `bottom` in a window `window` px high: below
/// it, or above where there is more room and it is needed.
pub fn place((top, bottom): (f32, f32), wanted: f32, window: f32) -> (f32, f32) {
    let wanted = wanted.min(LIST_MAX);
    let (above, below) = ((top - EDGE).max(0.0), (window - EDGE - bottom).max(0.0));
    if wanted <= below || below >= above {
        (bottom, wanted.min(below))
    } else {
        let height = wanted.min(above);
        (top - height, height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices(labels: &[&str], chosen: usize) -> Vec<Choice> {
        let choice = |(at, label): (usize, &&str)| Choice {
            label: (*label).to_owned(),
            about: None,
            chosen: at == chosen,
            act: Act::Keep,
        };
        labels.iter().enumerate().map(choice).collect()
    }

    /// AC-CONFIG-25.
    #[test]
    fn the_keys_move_choose_and_leave() {
        let list = choices(&["Owl", "Peanut", "Penguin", "None"], 1);
        assert_eq!(start(&list), 1);
        assert_eq!(start(&choices(&["Owl"], 9)), 0);
        for (at, key, does) in [
            (1, "up", Press::To(0)),
            (0, "up", Press::To(0)),
            (1, "down", Press::To(2)),
            (3, "down", Press::To(3)),
            (2, "home", Press::To(0)),
            (0, "end", Press::To(3)),
            // One after the other, and round again.
            (0, "p", Press::To(1)),
            (1, "p", Press::To(2)),
            (2, "p", Press::To(1)),
            (0, "o", Press::To(0)),
            (3, "o", Press::To(0)),
            (1, "x", Press::Stay),
            (1, "f5", Press::Stay),
            (1, "enter", Press::Choose),
            (1, "space", Press::Choose),
            (1, "escape", Press::Close),
            (1, "tab", Press::Leave),
        ] {
            assert_eq!(press(&list, at, key, true), Some(does), "{key} at {at}");
        }
        assert_eq!(press(&list, 1, "tab", false), Some(Press::Leave), "Shift+Tab");
        assert_eq!(press(&list, 1, "p", false), None, "a chord of the app");
    }

    /// AC-CONFIG-25: whole where it fits, else on the side with more room, and never out of the window.
    #[test]
    fn it_stands_below_or_above_and_in_the_window() {
        assert_eq!(place((100.0, 124.0), 200.0, 800.0), (124.0, 200.0));
        assert_eq!(place((100.0, 124.0), 900.0, 800.0), (124.0, LIST_MAX));
        assert_eq!(place((600.0, 624.0), 200.0, 800.0), (400.0, 200.0));
        assert_eq!(place((600.0, 624.0), 168.0, 800.0), (624.0, 168.0));
        // A low window: the roomier side, and it scrolls.
        assert_eq!(place((100.0, 124.0), 500.0, 360.0), (124.0, 228.0));
        assert_eq!(place((300.0, 324.0), 500.0, 360.0), (8.0, 292.0));
    }
}
