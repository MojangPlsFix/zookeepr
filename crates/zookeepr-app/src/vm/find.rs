//! Find in the terminal (AC-TERM-17 to 20): what the line over the terminal says, and where a step scrolls to.
//!
//! The search itself is `zookeepr_vt::find`; `ui/terminal_view/find.rs` runs its turns.

use zookeepr_vt::{
    find::{Found, Match, Toward},
    text::{Scrollbar, Selection},
};

use crate::vm::terminal_input::{Span, selection_spans};

/// The action that opens the line.
pub const EDIT_FIND: &str = "edit.find";
/// `copy.find_placeholder`, and `copy.find_placeholder_screen` over a full-screen program, which has no history.
pub const PLACEHOLDER: &str = "Find in terminal";
pub const PLACEHOLDER_SCREEN: &str = "Find on this screen";
/// `copy.no_matches`, and `copy.find_none_screen` over a full-screen program.
const NONE: &str = "No matches";
const NONE_SCREEN: &str = "Not on this screen";
/// `copy.tooltip_find_older` and `copy.tooltip_find_newer`: the buttons beside the count, with the field's keys.
pub const TOOLTIP_OLDER: &str = "Older match  Up, Enter";
pub const TOOLTIP_NEWER: &str = "Newer match  Down, Shift+Enter";

pub const fn placeholder(full_screen: bool) -> &'static str {
    if full_screen { PLACEHOLDER_SCREEN } else { PLACEHOLDER }
}

/// The count at the line's end: `3 of 12` once a step chose a match (1 is the newest), else `12 matches`; `50000+`
/// when the search stopped at its limit; nothing while a search has found nothing yet.
pub fn count(found: &Found, full_screen: bool) -> String {
    let total = match (found.complete, found.reading()) {
        (false, false) => format!("{}+", found.total),
        _ => found.total.to_string(),
    };
    match (found.total, found.selected) {
        (0, _) if found.reading() => String::new(),
        (0, _) if full_screen => NONE_SCREEN.to_owned(),
        (0, _) => NONE.to_owned(),
        (_, Some(selected)) => format!("{} of {total}", selected + 1),
        (1, None) => "1 match".to_owned(),
        (_, None) => format!("{total} matches"),
    }
}

/// The step a key of the line asks for: Enter and Up go up to older output, where a search from the prompt looks, and
/// Shift+Enter and Down back down.
pub fn step(key: &str, shift: bool, other: bool) -> Option<Toward> {
    match (key, shift, other) {
        ("enter" | "up", false, false) => Some(Toward::Older),
        ("enter", true, false) | ("down", false, false) => Some(Toward::Newer),
        _ => None,
    }
}

/// The cells of `found` in a `grid` (columns, rows).
pub fn spans(found: &[Match], grid: (u16, u16)) -> Vec<Span> {
    let rows = |m: &Match| {
        let sel = Selection {
            start: (m.start.0, u32::from(m.start.1)),
            end: (m.end.0, u32::from(m.end.1)),
            rectangle: false,
        };
        selection_spans(&sel, 0, grid)
    };
    found.iter().flat_map(rows).collect()
}

/// The first row to show so that the match in rows `first..=last` is in view below the `covered` rows under the line;
/// `None` when it is already.
pub fn reveal((first, last): (u32, u32), bar: Scrollbar, covered: u64) -> Option<usize> {
    let (first, last) = (u64::from(first), u64::from(last));
    let shown = first >= bar.offset + covered && last < bar.offset + bar.len;
    let top = first.saturating_sub(bar.len / 2).min(bar.max_offset());
    (!shown && top != bar.offset).then(|| usize::try_from(top).unwrap_or(usize::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zookeepr_vt::find::FIND_MAX;

    fn found(total: usize, selected: Option<usize>, complete: bool) -> Found {
        Found {
            total,
            selected,
            complete,
            ..Found::default()
        }
    }

    #[test]
    fn the_count_says_what_was_found() {
        for (f, full_screen, want) in [
            (found(0, None, false), false, ""),
            (found(0, None, true), false, "No matches"),
            (found(0, None, true), true, "Not on this screen"),
            (found(1, None, true), false, "1 match"),
            (found(12, None, false), true, "12 matches"),
            (found(12, Some(2), true), false, "3 of 12"),
            (found(FIND_MAX, None, true), false, "50000 matches"),
            (found(FIND_MAX, None, false), false, "50000+ matches"),
            (found(FIND_MAX, Some(0), false), false, "1 of 50000+"),
        ] {
            assert_eq!(count(&f, full_screen), want, "{f:?}");
        }
        assert_eq!(
            (placeholder(false), placeholder(true)),
            (PLACEHOLDER, PLACEHOLDER_SCREEN)
        );
    }

    #[test]
    fn enter_and_the_arrows_step_and_their_other_chords_do_not() {
        for (key, shift, other, want) in [
            ("enter", false, false, Some(Toward::Older)),
            ("enter", true, false, Some(Toward::Newer)),
            ("enter", false, true, None),
            ("up", false, false, Some(Toward::Older)),
            ("down", false, false, Some(Toward::Newer)),
            ("up", true, false, None),
            ("down", true, false, None),
            ("up", false, true, None),
            ("down", false, true, None),
            ("a", false, false, None),
        ] {
            assert_eq!(step(key, shift, other), want, "{key} {shift} {other}");
        }
    }

    #[test]
    fn a_step_scrolls_only_to_a_match_out_of_view() {
        let bar = |offset| Scrollbar {
            total: 100,
            offset,
            len: 10,
        };
        assert_eq!(reveal((92, 92), bar(90), 2), None);
        assert_eq!(reveal((99, 99), bar(90), 2), None);
        // Under the line, cut below, above and below the view: to its middle, as far as the ends allow.
        assert_eq!(reveal((51, 51), bar(50), 2), Some(46));
        assert_eq!(reveal((59, 60), bar(50), 2), Some(54));
        assert_eq!(reveal((20, 20), bar(90), 2), Some(15));
        assert_eq!(reveal((97, 97), bar(0), 2), Some(90));
        assert_eq!(reveal((3, 3), bar(90), 2), Some(0));
        // Nothing above to scroll to.
        assert_eq!(reveal((1, 1), bar(0), 2), None);
    }

    #[test]
    fn a_match_over_two_rows_is_two_spans() {
        let m = Match {
            start: (8, 1),
            end: (1, 2),
        };
        let span = |row, from, to| Span { row, from, to };
        assert_eq!(spans(&[m], (10, 5)), [span(1, 8, 10), span(2, 0, 2)]);
    }
}
