//! `restart_if_idle` against a fake core (AC-UPG-08, AC-UPG-09 unit): every request goes through the real dispatch
//! and the real [`Gate`], decided and admitted in one step as `ipc::hub` does under the registry lock; an accepted
//! restart runs the real drain order over fake PTYs.

use serde_json::{Map, Value, json};
use zookeepr_proto::error::{Busy, ErrorBody, ErrorCode};
use zookeepr_proto::handshake::{Handshake, Persistence};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::layout::Platform;
use zookeepr_proto::mgmt::StartClass;
use zookeepr_proto::model::{Creator, EnvPath, TermKind, TermState, TerminalRec};
use zookeepr_proto::msg::{Reply, Response, decode_client_msg};

use super::*;
use crate::core::dispatch::{Action, Conn, Ctx, Outbound, StopKind, on_msg};
use crate::core::info::{DaemonInfo, env_info};
use crate::core::lifecycle::{Drain, drain, load_of};

const PROTO: u32 = 9;

/// The project the spawns go to, added first.
const PROJECT: &str = "/w";

/// What a request got.
#[derive(Debug)]
enum Got {
    /// Answered at once.
    Answer(Result<Value, ErrorBody>),
    /// An accepted stop: its reply goes out, then the daemon drains and exits.
    Stop(Value, StopKind),
    /// Admitted for the IO shell to perform; `work`: it is pending work until done.
    Admitted { work: bool },
}

/// A core: the real gate and dispatch, fake PTYs, and what the drain did.
struct FakeCore {
    info: DaemonInfo,
    gate: Gate,
    /// Running PTYs by pid.
    ptys: Vec<u32>,
    /// PTYs the drain hung up.
    killed: Vec<u32>,
    next_pid: u32,
    clean_exit: bool,
}

impl FakeCore {
    fn new() -> FakeCore {
        FakeCore {
            info: DaemonInfo {
                proto: PROTO,
                build: "0.1.0".to_owned(),
                pid: 77,
                started_ms: 5,
                env: env_info(Platform::Linux, None, "/home/u", Some("/bin/sh"), 1000),
                start_class: StartClass::Clean,
                safe_mode: false,
                logout_ends: false,
                persistence: Persistence::Durable,
                features: Vec::new(),
                warnings: Vec::new(),
                paths: Map::new(),
            },
            gate: Gate::default(),
            ptys: Vec::new(),
            killed: Vec::new(),
            next_pid: 100,
            clean_exit: false,
        }
    }

    /// Request `m` on a fresh CLI connection: decided against the gate and admitted in the same step.
    fn request(&mut self, m: &str, p: Value) -> Got {
        let decode = |msg: Value| decode_client_msg(&serde_json::to_vec(&msg).expect("json"));
        let lookup = Vec::new;
        let ctx = Ctx {
            info: &self.info,
            live: self.gate.live(),
            now_ms: 0,
            harnesses: &lookup,
            draining: self.gate.closed(),
            test_clock: false,
            app: None,
        };
        let mut conn = Conn::default();
        let hello = on_msg(
            &mut conn,
            decode(json!({"hello":{"proto":PROTO,"client":"cli","build":"t"}})),
            &ctx,
        );
        assert!(
            matches!(hello, Action::Send(Outbound::Handshake(Handshake::Welcome(_)))),
            "{hello:?}"
        );
        let action = on_msg(&mut conn, decode(json!({"id":1,"m":m,"p":p})), &ctx);
        let work = self.gate.admit(action.admission());
        match action {
            Action::Send(Outbound::Response(Response {
                reply: Reply::Ok(ok), ..
            })) => Got::Answer(Ok(ok)),
            Action::Send(Outbound::Response(Response {
                reply: Reply::Err(err), ..
            })) => Got::Answer(Err(err)),
            Action::Stop {
                reply: Response {
                    reply: Reply::Ok(ok), ..
                },
                kind,
            } => Got::Stop(ok, kind),
            Action::Send(_) | Action::Stop { .. } => panic!("{m}: {action:?}"),
            _ => Got::Admitted { work },
        }
    }

    /// `core.restart {if_idle:true}`.
    fn restart_if_idle(&mut self) -> Got {
        self.request("core.restart", json!({"if_idle": true}))
    }

    /// `terminal.new` in the project, admitted (not yet performed).
    fn admit_spawn(&mut self) -> Got {
        self.request("terminal.new", json!({"cwd": PROJECT}))
    }

    /// A PTY starts; returns its pid.
    fn launch(&mut self) -> u32 {
        self.next_pid += 1;
        self.ptys.push(self.next_pid);
        self.next_pid
    }
}

impl Drain for FakeCore {
    fn close_admission(&mut self) {
        self.gate.close();
    }
    fn hand_over(&mut self) {}
    fn commit_records(&mut self, _: StopKind) -> Result<(), String> {
        Ok(())
    }
    fn hang_up(&mut self) {
        self.killed.append(&mut self.ptys);
    }
    fn flush(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn mark_clean(&mut self) -> Result<(), String> {
        self.clean_exit = true;
        Ok(())
    }
}

/// The `busy` details of a refused restart.
fn busy(got: &Got) -> Option<Busy> {
    match got {
        Got::Answer(Err(err)) if err.code == ErrorCode::Busy => err.busy,
        _ => None,
    }
}

fn rec(state: TermState) -> TerminalRec {
    TerminalRec {
        input_left: None,
        id: TerminalId::from_u32(1),
        worktree: EnvPath(PROJECT.to_owned()),
        kind: TermKind::Shell,
        argv: Vec::new(),
        start_cwd: EnvPath(PROJECT.to_owned()),
        last_cwd: None,
        title_user: None,
        size: (80, 24),
        state,
        status: Default::default(),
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
    }
}

/// A core over the records' load, as the daemon starts it.
fn with_records(core: &mut FakeCore, states: &[TermState]) {
    let records: Vec<TerminalRec> = states.iter().cloned().map(rec).collect();
    let (live, pending) = load_of(&records);
    core.gate = Gate::new(live, pending);
}

fn admitted(got: &Got) {
    assert!(matches!(got, Got::Admitted { work: true }), "{got:?}");
}

#[test]
fn restart_if_idle_table() {
    // AC-UPG-08: every kind of outstanding work makes the guarded restart `busy`, with admission open again after.
    type Setup = fn(&mut FakeCore);
    let busy_of = |live_terminals, pending| Busy {
        live_terminals,
        pending,
    };
    let table: [(&str, Setup, Busy); 9] = [
        ("a live terminal", |c| c.gate.set_live(1), busy_of(1, 0)),
        (
            "a pending record",
            |c| with_records(c, &[TermState::Pending]),
            busy_of(0, 1),
        ),
        (
            "a backoff record",
            |c| with_records(c, &[TermState::Backoff]),
            busy_of(0, 1),
        ),
        (
            "a lost record the resume plan has not decided yet",
            |c| with_records(c, &[TermState::Lost, TermState::Exited { code: Some(0) }]),
            busy_of(0, 1),
        ),
        (
            "a queued resume, no live terminal",
            |c| assert!(c.gate.set_pending(1)),
            busy_of(0, 1),
        ),
        (
            "an admitted unfinished spawn",
            |c| admitted(&c.admit_spawn()),
            busy_of(0, 1),
        ),
        (
            "an in-flight mutation",
            |c| admitted(&c.request("project.add", json!({"path": "/srv/repo"}))),
            busy_of(0, 1),
        ),
        (
            "a long operation",
            |c| admitted(&c.request("worktree.create", json!({"name": "feat/x"}))),
            busy_of(0, 1),
        ),
        (
            "all of them",
            |c| {
                with_records(c, &[TermState::Running, TermState::Running, TermState::Backoff]);
                admitted(&c.admit_spawn());
            },
            busy_of(2, 2),
        ),
    ];
    for (what, setup, want) in table {
        let mut core = FakeCore::new();
        setup(&mut core);
        let got = core.restart_if_idle();
        assert_eq!(busy(&got), Some(want), "{what}: {got:?}");
        assert!(!core.gate.closed(), "{what}: admission is open again");
        admitted(&core.admit_spawn());
        assert!((core.killed.is_empty(), core.clean_exit) == (true, false), "{what}");
    }

    // Nothing outstanding: a spawn that finished and exited, a mutation that is done.
    let mut core = FakeCore::new();
    admitted(&core.admit_spawn());
    core.gate.done();
    admitted(&core.request("project.add", json!({"path": "/srv/repo"})));
    core.gate.done();
    let Got::Stop(reply, kind) = core.restart_if_idle() else {
        panic!("an idle core restarts")
    };
    assert_eq!(
        (reply, kind),
        (json!({"restarted": true, "terminals": 0}), StopKind::Restart)
    );
    assert!(core.gate.closed(), "admission closed with the yes");
    let refused = core.admit_spawn();
    assert!(
        matches!(&refused, Got::Answer(Err(err)) if err.code == ErrorCode::Busy && err.busy.is_none()),
        "nothing is admitted into the drain: {refused:?}"
    );
    assert_eq!(core.gate.pending(), 0, "the refused spawn reserved nothing");
    assert_eq!(drain(&mut core, kind), Vec::<String>::new());
    assert!(core.clean_exit, "clean_exit:true");

    // The unguarded restart (the user's confirmation) restarts with live terminals.
    let mut core = FakeCore::new();
    core.gate.set_live(3);
    let Got::Stop(reply, _) = core.request("core.restart", json!({"if_idle": false})) else {
        panic!("the unguarded restart is accepted")
    };
    assert_eq!(reply, json!({"restarted": true, "terminals": 3}));
}

#[test]
fn gate_counts_work_until_done() {
    let mut gate = Gate::new(2, 1);
    assert_eq!(
        (gate.live().live_terminals, gate.pending(), gate.closed()),
        (2, 1, false)
    );
    assert!(gate.admit(Admission::Work));
    assert!(gate.admit(Admission::Work));
    assert!(!gate.admit(Admission::None));
    assert_eq!(gate.live().pending, 3);
    // A new resume plan replaces the records and resumes only, never the admitted work.
    assert!(!gate.set_pending(1));
    assert!(gate.set_pending(0));
    assert_eq!(gate.pending(), 2);
    gate.done();
    assert_eq!(gate.pending(), 1);
    gate.done();
    gate.done();
    assert_eq!(gate.pending(), 0, "never below zero");
    gate.set_live(0);
    assert_eq!(gate.live().live_terminals, 0);
    assert!(!gate.admit(Admission::Close));
    assert!(gate.closed());
    let mut idle = Gate::default();
    idle.close();
    assert!(idle.closed());
}

/// The two tasks of a race: a CLI's `terminal.new` and the app's `core.restart {if_idle:true}`, step by step in
/// the order the IO shells take them.
struct Race {
    core: FakeCore,
    /// Spawn steps done: 0 decide, 1 launch the PTY, 2 the terminal counts as live, 3 the work is done (reply).
    spawn: u8,
    spawned: Option<u32>,
    spawn_ok: Option<bool>,
    /// The restart's stop, once accepted; then the drain is its next step.
    stop: Option<StopKind>,
    restart_ok: Option<bool>,
}

impl Race {
    fn new() -> Race {
        let mut core = FakeCore::new();
        admitted(&core.request("project.add", json!({"path": PROJECT})));
        core.gate.done();
        Race {
            core,
            spawn: 0,
            spawned: None,
            spawn_ok: None,
            stop: None,
            restart_ok: None,
        }
    }

    fn spawn_step(&mut self) {
        match self.spawn {
            0 => match self.core.admit_spawn() {
                Got::Admitted { work: true } => {}
                Got::Answer(Err(err)) if err.code == ErrorCode::Busy => self.spawn_ok = Some(false),
                other => panic!("terminal.new: {other:?}"),
            },
            1 => self.spawned = Some(self.core.launch()),
            2 => {
                let live = self.core.gate.live().live_terminals;
                self.core.gate.set_live(live + 1);
            }
            _ => {
                self.core.gate.done();
                self.spawn_ok = Some(true);
            }
        }
        self.spawn += 1;
    }

    fn restart_step(&mut self) {
        match self.stop {
            None => match self.core.restart_if_idle() {
                Got::Stop(_, kind) => self.stop = Some(kind),
                got if busy(&got).is_some() => self.restart_ok = Some(false),
                other => panic!("core.restart: {other:?}"),
            },
            Some(kind) => {
                assert_eq!(drain(&mut self.core, kind), Vec::<String>::new());
                self.restart_ok = Some(true);
            }
        }
    }
}

/// splitmix64: the scheduler's choices.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn spawn_vs_restart_if_idle() {
    // AC-UPG-09: 1 000 seeded interleavings end (spawn ok, restart busy) or (spawn busy, restart ok); a spawned
    // terminal is never killed by the restart.
    let mut outcomes = [0u32; 2];
    for seed in 0..1_000u64 {
        let mut race = Race::new();
        let mut rng = seed;
        while race.spawn_ok.is_none() || race.restart_ok.is_none() {
            let spawn_next = match (race.spawn_ok.is_none(), race.restart_ok.is_none()) {
                (true, true) => next(&mut rng) & 1 == 0,
                (ready, _) => ready,
            };
            if spawn_next {
                race.spawn_step();
            } else {
                race.restart_step();
            }
        }
        match (race.spawn_ok, race.restart_ok) {
            (Some(true), Some(false)) => {
                let pid = race.spawned.expect("a spawned pid");
                assert_eq!(race.core.ptys, [pid], "seed {seed}: the spawned PTY runs");
                assert!(!race.core.gate.closed(), "seed {seed}: admission open after busy");
                outcomes[0] += 1;
            }
            (Some(false), Some(true)) => {
                assert_eq!(race.spawned, None, "seed {seed}: nothing launched");
                assert!(race.core.clean_exit, "seed {seed}");
                outcomes[1] += 1;
            }
            other => panic!("seed {seed}: (spawn ok, restart ok) = {other:?}"),
        }
        assert!(
            race.core.killed.is_empty(),
            "seed {seed}: killed {:?}",
            race.core.killed
        );
    }
    assert!(
        outcomes.iter().all(|n| *n > 100),
        "both outcomes are exercised: {outcomes:?}"
    );
}
