//! An address in the add-project step (user, 2026-12-28): its rows give way to `Clone <name>…`, which goes on to a step that
//! asks for the folder as adding one does. It starts empty: no folder is suggested or remembered. Its first row says where
//! the repository would go, as the core answers; an Enter before that waits for it, as a Create of the new-worktree step
//! waits for its base.

use std::borrow::Cow;

use zookeepr_proto::clone::ClonePlan;
use zookeepr_proto::repo_address::{Parsed, Refusal, parse};

use super::{Group, Mode, Outcome, Palette, PaletteItem, Step};

/// What every row of an address begins with.
const ROW: &str = "clone:";
const CHOOSE: &str = "clone:choose";
const HERE: &str = "clone:here";
const ADD: &str = "clone:add";
const OLDER: &str = "clone:older";

/// `copy.palette_clone_older`.
const CANNOT: &str = "The core there cannot clone yet";
/// `copy.palette_clone_pending`: the end text of the row Enter chose before the core said where the repository goes.
const PENDING: &str = "Looking at the folder…";

/// Where the core would clone an address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    pub address: String,
    /// The repository's.
    pub name: String,
    pub path: String,
    /// `path` as the user reads it, `~` for the home folder.
    pub shown: String,
    /// The repository is there already.
    pub exists: bool,
}

/// What came of asking for a [`ClonePlan`]; an error is why it cannot go there.
pub type Answer = Result<Planned, String>;

/// What a row of an address does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cloning {
    Clone {
        address: String,
        name: String,
        /// What the user typed for it.
        folder: String,
        path: String,
    },
    Add {
        path: String,
    },
}

/// What the open add step knows of its address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Asked {
    /// For the folder as it is typed.
    answer: Option<Answer>,
    /// Enter came before the answer: the row runs when that is there.
    held: bool,
    /// The core is from before clones; what helps.
    older: Option<String>,
}

/// Whether `text` in the add step is a folder's path.
pub(super) fn is_folder(text: &str) -> bool {
    parse(text) == Parsed::Path
}

pub(super) fn is_row(item: &PaletteItem) -> bool {
    item.id.starts_with(ROW)
}

fn row(id: &'static str, title: impl Into<Cow<'static, str>>) -> PaletteItem {
    PaletteItem::new(id, title).group(Group::Choices).fixed()
}

/// `<verb> <path>` with the path in the mono face.
fn path_row(id: &'static str, verb: &str, path: &str) -> PaletteItem {
    let title = format!("{verb} {path}");
    let mono = verb.len() + 1..title.len();
    row(id, title).mono(vec![mono])
}

impl Palette {
    /// The step that asks for the folder of `address`, with `folder` in the field.
    pub fn clone_to(address: &str, name: &str, folder: &str) -> Palette {
        let (address, name) = (address.to_owned(), name.to_owned());
        Palette::text(Step::CloneTo { address, name }, folder)
    }

    /// The core is from before clones: an address says so with `help`.
    pub fn cannot_clone(&mut self, help: String) {
        self.clone.older = Some(help);
        self.clone_rows();
        self.refresh();
    }

    /// What the core is asked for the text of the folder step.
    pub fn clone_question(&self) -> Option<ClonePlan> {
        let Mode::Text(Step::CloneTo { address, .. }) = &self.mode else {
            return None;
        };
        let path = self.query.trim();
        (!path.is_empty()).then(|| ClonePlan {
            address: address.clone(),
            path: path.to_owned(),
        })
    }

    /// The first row is one of an address: Enter takes it.
    pub(super) fn offers_clone(&self) -> bool {
        self.items.first().is_some_and(is_row)
    }

    /// The text changed: what was said about the one before is void.
    pub(super) fn retype_clone(&mut self) {
        self.clone.answer = None;
        self.clone.held = false;
        self.clone_rows();
    }

    /// The row of the address or of the folder for it, before the completions.
    pub(super) fn clone_rows(&mut self) {
        let row = match &self.mode {
            Mode::Text(Step::AddProject) => match parse(&self.query) {
                Parsed::Path => None,
                Parsed::Refused(why) => {
                    // While the address is typed it names no repository for long.
                    if why != Refusal::NoRepository {
                        self.error = Some(why.message().to_owned());
                    }
                    self.items.clear();
                    None
                }
                Parsed::Address(address) => {
                    self.items.clear();
                    Some(match &self.clone.older {
                        Some(help) => row(OLDER, CANNOT).second(help.clone(), Vec::new()),
                        None => row(CHOOSE, format!("Clone {}…", address.name)),
                    })
                }
            },
            Mode::Text(Step::CloneTo { name, .. }) => match &self.clone.answer {
                _ if self.query.trim().is_empty() => None,
                // No folder is named that the core has not.
                None => {
                    let mut row = row(HERE, format!("Clone {name}"));
                    row.end = self.clone.held.then_some(Cow::Borrowed(PENDING));
                    Some(row)
                }
                Some(Ok(plan)) if plan.exists => Some(path_row(ADD, "Add", &plan.shown)),
                Some(Ok(plan)) => Some(path_row(HERE, "Clone to", &plan.shown)),
                Some(Err(_)) => None,
            },
            _ => return,
        };
        self.items.retain(|item| !is_row(item));
        self.items.splice(0..0, row);
    }

    /// The core's answer to `question`, unless the text moved on since. The outcome of an Enter that waited for it is for
    /// the host to apply as if the key came now.
    pub fn answer_clone(&mut self, question: &ClonePlan, answer: Answer) -> Option<Outcome> {
        if self.clone_question().as_ref() != Some(question) {
            return None;
        }
        let selected = self.selected().map(|item| item.id.clone());
        let held = std::mem::take(&mut self.clone.held);
        if held && let Err(why) = &answer {
            self.error = Some(why.clone());
        }
        self.clone.answer = Some(answer);
        self.clone_rows();
        self.refresh();
        // A completion he moved to stays selected; the row above it only reads otherwise now.
        if let Some(id) = selected {
            self.select(&id);
        }
        (held && self.offers_clone()).then(|| self.enter())
    }

    /// Whether Backspace leaves the folder step: there is nothing left to delete.
    pub fn is_emptied(&self) -> bool {
        self.query.is_empty() && matches!(self.mode, Mode::Text(Step::CloneTo { .. }))
    }

    /// Escape in the folder step: the address again, as it was typed.
    pub(super) fn back_to_address(&mut self) -> Option<Outcome> {
        let Mode::Text(Step::CloneTo { address, .. }) = &self.mode else {
            return None;
        };
        let address = address.clone();
        Some(self.go_to(Step::AddProject, address))
    }

    fn go_to(&mut self, step: Step, text: String) -> Outcome {
        self.mode = Mode::Text(step);
        self.query.clone_from(&text);
        self.error = None;
        self.items.clear();
        self.retype_clone();
        self.refresh();
        Outcome::Fill(text)
    }

    /// Enter while the text is an address or the folder for one; `None` leaves it to the step.
    pub(super) fn enter_clone(&mut self) -> Option<Outcome> {
        let Mode::Text(step @ (Step::AddProject | Step::CloneTo { .. })) = &self.mode else {
            return None;
        };
        let Some(id) = self.selected().filter(|item| is_row(item)).map(|item| item.id.clone()) else {
            // A folder's own completion, or its path.
            if self.selected.is_some() {
                return None;
            }
            let why = match (step, parse(&self.query), &self.clone.answer) {
                (Step::AddProject, Parsed::Path, _) => return None,
                (Step::AddProject, Parsed::Refused(why), _) => Some(why.message().to_owned()),
                (_, _, Some(Err(why))) => Some(why.clone()),
                _ => None,
            };
            self.error = why.or(self.error.take());
            return Some(Outcome::Stay);
        };
        match (id.as_ref(), &self.clone.answer) {
            (OLDER, _) => Some(Outcome::Stay),
            (CHOOSE, _) => {
                let Parsed::Address(address) = parse(&self.query) else {
                    return Some(Outcome::Stay);
                };
                let step = Step::CloneTo {
                    address: self.query.trim().to_owned(),
                    name: address.name,
                };
                Some(self.go_to(step, String::new()))
            }
            (_, Some(Ok(plan))) => {
                let Planned {
                    address, name, path, ..
                } = plan.clone();
                let folder = self.query.trim().to_owned();
                Some(Outcome::Clone(if plan.exists {
                    Cloning::Add { path }
                } else {
                    Cloning::Clone {
                        address,
                        name,
                        folder,
                        path,
                    }
                }))
            }
            _ => {
                self.clone.held = true;
                self.clone_rows();
                self.refresh();
                Some(Outcome::Stay)
            }
        }
    }
}

#[cfg(test)]
#[path = "clone_tests.rs"]
mod tests;
