//! What the lists say, but for the lines about a change (`steps.rs`).

/// `copy.variables_hidden`: in the place of a value that is not for everyone's eyes.
pub const HIDDEN: &str = "hidden";
/// `copy.variables_paste`, `variables_add`, `variables_own`, `variables_kept`, `variables_find`.
pub const PASTE: &str = "Paste .env";
pub const ADD: &str = "Add";
pub const OWN: &str = "Change it here";
pub const KEPT: &str = "Kept as plain text in config.toml.";
pub const FIND: &str = "Find a variable";
/// `copy.variables_fields` and `copy.programs_command`: over the fields of the Edit window.
pub const NAME: &str = "Name";
pub const VALUE: &str = "Value";
pub const COMMAND: &str = "Command";
/// `copy.variables_none`.
pub const NONE: &str = "No variables yet.";
/// `copy.variables_set_for`: whose the chosen one of a wider place is.
pub const SET_FOR: &str = "Set for {whose}.";
/// `copy.variables_undo`.
pub const UNDO: &str = "Undo";
/// `copy.variables_no_text`.
pub const NO_TEXT: &str = "There is no text to paste.";
/// `copy.variables_gone`: what the window is about was taken out of the file, or its place is no more.
pub const GONE: [&str; 2] = ["{name} is no longer in config.toml.", "{place} is no longer there."];
/// `copy.variables_odd`: instead of [`KEPT`], for one that a field would change.
pub const ODD: &str = "It has {what}, which cannot be typed here. Change it in config.toml.";

/// `copy.variables_twins`: of one for all terminals that Windows takes for another one there: that one counts there, or this.
pub const TWINS: [&str; 2] = [
    "On Windows {name} is used in its place.",
    "On Windows it is used in place of {name}.",
];
