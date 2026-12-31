//! `[[programs]]` (DECISIONS "Own programs in the new-tab menu"): what an entry may hold and how its command is read.
//!
//! A command may hold a token, so no message repeats it.

use serde::{Deserialize, Serialize};
use toml::Spanned;
use toml::de::{DeTable, DeValue};
use zookeepr_proto::model::Style;

use super::Section;
use super::check::{IGNORED, Walk};
use super::servers::{COLOR, ICON, named};
use crate::vm::env_look::{Look, wrong};

pub(super) const NAME: &str = "name";
pub(super) const COMMAND: &str = "command";
/// What applies in place of a wrong entry.
const NOT_LISTED: &str = "It is not in the menu";

/// One entry of the file, already checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    pub name: String,
    /// The program and its arguments, at least the program.
    pub command: Vec<String>,
    /// As in [`Look`]; without one the sign of a shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl Program {
    /// The program typed as `name` and `line`, or what is wrong with it.
    pub fn typed(name: &str, line: &str) -> Result<Program, String> {
        let command = split(line).ok_or("The command has a quote that is not closed")?;
        Program::new(name, command)
    }

    pub fn new(name: &str, command: Vec<String>) -> Result<Program, String> {
        let name = named(name).ok_or("The program needs a name")?;
        if command.first().is_none_or(String::is_empty) {
            return Err("The program needs a command".to_owned());
        }
        Ok(Program {
            name,
            command,
            icon: None,
            color: None,
        })
    }

    /// Its icon and colour.
    pub fn look(&self) -> Look {
        Look {
            name: None,
            icon: self.icon.clone(),
            color: self.color.clone(),
        }
    }

    /// The program with the icon and the colour of `look`.
    pub fn with_look(self, look: Look) -> Program {
        Program {
            icon: look.icon,
            color: look.color,
            ..self
        }
    }

    /// How its tabs look.
    pub fn style(&self) -> Style {
        Style {
            icon: self.look().icon(),
            color: self.color.clone(),
        }
    }

    /// What is wrong with its look, for whoever chose it.
    pub(super) fn wrong_look(&self) -> Option<String> {
        let mut looks = [(ICON, &self.icon), (COLOR, &self.color)].into_iter();
        looks.find_map(|(key, text)| Some(format!("The {key} {}", wrong(key, text.as_deref()?)?)))
    }

    /// The command as one line, which reads back as it is.
    pub fn line(&self) -> String {
        line(&self.command)
    }
}

/// `words` as the line that [`split`] makes them of.
pub(super) fn line(words: &[String]) -> String {
    let quoted = |word: &String| {
        let plain = |c: char| !c.is_whitespace() && !matches!(c, '"' | '\'');
        match word {
            word if !word.is_empty() && word.chars().all(plain) => word.clone(),
            word if word.contains('"') && !word.contains('\'') => format!("'{word}'"),
            word => format!("\"{}\"", word.replace('"', "\"'\"'\"")),
        }
    };
    words.iter().map(quoted).collect::<Vec<_>>().join(" ")
}

/// Every entry of `text`, with its program where it is right and the first of its name.
pub(super) fn written(text: &str) -> Vec<Option<Program>> {
    let file = DeTable::parse(text).ok();
    let entries = file
        .as_ref()
        .and_then(|file| file.get_ref().get(Section::Programs.name()));
    let mut programs: Vec<Option<Program>> = Vec::new();
    for entry in entries
        .and_then(|entries| entries.get_ref().as_array())
        .into_iter()
        .flatten()
    {
        let program = entry.get_ref().as_table().and_then(|entry| {
            let name = named(entry.get(NAME)?.get_ref().as_str()?)?;
            let command = command(entry.get(COMMAND)?.get_ref()).ok()?;
            let look = |key| {
                let text = entry.get(key)?.get_ref().as_str()?;
                wrong(key, text).is_none().then(|| text.to_owned())
            };
            Some(Program {
                name,
                command,
                icon: look(ICON),
                color: look(COLOR),
            })
        });
        let first = |new: &Program| !programs.iter().flatten().any(|program| program.name == new.name);
        let program = program.filter(first);
        programs.push(program);
    }
    programs
}

/// `line` as a program and its arguments: split at white space, with a part in single or double quotes kept whole.
/// Nothing else has a meaning, as no shell reads it: not `$`, `~` or `|`, nor the `\` of a Windows path. `None` when a
/// quote is not closed.
pub(crate) fn split(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in line.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            None if c.is_whitespace() => words.extend(word.take()),
            None if matches!(c, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    quote.is_none().then_some(words)
}

/// The command written as `value`, or what is wrong with it, in words that follow "the command of …".
fn command(value: &DeValue<'_>) -> Result<Vec<String>, &'static str> {
    let words = match value {
        DeValue::String(line) => split(line).ok_or("has a quote that is not closed")?,
        DeValue::Array(list) => list
            .iter()
            .map(|word| word.get_ref().as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or("must be a list of texts such as [\"npm\", \"run\", \"dev\"]")?,
        _ => return Err("must be a text or a list of texts in quotes"),
    };
    if words.first().is_none_or(String::is_empty) {
        return Err("names no program");
    }
    Ok(words)
}

impl Walk<'_> {
    /// `[[programs]]`: a wrong entry is left out alone, and so is one with the name of another above it.
    pub(super) fn programs(&mut self, value: &Spanned<DeValue<'_>>) -> Vec<Program> {
        let mut programs = Vec::new();
        let Some(entries) = value.get_ref().as_array() else {
            let what = "a program must be written as [[programs]], in two brackets".to_owned();
            self.wrong(value.span().start, what, IGNORED);
            return programs;
        };
        for entry in entries {
            if let Some(program) = self.program(entry, &programs) {
                programs.push(program);
            }
        }
        programs
    }

    /// The program of `entry`, below those of `above`; `None` after saying why there is none.
    fn program(&mut self, entry: &Spanned<DeValue<'_>>, above: &[Program]) -> Option<Program> {
        let (mut name, mut line) = (None, None);
        let mut look = Look::default();
        for (key, value) in entry.get_ref().as_table().into_iter().flatten() {
            match key.get_ref().as_ref() {
                NAME => name = Some(value),
                COMMAND => line = Some(value),
                known @ (ICON | COLOR) => {
                    let text = value.get_ref().as_str();
                    let must = text.map_or(Some("must be a text in quotes"), |text| wrong(known, text));
                    if let Some(must) = must {
                        let what = format!("{known} of a program in [[programs]] {must}");
                        self.wrong(key.span().start, what, IGNORED);
                        continue;
                    }
                    let slot = if known == ICON { &mut look.icon } else { &mut look.color };
                    *slot = text.map(str::to_owned);
                }
                other => {
                    let what = format!("there is no setting {other} in [[programs]]");
                    self.wrong(key.span().start, what, IGNORED);
                }
            }
        }
        let at = entry.span().start;
        let Some(name) = name else {
            self.wrong(at, "a program has no name".to_owned(), NOT_LISTED);
            return None;
        };
        let at = name.span().start;
        let Some(name) = name.get_ref().as_str().and_then(named) else {
            self.wrong(
                at,
                "the name of a program must be a text in quotes".to_owned(),
                NOT_LISTED,
            );
            return None;
        };
        if above.iter().any(|program| program.name == name) {
            let what = format!("two programs are called \"{name}\"");
            self.wrong(at, what, "The first one has the name");
            return None;
        }
        let Some(line) = line else {
            self.wrong(at, format!("the program \"{name}\" has no command"), NOT_LISTED);
            return None;
        };
        match command(line.get_ref()) {
            Ok(command) => Some(Program {
                name,
                command,
                icon: look.icon,
                color: look.color,
            }),
            Err(why) => {
                self.wrong(
                    line.span().start,
                    format!("the command of \"{name}\" {why}"),
                    NOT_LISTED,
                );
                None
            }
        }
    }

    fn wrong(&mut self, at: usize, what: String, instead: &str) {
        self.report(at, Some(Section::Programs.name().to_owned()), what, instead.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::split;

    /// AC-CONFIG-17: a line is split as a user reads it, and nothing in it is anything else than text.
    #[test]
    fn a_line_is_split_without_a_shell() {
        for (line, words) in [
            ("lazygit", &["lazygit"][..]),
            ("  npm  run\tdev ", &["npm", "run", "dev"]),
            (r#"code "my file" 'it"s'"#, &["code", "my file", "it\"s"]),
            (r#"a --name="x y"z """#, &["a", "--name=x yz", ""]),
            (r"C:\Tools\x.exe \\srv\y", &[r"C:\Tools\x.exe", r"\\srv\y"]),
            ("echo $HOME ~ | wc > 'f'", &["echo", "$HOME", "~", "|", "wc", ">", "f"]),
            ("", &[]),
        ] {
            assert_eq!(split(line).expect(line), words, "{line}");
            let words: Vec<String> = words.iter().map(|&word| word.to_owned()).collect();
            assert_eq!(split(&super::line(&words)).expect(line), words, "{line}");
        }
        for line in ["a 'b", "a \"b'", "\""] {
            assert_eq!(split(line), None, "{line}");
        }
    }
}
