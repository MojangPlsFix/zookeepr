//! An address in the add-project step (user, 2026-12-28): its rows give way to `Clone to <folder>`, which one Enter takes,
//! and `Clone to another folder…`, a step of its own with the folder in the field. The core says which folder; an Enter
//! before it has waits for it, as a Create of the new-worktree step waits for its base.

use std::borrow::Cow;

use zookeepr_proto::clone::ClonePlan;
use zookeepr_proto::repo_address::{Parsed, Refusal, parse};

use super::{Group, Mode, Outcome, Palette, PaletteItem, Step};

/// What every row of an address begins with.
const ROW: &str = "clone:";
const HERE: &str = "clone:here";
const ADD: &str = "clone:add";
const ELSEWHERE: &str = "clone:elsewhere";
const OLDER: &str = "clone:older";

/// `copy.palette_clone_elsewhere`.
const TO_ANOTHER: &str = "Clone to another folder…";
/// `copy.palette_clone_older`.
const CANNOT: &str = "The core there cannot clone yet";
/// `copy.palette_clone_pending`: the end text of a row Enter chose before the core named the folder.
const PENDING: &str = "Looking for a free folder…";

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

/// What came of asking for a [`ClonePlan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Planned(Planned),
    /// Why not.
    Failed(String),
    /// The core is from before clones; what helps.
    Older(String),
}

/// What a row of an address does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cloning {
    Clone {
        address: String,
        name: String,
        path: String,
    },
    Add {
        path: String,
    },
}

/// What the open add step knows of its address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Asked {
    /// For the text as it is.
    answer: Option<Answer>,
    /// The row Enter chose before the answer: it runs when that comes.
    held: Option<&'static str>,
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
    /// What the core is asked for the text of an add step: where its address would go.
    pub fn clone_question(&self) -> Option<ClonePlan> {
        let text = self.query.trim();
        match &self.mode {
            Mode::Text(Step::AddProject) => matches!(parse(text), Parsed::Address(_)).then(|| ClonePlan {
                address: text.to_owned(),
                path: None,
            }),
            Mode::Text(Step::CloneTo { address, .. }) => (!text.is_empty()).then(|| ClonePlan {
                address: address.clone(),
                path: Some(text.to_owned()),
            }),
            _ => None,
        }
    }

    /// The first row is one of an address: Enter takes it.
    pub(super) fn offers_clone(&self) -> bool {
        self.items.first().is_some_and(is_row)
    }

    /// The text changed: what was said about the one before is void.
    pub(super) fn retype_clone(&mut self) {
        self.clone = Asked::default();
        self.clone_rows();
    }

    /// The rows of the address for what is known of it, before the completions of a folder step.
    pub(super) fn clone_rows(&mut self) {
        let rows = match &self.mode {
            Mode::Text(Step::AddProject) => match parse(&self.query) {
                Parsed::Path => Vec::new(),
                Parsed::Refused(why) => {
                    // While the address is typed it names no repository for long.
                    if why != Refusal::NoRepository {
                        self.error = Some(why.message().to_owned());
                    }
                    self.items.clear();
                    Vec::new()
                }
                Parsed::Address(address) => {
                    self.items.clear();
                    let mut rows = self.target_row(row(HERE, format!("Clone {}", address.name)));
                    if rows.first().is_some_and(|row| row.id != OLDER) {
                        rows.push(row(ELSEWHERE, TO_ANOTHER));
                    }
                    rows
                }
            },
            Mode::Text(Step::CloneTo { .. }) if !self.query.trim().is_empty() => {
                self.target_row(path_row(HERE, "Clone to", self.query.trim()))
            }
            Mode::Text(Step::CloneTo { .. }) => Vec::new(),
            _ => return,
        };
        self.items.retain(|item| !is_row(item));
        self.items.splice(0..0, rows);
        if let Some(held) = self.clone.held
            && let Some(row) = self.items.iter_mut().find(|item| item.id == held)
        {
            row.end = Some(Cow::Borrowed(PENDING));
        }
    }

    /// What the first Enter does; `unknown` until the core has answered.
    fn target_row(&self, unknown: PaletteItem) -> Vec<PaletteItem> {
        vec![match &self.clone.answer {
            None => unknown,
            Some(Answer::Planned(plan)) if plan.exists => path_row(ADD, "Add", &plan.shown),
            Some(Answer::Planned(plan)) => path_row(HERE, "Clone to", &plan.shown),
            Some(Answer::Older(help)) => row(OLDER, CANNOT).second(help.clone(), Vec::new()),
            Some(Answer::Failed(_)) => return Vec::new(),
        }]
    }

    /// The core's answer to `question`, unless the text moved on since. The outcome of an Enter that waited for it is for
    /// the host to apply as if the key came now.
    pub fn answer_clone(&mut self, question: &ClonePlan, answer: Answer) -> Option<Outcome> {
        if self.clone_question().as_ref() != Some(question) {
            return None;
        }
        let selected = self.selected().map(|item| item.id.clone());
        let at = self.selected;
        let held = self.clone.held.take();
        if let Answer::Failed(why) = &answer
            && (held.is_some() || matches!(self.mode, Mode::Text(Step::AddProject)))
        {
            self.error = Some(why.clone());
        }
        self.clone.answer = Some(answer);
        self.clone_rows();
        self.refresh();
        match selected {
            // The same row, whatever it reads now.
            Some(id) if id.starts_with(ROW) && self.offers_clone() => self.selected = at,
            Some(id) => self.select(&id),
            None => {}
        }
        (held.is_some() && self.offers_clone()).then(|| self.enter())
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
                (_, _, Some(Answer::Failed(why))) => Some(why.clone()),
                _ => None,
            };
            self.error = why.or(self.error.take());
            return Some(Outcome::Stay);
        };
        if id == OLDER {
            return Some(Outcome::Stay);
        }
        let Some(Answer::Planned(plan)) = &self.clone.answer else {
            let at = self.selected;
            self.clone.held = [HERE, ELSEWHERE].into_iter().find(|row| *row == id);
            self.clone_rows();
            self.refresh();
            self.selected = at;
            return Some(Outcome::Stay);
        };
        let Planned {
            address, name, path, ..
        } = plan.clone();
        Some(match id.as_ref() {
            ADD => Outcome::Clone(Cloning::Add { path }),
            HERE => Outcome::Clone(Cloning::Clone { address, name, path }),
            _ => {
                let shown = plan.shown.clone();
                self.mode = Mode::Text(Step::CloneTo { address, name });
                self.query.clone_from(&shown);
                self.error = None;
                self.items.clear();
                self.retype_clone();
                self.refresh();
                Outcome::Fill(shown)
            }
        })
    }
}

#[cfg(test)]
#[path = "clone_tests.rs"]
mod tests;
