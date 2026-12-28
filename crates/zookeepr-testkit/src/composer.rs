//! What a real agent's composer shows for the user's keys, recorded from the real program
//! (`zookeepr/tests/fixtures/composers/`): `zk-fake-harness` plays it, the test side types it.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Recording {
    /// Of the program it was recorded from.
    pub version: String,
    pub cols: u16,
    pub rows: u16,
    /// The rows around the cursor as bytes that draw them, and its place.
    pub screens: Vec<String>,
    /// The screens with nothing of the user's in the composer.
    pub empty: Vec<usize>,
    pub cases: Vec<Case>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Case {
    pub name: String,
    /// It was at work.
    pub working: bool,
    /// The screen before the first key.
    pub first: usize,
    /// Keys, and the screen that came of them.
    pub steps: Vec<(String, usize)>,
    /// Text of the user's stood in the composer at the end.
    pub text: bool,
}

impl Recording {
    pub fn parse(text: &str) -> Result<Recording, String> {
        serde_json::from_str(text).map_err(|err| format!("recording: {err}"))
    }

    /// Whether nothing of the user's stands in the composer after `step` keys of case `case`.
    pub fn is_empty(&self, case: usize, step: usize) -> bool {
        self.empty.contains(&self.screen(case, step))
    }

    fn screen(&self, case: usize, step: usize) -> usize {
        let at = &self.cases[case];
        step.checked_sub(1).map_or(at.first, |step| at.steps[step].1)
    }

    /// The bytes that draw case `case` after `step` keys, with [`Recording::marker`] in the first row.
    pub fn paint(&self, case: usize, step: usize) -> Vec<u8> {
        let screen = self.screen(case, step);
        let marker = Recording::marker(case, step);
        format!("\x1b[2J{}\x1b7\x1b[1;1H{marker}\x1b8", self.screens[screen]).into_bytes()
    }

    /// The composer with nothing in it.
    pub fn empty(&self) -> Vec<u8> {
        format!("\x1b[2J{}", self.screens[self.cases[0].first]).into_bytes()
    }

    /// What the screen says once it shows `step` of `case`.
    pub fn marker(case: usize, step: usize) -> String {
        format!("[case {case}, step {step}]")
    }
}
