//! Changes to the `[[programs]]` of [`AppConfig`].

use gpui::App;

use super::AppConfig;
use crate::vm::config::{ChangeError, ProgramEdit};

impl AppConfig {
    /// [`AppConfig::change`] for the user's own programs ([`ProgramEdit`]).
    pub fn change_program(cx: &mut App, edit: &ProgramEdit) -> (bool, Result<(), ChangeError>) {
        Self::changed(cx, |loader| loader.change_program(edit))
    }
}
