//! Which characters of terminal-controlled text (titles, status messages) never reach the screen. Control
//! characters are not listed here: each caller drops or spaces them in its own way.

/// Bidi controls and invisible characters a text could use to hide or reorder what is read (AC-PANEL-23,
/// AC-TABS-10). The joiners ([`joiner`]) are not among them.
pub fn hidden(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// ZERO WIDTH NON-JOINER and JOINER: invisible, but Persian and Indic words and joined emoji need them. Titles keep
/// them; status messages remove them (AC-PANEL-23).
pub fn joiner(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joiners_are_not_hidden_and_their_neighbours_are() {
        assert!(joiner('\u{200C}') && joiner('\u{200D}'));
        assert!(!hidden('\u{200C}') && !hidden('\u{200D}'));
        assert!(!joiner('\u{200B}') && !joiner('\u{200E}') && !joiner('a'));
        for c in [
            '\u{AD}', '\u{61C}', '\u{180E}', '\u{200B}', '\u{200E}', '\u{202E}', '\u{2064}', '\u{2069}',
        ] {
            assert!(hidden(c), "{c:?}");
        }
        assert!(!hidden('a') && !hidden('\n') && !hidden('\u{2010}'));
    }
}
