//! The one-line notice above the terminal (`term.notice`): how it reads, what can be done in it, and when it goes.

use crate::vm::remove::{DISMISS, HostOs};
use crate::vm::setup::SUMMARY_MS;
use crate::vm::sign::Sign;

/// How the notice reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    /// A create or remove runs.
    Progress,
    /// A success that asks nothing of the user: it goes by itself ([`Notice::stays_ms`]).
    Done,
    /// A result to read.
    Info,
    /// A refusal or failure.
    Error,
    /// Not done because an agent waits for the user first.
    Waits,
}

/// The one-line notice above the terminal (`term.notice`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub text: String,
    /// A directory to open in the file manager.
    pub reveal: Option<String>,
    /// A removal from the list that can be undone.
    pub undo: Option<OffList>,
}

/// What was taken off the list of environment `env`: a project or a worktree by its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OffList {
    pub env: String,
    pub id: String,
    pub name: String,
}

/// `copy.notice_undo`.
pub const UNDO: &str = "Undo";

/// How long a notice with [`UNDO`] stays: longer than one that asks nothing.
const UNDO_MS: u64 = 10_000;

/// `copy.notice_off_list`.
pub fn off_list(removed: OffList) -> Notice {
    Notice {
        undo: Some(removed.clone()),
        ..Notice::new(NoticeKind::Done, format!("{} removed", removed.name))
    }
}

/// `copy.notice_undo_failed`.
pub fn undo_failed(name: &str, message: &str) -> Notice {
    Notice::new(NoticeKind::Error, format!("Could not bring {name} back: {message}"))
}

/// What the user asked for did not happen, and why.
pub fn could_not(what: &str, why: &str) -> Notice {
    Notice::new(NoticeKind::Error, format!("Could not {what}: {why}"))
}

/// Whether `text` ends as a sentence does, a quoted one too. A name in quotes is none.
pub fn is_ended(text: &str) -> bool {
    text.trim_end_matches(['"', '”']).ends_with(['.', '…', '?', '!'])
}

/// What the user is told is a sentence, also where a core or a program wrote its end.
pub fn ended(mut text: String) -> String {
    if !is_ended(&text) {
        text.push('.');
    }
    text
}

impl Notice {
    /// As it reads while another environment than `env`, which it is about, is shown. Its folder is opened from there alone.
    pub fn from_elsewhere(self, env: &str) -> Notice {
        Notice {
            text: format!("{env}: {}", self.text),
            reveal: None,
            ..self
        }
    }

    /// When it goes by itself; `None`: it stays until it is dismissed.
    pub fn stays_ms(&self) -> Option<u64> {
        let done = self.kind == NoticeKind::Done;
        done.then_some(if self.undo.is_some() { UNDO_MS } else { SUMMARY_MS })
    }

    pub(crate) fn new(kind: NoticeKind, text: String) -> Self {
        Notice {
            kind,
            text: ended(text),
            reveal: None,
            undo: None,
        }
    }

    pub fn sign(&self) -> Option<Sign> {
        match self.kind {
            NoticeKind::Progress => Some(Sign::Works),
            NoticeKind::Error => Some(Sign::Failed),
            NoticeKind::Waits => Some(Sign::Waits),
            NoticeKind::Done | NoticeKind::Info => None,
        }
    }

    /// The bar's actions: the file manager when there is a folder, the undo of a removal, then dismiss (none while in progress).
    pub fn actions(&self, host: HostOs) -> Vec<&'static str> {
        let mut actions = Vec::new();
        if self.reveal.is_some() {
            actions.push(host.reveal_label());
        }
        if self.undo.is_some() {
            actions.push(UNDO);
        }
        if self.kind != NoticeKind::Progress {
            actions.push(DISMISS);
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_is_a_sentence() {
        for (why, text) in [
            (
                "nothing changed at \"a.rs\"",
                "Could not stage a.rs: nothing changed at \"a.rs\".",
            ),
            ("it asks \"Go on?\"", "Could not stage a.rs: it asks \"Go on?\""),
            ("read it again.", "Could not stage a.rs: read it again."),
        ] {
            assert_eq!(could_not("stage a.rs", why).text, text);
        }
    }

    #[test]
    fn a_notice_from_elsewhere_names_its_environment_and_opens_no_folder_there() {
        // AC-ERR-05
        let left = Notice {
            reveal: Some("/src/fix".into()),
            ..could_not("delete fix", "a file is open")
        };
        assert_eq!(left.text, "Could not delete fix: a file is open.");
        let told = left.from_elsewhere("Ubuntu");
        assert_eq!(told.text, "Ubuntu: Could not delete fix: a file is open.");
        assert_eq!((told.kind, told.reveal), (NoticeKind::Error, None));
    }

    #[test]
    fn a_removal_can_be_undone_for_a_while() {
        let of = |name: &str| OffList {
            env: "native".into(),
            id: "p_1".into(),
            name: name.into(),
        };
        let notice = off_list(of("shop"));
        assert_eq!(notice.text, "shop removed.");
        assert_eq!(notice.actions(HostOs::Linux), [UNDO, DISMISS]);
        assert_eq!(notice.stays_ms(), Some(10_000));
        assert_ne!(notice, off_list(of("game")), "the next one has its own time");
        assert_eq!(
            Notice::new(NoticeKind::Done, "Done".into()).stays_ms(),
            Some(SUMMARY_MS)
        );
        for kind in [NoticeKind::Info, NoticeKind::Error, NoticeKind::Progress] {
            assert_eq!(Notice::new(kind, "x".into()).stays_ms(), None);
        }
        let failed = undo_failed("shop", "it is in the list again");
        assert_eq!(failed.text, "Could not bring shop back: it is in the list again.");
    }
}
