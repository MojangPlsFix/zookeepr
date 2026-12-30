use std::collections::HashSet;

use serde_json::json;

use zookeepr_proto::model::{AgentStatus, EnvPath, Reason, Word};

use super::*;
use crate::agent::launch::Kind;
use crate::resume::plan::{Reported, agent_start};
use crate::resume::program::Identity;

const H: Harness = Harness::Claude;
const U: &str = "0b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c";
const V: &str = "1b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c";
const ROOT: Identity = Identity { pid: 7, start: 70 };

/// The system: its dirs and files, and what the program of a terminal reported.
#[derive(Default)]
struct Fake {
    there: HashSet<&'static str>,
    argv: Option<Vec<String>>,
}

impl World for Fake {
    fn is_dir(&self, path: &str) -> bool {
        self.there.contains(path)
    }
    fn transcript(&self, _: Harness, path: &str) -> Option<bool> {
        Some(self.there.contains(path))
    }
    fn is_worktree(&self, path: &str) -> bool {
        path == "/w"
    }
    fn alive(&self, _: &TerminalRec) -> bool {
        false
    }
    fn home(&self) -> &str {
        "/home/u"
    }
    fn reported(&self, _: &TerminalRec) -> Option<Reported> {
        Some(Reported {
            root: ROOT,
            owner: ROOT,
            argv: self.argv.clone()?,
            cwd: None,
            owner_cwd: None,
            options: None,
        })
    }
}

fn world() -> Fake {
    Fake {
        there: HashSet::from(["/w", "/s/there.jsonl"]),
        argv: None,
    }
}

fn rec(n: u32, kind: serde_json::Value, typed: serde_json::Value) -> TerminalRec {
    serde_json::from_value(json!({
        "id": TerminalId::from_u32(n), "worktree": "/w", "kind": kind, "argv": [], "start_cwd": "/w", "size": [80, 24],
        "state": {"type": "running"}, "created_by": {"type": "app"}, "typed_agent": typed, "pid_start": [7, 70]
    }))
    .unwrap()
}

fn agent(harness: &str, session: &str) -> TerminalRec {
    let kind = json!({"type": "agent", "harness": harness, "session_id": session});
    rec(1, kind, json!(null))
}

fn shell(n: u32, harness: &str, path: Option<&str>) -> TerminalRec {
    let typed = json!({"harness": harness, "session_id": U, "path": path, "seq": 1, "resumed": true});
    rec(n, json!({"type": "shell"}), typed)
}

/// The agent of a tab that shows session [`V`], kept in `path`, since it left [`U`].
fn moved(path: &str) -> TerminalRec {
    let mut rec = agent("claude", U);
    let mut told = shell(1, "claude", Some(path)).typed_agent.unwrap();
    told.session_id = V.to_owned();
    crate::agent::typed::show(&mut rec, &told);
    rec
}

/// Whether `rec` alone comes back as an agent of [`H`], with its session file `on_disk`.
fn back(rec: &TerminalRec, world: &Fake, on_disk: Option<bool>) -> bool {
    let back = returning(
        std::slice::from_ref(rec),
        Gate::Resume,
        world,
        &|_, _, _, _| on_disk,
        &|_, _| true,
    );
    back == [(rec.id.clone(), H, Back::Session)]
}

/// The agent of a tab zookeepr started with a flag of the user's, idle since: nobody has written to it.
fn unwritten() -> TerminalRec {
    let mut rec = agent("claude", U);
    rec.argv = ["/bin/claude", "--session-id", U, "--model", "opus"]
        .map(str::to_owned)
        .to_vec();
    rec.status = serde_json::from_value(json!({"word": "idle", "app": "claude-code", "seq": 1})).unwrap();
    rec
}

/// AC-AGENT-54: a tab nobody has written to is known by its record, not by the missing file alone.
#[test]
fn only_an_agent_nobody_can_have_written_to_starts_empty() {
    let of = |rec: &TerminalRec, world: &Fake, on_disk| {
        let back = returning(
            std::slice::from_ref(rec),
            Gate::Resume,
            world,
            &|_, _, _, _| on_disk,
            &|_, _| true,
        );
        back.first().map(|(.., back)| *back)
    };
    let gone = Some(false);
    assert_eq!(of(&unwritten(), &world(), gone), Some(Back::Empty));
    assert_eq!(of(&unwritten(), &world(), Some(true)), Some(Back::Session), "it was");
    let unreadable = of(&unwritten(), &world(), None);
    assert_eq!(
        unreadable,
        Some(Back::Session),
        "zookeepr cannot tell: with its id, as ever"
    );
    type Change = fn(&mut TerminalRec);
    let changes: [(&str, Change); 8] = [
        ("it works", |rec| rec.status.word = Some(Word::Working)),
        ("it asks", |rec| rec.status.word = Some(Word::Blocked)),
        ("it worked", |rec| rec.status.last_reason = Some(Reason::Interrupted)),
        ("it tells nothing", |rec| rec.status = AgentStatus::default()),
        ("no session known", |rec| {
            rec.kind = agent("claude", "").kind;
        }),
        ("a prompt", |rec| {
            rec.argv.extend(["--".to_owned(), "fix it".to_owned()]);
        }),
        ("another session", |rec| {
            rec.typed_agent = shell(1, "claude", None).typed_agent;
        }),
        ("another folder", |rec| rec.start_cwd = EnvPath("/w/gone".to_owned())),
    ];
    for (case, change) in changes {
        let mut rec = unwritten();
        change(&mut rec);
        assert_eq!(of(&rec, &world(), gone), None, "{case}");
    }
    let mut typed = shell(1, "claude", Some("/s/gone.jsonl"));
    typed.status = unwritten().status;
    assert_eq!(of(&typed, &world(), gone), None, "typed: with which flags is not known");
}

/// The core that ends such a tab may be killed at any point: whichever starts it reads the same record and looks for its
/// session again, so a first message that came in the last moment is not lost.
#[test]
fn an_ended_unwritten_agent_starts_as_its_session_file_says_then() {
    let mut rec = unwritten();
    rec.state = TermState::Lost;
    let Decision::Respawn(Respawn::Agent { session, cwd, .. }) = decide(&rec, &world()) else {
        panic!("it is lost");
    };
    assert_eq!((session.as_ref().map(AgentSession::id), cwd.as_str()), (Some(U), "/w"));
    let start = |on_disk| agent_start(H, session.as_ref(), on_disk);
    assert_eq!(start(Some(false)), Kind::New { prompt: None });
    assert_eq!(start(Some(true)), Kind::Resume(U));
    assert_eq!(
        launch::empty_start(H, &rec.argv, U),
        Some(&["--model".to_owned(), "opus".to_owned()][..])
    );
}

#[test]
fn only_a_session_the_resume_brings_back_returns() {
    let there = Some(true);
    let command = rec(1, json!({"type": "command", "argv": ["claude"]}), json!(null));
    for (rec, on_disk, want, case) in [
        (agent("claude", U), there, true, "a spawned one"),
        (
            agent("claude", U),
            None,
            true,
            "zookeepr cannot tell: the harness finds it",
        ),
        (agent("claude", U), Some(false), false, "it would start a fresh session"),
        (
            moved("/s/there.jsonl"),
            Some(false),
            true,
            "it shows another one, whose file is there",
        ),
        (
            moved("/s/gone.jsonl"),
            there,
            false,
            "it was cleared: its own is not the one it shows",
        ),
        (agent("claude", ""), there, false, "no session known"),
        (agent("claude", "--dangerous"), there, false, "no session id"),
        (agent("codex", U), there, false, "another harness's"),
        (shell(1, "claude", None), there, true, "typed, and resumed a moment ago"),
        (shell(1, "claude", None), None, false, "its shell would come back alone"),
        (
            shell(1, "claude", Some("/s/there.jsonl")),
            None,
            true,
            "its file is there",
        ),
        (
            shell(1, "claude", Some("/s/gone.jsonl")),
            there,
            false,
            "its file is gone",
        ),
        (
            rec(1, json!({"type": "shell"}), json!(null)),
            there,
            false,
            "typed, and told nothing",
        ),
        (command, there, false, "a command"),
    ] {
        assert_eq!(back(&rec, &world(), on_disk), want, "{case}");
    }
    let gone = Fake::default();
    assert!(!back(&agent("claude", U), &gone, there), "its worktree is gone");
}

#[test]
fn a_reported_command_decides_over_the_record() {
    let told = |argv: &str| Fake {
        argv: Some(vec![argv.to_owned(), "--resume".to_owned()]),
        ..world()
    };
    let plain = rec(1, json!({"type": "shell"}), json!(null));
    assert!(back(&plain, &told("/bin/claude"), Some(false)));
    assert!(
        !back(&shell(1, "claude", None), &told("omp"), Some(true)),
        "another program would come back"
    );
    assert!(!back(&agent("claude", U), &told("vim"), Some(true)));
}

/// What a loss would drop for every terminal is dropped here too.
#[test]
fn a_session_two_shells_hold_returns_once_and_none_without_the_resume() {
    let mut other = agent("claude", V);
    other.id = TerminalId::from_u32(3);
    let running = [shell(1, "claude", None), shell(2, "claude", None), other];
    let returning = |gate| returning(&running, gate, &world(), &|_, _, _, _| Some(true), &|_, _| true);
    let ids: Vec<TerminalId> = returning(Gate::Resume).into_iter().map(|(id, ..)| id).collect();
    assert_eq!(ids, [TerminalId::from_u32(1), TerminalId::from_u32(3)]);
    assert!(returning(Gate::Disabled).is_empty() && returning(Gate::SafeMode).is_empty());
}

#[test]
fn only_a_harness_with_known_files_loses_a_typed_session() {
    let pi = shell(1, "pi", None);
    let none = |_: &TerminalRec, _: Harness, _: &str, _: &str| None;
    assert!(typed_there(Harness::Pi, &pi, "/w", &world(), &none));
    assert!(!typed_there(H, &shell(1, "claude", None), "/w", &world(), &none));
}

/// A shell that cannot run the resume helper comes back alone, whatever it holds.
#[test]
fn an_agent_whose_shell_cannot_start_it_does_not_return() {
    let running = [shell(1, "claude", None), agent("claude", V)];
    let direct = |_: &TerminalRec, respawn: &Respawn| matches!(respawn, Respawn::Agent { .. });
    let mut other = running;
    other[1].id = TerminalId::from_u32(2);
    let back = returning(&other, Gate::Resume, &world(), &|_, _, _, _| Some(true), &direct);
    assert_eq!(back, [(TerminalId::from_u32(2), H, Back::Session)]);
}
