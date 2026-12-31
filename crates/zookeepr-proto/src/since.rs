//! What the app and the command send that a released core (alpha 6 and later) does not know. A core lists in `welcome.features` what it takes,
//! and they send each only where it is listed: after an update they are new while the core runs on. A new method
//! or frame kind of the app's gets its line here; `zookeepr/tests/going_back.rs` holds the lines against the released
//! core.

use serde_json::Value;

use crate::agent::AGENT_RESTART;
use crate::app_ask::{APP_ASK, APP_PROGRAMS};
use crate::clone::{PROJECT_CLONE, PROJECT_CLONE_CANCEL, PROJECT_CLONE_PLAN};
use crate::closed::{TERMINAL_CLOSED, TERMINAL_REOPEN};
use crate::files::{
    CHANGES_BASES, CHANGES_COMPARED, CHANGES_DIFF, CHANGES_FILE, CHANGES_LIST, CHANGES_STAGE, FILES_FIND, FILES_ICON,
    FILES_LIST, FILES_PART, FILES_READ,
};
use crate::notes::{
    CHANGES_EXPLAIN, CHANGES_NOTE_ADD, CHANGES_NOTE_EDIT, CHANGES_NOTE_MARK, CHANGES_NOTE_REMOVE, CHANGES_NOTES,
    CHANGES_SEND_NOTES,
};
use crate::terminal::{
    TERMINAL_CLEAR, TERMINAL_LINE_EMPTY, TERMINAL_LOCATE, TERMINAL_PIN, TERMINAL_TO_WORKTREE, TERMINAL_UPDATE,
};
use crate::workspace::{OWN_STYLES, PROJECT_UNDO_REMOVE, WORKTREE_RENAME};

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

/// The parameters a method took later than itself, and the feature each needs: an older core drops them and answers as if it
/// had done what they ask. The app offers what needs one only where it is listed.
pub const PARAMS: &[(&str, &str, &str)] = &[
    (TERMINAL_UPDATE, "pinned", TERMINAL_PIN),
    (TERMINAL_UPDATE, "worktree", TERMINAL_TO_WORKTREE),
    (TERMINAL_UPDATE, "icon", OWN_STYLES),
    (TERMINAL_UPDATE, "color", OWN_STYLES),
    (WORKTREE_RENAME, "icon", OWN_STYLES),
    (WORKTREE_RENAME, "color", OWN_STYLES),
    (CHANGES_BASES, "against", CHANGES_COMPARED),
];

/// The questions for the app (`do` of `app.ask`) that came later than `app.ask` itself, and the feature each needs: an older
/// core does not know them and does not pass them on.
pub const ASKS: &[(&str, &str)] = &[
    ("program_list", APP_PROGRAMS),
    ("program_add", APP_PROGRAMS),
    ("program_edit", APP_PROGRAMS),
    ("program_remove", APP_PROGRAMS),
];

/// The first feature a core with `features` lacks for `method` with `params`.
pub fn lacks(features: &[String], method: &str, params: &Value) -> Option<&'static str> {
    let given = |name: &str| params.get(name).is_some_and(|value| !value.is_null());
    let later = PARAMS.iter().filter(|(of, name, _)| *of == method && given(name));
    let asked = params["op"]["do"].as_str().filter(|_| method == APP_ASK);
    let asked = ASKS.iter().filter(|(op, _)| asked == Some(*op));
    let mut needs = feature(method)
        .into_iter()
        .chain(later.map(|(_, _, feature)| *feature))
        .chain(asked.map(|(_, feature)| *feature));
    needs.find(|feature| !features.iter().any(|listed| listed == feature))
}

/// The feature a core must list before `method` is sent to it.
pub fn feature(method: &str) -> Option<&'static str> {
    METHODS
        .iter()
        .find(|(name, _)| *name == method)
        .map(|(_, feature)| *feature)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_a_core_lacks_goes_by_the_method_and_what_is_given() {
        let has = |features: &[&str]| features.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
        let update = json!({"id": "t", "title": "x", "pinned": null, "icon": "md-owl", "color": "teal"});
        assert_eq!(
            lacks(&[], TERMINAL_UPDATE, &json!({"title": "x", "pinned": null})),
            None
        );
        assert_eq!(lacks(&has(&[TERMINAL_PIN]), TERMINAL_UPDATE, &update), Some(OWN_STYLES));
        assert_eq!(lacks(&has(&[OWN_STYLES]), TERMINAL_UPDATE, &update), None);
        assert_eq!(lacks(&[], AGENT_RESTART, &json!({})), Some(AGENT_RESTART));
        let asks = |op: &str| lacks(&[], APP_ASK, &json!({"op": {"do": op}}));
        assert_eq!((asks("program_add"), asks("program")), (Some(APP_PROGRAMS), None));
        // One the method itself needs comes first.
        let bases = json!({"against": "main"});
        assert_eq!(lacks(&[], CHANGES_BASES, &bases), Some(FILES_LIST));
        assert_eq!(
            lacks(&has(&[FILES_LIST]), CHANGES_BASES, &bases),
            Some(CHANGES_COMPARED)
        );
        assert_eq!(lacks(&[], "terminal.read", &json!({"id": "t"})), None);
    }
}
