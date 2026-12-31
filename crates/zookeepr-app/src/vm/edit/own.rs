//! The window that adds or edits one of the user's own environment variables or programs (AC-CONFIG-27, AC-CONFIG-28): the
//! Edit window with a second text below the name. Nothing is written before its button, and then only to the one it was opened
//! for, as the file is by then (`vm/config/sheets.rs`).

use zookeepr_proto::variables::{Secret, bad_value, refused, too_long};

use super::{ADD, Edit, Info, Kind, Outcome, SAVE, Stop};
use crate::vm::config::{Program, ProgramEdit};
use crate::vm::env_look::EnvEdit;
use crate::vm::settings::sheet::steps::{For, Write};
use crate::vm::settings::sheet::{
    COMMAND, Data, KEPT, Kind as Of, Line, NAME, ODD, OWN, PROGRAMS, SET_FOR, TWINS, VALUE, odd,
};
use crate::vm::variables::is_private;

/// `copy.modal_own`.
pub const ADD_VARIABLE: &str = "Add variable";
pub const EDIT_VARIABLE: &str = "Edit variable";
pub const ADD_PROGRAM: &str = "Add program";
pub const EDIT_PROGRAM: &str = "Edit program";

/// The text below the name: the value of a variable, the command of a program.
#[derive(Clone, Debug)]
pub struct Second {
    pub label: &'static str,
    /// Over the name, where the second one has a line of its own too.
    pub name_label: Option<&'static str>,
    /// It has several lines.
    pub lines: bool,
    pub before: Secret,
    pub now: Secret,
    /// It can only be read.
    pub fixed: bool,
    /// Under it.
    pub note: String,
    pub error: Option<String>,
}

/// What the window makes of the program `of`, or a new one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramSave {
    pub of: Option<Program>,
    pub to: Program,
}

impl ProgramSave {
    /// The change of the file, whose programs are `now`: what he left as it was is as the file has it by then.
    pub fn over(&self, now: &[Program]) -> ProgramEdit {
        let mut to = self.to.clone();
        let Some(of) = &self.of else {
            return ProgramEdit::Add(to);
        };
        if let Some(now) = now.iter().find(|program| program.name == of.name) {
            if to.command == of.command {
                to.command.clone_from(&now.command);
            }
            if to.icon == of.icon {
                to.icon.clone_from(&now.icon);
            }
            if to.color == of.color {
                to.color.clone_from(&now.color);
            }
        }
        ProgramEdit::Change {
            name: of.name.clone(),
            to,
        }
    }
}

impl Edit {
    /// The variable `line` of `data`, or a new one there.
    pub fn variable(data: &Data, line: Option<&Line>) -> Edit {
        let far = line.is_some_and(|line| line.whose.is_some());
        let (name, value) = line.map_or(("", Secret::default()), |line| (&*line.name, line.value.clone()));
        let what = odd(value.reveal(), true);
        let twin = data
            .twin(name)
            .map(|(name, first)| TWINS[usize::from(first)].replace("{name}", name));
        let whose = line.and_then(|line| line.whose.as_deref());
        let note = whose.map(|whose| SET_FOR.replace("{whose}", whose));
        let note = note.or(what.map(|what| ODD.replace("{what}", what)));
        let second = Second {
            label: VALUE,
            name_label: Some(NAME),
            lines: true,
            before: value.clone(),
            now: value,
            fixed: far || what.is_some(),
            note: note.or(twin).unwrap_or_else(|| KEPT.to_owned()),
            error: None,
        };
        let kind = Kind::Variable {
            spot: data.spot.clone(),
            of: line.map(|line| line.name.clone()),
            far,
        };
        let title = if line.is_some() { EDIT_VARIABLE } else { ADD_VARIABLE };
        let mut edit = Edit::new(kind, title.into(), name, None, None, None, &[], &[]).without_style();
        edit.second = Some(second);
        edit.info = Some(Info::Text(data.spot.named()));
        if far {
            edit.focus = Stop::Primary;
        }
        edit
    }

    /// `program`, or a new one.
    pub fn program(
        program: Option<&Program>,
        curated: &'static [(&'static str, char)],
        swatches: &'static [(&'static str, u32)],
    ) -> Edit {
        let line = Secret::new(program.map(Program::line).unwrap_or_default());
        let what = odd(line.reveal(), false);
        let second = Second {
            label: COMMAND,
            name_label: None,
            lines: false,
            before: line.clone(),
            now: line,
            fixed: what.is_some(),
            note: what.map_or_else(|| PROGRAMS.note.to_owned(), |what| ODD.replace("{what}", what)),
            error: None,
        };
        let title = if program.is_some() { EDIT_PROGRAM } else { ADD_PROGRAM };
        let (name, look) = program.map_or_else(Default::default, |program| (program.name.as_str(), program.look()));
        let kind = Kind::Program(program.cloned());
        let mut edit = Edit::new(
            kind,
            title.into(),
            name,
            None,
            None,
            look.color.as_deref(),
            curated,
            swatches,
        );
        edit.set_look_icon(&look);
        edit.second = Some(second);
        edit
    }

    pub fn second(&self) -> Option<&Second> {
        self.second.as_ref()
    }

    /// The name can only be read: it is one of a wider place.
    pub fn is_far(&self) -> bool {
        matches!(self.kind, Kind::Variable { far: true, .. })
    }

    /// Whether the second text is not for everyone's eyes: by the name it has, and by the one it is getting.
    pub fn hides(&self) -> bool {
        let Kind::Variable { of, .. } = &self.kind else {
            return false;
        };
        is_private(&self.name) || of.as_deref().is_some_and(is_private)
    }

    /// The field of the name holds `text` for the one it was opened for: what a field cannot hold is not typed.
    pub fn name_shown(&mut self, text: &str) {
        if self.second.is_some() {
            text.clone_into(&mut self.initial_name);
            text.clone_into(&mut self.name);
        }
    }

    /// The second field changed; its error goes.
    pub fn set_second(&mut self, text: &str) {
        if let Some(second) = self
            .second
            .as_mut()
            .filter(|second| !second.fixed && second.now.reveal() != text)
        {
            second.now = Secret::new(text);
            second.error = None;
        }
    }

    pub(super) fn own_primary(&self) -> Option<&'static str> {
        match &self.kind {
            Kind::Variable { far: true, .. } => Some(OWN),
            Kind::Variable { of: None, .. } | Kind::Program(None) => Some(ADD),
            Kind::Variable { .. } | Kind::Program(_) => Some(SAVE),
            _ => None,
        }
    }

    /// Enter in the name of a new one goes on to the text that is still missing.
    pub(super) fn goes_on(&self) -> bool {
        let new = matches!(self.kind, Kind::Variable { of: None, .. } | Kind::Program(None));
        let empty = |second: &super::Second| second.now.reveal().is_empty();
        new && self.focus == Stop::Name && self.second.as_ref().is_some_and(empty)
    }

    fn name_wrong(&mut self, why: String) -> Outcome {
        self.error = Some(why);
        self.focus = Stop::Name;
        Outcome::Stay
    }

    /// Where the keyboard goes for the second text: one that is only read has no field.
    fn second_stop(&self) -> Stop {
        let fixed = self.second.as_ref().is_some_and(|second| second.fixed);
        if fixed { Stop::Primary } else { Stop::Second }
    }

    fn second_wrong(&mut self, why: String) -> Outcome {
        if let Some(second) = &mut self.second {
            second.error = Some(why);
        }
        self.focus = self.second_stop();
        Outcome::Stay
    }

    /// The primary button; `None` for the other kinds.
    pub(super) fn save_own(&mut self) -> Option<Outcome> {
        let second = self.second.as_ref()?;
        let (text, typed) = (second.now.clone(), second.now != second.before);
        // A blank at its end cannot be seen.
        let typed_name = self.name.trim().to_owned();
        let renamed = self.name != self.initial_name && typed_name != self.initial_name;
        Some(match self.kind.clone() {
            Kind::Variable { far: true, spot, .. } => {
                // The same one for this place, to change and to add.
                self.kind = Kind::Variable {
                    spot,
                    of: None,
                    far: false,
                };
                ADD_VARIABLE.clone_into(&mut self.title);
                if let Some(second) = &mut self.second {
                    let what = odd(second.now.reveal(), true);
                    second.fixed = what.is_some();
                    second.note = what.map_or_else(|| KEPT.to_owned(), |what| ODD.replace("{what}", what));
                }
                self.focus = self.second_stop();
                Outcome::Stay
            }
            Kind::Variable { of: Some(_), .. } if !renamed && !typed => Outcome::Close,
            Kind::Variable { spot, of, .. } => {
                let name = match &of {
                    Some(of) if !renamed => of.clone(),
                    _ => typed_name,
                };
                if let Some(why) = refused(&name) {
                    let who = if name.is_empty() { "This" } else { &name };
                    return Some(self.name_wrong(format!("{who} {why}.")));
                }
                let wrong = bad_value(text.reveal()).or_else(|| too_long(&name, text.reveal(), spot.windows));
                if let Some(why) = wrong.filter(|_| typed || of.is_none()) {
                    return Some(self.second_wrong(format!("The value {why}.")));
                }
                // Not typed, it is what the file has by then.
                let value = (typed || of.is_none()).then_some(text);
                Outcome::Write(Write {
                    kind: Of::Variables,
                    spot,
                    of: For::Put { of, name, value },
                })
            }
            Kind::Program(of) => {
                let name = match &of {
                    Some(of) if !renamed => of.name.clone(),
                    _ => typed_name,
                };
                if let Err(why) = Program::typed(&name, "x") {
                    return Some(self.name_wrong(format!("{why}.")));
                }
                let changed = EnvEdit {
                    name: None,
                    ..self.env_edit("")
                };
                let look = changed.of(&of.as_ref().map(Program::look).unwrap_or_default());
                let to = match &of {
                    Some(of) if !typed => Ok(Program { name, ..of.clone() }),
                    _ => Program::typed(&name, text.reveal()),
                };
                let to = to.map(|to| to.with_look(look));
                match (to, of) {
                    (Err(why), _) => self.second_wrong(format!("{why}.")),
                    (Ok(to), Some(of)) if to == of => Outcome::Close,
                    (Ok(to), of) => Outcome::SaveProgram(ProgramSave { of, to }),
                }
            }
            _ => return None,
        })
    }
}
