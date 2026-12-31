//! What the screen shows of an input: whether there is text in it (DECISIONS "The user's line and a command's end").
//! Pure, but for reading the rows around the cursor.
//!
//! Every agent zookeepr knows keeps the terminal's cursor in its composer; how that looks is its harness's to say
//! ([`crate::agent::harness::Spec::composer`]), tried with the real programs (`tests/fixtures/composers/`).

use zookeepr_vt::{Color, Mode, Terminal};

/// How many blank cells are between an empty input and a prompt on the right, and how far from the edge that may end.
const RIGHT_GAP: usize = 8;
const RIGHT_EDGE: usize = 2;
const SYNCHRONIZED_OUTPUT: Mode = Mode::dec(2026);

/// What an input shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// Nothing is in it: proof that a line is over.
    Empty,
    /// Text is in it, or what only the user's text brings there: a second row, a mode of the input.
    Text,
    /// Behind the cursor stands what may be a suggestion of the agent's own or the user's text.
    Hint,
    /// The input is not there (a menu, a question, a program at work), or it is not known how it looks.
    #[default]
    Unknown,
}

/// Whether the program is in the middle of a frame: what `vt` shows is not whole.
pub fn drawing(vt: &Terminal) -> bool {
    vt.mode(SYNCHRONIZED_OUTPUT).unwrap_or(false)
}

/// Whether a program asks the user something before it shows any composer: whether to trust a folder, how to sign in. Every
/// agent draws these alike (`tests/fixtures/questions.json`): a mark before one of the answers, and below it which keys pick
/// it, or the next number; or that Enter goes on, or a code to paste. Enter takes the marked answer whatever text came before it.
pub fn asks(vt: &Terminal) -> bool {
    let rows = vt.size().map_or(0, |(_, rows)| u32::from(rows));
    let rows: Vec<String> = (0..rows).map(|y| text(&cells(vt, y)).to_lowercase()).collect();
    let words = |rows: &[String]| {
        let words = rows.iter().flat_map(|row| row.split(|c: char| !c.is_alphanumeric()));
        words
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let bare = |row: &str| row.trim_start_matches([' ', '│', '┃', '|']).to_owned();
    let answer = |row: &String| {
        let row = bare(row);
        let marked = ["❯ ", "› ", "→ "].iter().find_map(|mark| row.strip_prefix(mark));
        // Quoted text begins so too.
        let numbered = || row.strip_prefix("> ").filter(|answer| answer.starts_with("1."));
        marked.or_else(numbered).map(|answer| answer.trim_start().to_owned())
    };
    let Some((at, answer)) = rows.iter().enumerate().find_map(|(at, row)| Some((at, answer(row)?))) else {
        let asked = [["press", "enter", "to"], ["paste", "code", "here"]];
        return words(&rows)
            .windows(3)
            .any(|words| asked.iter().any(|asked| words == asked));
    };
    let below = &rows[at + 1..];
    if answer.starts_with("1.") && below.iter().any(|row| bare(row).starts_with("2.")) {
        return true;
    }
    // In a narrow window they stand in two rows.
    let keys = words(below);
    let has = |key: &str| keys.iter().any(|word| word == key);
    has("enter") && ["esc", "escape", "cancel", "continue"].iter().any(|key| has(key))
}

/// How a composer looks, from the rows around the cursor: [`Look::Text`] wherever the cursor stands in one that is not
/// proven to be empty.
pub type Composer = fn(&Around) -> Look;

/// A cell from the cursor's on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    pub color: Color,
    pub faint: bool,
}

/// The cursor's row, and the ones around it when they are asked for.
pub struct Around<'a> {
    vt: &'a Terminal,
    y: u32,
    rows: u32,
    /// The cursor's row up to the cursor, with its blanks.
    pub before: String,
    /// From the cursor's cell on, without the blanks at the end.
    pub rest: Vec<Cell>,
    /// How many cells the row has from the cursor's on.
    room: usize,
}

impl<'a> Around<'a> {
    /// The rows of `vt` around its cursor; `None` when they cannot be read.
    pub fn of(vt: &'a Terminal) -> Option<Around<'a>> {
        let (x, y) = vt.cursor().ok()?;
        let mut before = cells(vt, u32::from(y));
        let mut rest = before.split_off(usize::from(x).min(before.len()));
        let room = rest.len();
        trim(&mut rest);
        Some(Around {
            vt,
            y: u32::from(y),
            rows: u32::from(vt.size().ok()?.1),
            before: text(&before),
            rest,
            room,
        })
    }

    /// The `n`th row above the cursor's; `None` beyond the top of the screen.
    pub fn cells_above(&self, n: u32) -> Option<Vec<Cell>> {
        self.y.checked_sub(n).map(|y| cells(self.vt, y))
    }

    /// The `n`th row below the cursor's; `None` beyond the end of the screen.
    pub fn cells_below(&self, n: u32) -> Option<Vec<Cell>> {
        let y = self.y + n;
        (y < self.rows).then(|| cells(self.vt, y))
    }

    /// The text of the `n`th row above, without the blanks at its end.
    pub fn above(&self, n: u32) -> Option<String> {
        self.cells_above(n).map(|row| text(&row).trim_end().to_owned())
    }

    /// The text of the `n`th row below, without the blanks at its end.
    pub fn below(&self, n: u32) -> Option<String> {
        self.cells_below(n).map(|row| text(&row).trim_end().to_owned())
    }

    /// Whether the row above and the one below are the lines of a frame.
    pub fn ruled(&self) -> bool {
        self.above(1).is_some_and(rule) && self.below(1).is_some_and(rule)
    }

    /// Whether the cursor stands between the two lines of a frame, however many rows that holds.
    pub fn framed(&self) -> bool {
        (1..).map_while(|n| self.above(n)).any(rule) && (1..).map_while(|n| self.below(n)).any(rule)
    }

    /// Whether the cursor's row begins with `prompt`, or goes on from a row above that does: rows indented as wide as the
    /// prompt, and blank ones.
    pub fn in_input(&self, prompt: &str) -> bool {
        if self.before.starts_with(prompt) {
            return true;
        }
        let indent = " ".repeat(prompt.chars().count());
        self.before.starts_with(&indent)
            && (1..)
                .map_while(|n| self.above(n))
                .find(|row| !(row.is_empty() || row.starts_with(&indent)))
                .is_some_and(|row| row.starts_with(prompt.trim_end()))
    }

    /// Whether the first row below that is not blank is indented as wide as `prompt`: it goes on from the cursor's.
    pub fn goes_on_below(&self, prompt: &str) -> bool {
        let indent = " ".repeat(prompt.chars().count());
        (1..)
            .map_while(|n| self.below(n))
            .find(|row| !row.is_empty())
            .is_some_and(|row| row.starts_with(&indent))
    }

    /// Whether the row below is blank, or the cursor's is the last.
    pub fn open_below(&self) -> bool {
        self.below(1).is_none_or(|row| row.is_empty())
    }

    /// Whether behind the cursor stands a hint, written dim. The cursor's own cell may be drawn otherwise.
    pub fn hint(&self) -> bool {
        self.rest.len() > 1 && self.rest[1..].iter().all(|cell| cell.blank() || cell.faint)
    }

    /// Whether nothing stands behind the cursor but at the right edge, far from the input.
    pub fn far_right(&self) -> bool {
        let gap = self.rest.iter().take_while(|cell| cell.blank()).count();
        gap >= RIGHT_GAP && self.rest.len() + RIGHT_EDGE >= self.room
    }
}

impl Cell {
    pub fn blank(&self) -> bool {
        self.text.trim().is_empty()
    }
}

fn rule(row: impl AsRef<str>) -> bool {
    row.as_ref().starts_with('─')
}

/// Takes the blanks off the end of `cells`.
pub fn trim(cells: &mut Vec<Cell>) {
    while cells.last().is_some_and(Cell::blank) {
        cells.pop();
    }
}

fn cells(vt: &Terminal, y: u32) -> Vec<Cell> {
    let cols = vt.size().map_or(0, |(cols, _)| cols);
    (0..cols)
        .map_while(|x| vt.cell(x, y).ok())
        .map(|cell| Cell {
            text: if cell.text.is_empty() && cell.width == zookeepr_vt::CellWidth::Narrow {
                " ".to_owned()
            } else {
                cell.text
            },
            color: cell.fg,
            faint: cell.faint,
        })
        .collect()
}

/// Some prompts end in a space that does not break.
fn text(cells: &[Cell]) -> String {
    let text: String = cells.iter().map(|cell| cell.text.as_str()).collect();
    text.replace('\u{a0}', " ")
}

/// Where the user began a line in a program that marks nothing: its prompt, as the cursor's row showed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    before: String,
    /// What stood behind the cursor, as a prompt on the right, wherever the window's width puts that.
    rest: Vec<Cell>,
}

impl Place {
    /// `None` where nothing stands before the cursor to know the place by, or only a `>`: a shell with that prompt asks
    /// for the rest of a line by the same.
    pub fn of(around: Around) -> Option<Place> {
        (!matches!(around.before.trim(), "" | ">")).then_some(Place {
            before: around.before,
            rest: around.rest.into_iter().filter(|cell| !cell.blank()).collect(),
        })
    }

    /// The same prompt with nothing behind it is an empty input; a continued line has another prompt.
    pub fn look(&self, around: &Around) -> Look {
        let same = || around.rest.iter().filter(|cell| !cell.blank()).eq(&self.rest);
        // A prompt on the right says the time or the last command's code.
        if around.before == self.before && (same() || (around.far_right() && around.open_below())) {
            Look::Empty
        } else if around.before.len() > self.before.len() && around.before.starts_with(&self.before) {
            Look::Text
        } else {
            Look::Unknown
        }
    }
}

/// Whether `around` shows the prompt of a program that took the Enter of a line begun at `place`: one that names another
/// directory, or that of another shell (behind a password). `false` where it may ask for the rest of the line, as `> `,
/// `quote> ` and psql's `db-# ` do.
pub fn next_prompt(around: &Around, place: Option<&Place>) -> bool {
    let blank = around.rest.is_empty() || (around.far_right() && around.open_below());
    if !blank {
        return false;
    }
    let ends = |text: &str| {
        let prompt = text.trim_end();
        (prompt.chars().next_back(), text.len() - prompt.len())
    };
    let (sign, blanks) = ends(&around.before);
    let inner = around.before.trim_end().chars().rev().nth(1);
    match sign {
        Some('$' | '#') if blanks > 0 => inner.is_none_or(|c| c.is_alphanumeric() || "~/]) _.".contains(c)),
        Some('%') if blanks > 0 => inner.is_none_or(|c| c.is_alphabetic() || "~/]) _.".contains(c)),
        // Not one that asks: `password: `, `[y/N] `.
        Some(other) if other == '>' || !other.is_ascii() => place.is_some_and(|place| {
            let start = place
                .before
                .chars()
                .zip(around.before.chars())
                .take_while(|(a, b)| a == b);
            ends(&place.before) == (sign, blanks) && start.map(|(c, _)| c).any(|c| !c.is_alphanumeric())
        }),
        _ => false,
    }
}

#[cfg(test)]
#[path = "look_tests.rs"]
mod tests;
