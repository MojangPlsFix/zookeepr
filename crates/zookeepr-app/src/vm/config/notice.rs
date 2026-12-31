//! The banner about problems in `config.toml` (AC-CONFIG-01): which one it names and what `Dismiss` hides.

use super::check::Problem;

/// The problems the user dismissed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notice {
    /// By what is wrong: the same mistake on another line is the same problem.
    dismissed: Vec<String>,
}

impl Notice {
    /// The banner's text for the file's `problems`: the first one not dismissed and how many more there are.
    pub fn text(&self, problems: &[Problem]) -> Option<String> {
        let mut open = problems.iter().filter(|p| !self.dismissed.contains(&p.what));
        let first = open.next()?;
        Some(match open.count() {
            0 => first.to_string(),
            more => format!("{first} And {more} more."),
        })
    }

    /// `Dismiss`: hides `problems` until a different one shows up.
    pub fn dismiss(&mut self, problems: &[Problem]) {
        self.dismissed = problems.iter().map(|p| p.what.clone()).collect();
    }

    /// The file was read again and has `problems` now: a dismissed one that was fixed shows again if it comes back.
    pub fn read_again(&mut self, problems: &[Problem]) {
        self.dismissed.retain(|what| problems.iter().any(|p| p.what == *what));
    }
}
