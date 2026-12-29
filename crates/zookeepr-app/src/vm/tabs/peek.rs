//! What a tab's tooltip shows of its terminal (AC-TABS-44): its last lines as they are when the tooltip comes. They are asked
//! for once then, never before and never again while it stands there.

/// The lines shown.
const LINES: usize = 8;
/// The lines asked for: below what a program printed the screen may be empty.
pub const ASKED: u32 = 24;
/// The columns shown; the tooltip's width cuts what is still wider.
const COLUMNS: usize = 80;

/// The last lines of terminal `tab`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Peek {
    pub tab: String,
    pub lines: Vec<String>,
}

impl Peek {
    /// Of `text`, the end of the terminal's screen; without the empty lines around it.
    pub fn new(tab: &str, text: &str) -> Peek {
        let written: Vec<&str> = text.lines().map(str::trim_end).collect();
        let end = written.iter().rposition(|line| !line.is_empty()).map_or(0, |at| at + 1);
        let last = &written[end.saturating_sub(LINES)..end];
        let begin = last.iter().position(|line| !line.is_empty()).unwrap_or(0);
        Peek {
            tab: tab.to_owned(),
            lines: last[begin..]
                .iter()
                .map(|line| line.chars().take(COLUMNS).collect())
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peek_is_the_end_of_what_is_written() {
        // AC-TABS-44
        let text = "0\n\n\n1\n2  \n3\n4\n5\n6\n$ \n\n\n";
        assert_eq!(Peek::new("t", text).lines, ["1", "2", "3", "4", "5", "6", "$"]);
        assert_eq!(Peek::new("t", &"é".repeat(200)).lines, ["é".repeat(80)]);
        assert!(Peek::new("t", " \n\n").lines.is_empty());
        let many: String = (0..20).map(|n| format!("{n}\n")).collect();
        assert_eq!(Peek::new("t", &many).lines.len(), 8);
    }
}
