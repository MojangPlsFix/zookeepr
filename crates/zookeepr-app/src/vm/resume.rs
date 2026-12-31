//! Resume UI (M3.U5; D41, PLAN §States, §Persistence): what a tab shows for a terminal that is not running, decided
//! from the daemon's record (`TerminalInfo::state`); `ui/*` paints it. No `gpui` import.
//!
//! - A `pending` or `backoff` terminal is resuming: the `↻` glyph and ` (resuming)` after its title (AC-STAT-08).
//! - A resume that ended `stopped{resume_failed}` keeps its tab under the line `Could not resume` with `Start fresh`
//!   (also Enter) and `Close tab` (AC-STATE-15).
//! - An agent that exited (not 0: that closes the tab) or was left `lost` / `stopped` offers `Resume` (`terminal.resume`),
//!   `Shell` (a shell in its worktree) and `Close tab`; any other terminal keeps `Restart` after an exit. One whose
//!   harness its core does not support, or that would come back with more access than it had, says so and offers no `Resume`
//!   (AC-STATE-37, AC-RESUME-49).
//! - The core in safe mode shows its banner with `Resume all` (`vm::conn_state`, AC-STATE-14).

use zookeepr_proto::model::{HARNESS_UNSUPPORTED, RESTRICTION_LOST, TermState};
use zookeepr_proto::msg::{TerminalInfo, TerminalKind};

use crate::vm::close::{ACTION_CLOSE_TAB, ACTION_RESTART, ExitOutcome, on_exit};
use crate::vm::tabs::Harness;

/// `stopped{reason}` of a terminal whose resume retries ran out (`zookeepr::core::startup::RESUME_FAILED`).
pub const RESUME_FAILED: &str = "resume_failed";
/// `copy`: the resume-failed line.
pub const FAILED_TEXT: &str = "Could not resume.";
/// Its action, and the one Enter runs.
pub const ACTION_START_FRESH: &str = "Start fresh";
/// The exited agent's action: `terminal.resume`.
pub const ACTION_RESUME: &str = "Resume";
/// The exited agent's other action: a shell in its worktree, replacing the tab.
pub const ACTION_SHELL: &str = "Shell";
/// The line of a `lost` or `stopped` terminal.
pub const STOPPED_TEXT: &str = "Not running.";
/// `copy.harness_unsupported`: the line of an agent whose harness its core does not support.
pub const UNSUPPORTED_TEXT: &str = "zookeepr no longer supports {name}.";
/// `copy.restriction_lost`: the line of an agent that would come back with more access than it had.
pub const RESTRICTION_TEXT: &str = "Not started again: a restriction {name} was started with cannot be set again.";
/// Appended to a resuming terminal's title (`claude (resuming)`).
const RESUMING_SUFFIX: &str = " (resuming)";

/// Whether the record is queued to come back: `pending` or in `backoff`.
pub fn resuming(state: Option<&TermState>) -> bool {
    matches!(state, Some(TermState::Pending | TermState::Backoff))
}

/// Whether the resume gave up (`stopped{resume_failed}`).
pub fn failed(state: Option<&TermState>) -> bool {
    matches!(state, Some(TermState::Stopped { reason }) if reason == RESUME_FAILED)
}

/// The tab title: `title`, then ` (resuming)` while the terminal is resuming.
pub fn tab_title(title: &str, resuming: bool) -> String {
    if resuming {
        format!("{title}{RESUMING_SUFFIX}")
    } else {
        title.to_owned()
    }
}

/// Where a bar sits in the tree: the exited tab's bar (`term.exited`) or a banner (`term.banner:<key>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarKind {
    Exited,
    Banner(&'static str),
}

/// The bar above a tab's terminal: its text and actions in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bar {
    pub kind: BarKind,
    pub text: String,
    pub actions: Vec<&'static str>,
}

/// An agent: a terminal started with a harness.
pub fn is_agent(t: &TerminalInfo) -> bool {
    t.harness.is_some() && t.kind != TerminalKind::Shell
}

/// Whether the agent that runs in `t`, typed by hand too, has a conversation it would come back to.
pub fn can_restart(t: &TerminalInfo) -> bool {
    t.running && t.harness.is_some() && (t.sessions > 0 || t.resumable)
}

/// The bar of the visible tab `t`; `None` while it runs, while it resumes, and after exit 0 (which closes the tab).
pub fn bar(t: &TerminalInfo) -> Option<Bar> {
    if t.running || resuming(t.state.as_ref()) {
        return None;
    }
    if failed(t.state.as_ref()) {
        return Some(Bar {
            kind: BarKind::Banner("resume_failed"),
            text: FAILED_TEXT.to_owned(),
            actions: vec![ACTION_START_FRESH, ACTION_CLOSE_TAB],
        });
    }
    if let (Some(TermState::Stopped { reason }), Some(harness)) = (&t.state, &t.harness)
        && let Some(text) = [
            (HARNESS_UNSUPPORTED, UNSUPPORTED_TEXT),
            (RESTRICTION_LOST, RESTRICTION_TEXT),
        ]
        .into_iter()
        .find_map(|(stop, text)| (stop == reason).then_some(text))
    {
        return Some(Bar {
            kind: BarKind::Exited,
            text: text.replace("{name}", Harness::of_key(harness).name()),
            actions: vec![ACTION_SHELL, ACTION_CLOSE_TAB],
        });
    }
    let agent = is_agent(t);
    let (text, restart) = match (&t.state, on_exit(t.exit_code)) {
        (Some(TermState::Lost | TermState::Stopped { .. }), _) => (STOPPED_TEXT.to_owned(), None),
        (_, ExitOutcome::CloseTab) => return None,
        (_, ExitOutcome::Keep(exited)) => (exited.text, Some(ACTION_RESTART)),
    };
    let actions = match (agent, restart) {
        (true, _) => vec![ACTION_RESUME, ACTION_SHELL, ACTION_CLOSE_TAB],
        (false, Some(restart)) => vec![restart, ACTION_CLOSE_TAB],
        (false, None) => vec![ACTION_RESUME, ACTION_CLOSE_TAB],
    };
    Some(Bar {
        kind: BarKind::Exited,
        text,
        actions,
    })
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::handshake::Persistence;
    use zookeepr_proto::ids::TerminalId;

    use super::*;

    fn info(kind: TerminalKind, harness: Option<&str>) -> TerminalInfo {
        TerminalInfo {
            held: Vec::new(),
            id: TerminalId::from_u32(1),
            title: "t".into(),
            env: "native".into(),
            cwd: "/w".into(),
            worktree: "/w".into(),
            kind,
            harness: harness.map(str::to_owned),
            running: false,
            exit_code: None,
            persistence: Persistence::Durable,
            foreground: None,
            program: None,
            file: None,
            jobs: Vec::new(),
            resumable: false,
            status: None,
            state: None,
            last_active_ms: None,
            sessions: 0,
            command: None,
            pinned: false,
            quiet: false,
            style: Default::default(),
        }
    }

    fn agent(state: Option<TermState>, exit_code: Option<i32>) -> TerminalInfo {
        TerminalInfo {
            state,
            exit_code,
            ..info(TerminalKind::Command, Some("codex"))
        }
    }

    fn stopped(reason: &str) -> Option<TermState> {
        Some(TermState::Stopped { reason: reason.into() })
    }

    /// AC-STAT-08: pending and backoff are resuming; nothing else is.
    #[test]
    fn ac_stat_08_only_pending_and_backoff_resume() {
        assert!(resuming(Some(&TermState::Pending)) && resuming(Some(&TermState::Backoff)));
        for state in [
            None,
            Some(TermState::Running),
            Some(TermState::Lost),
            Some(TermState::Exited { code: Some(1) }),
            stopped(RESUME_FAILED),
        ] {
            assert!(!resuming(state.as_ref()), "{state:?}");
        }
    }

    #[test]
    fn only_the_resume_failed_stop_is_a_failure() {
        assert!(failed(stopped(RESUME_FAILED).as_ref()));
        assert!(!failed(stopped("safe_mode").as_ref()));
        assert!(!failed(Some(&TermState::Backoff)) && !failed(None));
    }

    /// AC-STAT-08: the title gains ` (resuming)`.
    #[test]
    fn ac_stat_08_a_resuming_title_says_so() {
        assert_eq!(tab_title("codex", true), "codex (resuming)");
        assert_eq!(tab_title("codex", false), "codex");
    }

    /// AC-STATE-15: `Could not resume`, then `Start fresh` and `Close tab`.
    #[test]
    fn ac_state_15_a_failed_resume_offers_start_fresh() {
        let bar = bar(&agent(stopped(RESUME_FAILED), None)).expect("a bar");
        assert_eq!(bar.kind, BarKind::Banner("resume_failed"));
        assert_eq!(bar.text, "Could not resume.");
        assert_eq!(bar.actions, ["Start fresh", "Close tab"]);
        let shell = TerminalInfo {
            state: stopped(RESUME_FAILED),
            ..info(TerminalKind::Shell, None)
        };
        assert_eq!(
            super::bar(&shell).map(|b| b.actions),
            Some(vec!["Start fresh", "Close tab"])
        );
    }

    #[test]
    fn a_running_or_resuming_tab_has_no_bar() {
        let running = TerminalInfo {
            running: true,
            ..agent(None, None)
        };
        assert_eq!(bar(&running), None);
        for state in [TermState::Pending, TermState::Backoff] {
            assert_eq!(bar(&agent(Some(state), None)), None);
        }
    }

    /// An agent that exited keeps its tab with Resume, Shell and Close tab; exit 0 closes it.
    #[test]
    fn an_exited_agent_offers_resume_and_shell() {
        let bar = bar(&agent(Some(TermState::Exited { code: Some(2) }), Some(2))).expect("a bar");
        assert_eq!(bar.kind, BarKind::Exited);
        assert_eq!(bar.text, "Exited with code 2.");
        assert_eq!(bar.actions, ["Resume", "Shell", "Close tab"]);
        let live = agent(None, Some(1));
        assert_eq!(
            super::bar(&live).map(|b| b.actions),
            Some(vec!["Resume", "Shell", "Close tab"])
        );
        assert_eq!(super::bar(&agent(None, Some(0))), None);
        assert_eq!(
            super::bar(&agent(None, None)).map(|b| b.text),
            Some("Exited.".to_owned())
        );
    }

    /// A lost or safe-mode-stopped terminal is not running: agents resume or open a shell, others resume.
    #[test]
    fn a_lost_terminal_can_be_resumed() {
        for state in [Some(TermState::Lost), stopped("safe_mode")] {
            let bar = bar(&agent(state.clone(), None)).expect("a bar");
            assert_eq!((bar.kind, bar.text.as_str()), (BarKind::Exited, "Not running."));
            assert_eq!(bar.actions, ["Resume", "Shell", "Close tab"]);
            let shell = TerminalInfo {
                state,
                ..info(TerminalKind::Shell, None)
            };
            assert_eq!(super::bar(&shell).map(|b| b.actions), Some(vec!["Resume", "Close tab"]));
        }
    }

    /// AC-STATE-37: an agent its core does not support says so and offers no resume, under the name the core gave it or its
    /// key.
    #[test]
    fn ac_state_37_an_unsupported_agent_says_so() {
        use zookeepr_proto::handshake::HarnessDescriptor;
        let (key, name) = ("zk-gone".to_owned(), "Gone".to_owned());
        Harness::describe(&[HarnessDescriptor { key, name }]);
        for (key, name) in [("zk-gone", "Gone"), ("zk-later", "zk-later")] {
            let tab = TerminalInfo {
                state: stopped("harness_unsupported"),
                ..info(TerminalKind::Command, Some(key))
            };
            let bar = bar(&tab).expect("a bar");
            assert_eq!(bar.kind, BarKind::Exited);
            assert_eq!(bar.text, format!("zookeepr no longer supports {name}."));
            assert_eq!(bar.actions, ["Shell", "Close tab"]);
        }
    }

    /// AC-RESUME-49: one that would have more access than before is not offered to resume.
    #[test]
    fn an_agent_that_would_lose_a_restriction_says_so() {
        let bar = bar(&agent(stopped("restriction_lost"), None)).expect("a bar");
        assert_eq!(
            bar.text,
            "Not started again: a restriction Codex was started with cannot be set again."
        );
        assert_eq!(bar.actions, ["Shell", "Close tab"]);
    }

    /// A shell or command that exited keeps AC-STATE-16's Restart and Close tab.
    #[test]
    fn a_plain_exit_keeps_restart() {
        let shell = TerminalInfo {
            exit_code: Some(3),
            ..info(TerminalKind::Shell, None)
        };
        let bar = bar(&shell).expect("a bar");
        assert_eq!((bar.kind, bar.text.as_str()), (BarKind::Exited, "Exited with code 3."));
        assert_eq!(bar.actions, ["Restart", "Close tab"]);
        let command = TerminalInfo {
            exit_code: Some(1),
            ..info(TerminalKind::Command, None)
        };
        assert_eq!(
            super::bar(&command).map(|b| b.actions),
            Some(vec!["Restart", "Close tab"])
        );
    }

    #[test]
    fn only_a_running_agent_with_a_conversation_can_be_restarted() {
        let runs = |kind, harness, sessions, resumable| TerminalInfo {
            running: true,
            sessions,
            resumable,
            ..info(kind, harness)
        };
        assert!(can_restart(&runs(TerminalKind::Command, Some("claude"), 1, false)));
        assert!(can_restart(&runs(TerminalKind::Shell, Some("claude"), 2, false)));
        assert!(can_restart(&runs(TerminalKind::Command, Some("codex"), 0, true)));
        assert!(!can_restart(&runs(TerminalKind::Command, Some("codex"), 0, false)));
        assert!(!can_restart(&runs(TerminalKind::Shell, None, 0, true)), "a program");
        let ended = TerminalInfo {
            running: false,
            ..runs(TerminalKind::Command, Some("claude"), 1, false)
        };
        assert!(!can_restart(&ended));
    }

    /// An agent is a terminal with a harness that is not a shell.
    #[test]
    fn agents_have_a_harness() {
        assert!(is_agent(&info(TerminalKind::Command, Some("claude"))));
        assert!(!is_agent(&info(TerminalKind::Command, None)));
        assert!(!is_agent(&info(TerminalKind::Shell, Some("claude"))));
    }
}
