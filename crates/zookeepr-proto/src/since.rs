//! What the app sends that a released core (alpha 6 and later) does not know. A core lists in `welcome.features` what it takes,
//! and the app sends each only where it is listed: after an update the app is new while the core runs on. A new method
//! or frame kind of the app's gets its line here; `zookeepr/tests/going_back.rs` holds the lines against the released
//! core.

use crate::agent::AGENT_RESTART;
use crate::clone::{PROJECT_CLONE, PROJECT_CLONE_CANCEL, PROJECT_CLONE_PLAN};
use crate::closed::{TERMINAL_CLOSED, TERMINAL_REOPEN};
use crate::files::{
    CHANGES_BASES, CHANGES_DIFF, CHANGES_FILE, CHANGES_LIST, CHANGES_STAGE, FILES_FIND, FILES_ICON, FILES_LIST,
    FILES_PART, FILES_READ,
};
use crate::notes::{
    CHANGES_EXPLAIN, CHANGES_NOTE_ADD, CHANGES_NOTE_EDIT, CHANGES_NOTE_MARK, CHANGES_NOTE_REMOVE, CHANGES_NOTES,
    CHANGES_SEND_NOTES,
};
use crate::terminal::{TERMINAL_CLEAR, TERMINAL_LINE_EMPTY, TERMINAL_LOCATE};
use crate::workspace::PROJECT_UNDO_REMOVE;

/// The feature of the frame kind `WHEEL`: an older core ends the connection at one.
pub const WHEEL: &str = "input.wheel";

/// Each method and the feature it needs.
pub const METHODS: &[(&str, &str)] = &[
    (FILES_LIST, FILES_LIST),
    (FILES_READ, FILES_LIST),
    (FILES_FIND, FILES_LIST),
    (FILES_PART, FILES_PART),
    (FILES_ICON, FILES_ICON),
    (CHANGES_LIST, FILES_LIST),
    (CHANGES_DIFF, FILES_LIST),
    (CHANGES_BASES, FILES_LIST),
    (CHANGES_STAGE, FILES_LIST),
    (CHANGES_FILE, CHANGES_FILE),
    (CHANGES_NOTES, CHANGES_NOTES),
    (CHANGES_NOTE_ADD, CHANGES_NOTES),
    (CHANGES_NOTE_EDIT, CHANGES_NOTES),
    (CHANGES_NOTE_REMOVE, CHANGES_NOTES),
    (CHANGES_NOTE_MARK, CHANGES_NOTES),
    (CHANGES_SEND_NOTES, CHANGES_NOTES),
    (CHANGES_EXPLAIN, CHANGES_NOTES),
    (TERMINAL_CLOSED, TERMINAL_CLOSED),
    (TERMINAL_REOPEN, TERMINAL_CLOSED),
    (TERMINAL_LINE_EMPTY, TERMINAL_LINE_EMPTY),
    (AGENT_RESTART, AGENT_RESTART),
    (TERMINAL_CLEAR, TERMINAL_CLEAR),
    (TERMINAL_LOCATE, TERMINAL_LOCATE),
    (PROJECT_CLONE, PROJECT_CLONE),
    (PROJECT_CLONE_PLAN, PROJECT_CLONE),
    (PROJECT_CLONE_CANCEL, PROJECT_CLONE),
    (PROJECT_UNDO_REMOVE, PROJECT_UNDO_REMOVE),
];

/// The feature a core must list before `method` is sent to it.
pub fn feature(method: &str) -> Option<&'static str> {
    METHODS
        .iter()
        .find(|(name, _)| *name == method)
        .map(|(_, feature)| *feature)
}
