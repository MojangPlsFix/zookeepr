//! Changes one key in the text of `config.toml` and leaves every other byte as it is (AC-CONFIG-08): comments, order,
//! unknown keys, line endings and a byte order mark. `toml_edit` says where things stand; the text itself is cut and
//! joined here, because printing a parsed document would rewrite its line endings.
//!
//! What was changed is read again and compared: the result differs from the file before in that one key, or nothing is
//! written ([`EditError::ByHand`]).

use std::ops::Range;

use toml::Value;
use toml_edit::{Array, Document, InlineTable, Item, Table, Value as Node};

use super::TEMPLATE;
use super::check::{Unparsable, line_of};

mod programs;

pub use programs::{ProgramEdit, change_program};

/// The section of the shortcuts.
const KEYS: &str = "keys";

/// Why a key was not changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// The file does not parse; it is never written then.
    Unparsable(Unparsable),
    /// The file sets the key in a form this module does not change.
    ByHand,
}

/// What becomes of a key.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// It is as wanted already.
    Keep,
    Set(Value),
    /// Back to its default.
    Reset,
}

/// A key: `name` in the table at the dotted path `table`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key<'a> {
    pub table: &'a str,
    pub name: &'a str,
}

/// The parts of the dotted path of a table: a section and at most one name in it, dots and all (`wsl:Ubuntu-22.04`).
fn parts(table: &str) -> impl Iterator<Item = &str> {
    table.splitn(2, '.')
}

impl<'a> Key<'a> {
    /// The key at the dotted `path`; what follows `keys.` is one action id, dots and all.
    pub fn at(path: &'a str) -> Key<'a> {
        let (table, name) = match path.split_once('.') {
            Some((KEYS, action)) => (KEYS, action),
            _ => path.rsplit_once('.').unwrap_or(("", path)),
        };
        Key { table, name }
    }
}

/// `text` with `key` set to `value`, or, for `None`, no longer set. An untouched template line `#key = value` becomes
/// the key at its place, and back; else a new key goes below the others of its section, a new section to the end.
pub fn change(text: &str, key: Key<'_>, value: Option<&Value>) -> Result<String, EditError> {
    if let Some(rest) = text.strip_prefix('\u{feff}') {
        return Ok(format!("\u{feff}{}", change(rest, key, value)?));
    }
    with_file(text, |file| match value {
        Some(value) => file.set(key, value),
        None => file.reset(key),
    })?
    .filter(|new| only_changed(text, new, key, value))
    .ok_or(EditError::ByHand)
}

/// `text` with each of `keys`, names of the table at `table`, set or no longer set, as [`change`] does it for one. None may be
/// there twice.
pub fn change_many(text: &str, table: &str, keys: &[(&str, Option<&Value>)]) -> Result<String, EditError> {
    if let Some(rest) = text.strip_prefix('\u{feff}') {
        return Ok(format!("\u{feff}{}", change_many(rest, table, keys)?));
    }
    let made = with_file(text, |file| file.set_many(table, keys))?;
    if let Some(made) = made.filter(|new| only_these_changed(text, new, table, keys)) {
        return Ok(made);
    }
    // Written in a form that is seldom: one after the other.
    keys.iter().try_fold(text.to_owned(), |text, (name, value)| {
        change(&text, Key { table, name }, *value)
    })
}

/// [`only_changed`] for several names of one table.
fn only_these_changed(old: &str, new: &str, table: &str, keys: &[(&str, Option<&Value>)]) -> bool {
    let (Ok(mut old), Ok(mut new)) = (old.parse::<toml::Table>(), new.parse::<toml::Table>()) else {
        return false;
    };
    let mut right = true;
    for (name, value) in keys {
        take(&mut old, parts(table), name);
        right &= take(&mut new, parts(table), name).as_ref() == *value;
    }
    right && old.to_string() == new.to_string()
}

/// What `edit` makes of the parsed `text`.
fn with_file<R>(text: &str, edit: impl FnOnce(&File<'_>) -> R) -> Result<R, EditError> {
    let doc = Document::parse(text).map_err(|e| {
        EditError::Unparsable(Unparsable {
            line: e.span().map(|span| line_of(text, span.start)),
            what: e.message().to_owned(),
        })
    })?;
    Ok(edit(&File {
        text,
        root: doc.as_table(),
        newline: if text.find('\n').is_some_and(|at| text[..at].ends_with('\r')) {
            "\r\n"
        } else {
            "\n"
        },
    }))
}

/// `text` without `name` of the table at `table`: a section `[table.name]` with its lines, or a value. A comment above
/// its header stays.
pub fn remove(text: &str, table: &str, name: &str) -> Result<String, EditError> {
    if let Some(rest) = text.strip_prefix('\u{feff}') {
        return Ok(format!("\u{feff}{}", remove(rest, table, name)?));
    }
    let key = Key { table, name };
    with_file(text, |file| {
        let section = file.root.get(table).and_then(Item::as_table).and_then(|t| t.get(name));
        match section.and_then(Item::as_table) {
            Some(section) if !section.is_dotted() => file.cut_section(section),
            Some(_) => None,
            None => file.reset(key),
        }
    })?
    .filter(|new| only_changed(text, new, key, None))
    .ok_or(EditError::ByHand)
}

/// Whether `new` holds what `old` does but for `key`, which is `value` in it.
fn only_changed(old: &str, new: &str, key: Key<'_>, value: Option<&Value>) -> bool {
    let without_key = |text: &str| -> Option<(toml::Table, Option<Value>)> {
        let mut root: toml::Table = text.parse().ok()?;
        let taken = take(&mut root, parts(key.table), key.name);
        Some((root, taken))
    };
    let (Some((old, _)), Some((new, now))) = (without_key(old), without_key(new)) else {
        return false;
    };
    // As text: a `nan` elsewhere in the file equals itself there.
    old.to_string() == new.to_string() && now.as_ref() == value
}

/// Takes `name` out of the table at `path`, and every table on the way that is empty then.
fn take<'a>(table: &mut toml::Table, mut path: impl Iterator<Item = &'a str>, name: &str) -> Option<Value> {
    let Some(part) = path.next() else {
        return table.remove(name);
    };
    let inner = table.get_mut(part)?.as_table_mut()?;
    let taken = take(inner, path, name);
    if inner.is_empty() {
        table.remove(part);
    }
    taken
}

/// Where a table's keys are written.
enum Place<'d> {
    /// Below its `[header]`.
    Section(&'d Table),
    /// As `table.key = value` in the section around it.
    Dotted(&'d Table),
    /// `{ key = value }`.
    Inline(&'d InlineTable),
    /// Nowhere yet, or only its sub-tables have headers.
    Absent,
}

struct File<'t> {
    text: &'t str,
    root: &'t Table,
    newline: &'static str,
}

impl<'t> File<'t> {
    fn place(&self, path: &str) -> Option<Place<'t>> {
        let mut table = self.root;
        let mut parts = parts(path);
        while let Some(part) = parts.next() {
            match table.get(part) {
                None => return Some(Place::Absent),
                Some(Item::Table(inner)) => table = inner,
                Some(Item::Value(Node::InlineTable(inner))) => {
                    let mut inline = inner;
                    for part in parts {
                        inline = inline.get(part)?.as_inline_table()?;
                    }
                    return Some(Place::Inline(inline));
                }
                Some(_) => return None,
            }
        }
        Some(match (table.is_dotted(), table.is_implicit()) {
            (true, _) => Place::Dotted(table),
            (false, true) => Place::Absent,
            (false, false) => Place::Section(table),
        })
    }

    fn set(&self, key: Key<'_>, value: &Value) -> Option<String> {
        self.set_at(self.place(key.table)?, key, value)
    }

    /// [`File::set`] in the table at `place`.
    fn set_at(&self, place: Place<'t>, key: Key<'_>, value: &Value) -> Option<String> {
        let entry = format!("{} = {value}", toml_edit::Key::new(key.name));
        match place {
            Place::Section(table) => {
                if let Some(old) = table.get(key.name) {
                    return self.replace_value(old.as_value()?, key, value);
                }
                let body = self.body(table)?;
                if let Some(line) = self.template_line(table, key, &body) {
                    return Some(self.splice(line, &entry));
                }
                let after = match values_end(table) {
                    Some(end) => self.line_end(end),
                    None => self.comments_end(body.start),
                };
                Some(self.insert_line(after, &entry))
            }
            Place::Dotted(table) => {
                if let Some(old) = table.get(key.name) {
                    return self.replace_value(old.as_value()?, key, value);
                }
                let (sibling, end) = entries(table).max_by_key(|(_, value)| value.end)?;
                let prefix = &self.text[self.line_start(sibling.start)..sibling.start];
                Some(self.insert_line(self.line_end(end.end), &format!("{prefix}{entry}")))
            }
            Place::Inline(table) => {
                if let Some(old) = table.get(key.name) {
                    return self.replace_value(old, key, value);
                }
                let items: Vec<Range<usize>> = table.iter().filter_map(|(_, v)| v.span()).collect();
                self.add_item(table.span()?, &items, &format!(" {entry} "), &entry)
            }
            Place::Absent => Some(self.new_section(key.table, &format!("{entry}{}", self.newline))),
        }
    }

    /// With a section for the table at `path` at the end, which holds `lines`.
    fn new_section(&self, path: &str, lines: &str) -> String {
        let nl = self.newline;
        let gap = match self.text {
            "" => String::new(),
            text if text.ends_with('\n') => nl.to_owned(),
            _ => nl.repeat(2),
        };
        let header: Vec<String> = parts(path).map(|part| toml_edit::Key::new(part).to_string()).collect();
        format!("{}{gap}[{}]{nl}{lines}", self.text, header.join("."))
    }

    /// All in one pass; `None` where the table is not written below a header of its own.
    fn set_many(&self, path: &str, keys: &[(&str, Option<&Value>)]) -> Option<String> {
        let nl = self.newline;
        let line = |name: &str, value: &Value| format!("{} = {value}{nl}", toml_edit::Key::new(name));
        let table = match self.place(path)? {
            Place::Section(table) => table,
            Place::Absent => {
                let lines = keys.iter().filter_map(|(name, value)| Some(line(name, (*value)?)));
                let lines: String = lines.collect();
                return Some(if lines.is_empty() {
                    self.text.to_owned()
                } else {
                    self.new_section(path, &lines)
                });
            }
            Place::Dotted(_) | Place::Inline(_) => return None,
        };
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        let mut added = String::new();
        for (name, value) in keys {
            match (table.get_key_value(name), value) {
                (Some((_, old)), Some(value)) => edits.push((old.as_value()?.span()?, value.to_string())),
                (Some((key, old)), None) => {
                    let end = old.as_value()?.span()?.end;
                    let line_end = self.line_end(end);
                    let comment = self.text[end..line_end].find('#');
                    let start = self.line_start(key.span()?.start);
                    edits.push((start..comment.map_or(line_end, |at| end + at), String::new()));
                }
                (None, Some(value)) => added.push_str(&line(name, value)),
                (None, None) => {}
            }
        }
        if !added.is_empty() {
            let at = match values_end(table) {
                Some(end) => self.line_end(end),
                None => self.comments_end(self.body(table)?.start),
            };
            if !self.text[..at].ends_with('\n') {
                added.insert_str(0, nl);
                added.truncate(added.len() - nl.len());
            }
            edits.push((at..at, added));
        }
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        let (mut made, mut done) = (String::with_capacity(self.text.len()), 0);
        for (range, with) in &edits {
            made.push_str(self.text.get(done..range.start)?);
            made.push_str(with);
            done = range.end;
        }
        made.push_str(&self.text[done..]);
        Some(made)
    }

    fn reset(&self, key: Key<'_>) -> Option<String> {
        self.reset_at(self.place(key.table)?, key)
    }

    /// [`File::reset`] in the table at `place`.
    fn reset_at(&self, place: Place<'t>, key: Key<'_>) -> Option<String> {
        let (table, in_section) = match place {
            Place::Section(table) => (table, true),
            Place::Dotted(table) => (table, false),
            Place::Inline(table) => {
                let Some((name, _)) = table.get_key_value(key.name) else {
                    return Some(self.text.to_owned());
                };
                let start = name.span()?.start;
                let mut items: Vec<Range<usize>> = table
                    .iter()
                    .filter_map(|(k, v)| Some(table.get_key_value(k)?.0.span()?.start..v.span()?.end))
                    .collect();
                items.sort_by_key(|item| item.start);
                let at = items.iter().position(|item| item.start == start)?;
                return Some(self.splice(self.item_cut(&items, at), ""));
            }
            Place::Absent => return Some(self.text.to_owned()),
        };
        let Some((name, item)) = table.get_key_value(key.name) else {
            return Some(self.text.to_owned());
        };
        let start = self.line_start(name.span()?.start);
        let end = item.as_value()?.span()?.end;
        if in_section
            && let Some(line) = template_line(key).filter(|_| self.is_template())
            && self.template_line(table, key, &self.body(table)?).is_none()
        {
            return Some(self.splice(start..end, line));
        }
        // A comment behind the value stays, on a line of its own.
        let rest = &self.text[end..self.line_end(end)];
        let comment = rest.find('#').map_or(self.line_end(end), |at| end + at);
        Some(self.splice(start..comment, ""))
    }

    /// The text without the header of `table` and its lines down to its last value, and without the empty line that
    /// parted it from what is above when nothing follows directly.
    fn cut_section(&self, table: &Table) -> Option<String> {
        let header = table.span()?;
        let start = self.line_start(header.start);
        let end = self.line_end(values_end(table).unwrap_or(header.end));
        let blank = |rest: &str| rest.is_empty() || rest.starts_with(self.newline);
        let above = &self.text[..start];
        let start = match above.strip_suffix(self.newline) {
            Some(above) if above.ends_with('\n') && blank(&self.text[end..]) => above.len(),
            _ => start,
        };
        // At the top the empty line behind it goes instead.
        let end = match self.text[end..].strip_prefix(self.newline) {
            Some(rest) if start == 0 => self.text.len() - rest.len(),
            _ => end,
        };
        Some(self.splice(start..end, ""))
    }

    /// `value` in the place of `old`, the value of `key`. A list keeps the comments between its items: only what is new
    /// or gone changes.
    fn replace_value(&self, old: &Node, key: Key<'_>, value: &Value) -> Option<String> {
        if let (Some(old), Value::Array(new)) = (old.as_array(), value)
            && let Some(ids) = strings(old)
        {
            return self.replace_items(old, &ids, key, new);
        }
        Some(self.splice(old.span()?, &value.to_string()))
    }

    fn replace_items(&self, old: &Array, ids: &[&str], key: Key<'_>, new: &[Value]) -> Option<String> {
        let items: Vec<Range<usize>> = old.iter().filter_map(Node::span).collect();
        let anew = || Value::Array(new.to_vec());
        let gone = ids.iter().position(|id| !new.iter().any(|v| v.as_str() == Some(id)));
        let added = new.iter().find(|v| v.as_str().is_some_and(|v| !ids.contains(&v)));
        match (gone, added) {
            // One gone at a time, then the rest over the text without it.
            (Some(at), _) => change(&self.splice(self.item_cut(&items, at), ""), key, Some(&anew())).ok(),
            (None, None) if new.iter().map(Value::as_str).eq(ids.iter().copied().map(Some)) => {
                Some(self.text.to_owned())
            }
            (None, Some(id)) if new.len() == ids.len() + 1 => {
                self.add_item(old.span()?, &items, &id.to_string(), &id.to_string())
            }
            // More than one is new; the page adds one at a time.
            _ => Some(self.splice(old.span()?, &anew().to_string())),
        }
    }

    /// `item` behind the last of `items` between the brackets at `span`; when there is none, `only` between them, or
    /// `item` on a line of its own above the closing one, below the comments.
    fn add_item(&self, span: Range<usize>, items: &[Range<usize>], only: &str, item: &str) -> Option<String> {
        let Some(last) = items.iter().max_by_key(|item| item.end) else {
            let (start, end) = (span.start + 1, span.end - 1);
            let Some(above) = self.text[start..end]
                .rfind('\n')
                .map(|nl| &self.text[start..start + nl])
            else {
                return Some(self.splice(start..end, only));
            };
            let blank = |line: &str| line[..line.len() - line.trim_start().len()].to_owned();
            // As the comment above it, or deeper than the line that opened the brackets.
            let comment = above.lines().skip(1).filter(|line| !line.trim().is_empty()).last();
            let indent = comment.map_or_else(
                || format!("{}  ", blank(&self.text[self.line_start(start)..start])),
                blank,
            );
            let at = self.line_start(end);
            return Some(self.splice(at..at, &format!("{indent}{item},{}", self.newline)));
        };
        if !self.alone(last) {
            return Some(self.splice(last.end..last.end, &format!(", {item}")));
        }
        // One item a line: another line like it, the one above ended with its comma.
        let indent = &self.text[self.line_start(last.start)..last.start];
        let comma = if self.text[last.end..].starts_with(',') {
            ""
        } else {
            ","
        };
        let (rest, nl) = (&self.text[last.end..self.line_end(last.end)], self.newline);
        let line = rest.trim_end_matches(['\r', '\n']);
        Some(self.splice(
            last.end..self.line_end(last.end),
            &format!("{comma}{line}{nl}{indent}{item},{nl}"),
        ))
    }

    /// What goes with item `at` of `items`: its line when it has one, else the item and a comma beside it. A comment
    /// between two items stays.
    fn item_cut(&self, items: &[Range<usize>], at: usize) -> Range<usize> {
        let item = &items[at];
        if self.alone(item) {
            return self.line_start(item.start)..self.line_end(item.end);
        }
        // The last one: the comma before it, unless a comment stands between them.
        if at + 1 == items.len()
            && let Some(before) = at.checked_sub(1).map(|before| items[before].end)
            && !self.text[before..item.start].contains('#')
        {
            return before..item.end;
        }
        let rest = &self.text[item.end..];
        let Some(behind) = rest.trim_start().strip_prefix(',') else {
            return item.clone();
        };
        // The gap to what follows on the line goes too.
        let next = behind.trim_start_matches([' ', '\t']);
        let end = if next.starts_with(['#', '\r', '\n']) {
            behind
        } else {
            next
        };
        item.start..self.text.len() - end.len()
    }

    /// Whether the line of `item` holds nothing else but its comma and a comment.
    fn alone(&self, item: &Range<usize>) -> bool {
        let before = &self.text[self.line_start(item.start)..item.start];
        let after = self.text[item.end..self.line_end(item.end)].trim_start();
        let after = after.strip_prefix(',').unwrap_or(after).trim();
        before.trim().is_empty() && (after.is_empty() || after.starts_with('#'))
    }

    /// The text below the header of `table`, up to the next header.
    fn body(&self, table: &Table) -> Option<Range<usize>> {
        let start = self.line_end(table.span()?.end);
        let mut headers = Vec::new();
        collect_headers(self.root, &mut headers);
        let end = headers.into_iter().filter(|at| *at >= start).min();
        Some(start..end.unwrap_or(self.text.len()))
    }

    /// The untouched template line of `key` in `body`, without what follows it.
    fn template_line(&self, table: &Table, key: Key<'_>, body: &Range<usize>) -> Option<Range<usize>> {
        let line = template_line(key)?;
        let mut at = body.start;
        for written in self.text[body.clone()].split_inclusive('\n') {
            let rest = written
                .strip_prefix(line)
                .map(|rest| rest.starts_with(char::is_whitespace) || rest.is_empty());
            // A line of a longer string only looks like a comment.
            if rest == Some(true) && !entries(table).any(|(_, value)| value.contains(&at)) {
                return Some(at..at + line.len());
            }
            at += written.len();
        }
        None
    }

    /// Whether the file began as the template.
    fn is_template(&self) -> bool {
        let first = |text: &str| text.trim_start_matches('\u{feff}').lines().next().map(str::to_owned);
        first(self.text) == first(TEMPLATE)
    }

    /// The end of the comment lines that start at `at`.
    fn comments_end(&self, at: usize) -> usize {
        let comments = self.text[at..]
            .split_inclusive('\n')
            .take_while(|line| line.starts_with('#'));
        at + comments.map(str::len).sum::<usize>()
    }

    fn insert_line(&self, at: usize, line: &str) -> String {
        let nl = self.newline;
        // The line before may be the file's last, without an end.
        if !self.text[..at].ends_with('\n') {
            return self.splice(at..at, &format!("{nl}{line}"));
        }
        self.splice(at..at, &format!("{line}{nl}"))
    }

    fn splice(&self, range: Range<usize>, with: &str) -> String {
        [&self.text[..range.start], with, &self.text[range.end..]].concat()
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |nl| nl + 1)
    }

    /// Behind the line break of the line at `at`.
    fn line_end(&self, at: usize) -> usize {
        self.text[at..].find('\n').map_or(self.text.len(), |nl| at + nl + 1)
    }
}

/// `#key = default`, as [`TEMPLATE`] has it in the section of `key`.
fn template_line(key: Key<'_>) -> Option<&'static str> {
    let (header, start) = (format!("[{}]", key.table), format!("#{} = ", key.name));
    TEMPLATE
        .lines()
        .skip_while(|line| *line != header)
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find(|line| line.starts_with(&start))
}

/// The items of `list` when all are strings.
fn strings(list: &Array) -> Option<Vec<&str>> {
    list.iter().map(Node::as_str).collect()
}

/// Where the names and values written in the lines of `table` itself stand.
fn entries(table: &Table) -> impl Iterator<Item = (Range<usize>, Range<usize>)> + '_ {
    table.iter().filter_map(|(name, item)| {
        let name = table.get_key_value(name)?.0.span()?;
        Some((name, item.as_value()?.span()?))
    })
}

/// Where the last value in the lines below the header of `table` ends, dotted ones included.
fn values_end(table: &Table) -> Option<usize> {
    let dotted = table
        .iter()
        .filter_map(|(_, item)| item.as_table().filter(|t| t.is_dotted()).and_then(values_end));
    entries(table).map(|(_, value)| value.end).chain(dotted).max()
}

/// Where every `[header]` and `[[header]]` below `table` starts.
fn collect_headers(table: &Table, out: &mut Vec<usize>) {
    for (_, item) in table.iter() {
        let tables: Vec<&Table> = match item {
            Item::Table(table) => vec![table],
            Item::ArrayOfTables(tables) => tables.iter().collect(),
            _ => continue,
        };
        for table in tables {
            if !table.is_dotted() {
                out.extend(table.span().map(|span| span.start));
            }
            collect_headers(table, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Many at once are what one after the other makes, wherever the table stands.
    #[test]
    fn many_keys_are_as_one_after_the_other() {
        let value = |text: &str| Value::String(text.to_owned());
        let (one, two, long) = (value("1"), value("x \"y\""), value("a\nb"));
        let keys = [
            ("A", Some(&one)),
            ("NEW", Some(&two)),
            ("C", None),
            ("GONE", None),
            ("LONG", Some(&long)),
        ];
        for text in [
            "",
            "x = 1",
            "[variables]\n",
            "[variables]\n# mine\n\n[app]\nx = 1\n",
            "[variables]\nA = \"0\" # why\nB = \"2\"\nC = \"3\" # stays\n\n[app]\nx = 1\n",
            "[variables]\r\nC = '''\r\nthree\r\n'''\r\nB = \"2\"",
            "variables = { A = \"0\", C = \"3\" }\n",
            "variables.A = \"0\"\nvariables.C = \"3\"\n",
        ] {
            let single = keys.iter().fold(text.to_owned(), |text, (name, value)| {
                let table = "variables";
                change(&text, Key { table, name }, *value).expect(name)
            });
            let many = change_many(text, "variables", &keys).expect(text);
            assert_eq!(many, single, "{text}");
            // In one pass, but for the forms that are seldom.
            let pass = with_file(text, |file| file.set_many("variables", &keys)).expect(text);
            let seldom = text.starts_with("variables");
            assert_eq!(pass, (!seldom).then_some(single), "{text}");
        }
        let place = "project_variables.wsl:Ubuntu:/a.b";
        let made = change_many("", place, &keys[..1]).expect("made");
        assert_eq!(made, "[project_variables.\"wsl:Ubuntu:/a.b\"]\nA = \"1\"\n");
    }

    /// The last check before a write: neither another key nor another value slips through.
    #[test]
    fn a_result_with_another_change_is_no_result() {
        let key = Key::at("terminal.font_size");
        let sixteen = Value::Integer(16);
        let old = "x = 1\n[terminal]\nfont_size = 15\n";
        for (new, value, right) in [
            ("x = 1\n[terminal]\nfont_size = 16\n", Some(&sixteen), true),
            ("x = 2\n[terminal]\nfont_size = 16\n", Some(&sixteen), false),
            ("x = 1\n[terminal]\nfont_size = 17\n", Some(&sixteen), false),
            ("x = 1\n[terminal\nfont_size = 16\n", Some(&sixteen), false),
            ("x = 1\n[terminal]\n", None, true),
            ("x = 1\n", None, true),
            (old, None, false),
        ] {
            assert_eq!(only_changed(old, new, key, value), right, "{new}");
        }
        let old = "x = 1\n[terminal]\nfont_size = 15\nfont = \"a\"\n";
        let keys = [("font_size", Some(&sixteen)), ("font", None)];
        for (new, right) in [
            ("x = 1\n[terminal]\nfont_size = 16\n", true),
            ("x = 2\n[terminal]\nfont_size = 16\n", false),
            ("x = 1\n[terminal]\nfont_size = 17\n", false),
            ("x = 1\n[terminal]\nfont_size = 16\nfont = \"a\"\n", false),
            ("x = 1\n[terminal\nfont_size = 16\n", false),
        ] {
            assert_eq!(only_these_changed(old, new, "terminal", &keys), right, "{new}");
        }
    }
}
