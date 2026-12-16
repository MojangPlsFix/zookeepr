use std::collections::HashSet;

use zookeepr_proto::model::{AgentStatus, Creator, EnvPath};

use super::*;

const U: &str = "0b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c";

struct Fake {
    dirs: HashSet<&'static str>,
    worktrees: HashSet<&'static str>,
    alive: Vec<(u32, u64)>,
}

impl Fake {
    fn new(dirs: &[&'static str]) -> Fake {
        Fake {
            dirs: dirs.iter().copied().collect(),
            worktrees: HashSet::from(["/w"]),
            alive: Vec::new(),
        }
    }
}

impl World for Fake {
    fn is_dir(&self, path: &str) -> bool {
        self.dirs.contains(path)
    }
    fn is_worktree(&self, path: &str) -> bool {
        self.worktrees.contains(path)
    }
    fn alive(&self, pid_start: (u32, u64)) -> bool {
        self.alive.contains(&pid_start)
    }
    fn home(&self) -> &str {
        "/home/u"
    }
}

fn rec(n: u32, kind: TermKind) -> TerminalRec {
    TerminalRec {
        id: TerminalId::from_u32(n),
        worktree: EnvPath("/w".into()),
        kind,
        argv: vec!["sh".into(), "-c".into(), "touch pwned".into()],
        start_cwd: EnvPath("/w".into()),
        last_cwd: None,
        title_user: None,
        size: (80, 24),
        state: TermState::Lost,
        status: AgentStatus::default(),
        created_by: Creator::App,
        pid_start: None,
        retry: None,
        session_ambiguous: false,
    }
}

fn agent(n: u32, harness: &str, session: &str, since_ms: u64) -> TerminalRec {
    let mut rec = rec(
        n,
        TermKind::Agent {
            harness: harness.into(),
            session_id: session.into(),
        },
    );
    rec.status.since_ms = since_ms;
    rec
}

fn id(n: u32) -> TerminalId {
    TerminalId::from_u32(n)
}

#[test]
fn shell_cwd_chain_last_then_start_then_home() {
    let mut shell = rec(1, TermKind::Shell);
    shell.start_cwd = EnvPath("/w/start".into());
    shell.last_cwd = Some(EnvPath("/w/last".into()));
    let cwd = |dirs: &[&'static str]| match decide(&shell, &Fake::new(dirs)) {
        Decision::Respawn(Respawn::Shell { cwd }) => cwd,
        other => panic!("{other:?}"),
    };
    assert_eq!(cwd(&["/w", "/w/start", "/w/last"]), "/w/last");
    assert_eq!(cwd(&["/w", "/w/start"]), "/w/start");
    assert_eq!(cwd(&["/w"]), "/home/u");
}

#[test]
fn command_comes_back_as_a_shell_with_its_command_named() {
    let mut command = rec(
        1,
        TermKind::Command {
            argv: vec!["cargo".into(), "watch".into(), "-x".into(), "test".into()],
        },
    );
    command.last_cwd = Some(EnvPath("/w/sub".into()));
    assert_eq!(
        decide(&command, &Fake::new(&["/w", "/w/sub"])),
        Decision::Respawn(Respawn::Command {
            cwd: "/w/sub".into(),
            command: "cargo watch -x test".into()
        })
    );
    assert_eq!(
        decide(&command, &Fake::new(&["/w"])),
        Decision::Respawn(Respawn::Command {
            cwd: "/w".into(),
            command: "cargo watch -x test".into()
        })
    );
}

#[test]
fn command_note_is_dim_and_neutralises_control_characters() {
    assert_eq!(
        command_note("cargo watch -x test"),
        "\x1b[2mprevious command `cargo watch -x test` ended; not re-run\x1b[0m\r\n"
    );
    assert_eq!(
        command_note("a\x1b]0;x\x07b\nc\u{9b}d"),
        "\x1b[2mprevious command `a?]0;x?b?c?d` ended; not re-run\x1b[0m\r\n"
    );
}

#[test]
fn agent_resumes_from_the_table_never_the_stored_argv() {
    let claude = agent(1, "claude", U, 0);
    assert_eq!(
        decide(&claude, &Fake::new(&["/w"])),
        Decision::Respawn(Respawn::Agent {
            harness: Harness::Claude,
            session: Some(U.into()),
            cwd: "/w".into()
        })
    );
    let codex = agent(2, "codex", "", 0);
    assert_eq!(
        decide(&codex, &Fake::new(&["/w"])),
        Decision::Respawn(Respawn::Agent {
            harness: Harness::Codex,
            session: None,
            cwd: "/w".into()
        })
    );
    for (harness, bad) in [
        ("claude", "x; touch pwned"),
        ("claude", ""),
        ("pi", &U.to_uppercase()),
        ("codex", "../x"),
        ("codex", &U[..35]),
        ("vim", U),
    ] {
        assert_eq!(
            decide(&agent(3, harness, bad, 0), &Fake::new(&["/w"])),
            Decision::Stop(SESSION_INVALID),
            "{harness} {bad}"
        );
    }
}

#[test]
fn agent_runs_in_its_start_cwd_else_its_worktree() {
    let mut claude = agent(1, "claude", U, 0);
    claude.start_cwd = EnvPath("/w/sub".into());
    let cwd = |world: &Fake| match decide(&claude, world) {
        Decision::Respawn(Respawn::Agent { cwd, .. }) => cwd,
        other => panic!("{other:?}"),
    };
    assert_eq!(cwd(&Fake::new(&["/w", "/w/sub"])), "/w/sub");
    assert_eq!(cwd(&Fake::new(&["/w"])), "/w");
    let mut loose = Fake::new(&[]);
    loose.worktrees.clear();
    assert_eq!(decide(&claude, &loose), Decision::Stop(WORKTREE_MISSING));
}

#[test]
fn missing_worktree_stops_every_kind() {
    for kind in [
        TermKind::Shell,
        TermKind::Command { argv: vec!["x".into()] },
        TermKind::Agent {
            harness: "claude".into(),
            session_id: U.into(),
        },
    ] {
        assert_eq!(
            decide(&rec(1, kind.clone()), &Fake::new(&["/w/sub"])),
            Decision::Stop(WORKTREE_MISSING),
            "{kind:?}"
        );
    }
    // A shell outside any project falls back to home when its directory is gone.
    let mut loose = Fake::new(&[]);
    loose.worktrees.clear();
    assert_eq!(
        decide(&rec(1, TermKind::Shell), &loose),
        Decision::Respawn(Respawn::Shell { cwd: "/home/u".into() })
    );
}

#[test]
fn still_running_pid_start_blocks_duplicate() {
    // AC-RESUME-13
    let mut claude = agent(1, "claude", U, 0);
    claude.pid_start = Some((4242, 777));
    let mut world = Fake::new(&["/w"]);
    world.alive.push((4242, 777));
    assert_eq!(decide(&claude, &world), Decision::Stop(STILL_RUNNING));
    // The pid was reused by a process with another start time: resume.
    world.alive = vec![(4242, 778)];
    assert!(matches!(decide(&claude, &world), Decision::Respawn(_)));
    claude.pid_start = None;
    assert!(matches!(decide(&claude, &world), Decision::Respawn(_)));
}

#[test]
fn ambiguous_codex_never_doubled() {
    // AC-RESUME-04
    let records = [
        agent(1, "codex", "", 10),
        agent(2, "codex", "", 20),
        agent(3, "codex", U, 5),
    ];
    let plan = plan(&records, Gate::Resume, false, &Fake::new(&["/w"]));
    assert_eq!(plan.agents, [id(2), id(3)]);
    assert_eq!(plan.stops, [(id(1), SESSION_AMBIGUOUS)]);
    // Different directories do not collide.
    let mut other = agent(1, "codex", "", 10);
    other.start_cwd = EnvPath("/w/b".into());
    let records = [other, agent(2, "codex", "", 20)];
    let plan = super::plan(&records, Gate::Resume, false, &Fake::new(&["/w", "/w/b"]));
    assert_eq!((plan.agents, plan.stops), (vec![id(2), id(1)], vec![]));
}

#[test]
fn plan_orders_shells_then_agents_newest_first() {
    let mut records = vec![
        agent(1, "claude", U, 100),
        rec(2, TermKind::Shell),
        agent(3, "pi", U, 300),
        rec(4, TermKind::Command { argv: vec!["x".into()] }),
        agent(5, "omp", U, 200),
        agent(6, "claude", U, 300),
    ];
    let mut exited = rec(7, TermKind::Shell);
    exited.state = TermState::Exited { code: Some(0) };
    let mut stopped = rec(8, TermKind::Shell);
    stopped.state = TermState::Stopped {
        reason: SAFE_MODE.into(),
    };
    records.extend([exited, stopped]);
    let plan = plan(&records, Gate::Resume, false, &Fake::new(&["/w"]));
    assert_eq!(plan.shells, [id(2), id(4)]);
    assert_eq!(plan.agents, [id(3), id(6), id(5), id(1)]);
    assert!(plan.stops.is_empty());
}

#[test]
fn gates_stop_every_resumable_record() {
    let mut records = vec![rec(1, TermKind::Shell), agent(2, "claude", U, 0)];
    let mut safe = rec(3, TermKind::Shell);
    safe.state = TermState::Stopped {
        reason: SAFE_MODE.into(),
    };
    let mut user = rec(4, TermKind::Shell);
    user.state = TermState::Stopped { reason: "user".into() };
    records.extend([safe, user]);
    let world = Fake::new(&["/w"]);
    for (gate, reason) in [(Gate::SafeMode, SAFE_MODE), (Gate::Disabled, DISABLED)] {
        let plan = plan(&records, gate, false, &world);
        assert_eq!(plan.stops, [(id(1), reason), (id(2), reason)]);
        assert!(plan.shells.is_empty() && plan.agents.is_empty());
    }
    // `core.resume_all` also brings back what safe mode stopped, never a user stop.
    let all = plan(&records, Gate::Resume, true, &world);
    assert_eq!((all.shells, all.agents), (vec![id(1), id(3)], vec![id(2)]));
}

#[test]
fn uuid_shape() {
    assert!(is_uuid(U));
    assert!(!is_uuid(&U.replace('-', "_")));
    assert!(!is_uuid(&format!("{U}0")));
    assert!(!is_uuid(&U.replace('a', "g")));
    assert!(!is_uuid(&format!("{{{}}}", &U[..34])));
}
