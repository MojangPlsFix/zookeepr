//! `terminal.send`, `terminal.close` and `terminal.kill` decisions (M3.C2, D44, D46): whether the program's
//! displayed agent state (D39) refuses them, the bytes one send writes, the delay before its Enter, and what a
//! kill does to the record it finds. Pure; the registry and the connection perform them.

use std::time::Duration;

use crate::model::closed::{last_part, title_of};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{EnvPath, Shown, TermId, TermState, TerminalRec};

/// How long after the text reached the PTY `terminal.send` presses Enter, so a TUI sees the paste end before the
/// key: the 50 ms minimum the program must see (D44, AC-CLI-22) plus 50 ms for the delivery jitter on the way to
/// the program. The jitter is the PTY's hand-over plus the program's own wake-up for the text: ~6 ms idle, but up
/// to a scheduler quantum or two (15.6 ms each on Windows) when the machine is loaded; the measured worst case on
/// a saturated Windows 11 host was 17 ms, so 60 ms left Enter 43 ms behind the text on about one send in six.
pub const ENTER_DELAY: Duration = Duration::from_millis(100);

/// So long after an Esc a shell takes it for a key of its own at the latest: bash and zsh wait 500 ms and 400 ms in their vi
/// modes, fish 30 ms.
pub const KEY_WAIT: Duration = Duration::from_millis(600);

/// The Enter key.
pub const ENTER: &[u8] = b"\r";

/// `terminal.send` to an agent displaying `blocked` is refused unless `force`: its prompt is the user's to answer.
pub fn send_refusal(shown: Option<Shown>, force: bool) -> Option<ErrorBody> {
    (shown == Some(Shown::Blocked) && !force).then(|| {
        ErrorBody::new(ErrorCode::TargetBlocked, "the agent is waiting for the user's answer").with_hint(
            "nothing was sent: only the user answers this; tell him, then wait for the agent with `agent wait`",
        )
    })
}

/// A message that would be glued to the line the user is typing is not sent; `force` sends it anyway.
pub fn held_refusal() -> ErrorBody {
    ErrorBody::new(ErrorCode::Busy, "the user may have an unfinished line in this terminal").with_hint(
        "nothing was sent: it waited a while for him to send or clear it, or to click that it is empty (the window \
         says so there); tell him, or try again later",
    )
}

/// The agent asks the user something before it takes any message, and says so only on its screen.
pub fn question_refusal() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Busy,
        "the agent asks the user something first, for example whether it may trust this folder",
    )
    .with_hint("nothing was sent: tell him to answer it in the agent's tab (`agent output` shows it), then send again")
}

/// The agent has not drawn its first screen: what is typed now could answer a question it is about to ask.
pub fn starting_refusal() -> ErrorBody {
    ErrorBody::new(ErrorCode::Busy, "the agent is still starting")
        .with_hint("nothing was sent: try again when it shows its input")
}

/// How many characters of a text that stands in an input are told.
const TOLD: usize = 60;
const STOPPED_HINT: &str = "do not send it again before you looked at the agent's screen (`agent output`): its text may \
                            stand in the agent's input; or tell the user";

/// The text was typed, and then something else took the place of its input: the Enter would have answered that.
pub fn stopped() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::NotTaken,
        "the message was typed but not sent off: before the Enter the agent put something else in front of its input, for \
         example a question to the user",
    )
    .with_hint(STOPPED_HINT)
}

/// The agent asks its first question behind a message that went in before.
pub fn asked_since() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::NotTaken,
        "the message was typed, but then the agent put something else in front of its input, for example a question whether \
         it may trust this folder: it may not have taken the message",
    )
    .with_hint(STOPPED_HINT)
}

/// The agent shows nothing of a message that was typed.
pub fn unseen() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::NotTaken,
        "the message was typed, but the agent shows nothing of it: it may still take it, or it is lost",
    )
    .with_hint(STOPPED_HINT)
}

/// A message before this one is not in the agent yet: it would take both for one.
pub fn pending_refusal() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Busy,
        "the agent has not taken the message before this one yet, and would read both as one",
    )
    .with_hint("nothing was sent: try again later")
}

/// The message before this one, `text` where that is known, stays in the agent's input: nobody but its sender or the user can
/// say whether it is to go.
pub fn standing_refusal(text: &str) -> ErrorBody {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut start: String = words.chars().take(TOLD).collect();
    if start.len() < words.len() {
        start.push('…');
    }
    let what = if start.is_empty() {
        start
    } else {
        format!(": {start:?}")
    };
    ErrorBody::new(
        ErrorCode::Busy,
        format!("a message before this one still stands in the agent's input, which would read both as one{what}"),
    )
    .with_hint("nothing was sent: `terminal send-key <terminal> enter` sends off what stands there, or `ctrl+c` takes it away where Enter does not; then send yours")
}

/// The program takes no pastes now, as an agent whose screen this core did not see drawn: every line would be sent off by itself.
pub fn split_refusal() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::PromptUnencodable,
        "this terminal does not take several lines as one message now: each would be submitted by itself",
    )
    .with_hint("nothing was sent: send it as one line, or when the agent is at its prompt")
}

/// The first character of a message runs it in a shell.
pub fn runs_refusal() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::PromptUnencodable,
        "the agent would run this in a shell without asking anyone, not read it as a message",
    )
    .with_hint("nothing was sent: put a word in front of it")
}

/// A message that was typed into an agent's input and still stands there.
pub fn not_taken() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::NotTaken,
        "the agent did not take the message: it stands in its input",
    )
    .with_hint(
        "do not send it again: look at the agent's screen (`agent output`); `terminal send-key <terminal> enter` sends it off, or \
         `ctrl+c` takes it away where Enter does not",
    )
}

/// The app's message would be glued to the line the user is typing.
pub fn typing_refusal() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Busy,
        "You have started typing in this agent. Send or clear that first.",
    )
}

/// `terminal.close` of an agent displaying `working` or `blocked` is refused unless `force`.
pub fn close_refusal(shown: Option<Shown>, force: bool) -> Option<ErrorBody> {
    (matches!(shown, Some(Shown::Working | Shown::Blocked)) && !force).then(|| {
        ErrorBody::new(ErrorCode::Busy, "the agent is working or waiting for an answer")
            .with_hint("pass --force to close it anyway")
    })
}

/// Which agents [`super::registry::Terminals::suspend`] ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    /// One that has been idle for so long, ms.
    Rested(u64),
    /// One the user wants restarted; `force`: also while it works or waits for an answer.
    Asked { force: bool },
}

impl Ends {
    /// Why the agent that displays `shown` since `rested` ms goes on.
    pub fn refusal(self, shown: Option<Shown>, rested: u64) -> Option<ErrorBody> {
        match self {
            Ends::Rested(least) => {
                let idle = rested >= least && matches!(shown, Some(Shown::Idle | Shown::Done));
                (!idle).then(|| ErrorBody::new(ErrorCode::Busy, "the agent is not idle"))
            }
            Ends::Asked { force } => (matches!(shown, Some(Shown::Working | Shown::Blocked)) && !force).then(|| {
                ErrorBody::new(ErrorCode::Busy, "the agent is working or waiting for an answer")
                    .with_hint("pass --force to restart it anyway")
            }),
        }
    }
}

/// Removing a worktree (`worktree.hide`, `worktree.remove`) stops its terminals: refused like [`close_refusal`]
/// while one of their agents displays `working` or `blocked` (`shown`, one per terminal), unless `force`
/// (AC-PROJ-10's rule; consistency fix 2026-12-16).
pub fn removal_refusal(shown: impl IntoIterator<Item = Option<Shown>>, force: bool) -> Option<ErrorBody> {
    shown.into_iter().find_map(|s| close_refusal(s, force)).map(|_| {
        ErrorBody::new(
            ErrorCode::Busy,
            "an agent in the worktree is working or waiting for an answer",
        )
        .with_hint("pass --force to stop it anyway")
    })
}

/// The terminals removing worktree `path` stops, chosen from `records` in the same model lock that checks them:
/// `busy` ([`removal_refusal`]) while one running there displays `working` or `blocked`, unless `stop_busy`. A
/// record of an earlier run is not running: its working or blocked status ended with it. One whose tab was moved to another
/// worktree is not stopped, but it refuses too while the folder it runs in goes (`gone`).
pub fn removal_set(
    records: &[TerminalRec],
    path: &EnvPath,
    gone: impl Fn(&EnvPath) -> bool,
    stop_busy: bool,
) -> Result<Vec<TermId>, ErrorBody> {
    let inside = || records.iter().filter(|t| t.worktree == *path);
    let folder = |t: &TerminalRec| t.last_cwd.clone().unwrap_or_else(|| t.start_cwd.clone());
    let shown = |t: &TerminalRec| {
        let running = t.state == TermState::Running;
        running.then(|| crate::status::shown(&t.status)).flatten()
    };
    if let Some(busy) = removal_refusal(inside().map(shown), stop_busy) {
        return Err(busy);
    }
    // The user does not find it in the worktree: where its tab is.
    let mut moved = records.iter().filter(|t| t.worktree != *path && gone(&folder(t)));
    if let Some((tab, busy)) = moved.find_map(|t| Some((t, removal_refusal([shown(t)], stop_busy)?))) {
        let title = title_of(tab, folder(tab).as_str());
        let place = last_part(tab.worktree.as_str());
        return Err(ErrorBody {
            message: format!(
                "the agent in the tab {title} of {place} is working in its folder, or waits for an answer"
            ),
            ..busy
        });
    }
    Ok(inside().map(|t| t.id.clone()).collect())
}

/// The bytes typing `text` writes: a bracketed paste when the program enabled mode 2004 (`bracketed`), else the
/// text with `\n` as `\r`; control bytes become spaces, as the app's paste does.
pub fn paste(text: &str, bracketed: bool) -> Result<Vec<u8>, ErrorBody> {
    let mut data = text.as_bytes().to_vec();
    let mut out = Vec::with_capacity(data.len() + 12);
    zookeepr_vt::input::encode_paste(&mut data, bracketed, true, &mut out)
        .map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))?;
    Ok(out)
}

/// What one send writes in total: the paste plus Enter when asked.
pub fn sent(paste: usize, enter: bool) -> u64 {
    (paste + if enter { ENTER.len() } else { 0 }) as u64
}

/// What `terminal.kill` does, decided in the same record update that writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kill {
    /// The record becomes `stopped{user}`, the program (if it still runs) is killed.
    Stop,
    /// A terminal waiting to be resumed is `exited` and its retry dropped.
    StopRetrying,
    /// Nothing to stop.
    NotRunning,
}

/// The kill of a terminal whose record is in `state` (`None`: it has none, nothing persists) and whose tab in this
/// daemon has `exited` its program (`None`: no tab). A running record with a tab is stopped even when its program
/// has just exited but the exit is not recorded yet: the exit then keeps the stop and nothing is retried.
pub fn kill(state: Option<&TermState>, exited: Option<bool>) -> Kill {
    match (state, exited) {
        (Some(TermState::Pending | TermState::Backoff), _) => Kill::StopRetrying,
        (Some(TermState::Running), Some(_)) | (None, Some(false)) => Kill::Stop,
        _ => Kill::NotRunning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_refuses_only_a_blocked_agent_without_force() {
        let refused = send_refusal(Some(Shown::Blocked), false).expect("refused");
        assert_eq!(refused.code, ErrorCode::TargetBlocked);
        // An agent does what a hint says: this one would have it answer for the user.
        assert!(
            refused
                .hint
                .is_some_and(|h| h.contains("only the user") && !h.contains("--force"))
        );
        assert_eq!(send_refusal(Some(Shown::Blocked), true), None);
        for other in [Some(Shown::Working), Some(Shown::Done), Some(Shown::Idle), None] {
            assert_eq!(send_refusal(other, false), None, "{other:?}");
        }
    }

    #[test]
    fn close_refuses_a_working_or_blocked_agent_without_force() {
        for busy in [Shown::Working, Shown::Blocked] {
            assert_eq!(close_refusal(Some(busy), false).map(|e| e.code), Some(ErrorCode::Busy));
            assert_eq!(close_refusal(Some(busy), true), None);
        }
        for other in [Some(Shown::Done), Some(Shown::Idle), None] {
            assert_eq!(close_refusal(other, false), None, "{other:?}");
        }
    }

    #[test]
    fn a_restart_spares_a_busy_agent_and_an_update_every_one_that_has_not_rested() {
        let code = |refused: Option<ErrorBody>| refused.map(|err| err.code);
        let busy = Some(ErrorCode::Busy);
        let (asked, forced) = (Ends::Asked { force: false }, Ends::Asked { force: true });
        for shown in [Shown::Working, Shown::Blocked] {
            assert_eq!(code(asked.refusal(Some(shown), 9)), busy);
            assert_eq!(forced.refusal(Some(shown), 9), None);
            assert_eq!(code(Ends::Rested(5).refusal(Some(shown), 9)), busy);
        }
        for shown in [Shown::Idle, Shown::Done] {
            assert_eq!(asked.refusal(Some(shown), 0), None);
            assert_eq!(Ends::Rested(5).refusal(Some(shown), 5), None);
            assert_eq!(code(Ends::Rested(5).refusal(Some(shown), 4)), busy);
        }
        // One that tells no status: the user sees what he restarts.
        assert_eq!(
            (asked.refusal(None, 9), code(Ends::Rested(5).refusal(None, 9))),
            (None, busy)
        );
    }

    #[test]
    fn removal_refuses_while_any_agent_is_working_or_blocked() {
        for busy in [Shown::Working, Shown::Blocked] {
            let shown = [None, Some(Shown::Idle), Some(busy)];
            let refused = removal_refusal(shown, false).expect("busy");
            assert_eq!(refused.code, ErrorCode::Busy);
            assert!(refused.hint.is_some_and(|h| h.contains("--force")));
            assert_eq!(removal_refusal(shown, true), None);
        }
        assert_eq!(
            removal_refusal([None, Some(Shown::Done), Some(Shown::Idle)], false),
            None
        );
        assert_eq!(removal_refusal([], false), None);
    }

    #[test]
    fn removal_set_checks_running_agents_and_takes_every_terminal_of_the_worktree() {
        use zookeepr_proto::model::{AgentStatus, Creator, TermKind, Word};
        let rec = |id: u32, worktree: &str, state: TermState, word: Option<Word>| TerminalRec {
            input_left: None,
            id: TermId::from_u32(id),
            worktree: EnvPath(worktree.to_owned()),
            kind: TermKind::Shell,
            argv: Vec::new(),
            start_cwd: EnvPath(worktree.to_owned()),
            last_cwd: None,
            title_user: None,
            size: (80, 24),
            state,
            status: AgentStatus {
                word,
                ..AgentStatus::default()
            },
            created_by: Creator::App,
            pid_start: None,
            retry: None,
            session_ambiguous: false,
            quiet: false,
            unread_hold: false,
            typed_agent: None,
            pinned: false,
            pinned_here: false,
            program: None,
            folders: Default::default(),
            style: Default::default(),
        };
        let path = EnvPath("/r/a".to_owned());
        let idle = rec(1, "/r/a", TermState::Running, Some(Word::Idle));
        let stale = rec(2, "/r/a", TermState::Exited { code: None }, Some(Word::Working));
        let other = rec(3, "/r/b", TermState::Running, Some(Word::Working));
        let working = rec(4, "/r/a", TermState::Running, Some(Word::Working));
        let records = [idle.clone(), stale.clone(), other.clone()];
        assert_eq!(
            removal_set(&records, &path, |_| false, false),
            Ok(vec![idle.id.clone(), stale.id]),
            "an earlier run's status and another worktree's agent never refuse"
        );
        // Its tab was moved to another worktree, and its folder goes.
        let mut moved = other.clone();
        moved.start_cwd = EnvPath("/r/a/src".to_owned());
        let gone = |folder: &EnvPath| folder.as_str().starts_with("/r/a/");
        let away = [idle.clone(), moved];
        let busy = removal_set(&away, &path, gone, false).expect_err("busy");
        assert_eq!(busy.code, ErrorCode::Busy);
        // It says where the tab is, which the worktree does not show.
        assert!(busy.message.contains("the tab src of b"), "{}", busy.message);
        assert!(busy.hint.is_some_and(|hint| hint.contains("--force")));
        assert_eq!(
            removal_set(&away, &path, gone, true),
            Ok(vec![idle.id.clone()]),
            "it is not of this worktree"
        );
        let records = [idle.clone(), working.clone(), other];
        assert_eq!(
            removal_set(&records, &path, |_| false, false).map_err(|e| e.code),
            Err(ErrorCode::Busy)
        );
        assert_eq!(removal_set(&records, &path, gone, true), Ok(vec![idle.id, working.id]));
    }

    #[test]
    fn paste_brackets_only_in_mode_2004() {
        assert_eq!(paste("hello", true).expect("paste"), b"\x1b[200~hello\x1b[201~");
        assert_eq!(paste("hello", false).expect("paste"), b"hello");
        assert_eq!(paste("a\nb", false).expect("paste"), b"a\rb");
    }

    #[test]
    fn sent_counts_the_enter() {
        assert_eq!(sent(5, true), 6);
        assert_eq!(sent(5, false), 5);
    }

    #[test]
    fn kill_decides_on_the_record_it_finds() {
        let ended = [
            TermState::Exited { code: Some(0) },
            TermState::Stopped { reason: "user".into() },
            TermState::Lost,
        ];
        for tab in [None, Some(false), Some(true)] {
            for waiting in [TermState::Pending, TermState::Backoff] {
                assert_eq!(kill(Some(&waiting), tab), Kill::StopRetrying, "{waiting:?} {tab:?}");
            }
            for state in &ended {
                assert_eq!(kill(Some(state), tab), Kill::NotRunning, "{state:?} {tab:?}");
            }
        }
        // Running with its tab: stopped, also while its exit is still being recorded.
        assert_eq!(kill(Some(&TermState::Running), Some(false)), Kill::Stop);
        assert_eq!(kill(Some(&TermState::Running), Some(true)), Kill::Stop);
        // A record still `running` from an earlier run has no program here.
        assert_eq!(kill(Some(&TermState::Running), None), Kill::NotRunning);
        // Without records only a live program is stopped.
        assert_eq!(kill(None, Some(false)), Kill::Stop);
        assert_eq!(kill(None, Some(true)), Kill::NotRunning);
        assert_eq!(kill(None, None), Kill::NotRunning);
    }
}
