//! The plan's commit on the daemon's records (M3.A8): one transaction, so a failed write resumes nothing and
//! forgets nothing, and of two shells claiming one hand-typed session only one ever resumes.

use std::path::PathBuf;

use zookeepr_proto::model::{Creator, EnvId, EnvPath, TypedAgent};

use super::*;
use crate::ipc::hub::Hub;
use crate::ipc::server::{Config, Shared};
use crate::model::Service;
use crate::model::Workspace;
use crate::store::memfs::{ManualClock, MemFs};

const U: &str = "0b5e2c1a-3f4d-4e6b-8a7c-9d0e1f2a3b4c";

/// A lost shell in `dir` whose hand-typed Codex ran session [`U`], last active at `since_ms`.
fn claimant(n: u32, dir: &str, since_ms: u64) -> TerminalRec {
    let mut rec = TerminalRec {
        id: TerminalId::from_u32(n),
        worktree: EnvPath(dir.to_owned()),
        kind: TermKind::Shell,
        argv: Vec::new(),
        start_cwd: EnvPath(dir.to_owned()),
        last_cwd: None,
        title_user: None,
        size: (80, 24),
        state: TermState::Lost,
        status: Default::default(),
        created_by: Creator::App,
        pid_start: None,
        retry: None,
        session_ambiguous: false,
        quiet: false,
        unread_hold: false,
        typed_agent: Some(TypedAgent {
            harness: "codex".to_owned(),
            session_id: U.to_owned(),
            path: None,
            seq: 1,
            resumed: false,
        }),
    };
    rec.status.since_ms = since_ms;
    rec
}

/// A daemon whose workspace, on `fs`, holds `terminals`.
fn daemon(fs: &Arc<MemFs>, terminals: Vec<TerminalRec>) -> Arc<Shared> {
    daemon_after(false, fs, terminals)
}

/// [`daemon`], the machine `rebooted` since the one before it or not.
fn daemon_after(rebooted: bool, fs: &Arc<MemFs>, terminals: Vec<TerminalRec>) -> Arc<Shared> {
    let info = DaemonInfo {
        proto: 1,
        build: "test".to_owned(),
        pid: 1,
        started_ms: 0,
        env: crate::core::info::env_info(zookeepr_proto::layout::Platform::Linux, None, "/", None, 0),
        start_class: zookeepr_proto::mgmt::StartClass::Clean,
        rebooted,
        safe_mode: false,
        logout_ends: false,
        persistence: zookeepr_proto::handshake::Persistence::Durable,
        features: Vec::new(),
        warnings: Vec::new(),
        paths: serde_json::Map::new(),
    };
    let config = Config {
        socket: PathBuf::from("/nonexistent/core.sock"),
        queue_cap: 1024,
        info,
    };
    let shared = Shared::new(Hub::default(), config, Arc::new(DaemonClock::real()), None, None);
    let file = PathBuf::from("/s/workspace.json");
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.terminals = terminals;
    fs.put(&file, &serde_json::to_vec(&ws).expect("serialized"));
    let env = crate::store::Env {
        fs: Arc::clone(fs) as _,
        clock: Arc::new(ManualClock::default()),
        pid: 1,
    };
    let ids: Box<dyn FnMut() -> u32 + Send> = Box::new(|| 7);
    let (service, _) = Service::open(env, file, EnvId::Native, false, ids).expect("opened");
    *shared.projects.lock() = Some(service);
    Arc::new(shared)
}

/// An adopted agent that had quit cleanly asks for its shell before the start's plan is made: the plan keeps it.
#[test]
fn a_shell_requested_before_the_start_still_comes() {
    let shared = daemon(&MemFs::new(), Vec::new());
    let id = TerminalId::from_u32(1);
    shared.resumer.requeue(&id);
    shared.resumer.start(&shared, false);
    assert_eq!(lock(&shared.resumer.sched).resuming(), [id]);
}

#[test]
fn a_failed_plan_write_changes_nothing_and_one_session_resumes_once() {
    let dir = std::env::temp_dir();
    let dir = dir.to_str().expect("utf-8");
    let lost = vec![claimant(1, dir, 100), claimant(2, dir, 200)];
    let fs = MemFs::new();
    let shared = daemon(&fs, lost.clone());

    fs.err_at_op(fs.ops());
    let failed = shared.resumer.begin(&shared, Gate::Resume, By::Start);
    assert_eq!(failed.map_err(|err| err.code), Err(ErrorCode::Internal));
    assert_eq!(shared.projects.terminals(), lost, "nothing cleared, nothing queued");
    assert!(lock(&shared.resumer.sched).resuming().is_empty(), "nothing launches");

    let queued = shared.resumer.begin(&shared, Gate::Resume, By::Start).expect("planned");
    assert_eq!(queued.len(), 2);
    let records = shared.projects.terminals();
    let commands: Vec<bool> = records
        .iter()
        .map(|rec| {
            assert_eq!(rec.state, TermState::Pending);
            let respawn = plan::decide(rec, &Real::of(&shared));
            matches!(respawn, Decision::Respawn(Respawn::Typed { .. }))
        })
        .collect();
    assert_eq!(
        commands,
        [false, true],
        "only the more recently active shell resumes the session"
    );
}

/// AC-RESUME-13: a process with the pid and the start time of the last run is that run, unless the machine started since.
#[test]
fn a_process_of_another_boot_is_not_the_old_program() {
    let dir = std::env::temp_dir();
    let mut lost = claimant(1, dir.to_str().expect("utf-8"), 100);
    lost.pid_start = crate::pty::sys_pid_start(std::process::id());
    assert!(lost.pid_start.is_some(), "this test's own process");
    for rebooted in [false, true] {
        let shared = daemon_after(rebooted, &MemFs::new(), vec![lost.clone()]);
        let decision = plan::decide(&lost, &Real::of(&shared));
        assert_eq!(
            matches!(decision, Decision::Stop(plan::STILL_RUNNING)),
            !rebooted,
            "{decision:?}"
        );
        assert_eq!(matches!(decision, Decision::Respawn(_)), rebooted, "{decision:?}");
    }
}
