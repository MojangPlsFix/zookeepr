//! `Close other tabs` (AC-TABS-39): the tabs beside one close together, with one question when closing any of them alone would
//! ask one ([`tab_close`]).

use crate::vm::close::{Action, Dialog, TabClose, TabFacts, tab_close};
use crate::vm::tabs::Harness;

/// `copy.confirm_title_others`.
pub const TITLE: &str = "Close the other tabs?";
/// How many of what ends the question names.
const NAMED: usize = 3;

/// The tab that stays, the id of the worktree it is in, and the terminals beside it that were to close when the user chose it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Beside {
    pub kept: String,
    pub worktree: Option<String>,
    pub tabs: Vec<String>,
}

/// The tabs that close, each with whether past the core's guard of busy agents, and the one that stays in `worktree`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Others {
    pub kept: String,
    pub worktree: Option<String>,
    pub close: Vec<(String, bool)>,
}

/// The decision for closing `tabs`, those of `beside` that are still there.
pub fn close_others(beside: &Beside, tabs: &[TabFacts<'_>]) -> TabClose {
    let asks = |tab: &&TabFacts<'_>| matches!(tab_close(tab), TabClose::Confirm(_));
    let ends: Vec<&str> = tabs
        .iter()
        .filter(asks)
        .map(|tab| match tab.foreground_child {
            Some(program) if tab.harness == Harness::Shell => program,
            _ => tab.harness.name(),
        })
        .collect();
    let close = tabs
        .iter()
        .map(|tab| (tab.id.to_owned(), !ends.is_empty() || !tab.running));
    let action = Action::CloseOthers(Others {
        kept: beside.kept.clone(),
        worktree: beside.worktree.clone(),
        close: close.collect(),
    });
    let Some(worktree) = tabs.first().map(|tab| tab.worktree).filter(|_| !ends.is_empty()) else {
        return TabClose::Now(action);
    };
    let (verb, them) = if ends.len() == 1 { ("is", "it") } else { ("are", "them") };
    TabClose::Confirm(Dialog {
        title: TITLE.to_owned(),
        body: format!(
            "{} {verb} still running in {worktree}. Closing the tabs stops {them}.",
            named(&ends)
        ),
        confirm: match tabs.len() {
            1 => "Close 1 tab".to_owned(),
            n => format!("Close {n} tabs"),
        },
        action,
        alternate: None,
        decline: None,
        option: None,
    })
}

/// `npm`, `npm and Codex`, `npm, Codex, vim and 2 more`.
fn named(names: &[&str]) -> String {
    let more = names.len().saturating_sub(NAMED);
    let (last, first) = match (more, names) {
        (0, [first @ .., last]) => ((*last).to_owned(), first),
        _ => (format!("{more} more"), &names[..names.len() - more]),
    };
    match first {
        [] => last,
        _ => format!("{} and {last}", first.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::tabs::TabStatus;

    fn beside() -> Beside {
        Beside {
            kept: "k".to_owned(),
            worktree: Some("w".to_owned()),
            tabs: Vec::new(),
        }
    }

    fn tab<'a>(id: &'a str, child: Option<&'a str>) -> TabFacts<'a> {
        TabFacts {
            id,
            harness: Harness::Shell,
            status: None,
            running: true,
            foreground_child: child,
            worktree: "main",
        }
    }

    #[test]
    fn idle_tabs_close_at_once_and_unforced() {
        // AC-TABS-39
        let ended = TabFacts {
            running: false,
            ..tab("b", None)
        };
        let TabClose::Now(Action::CloseOthers(all)) = close_others(&beside(), &[tab("a", None), ended]) else {
            panic!("no question");
        };
        assert_eq!((all.kept.as_str(), all.worktree.as_deref()), ("k", Some("w")));
        assert_eq!(all.close, [("a".to_owned(), false), ("b".to_owned(), true)]);
    }

    #[test]
    fn one_question_names_what_ends() {
        let agent = TabFacts {
            harness: Harness::Claude,
            status: Some(TabStatus::Working),
            ..tab("c", None)
        };
        let ask = |tabs: &[TabFacts<'_>]| match close_others(&beside(), tabs) {
            TabClose::Confirm(dialog) => dialog,
            TabClose::Now(_) => panic!("a question"),
        };
        let dialog = ask(&[tab("a", None), tab("b", Some("npm")), agent]);
        assert_eq!(
            dialog.body,
            "npm and Claude Code are still running in main. Closing the tabs stops them."
        );
        assert_eq!(dialog.why(), "npm and Claude Code are still running in main");
        assert_eq!(dialog.confirm, "Close 3 tabs");
        let Action::CloseOthers(all) = dialog.action else {
            panic!("closes")
        };
        assert!(all.close.iter().all(|(_, force)| *force) && all.close.len() == 3);
        let one = ask(&[tab("b", Some("vim"))]);
        assert_eq!(one.body, "vim is still running in main. Closing the tabs stops it.");
        assert_eq!(one.confirm, "Close 1 tab");
        assert_eq!(named(&["a", "b", "c"]), "a, b and c");
        assert_eq!(named(&["a", "b", "c", "d", "e"]), "a, b, c and 2 more");
    }
}
