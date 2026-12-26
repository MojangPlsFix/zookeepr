//! Placeholders of the kitty graphics protocol: cells of text (U+10EEEE) that say which piece of which picture they show,
//! so the picture goes where the text goes. A cell's combining marks number the row and column of its piece, its colours
//! the picture and the placement.
//!
//! Derived from libghostty-vt src/terminal/kitty/graphics_unicode.zig (`IncompletePlacement`, the list of marks), MIT;
//! modified: the list as runs, and a run of cells is kept as what it shows, not as what to draw.

/// The character a placeholder cell holds.
pub(crate) const PLACEHOLDER: char = '\u{10EEEE}';

/// The marks that number rows and columns, as runs of code points: the first is 0 and each next one counts on.
#[rustfmt::skip]
const MARKS: [(u32, u32); 86] = [
    (0x0305, 1), (0x030D, 2), (0x0310, 1), (0x0312, 1), (0x033D, 3), (0x0346, 1), (0x034A, 3), (0x0350, 3),
    (0x0357, 1), (0x035B, 1), (0x0363, 13), (0x0483, 5), (0x0592, 4), (0x0597, 3), (0x059C, 6), (0x05A8, 2),
    (0x05AB, 2), (0x05AF, 1), (0x05C4, 1), (0x0610, 8), (0x0657, 5), (0x065D, 2), (0x06D6, 7), (0x06DF, 4),
    (0x06E4, 1), (0x06E7, 2), (0x06EB, 2), (0x0730, 1), (0x0732, 2), (0x0735, 2), (0x073A, 1), (0x073D, 1),
    (0x073F, 3), (0x0743, 1), (0x0745, 1), (0x0747, 1), (0x0749, 2), (0x07EB, 7), (0x07F3, 1), (0x0816, 4),
    (0x081B, 9), (0x0825, 3), (0x0829, 5), (0x0951, 1), (0x0953, 2), (0x0F82, 2), (0x0F86, 2), (0x135D, 3),
    (0x17DD, 1), (0x193A, 1), (0x1A17, 1), (0x1A75, 8), (0x1B6B, 1), (0x1B6D, 7), (0x1CD0, 3), (0x1CDA, 2),
    (0x1CE0, 1), (0x1DC0, 2), (0x1DC3, 7), (0x1DCB, 2), (0x1DD1, 22), (0x1DFE, 1), (0x20D0, 2), (0x20D4, 4),
    (0x20DB, 2), (0x20E1, 1), (0x20E7, 1), (0x20E9, 1), (0x20F0, 1), (0x2CEF, 3), (0x2DE0, 32), (0xA66F, 1),
    (0xA67C, 2), (0xA6F0, 2), (0xA8E0, 18), (0xAAB0, 1), (0xAAB2, 2), (0xAAB7, 2), (0xAABE, 2), (0xAAC1, 1),
    (0xFE20, 7), (0x10A0F, 1), (0x10A38, 1), (0x1D185, 5), (0x1D1AA, 4), (0x1D242, 3),
];

/// The number a mark stands for.
fn number(mark: char) -> Option<u32> {
    let mark = u32::from(mark);
    let mut before = 0;
    for (first, len) in MARKS {
        if mark < first {
            return None;
        }
        if mark < first + len {
            return Some(before + mark - first);
        }
        before += len;
    }
    None
}

/// What one placeholder cell says; what it leaves out follows from the cell before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cell {
    /// The image's low 24 bits (the text colour) and the placement (the underline colour, 0: any).
    colors: (u32, u32),
    row: Option<u32>,
    col: Option<u32>,
    /// The image's high 8 bits.
    high: Option<u32>,
}

impl Cell {
    /// The cell with `text`, if it is a placeholder.
    pub(crate) fn read(text: &str, colors: (u32, u32)) -> Option<Cell> {
        let mut marks = text.strip_prefix(PLACEHOLDER)?.chars().map(number);
        let mut next = || marks.next().flatten();
        Some(Cell {
            colors,
            row: next(),
            col: next(),
            high: next().filter(|&high| high < 256),
        })
    }
}

/// Neighbouring cells of one row that show a strip of one picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// The first cell's column in the terminal, and how many cells.
    pub x: u16,
    pub width: u16,
    pub image: u32,
    /// 0: whichever the image has.
    pub placement: u32,
    /// The piece the first cell shows.
    pub row: u32,
    pub col: u32,
}

/// The runs of one row, built from its cells from left to right.
#[derive(Debug, Default)]
pub(crate) struct Runs(Vec<Run>);

impl Runs {
    pub(crate) fn push(&mut self, x: u16, cell: Cell) {
        let (low, placement) = cell.colors;
        if let Some(run) = self.0.last_mut()
            && run.x + run.width == x
            && run.image & 0xff_ffff == low
            && run.placement == placement
            && cell.high.is_none_or(|high| high == run.image >> 24)
            && cell.row.is_none_or(|row| row == run.row)
            && cell.col.is_none_or(|col| col == run.col + u32::from(run.width))
        {
            run.width += 1;
            return;
        }
        self.0.push(Run {
            x,
            width: 1,
            image: cell.high.unwrap_or(0) << 24 | low,
            placement,
            row: cell.row.unwrap_or(0),
            col: cell.col.unwrap_or(0),
        });
    }

    /// None for the row of nearly every screen: one without a picture.
    pub(crate) fn done(self) -> Option<std::sync::Arc<[Run]>> {
        (!self.0.is_empty()).then(|| self.0.into())
    }
}

/// `text` with blanks for the placeholders, which are no text to read, copy or find; a line that ends in them ends before
/// them, and so does the text.
pub(crate) fn blanked(text: String) -> String {
    if !text.contains(PLACEHOLDER) {
        return text;
    }
    let mut lines = Vec::new();
    // The lines up to the last one with text.
    let mut end = 0;
    for line in text.split('\n') {
        if !line.contains(PLACEHOLDER) {
            lines.push(line.to_owned());
            end = lines.len();
            continue;
        }
        let mut out = String::with_capacity(line.len());
        let mut marks = false;
        for c in line.chars() {
            if c == PLACEHOLDER {
                out.push(' ');
                marks = true;
            } else if !(marks && number(c).is_some()) {
                out.push(c);
                marks = false;
            }
        }
        out.truncate(out.trim_end().len());
        lines.push(out);
        if lines.last().is_some_and(|line| !line.is_empty()) {
            end = lines.len();
        }
    }
    lines.truncate(end);
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(n: u32) -> char {
        (0x300..0x1D300)
            .filter_map(char::from_u32)
            .find(|&c| number(c) == Some(n))
            .expect("a mark")
    }

    fn cell(marks: &[u32], colors: (u32, u32)) -> Cell {
        let text: String = std::iter::once(PLACEHOLDER)
            .chain(marks.iter().map(|&n| mark(n)))
            .collect();
        Cell::read(&text, colors).expect("a placeholder")
    }

    /// Known entries of kitty's `rowcolumn-diacritics.txt`.
    #[test]
    fn marks_count_as_in_the_protocols_list() {
        for (n, code) in [
            (0, 0x305),
            (1, 0x30d),
            (2, 0x30e),
            (100, 0x7eb),
            (255, 0xa8e5),
            (296, 0x1d244),
        ] {
            assert_eq!(number(char::from_u32(code).expect("a char")), Some(n));
        }
        assert_eq!(MARKS.iter().map(|(_, len)| len).sum::<u32>(), 297);
        for none in ['a', '\u{304}', '\u{306}', '\u{1d245}', PLACEHOLDER] {
            assert_eq!(number(none), None, "{none:?}");
        }
    }

    #[test]
    fn neighbours_that_go_on_are_one_run() {
        let mut runs = Runs::default();
        // Each cell numbered, then two that leave out what follows from the one before.
        for (x, marks) in [(3, &[1, 4, 2][..]), (4, &[1, 5]), (5, &[1]), (6, &[])] {
            runs.push(x, cell(marks, (0x10203, 9)));
        }
        let run = Run {
            x: 3,
            width: 4,
            image: 0x2_010203,
            placement: 9,
            row: 1,
            col: 4,
        };
        assert_eq!(runs.done().as_deref(), Some(&[run][..]));
    }

    #[test]
    fn a_change_starts_a_new_run() {
        let first = cell(&[1, 4, 2], (7, 9));
        for (x, next) in [
            (5, cell(&[1, 5, 2], (7, 9))),
            (4, cell(&[2, 5, 2], (7, 9))),
            (4, cell(&[1, 6, 2], (7, 9))),
            (4, cell(&[1, 5, 3], (7, 9))),
            (4, cell(&[1, 5, 2], (8, 9))),
            (4, cell(&[1, 5, 2], (7, 8))),
        ] {
            let mut runs = Runs::default();
            runs.push(3, first);
            runs.push(x, next);
            assert_eq!(runs.0.len(), 2, "{next:?} at {x}");
        }
    }

    #[test]
    fn what_is_left_out_at_the_start_is_zero_and_other_marks_count_for_nothing() {
        let mut runs = Runs::default();
        let odd = Cell::read("\u{10EEEE}\u{304}\u{30d}", (7, 0)).expect("a placeholder");
        runs.push(0, odd);
        assert_eq!((runs.0[0].row, runs.0[0].col, runs.0[0].image), (0, 1, 7));
        // The high byte has 256 values, the marks 297.
        assert_eq!(cell(&[0, 0, 256], (7, 0)).high, None);
        assert_eq!(cell(&[0, 0, 255], (7, 0)).high, Some(255));
        assert_eq!(Cell::read("x", (7, 0)), None);
        assert_eq!(Runs::default().done(), None);
    }

    #[test]
    fn text_reads_blanks_for_placeholders() {
        let line = "\u{10EEEE}\u{305}\u{305}\u{10EEEE}\u{305}\u{30d}";
        assert_eq!(
            blanked(format!("a  \n{line}\n  {line} e\u{305}\nz ")),
            "a  \n\n     e\u{305}\nz "
        );
        assert_eq!(blanked("e\u{305}  ".to_owned()), "e\u{305}  ");
        assert_eq!(blanked(format!("a\n{line}\n\n{line}")), "a\n\n");
        assert_eq!(blanked(line.to_owned()), "");
    }
}
