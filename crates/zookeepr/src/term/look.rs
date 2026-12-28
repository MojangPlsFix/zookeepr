//! What the screen shows of an input: whether there is text in it (DECISIONS "The user's line and a command's end").
//! Pure, but for reading the rows around the cursor.
//!
//! Every agent zookeepr knows keeps the terminal's cursor in its composer; how an empty one looks is its harness's to
//! say ([`crate::agent::harness::Spec::composer`]), tried with the real programs (`tests/composers/`).

use zookeepr_vt::{Color, Terminal};

/// How many rows above and below the cursor's are read.
const ROWS: u32 = 4;
/// How many blank cells are between an empty input and a prompt on the right, and how far from the edge that may end.
const RIGHT_GAP: usize = 8;
const RIGHT_EDGE: usize = 2;

/// What an input shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// Nothing is in it: proof that a line is over.
    Empty,
    /// Text stands before the cursor.
    Text,
    /// The input is not there (a menu, a question, a program at work), or it is not known how it looks.
    #[default]
    Unknown,
}

/// How a composer looks, from the rows around the cursor.
pub type Composer = fn(&Around) -> Look;

/// A cell behind the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    pub color: Color,
    pub faint: bool,
}

/// The cursor's row and the ones around it, without the blanks at their ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Around {
    /// The rows above, the nearest first.
    pub above: Vec<String>,
    /// The rows below, the nearest first.
    pub below: Vec<String>,
    /// The cursor's row up to the cursor, with its blanks.
    pub before: String,
    /// The colour of the cell before the cursor.
    pub color: Option<Color>,
    /// The colour the user's text was last shown in, since he began his line.
    pub his: Option<Color>,
    /// From the cursor's cell on.
    pub rest: Vec<Cell>,
    /// How many cells the row has from the cursor's on.
    pub room: usize,
}

impl Around {
    /// The rows of `vt` around its cursor; `None` when they cannot be read.
    pub fn of(vt: &Terminal, his: Option<Color>) -> Option<Around> {
        let (cols, rows) = vt.size().ok()?;
        let (x, y) = vt.cursor().ok()?;
        let y = u32::from(y);
        let row = |y: u32| -> Option<Vec<zookeepr_vt::Cell>> { (0..cols).map(|x| vt.cell(x, y).ok()).collect() };
        let text = |y: u32| {
            let cells = row(y).unwrap_or_default();
            let line: String = cells.iter().map(shown).collect();
            line.trim_end().to_owned()
        };
        let mut before = row(y)?;
        let mut rest: Vec<Cell> = before
            .split_off(usize::from(x).min(before.len()))
            .into_iter()
            .map(|cell| Cell {
                text: shown(&cell).to_owned(),
                color: cell.fg,
                faint: cell.faint,
            })
            .collect();
        let room = rest.len();
        while rest.last().is_some_and(Cell::blank) {
            rest.pop();
        }
        Some(Around {
            above: (1..=ROWS).filter_map(|up| y.checked_sub(up)).map(text).collect(),
            below: (y + 1..=y + ROWS)
                .take_while(|&y| y < u32::from(rows))
                .map(text)
                .collect(),
            color: before.last().map(|cell| cell.fg),
            // Some prompts end in a space that does not break.
            before: before.iter().map(shown).collect::<String>().replace('\u{a0}', " "),
            his,
            rest,
            room,
        })
    }

    /// Whether the row above and the one below are the lines of a frame.
    pub fn ruled(&self) -> bool {
        let rule = |rows: &[String]| rows.first().is_some_and(|row| row.starts_with('─'));
        rule(&self.above) && rule(&self.below)
    }

    /// Whether the row below is blank, or the cursor's is the last.
    pub fn open_below(&self) -> bool {
        self.below.first().is_none_or(String::is_empty)
    }

    /// Whether behind the cursor stands nothing but a hint, written dim. The cursor's own cell may be drawn otherwise.
    pub fn hint_or_nothing(&self) -> bool {
        self.rest.is_empty() || (self.rest.len() > 1 && self.rest[1..].iter().all(|cell| cell.blank() || cell.faint))
    }

    /// Whether what stands behind the cursor is written in a colour of its own, not in that of the user's text.
    pub fn in_another_color(&self) -> bool {
        let mut colors = self.rest.iter().filter(|cell| !cell.blank()).map(|cell| cell.color);
        let first = colors.next();
        first.is_none_or(|first| Some(first) != self.his && colors.all(|color| color == first))
    }

    /// Whether nothing but a prompt on the right stands behind the cursor: at the edge, far from the input.
    fn right_prompt(&self) -> bool {
        let gap = self.rest.iter().take_while(|cell| cell.blank()).count();
        gap >= RIGHT_GAP && self.rest.len() + RIGHT_EDGE >= self.room && self.open_below()
    }

    /// An input behind `prompt`, empty when `empty` says that what stands behind the cursor is none of the user's.
    pub fn behind(&self, prompt: &str, empty: bool) -> Look {
        match self.before.strip_prefix(prompt) {
            Some("") if empty => Look::Empty,
            Some(text) if !text.trim().is_empty() => Look::Text,
            _ => Look::Unknown,
        }
    }
}

impl Cell {
    pub fn blank(&self) -> bool {
        self.text.trim().is_empty()
    }
}

fn shown(cell: &zookeepr_vt::Cell) -> &str {
    if cell.text.is_empty() && cell.width == zookeepr_vt::CellWidth::Narrow {
        " "
    } else {
        &cell.text
    }
}

/// Where the user began a line in a program that marks nothing: its prompt, as the cursor's row showed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    before: String,
    /// What stood behind the cursor, as a prompt on the right, wherever the window's width puts that.
    rest: Vec<Cell>,
}

impl Place {
    /// `None` where nothing stands before the cursor to know the place by.
    pub fn of(around: Around) -> Option<Place> {
        (!around.before.trim().is_empty()).then_some(Place {
            before: around.before,
            rest: around.rest.into_iter().filter(|cell| !cell.blank()).collect(),
        })
    }

    /// The same prompt with nothing behind it is an empty input; a continued line has another prompt.
    pub fn look(&self, around: &Around) -> Look {
        let same = || around.rest.iter().filter(|cell| !cell.blank()).eq(&self.rest);
        // A prompt on the right says the time or the last command's code.
        if around.before == self.before && (same() || around.right_prompt()) {
            Look::Empty
        } else if around.before.len() > self.before.len() && around.before.starts_with(&self.before) {
            Look::Text
        } else {
            Look::Unknown
        }
    }
}

#[cfg(test)]
#[path = "look_tests.rs"]
mod tests;
