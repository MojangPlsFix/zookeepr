use zookeepr_proto::handshake::Persistence;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, BlockKind, Reason, Shown, StatusView, Word};
use zookeepr_proto::msg::{TerminalInfo, TerminalKind};

use super::*;

fn info(harness: Option<&str>, status: Option<StatusView>) -> TerminalInfo {
    TerminalInfo {
        held: Vec::new(),
        id: TerminalId::from_u32(1),
        title: "claude".into(),
        env: "native".into(),
        cwd: "/w".into(),
        worktree: "/w".into(),
        kind: TerminalKind::Command,
        harness: harness.map(str::to_owned),
        running: true,
        exit_code: None,
        persistence: Persistence::Durable,
        foreground: None,
        program: None,
        file: None,
        jobs: Vec::new(),
        resumable: false,
        status,
        state: None,
        last_active_ms: None,
        sessions: 0,
        command: None,
        pinned: false,
        quiet: false,
        style: Default::default(),
    }
}

fn stored(session_id: &str, ambiguous: bool) -> Stored<'_> {
    Stored {
        session_id,
        ambiguous,
        quiet: false,
    }
}

fn blocked() -> StatusView {
    StatusView {
        status: AgentStatus {
            word: Some(Word::Blocked),
            kind: Some(BlockKind::Permission),
            app: Some("claude-code".into()),
            msg: Some("approve".into()),
            since_ms: 42,
            seq: 3,
            ..AgentStatus::default()
        },
        state: Some(Shown::Blocked),
        error: false,
        seen: false,
    }
}

#[test]
fn only_agents_have_rows() {
    assert_eq!(row(&info(None, None), stored("", false), None), None);
}

#[test]
fn a_row_carries_status_session_and_home() {
    // AC-CLI-27.
    let home = Home {
        project: "p_1",
        worktree: "w_1",
    };
    let r = row(&info(Some("claude"), Some(blocked())), stored("abc", false), Some(home)).unwrap();
    assert_eq!(
        (
            r.state,
            r.app.as_deref(),
            r.kind,
            r.msg.as_deref(),
            r.since_ms,
            r.seen,
            r.session_id.as_deref(),
            r.project.as_deref(),
            r.worktree.as_str()
        ),
        (
            Some(Shown::Blocked),
            Some("claude-code"),
            Some(BlockKind::Permission),
            Some("approve"),
            42,
            false,
            Some("abc"),
            Some("p_1"),
            "w_1"
        )
    );
}

#[test]
fn a_row_carries_the_status_generations() {
    // AC-AGENT-14, AC-AGENT-19.
    let mut view = blocked();
    view.status.completion_gen = 4;
    view.status.seen_gen = 3;
    view.status.last_reason = Some(Reason::Blocked);
    let r = row(&info(Some("claude"), Some(view)), stored("", false), None).unwrap();
    assert_eq!(
        (r.word, r.seq, r.completion_gen, r.seen_gen, r.last_reason),
        (Some(Word::Blocked), 3, 4, 3, Some(Reason::Blocked))
    );
}

#[test]
fn no_status_shows_no_state_and_a_seen_result() {
    let r = row(&info(Some("pi"), None), stored("s", false), None).unwrap();
    assert_eq!((r.state, r.seen, r.since_ms), (None, true, 0));
    assert_eq!((r.project, r.worktree.as_str()), (None, "/w"));
}

#[test]
fn an_unbound_codex_session_is_absent_and_ambiguity_labels_only_that() {
    // AC-RESUME-03, AC-AGENT-40.
    let ambiguous = row(&info(Some("codex"), None), stored("", true), None).unwrap();
    assert_eq!((ambiguous.session_id, ambiguous.session_ambiguous), (None, true));
    let plain = row(&info(Some("codex"), None), stored("", false), None).unwrap();
    assert!(!plain.session_ambiguous);
    // Once an id is captured the label is gone.
    let bound = row(&info(Some("codex"), None), stored("u", true), None).unwrap();
    assert_eq!(
        (bound.session_id.as_deref(), bound.session_ambiguous),
        (Some("u"), false)
    );
}

#[test]
fn the_state_filter_keeps_exactly_that_state() {
    let r = row(&info(Some("claude"), Some(blocked())), stored("", false), None).unwrap();
    assert!(in_state(&r, None));
    assert!(in_state(&r, Some(Shown::Blocked)));
    assert!(!in_state(&r, Some(Shown::Idle)));
    let none = row(&info(Some("claude"), None), stored("", false), None).unwrap();
    assert!(!in_state(&none, Some(Shown::Idle)));
}

#[test]
fn a_quiet_agent_says_so_and_only_then() {
    let quiet = Stored {
        quiet: true,
        ..stored("", false)
    };
    let row_of = |stored| serde_json::to_value(row(&info(Some("claude"), None), stored, None).unwrap()).unwrap();
    assert_eq!(row_of(quiet)["quiet"], true);
    assert_eq!(row_of(stored("", false)).get("quiet"), None);
}
