//! A CSV or TSV text as a table: its cells, how wide its columns are and which of them are numbers. It knows nothing of
//! files; [`view`] holds what of it is in sight and selected. Cells are text: nothing is computed or opened.

use super::drawn::columns;

pub mod view;

/// A cell is drawn no wider, in characters; its text stays whole.
pub const WIDTH_MAX: u16 = 40;
/// Columns that are read; what a row has beyond them is left out.
pub const COLUMNS_MAX: usize = 256;
/// What stands for a line break inside a cell.
const BREAK: char = '⏎';

pub const CUT: &str = "The file is too large to show whole";
pub const CUT_COLUMNS: &str = "Only the first 256 columns are shown";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Column {
    /// How wide it is drawn, in characters.
    pub width: u16,
    /// Its cells are numbers: they stand at the right.
    pub numeric: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    /// Index of its first cell.
    first: u32,
    /// The line of the text it begins on, from 1.
    line: u32,
}

/// The first row is the head.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Table {
    /// The text of every cell, one after the other.
    text: String,
    /// Where each cell ends in it.
    ends: Vec<u32>,
    rows: Vec<Row>,
    pub columns: Vec<Column>,
    /// Why not all of it is here.
    pub cut: Option<&'static str>,
}

impl Table {
    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    /// The text of the cell, empty where the row is shorter than the table is wide.
    pub fn cell(&self, row: usize, column: usize) -> &str {
        let Some(at) = self.rows.get(row) else { return "" };
        let next = self
            .rows
            .get(row + 1)
            .map_or(self.ends.len(), |next| next.first as usize);
        let index = at.first as usize + column;
        if index >= next {
            return "";
        }
        let start = index.checked_sub(1).map_or(0, |before| self.ends[before] as usize);
        &self.text[start..self.ends[index] as usize]
    }

    /// The line of the text `row` begins on.
    pub fn line(&self, row: usize) -> u32 {
        self.rows.get(row).map_or(1, |row| row.line)
    }

    /// The row that line `line` of the text is in.
    pub fn row_of(&self, line: u32) -> usize {
        self.rows.partition_point(|row| row.line <= line).saturating_sub(1)
    }

    /// The table of `text`, whose cells `separator` parts; `more`: only its beginning is here.
    pub fn read(text: &str, separator: char, more: bool) -> Table {
        let mut table = Table::default();
        let mut reader = Reader {
            rest: text.strip_prefix('\u{feff}').unwrap_or(text),
            line: 1,
            separator,
        };
        let mut wide = false;
        while !reader.rest.is_empty() {
            let row = Row {
                first: table.ends.len() as u32,
                line: reader.line,
            };
            let mut column = 0;
            loop {
                let cell = column < COLUMNS_MAX;
                let ends_row = reader.field(cell.then_some(&mut table.text));
                if cell {
                    table.ends.push(table.text.len() as u32);
                } else {
                    wide = true;
                }
                column += 1;
                if ends_row {
                    break;
                }
            }
            table.rows.push(row);
        }
        // Its last row is cut in the middle.
        if more
            && table.rows.len() > 1
            && let Some(last) = table.rows.pop()
        {
            table.ends.truncate(last.first as usize);
            table.text.truncate(table.ends.last().map_or(0, |end| *end as usize));
        }
        table.cut = if more { Some(CUT) } else { wide.then_some(CUT_COLUMNS) };
        table.columns = table.measure();
        table
    }

    /// The widths of the columns and which are numbers, from every row.
    fn measure(&self) -> Vec<Column> {
        #[derive(Clone, Copy, Default)]
        struct Seen {
            width: u16,
            numbers: u32,
            words: u32,
        }
        let mut seen: Vec<Seen> = Vec::new();
        for (row, at) in self.rows.iter().enumerate() {
            let next = self
                .rows
                .get(row + 1)
                .map_or(self.ends.len(), |next| next.first as usize);
            let count = next - at.first as usize;
            if count > seen.len() {
                seen.resize(count, Seen::default());
            }
            for (column, seen) in seen.iter_mut().enumerate().take(count) {
                let text = self.cell(row, column);
                if seen.width < WIDTH_MAX {
                    seen.width = seen.width.max(width(text));
                }
                // The head names them; it says nothing of what they are.
                if row > 0 && !text.trim().is_empty() {
                    if is_number(text) {
                        seen.numbers += 1;
                    } else {
                        seen.words += 1;
                    }
                }
            }
        }
        seen.into_iter()
            .map(|seen| Column {
                width: seen.width.max(1),
                numeric: seen.numbers > seen.words,
            })
            .collect()
    }
}

/// The characters `text` takes when drawn, [`WIDTH_MAX`] at most.
fn width(text: &str) -> u16 {
    // No character takes less than one byte, so a longer text is cut before it is counted.
    let mut end = text.len().min(4 * usize::from(WIDTH_MAX));
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    columns(&shown(&text[..end])).min(u32::from(WIDTH_MAX)) as u16
}

/// A cell's text on its one line.
pub fn shown(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains('\n') {
        text.replace('\n', &BREAK.to_string()).into()
    } else {
        text.into()
    }
}

/// Whether `text` reads as a number: digits with their signs, separators, a currency or a percent sign.
pub fn is_number(text: &str) -> bool {
    let text = text.trim();
    let text = text.strip_suffix(['%', '€', '$', '£']).unwrap_or(text).trim_end();
    let text = text.strip_prefix(['+', '-', '−']).unwrap_or(text);
    let text = text.strip_prefix(['€', '$', '£']).unwrap_or(text).trim_start();
    let part = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',' | '\'' | ' ' | '\u{a0}' | '\u{202f}');
    text.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && text.contains(|c: char| c.is_ascii_digit())
        && text.chars().all(part)
}

/// The separator of the file `name`: a tab for `.tsv`, else the one of `,`, `;` and tab that its first row has most of,
/// as German spreadsheets write `;`.
pub fn separator(name: &str, text: &str) -> char {
    if name.to_ascii_lowercase().ends_with(".tsv") {
        return '\t';
    }
    let mut counts = [(',', 0usize), (';', 0), ('\t', 0)];
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\n' if !quoted => break,
            _ if !quoted => counts
                .iter_mut()
                .filter(|(separator, _)| *separator == c)
                .for_each(|(_, count)| *count += 1),
            _ => {}
        }
    }
    // Of two that are as often, the first of the list.
    let best = counts.into_iter().rev().max_by_key(|(_, count)| *count);
    best.filter(|(_, count)| *count > 0)
        .map_or(',', |(separator, _)| separator)
}

/// Reads the fields of a text one after the other.
struct Reader<'a> {
    rest: &'a str,
    line: u32,
    separator: char,
}

impl Reader<'_> {
    /// The next field into `into`, without its quotes; true when it is the last of its row.
    fn field(&mut self, mut into: Option<&mut String>) -> bool {
        let push = |text: &str, into: &mut Option<&mut String>| {
            if let Some(into) = into {
                into.push_str(text);
            }
        };
        if let Some(quoted) = self.rest.strip_prefix('"') {
            self.rest = quoted;
            loop {
                let Some(at) = self.rest.find('"') else {
                    // Never closed: what is left is the field.
                    self.take(self.rest.len(), &mut into);
                    return true;
                };
                self.take(at, &mut into);
                self.rest = &self.rest[1..];
                // Two quotes are one of the field.
                let Some(after) = self.rest.strip_prefix('"') else {
                    break;
                };
                push("\"", &mut into);
                self.rest = after;
            }
        }
        // Up to the separator or the end of the line; after a closing quote what is left there belongs to it too.
        let separator = self.separator;
        let end = self.rest.find([separator, '\n']).unwrap_or(self.rest.len());
        let field = &self.rest[..end];
        let ends_row = !self.rest[end..].starts_with(separator);
        push(
            if ends_row {
                field.strip_suffix('\r').unwrap_or(field)
            } else {
                field
            },
            &mut into,
        );
        self.rest = self.rest.get(end + 1..).unwrap_or("");
        if ends_row {
            self.line += 1;
        }
        ends_row
    }

    /// `len` bytes of the text into a field, with the lines in them counted.
    fn take(&mut self, len: usize, into: &mut Option<&mut String>) {
        let (part, rest) = self.rest.split_at(len);
        self.line += part.bytes().filter(|byte| *byte == b'\n').count() as u32;
        if let Some(into) = into {
            into.push_str(part);
        }
        self.rest = rest;
    }
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
