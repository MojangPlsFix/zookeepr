//! Start classification, reconcile and start order (AC-PERSIST-10, AC-PERSIST-11, AC-PERSIST-12).

use serde_json::json;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{Creator, EnvPath, Retry, TermKind};

use super::*;

const MIN: u64 = 60_000;
const T0: u64 = 1_765_612_300_000;

fn boot(id: &str, time_ms: u64) -> BootFacts {
    BootFacts {
        id: Some(id.to_owned()),
        time_ms: Some(time_ms),
    }
}

fn facts(now_ms: u64, boot: BootFacts) -> Facts {
    Facts {
        pid: 4242,
        build: "0.4.0+1a2b3c4d".to_owned(),
        proto: 4,
        now_ms,
        boot,
        run_dir: "/run/zk".to_owned(),
    }
}

fn prev(clean_exit: bool, boot_id: &str, window: &[u64]) -> CoreRecord {
    CoreRecord {
        version: 1,
        pid: 1,
        build: "old".to_owned(),
        proto: 4,
        started_ms: T0 - MIN,
        boot_id: Some(boot_id.to_owned()),
        boot_time_ms: Some(T0 - 60 * MIN),
        clean_exit,
        unclean_starts_ms: window.to_vec(),
        run_dir: None,
        rest: Map::new(),
    }
}

/// Runs successive unclean starts (each a crash right after its commit, the first after an unclean run of the
/// same boot) and returns their classes.
fn crash_series(starts: &[(u64, &str, u64)]) -> Vec<StartClass> {
    let mut last = Some(prev(false, starts[0].1, &[]));
    starts
        .iter()
        .map(|&(now, id, booted)| {
            let facts = facts(now, boot(id, booted));
            let (class, window) = classify(last.as_ref(), &facts.boot, now);
            last = Some(CoreRecord::next(last.as_ref(), &facts, window));
            class
        })
        .collect()
}

#[test]
fn start_class_table() {
    let a = boot("A", T0 - 60 * MIN);
    // First start ever: clean, empty window.
    assert_eq!(classify(None, &a, T0), (StartClass::Clean, vec![]));
    // clean_exit:true → clean; nothing is added, recent entries are kept, old ones dropped.
    let p = prev(true, "A", &[T0 - 6 * MIN, T0 - MIN]);
    assert_eq!(classify(Some(&p), &a, T0), (StartClass::Clean, vec![T0 - MIN]));
    // A clean previous run is clean even after a reboot, but its processes are gone.
    assert_eq!(classify(Some(&p), &boot("B", T0 - MIN), T0).0, StartClass::Clean);
    assert_eq!(
        (rebooted(&p, Some("B")), rebooted(&p, Some("A")), rebooted(&p, None)),
        (true, false, false)
    );
    // Unclean, same boot → crash; this start joins the window.
    let p = prev(false, "A", &[]);
    assert_eq!(classify(Some(&p), &a, T0), (StartClass::Crash, vec![T0]));
    // ±60 s clock skew with an equal boot id is never reboot.
    for now in [T0 - MIN, T0 + MIN] {
        assert_eq!(classify(Some(&p), &a, now).0, StartClass::Crash);
        assert_eq!(classify(Some(&prev(true, "A", &[])), &a, now).0, StartClass::Clean);
    }
    // A different boot id is reboot with identical clocks.
    assert_eq!(
        classify(Some(&p), &boot("B", T0 - 60 * MIN), T0),
        (StartClass::Reboot, vec![T0])
    );
    // An unknown boot id on either side never reads as a reboot.
    let unknown = BootFacts::default();
    assert_eq!(classify(Some(&p), &unknown, T0).0, StartClass::Crash);
    let mut no_id = p;
    no_id.boot_id = None;
    assert_eq!(classify(Some(&no_id), &a, T0).0, StartClass::Crash);
    // 2 earlier unclean starts within 5 min → crash_loop on the third.
    let p = prev(false, "A", &[T0 - 2 * MIN, T0 - MIN]);
    assert_eq!(
        classify(Some(&p), &a, T0),
        (StartClass::CrashLoop, vec![T0 - 2 * MIN, T0 - MIN, T0])
    );
    // Exactly 5 min is inside the window, 5 min + 1 ms is not.
    let p = prev(false, "A", &[T0 - 5 * MIN, T0 - MIN]);
    assert_eq!(classify(Some(&p), &a, T0).0, StartClass::CrashLoop);
    let p = prev(false, "A", &[T0 - 5 * MIN - 1, T0 - MIN]);
    assert_eq!(classify(Some(&p), &a, T0), (StartClass::Crash, vec![T0 - MIN, T0]));
}

#[test]
fn crash_loop_survives_a_reboot_classification() {
    let booted = T0 + 30_000;
    // Boot changes between the 2nd and 3rd start, all three after the new boot's time: crash_loop.
    let classes = crash_series(&[
        (T0 + 40_000, "A", T0 - 60 * MIN),
        (T0 + 50_000, "A", T0 - 60 * MIN),
        (T0 + 60_000, "B", booted),
    ]);
    assert_eq!(
        classes,
        vec![StartClass::Crash, StartClass::Crash, StartClass::CrashLoop]
    );
    // The middle start is the reboot: still a loop on the third.
    let classes = crash_series(&[
        (T0 + 40_000, "A", booted),
        (T0 + 50_000, "B", booted),
        (T0 + 60_000, "B", booted),
    ]);
    assert_eq!(
        classes,
        vec![StartClass::Crash, StartClass::Reboot, StartClass::CrashLoop]
    );
    // A reboot drops the entries older than the boot: two crashes before it do not count.
    let classes = crash_series(&[
        (T0, "A", T0 - 60 * MIN),
        (T0 + 10_000, "A", T0 - 60 * MIN),
        (T0 + 60_000, "B", T0 + 50_000),
    ]);
    assert_eq!(classes, vec![StartClass::Crash, StartClass::Crash, StartClass::Reboot]);
    // An unknown boot time prunes nothing.
    let p = prev(false, "A", &[T0 - 2 * MIN, T0 - MIN]);
    let b = BootFacts {
        id: Some("B".to_owned()),
        time_ms: None,
    };
    assert_eq!(classify(Some(&p), &b, T0).0, StartClass::CrashLoop);
    // Spread over 5 min + 1 s: no loop.
    let classes = crash_series(&[(T0, "A", 0), (T0 + 2 * MIN, "A", 0), (T0 + 5 * MIN + 1_000, "A", 0)]);
    assert_eq!(classes, vec![StartClass::Crash, StartClass::Crash, StartClass::Crash]);
}

#[test]
fn window_keeps_only_the_newest_entries() {
    let a = boot("A", 0);
    let p = prev(false, "A", &[T0 - 4 * MIN, T0 - 3 * MIN, T0 - 2 * MIN, T0 - MIN]);
    let (class, window) = classify(Some(&p), &a, T0);
    assert_eq!(class, StartClass::CrashLoop);
    assert_eq!(window, vec![T0 - 2 * MIN, T0 - MIN, T0]);
    // Entries from a clock that later went back stay counted.
    let p = prev(false, "A", &[T0 + MIN, T0 + 2 * MIN]);
    assert_eq!(classify(Some(&p), &a, T0).0, StartClass::CrashLoop);
}

#[test]
fn next_record_marks_unclean_and_keeps_foreign_keys() {
    let mut p = prev(true, "A", &[]);
    p.rest.insert("settings".to_owned(), json!({"shell":"auto"}));
    let f = facts(T0, boot("B", T0 - 5));
    let next = CoreRecord::next(Some(&p), &f, vec![T0]);
    let doc = serde_json::to_value(&next).unwrap();
    assert_eq!(
        doc,
        json!({"version":1,"pid":4242,"build":"0.4.0+1a2b3c4d","proto":4,"started_ms":T0,"boot_id":"B",
               "boot_time_ms":T0 - 5,"clean_exit":false,"unclean_starts_ms":[T0],"run_dir":"/run/zk","settings":{"shell":"auto"}})
    );
    assert_eq!(serde_json::from_value::<CoreRecord>(doc).unwrap(), next);
    assert!(CoreRecord::next(None, &f, vec![]).rest.is_empty());
}

fn rec(n: u32, state: TermState, retry: Option<Retry>) -> TerminalRec {
    TerminalRec {
        input_left: None,
        id: TerminalId::from_u32(n),
        worktree: EnvPath("/w".to_owned()),
        kind: TermKind::Shell,
        argv: Vec::new(),
        start_cwd: EnvPath("/w".to_owned()),
        last_cwd: None,
        title_user: None,
        size: (80, 24),
        state,
        status: Default::default(),
        created_by: Creator::App,
        pid_start: None,
        retry,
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

#[test]
fn reconcile_persisted_states() {
    let stopped = |r: &str| TermState::Stopped { reason: r.to_owned() };
    let exhausted = Some(Retry {
        failures: 5,
        next_at_ms: 0,
        eligible: false,
    });
    let eligible = Some(Retry {
        failures: 2,
        next_at_ms: 9,
        eligible: true,
    });
    let table = [
        (TermState::Running, None, Some(TermState::Lost)),
        (TermState::Pending, None, Some(TermState::Lost)),
        (TermState::Backoff, eligible.clone(), Some(TermState::Lost)),
        (TermState::Backoff, exhausted.clone(), Some(stopped(RESUME_FAILED))),
        (TermState::Pending, exhausted.clone(), Some(stopped(RESUME_FAILED))),
        (TermState::Running, eligible, Some(TermState::Lost)),
        (TermState::Exited { code: Some(0) }, None, None),
        (TermState::Exited { code: None }, exhausted, None),
        (stopped("user"), None, None),
        (TermState::Lost, None, None),
    ];
    for (state, retry, want) in table {
        assert_eq!(reconcile_state(&rec(1, state.clone(), retry), false), want, "{state:?}");
    }
}

#[test]
fn a_held_running_record_stays_running_and_nothing_else_changes() {
    assert_eq!(reconcile_state(&rec(1, TermState::Running, None), true), None);
    let exhausted = Some(Retry {
        failures: 5,
        next_at_ms: 0,
        eligible: false,
    });
    assert_eq!(reconcile_state(&rec(1, TermState::Running, exhausted), true), None);
    assert_eq!(
        reconcile_state(&rec(1, TermState::Pending, None), true),
        Some(TermState::Lost),
        "only a running program is held"
    );
    assert_eq!(reconcile_state(&rec(1, TermState::Lost, None), true), None);
}

/// Recording start IO with a fake PTY spawner.
#[derive(Default)]
struct Recorder {
    log: Vec<String>,
    prev: Option<CoreRecord>,
    fail: Option<Step>,
}

impl Recorder {
    fn step(&mut self, step: Step, name: &str) -> Result<(), String> {
        if self.fail == Some(step) {
            self.log.push(format!("{name} failed"));
            return Err(format!("{name} broke"));
        }
        self.log.push(name.to_owned());
        Ok(())
    }

    fn spawn(&mut self) {
        self.log.push("spawn".to_owned());
    }
}

impl StartIo for Recorder {
    type Bound = &'static str;
    fn read_core(&mut self) -> Result<Option<CoreRecord>, String> {
        self.step(Step::ReadCore, "read core.json")?;
        Ok(self.prev.clone())
    }
    fn read_records(&mut self) -> Result<(), String> {
        self.step(Step::ReadRecords, "read workspace.json")
    }
    fn take_over(&mut self, previous: Option<&CoreRecord>) -> Result<(), String> {
        assert_eq!(previous, self.prev.as_ref());
        self.step(Step::TakeOver, "take over holders")
    }
    fn commit_core(&mut self, record: &CoreRecord) -> Result<(), String> {
        self.step(Step::CommitCore, "begin commit core.json")?;
        self.log.push(format!(
            "commit core.json clean_exit={} window={:?} returned",
            record.clean_exit, record.unclean_starts_ms
        ));
        Ok(())
    }
    fn reconcile(&mut self) -> Result<(), String> {
        self.step(Step::Reconcile, "reconcile")
    }
    fn bind(&mut self, core: &CoreRecord, class: StartClass) -> Result<&'static str, String> {
        self.step(Step::Bind, "bind")?;
        self.log.push(format!("bound as {class:?} pid {}", core.pid));
        Ok("listener")
    }
    fn plan_resume(&mut self, bound: &&'static str, safe_mode: bool) -> Result<(), String> {
        self.step(Step::Resume, &format!("plan resume on {bound} safe_mode={safe_mode}"))
    }
    fn serve(&mut self, bound: &mut &'static str) -> Result<(), String> {
        self.step(Step::Serve, "serve")?;
        *bound = "serving";
        Ok(())
    }
}

#[test]
fn marker_committed_before_any_spawn() {
    let mut io = Recorder {
        prev: Some(prev(false, "A", &[T0 - MIN])),
        ..Recorder::default()
    };
    let f = facts(T0, boot("A", 0));
    let started = start(&mut io, &f).unwrap();
    if !started.safe_mode {
        io.spawn();
    }
    assert_eq!(
        io.log,
        vec![
            "read core.json".to_owned(),
            "read workspace.json".to_owned(),
            "take over holders".to_owned(),
            "begin commit core.json".to_owned(),
            format!("commit core.json clean_exit=false window={:?} returned", [T0 - MIN, T0]),
            "reconcile".to_owned(),
            "bind".to_owned(),
            "bound as Crash pid 4242".to_owned(),
            // The resume plan is committed before any request is served: none can interleave with it.
            "plan resume on listener safe_mode=false".to_owned(),
            "serve".to_owned(),
            "spawn".to_owned(),
        ]
    );
    assert_eq!(
        (started.class, started.safe_mode, started.bound),
        (StartClass::Crash, false, "serving")
    );
    assert_eq!(started.core.pid, 4242);
    assert!(!started.core.clean_exit);

    // A failed step stops the start there: nothing after it runs. A holder that cannot be taken over stops it
    // before anything is written.
    for (step, after) in [
        (Step::ReadCore, 1),
        (Step::ReadRecords, 2),
        (Step::TakeOver, 3),
        (Step::CommitCore, 4),
        (Step::Reconcile, 6),
        (Step::Bind, 7),
        (Step::Resume, 9),
        (Step::Serve, 10),
    ] {
        let mut io = Recorder {
            fail: Some(step),
            ..Recorder::default()
        };
        let err = start(&mut io, &f).unwrap_err();
        assert_eq!(err.step, step);
        assert!(err.message.ends_with("broke"), "{}", err.message);
        assert_eq!(io.log.len(), after, "{step:?}: {:?}", io.log);
        assert!(io.log.last().unwrap().ends_with("failed"));
    }
}

#[test]
fn crash_loop_start_is_safe_mode() {
    let mut io = Recorder {
        prev: Some(prev(false, "A", &[T0 - 2 * MIN, T0 - MIN])),
        ..Recorder::default()
    };
    let started = start(&mut io, &facts(T0, boot("A", 0))).unwrap();
    assert_eq!((started.class, started.safe_mode), (StartClass::CrashLoop, true));
    assert!(
        io.log.contains(&"plan resume on listener safe_mode=true".to_owned()),
        "{:?}",
        io.log
    );
    let mut io = Recorder::default();
    let started = start(&mut io, &facts(T0, boot("A", 0))).unwrap();
    assert_eq!((started.class, started.safe_mode), (StartClass::Clean, false));
    assert!(started.core.unclean_starts_ms.is_empty());
}
