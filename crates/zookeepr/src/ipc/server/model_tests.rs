//! What waits for its time in the workspace always has a timer that writes it.

use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use zookeepr_proto::model::{Creator, EnvId, TermKind};
use zookeepr_proto::terminal::TerminalPutPart;

use super::*;
use crate::core::timer::Cmd;
use crate::git::search::Search;
use crate::ipc::clock::DaemonClock;
use crate::ipc::hub::{Deadline, IdleHook};
use crate::model::Workspace;
use crate::store::memfs::{ManualClock, MemFs, env};
use crate::store::{DEBOUNCE_MS, to_bytes};
use crate::term::Facts;
use crate::term::registry::Terminals;

const ROUNDS: u32 = 300;
const TERMINALS: u32 = 6;
/// Longer than anything waits.
const LONG_MS: u64 = 60_000;

/// The model of [`TERMINALS`] terminals on a clock the test moves, its file and what the timer thread is told.
struct Fixture {
    model: Model,
    fs: Arc<MemFs>,
    clock: Arc<ManualClock>,
    timer: Mutex<Receiver<Cmd<Deadline>>>,
}

pub(super) fn file() -> PathBuf {
    PathBuf::from("/s/workspace.json")
}

fn fixture() -> Fixture {
    let (fs, clock) = (MemFs::new(), ManualClock::new(0));
    let mut ws = Workspace::new(EnvId::Native, false);
    ws.terminals = (1..=TERMINALS).map(record).collect();
    fs.put(&file(), &to_bytes(&ws).unwrap());
    let ids: Box<dyn FnMut() -> u32 + Send> = Box::new(|| 7);
    let (projects, _) = Service::open(env(&fs, &clock), file(), EnvId::Native, false, ids).unwrap();
    let (send, timer) = mpsc::channel();
    let hook = IdleHook {
        clock: Arc::new(DaemonClock::virtual_at(0)),
        timer: send,
    };
    let model = Model::new(
        Arc::new(Hub::with_idle(hook, 1, 0)),
        Arc::new(Git::new(Search::new(None, false, Box::new(|| None)), true)),
    );
    *model.lock() = Some(projects);
    Fixture {
        model,
        fs,
        clock,
        timer: Mutex::new(timer),
    }
}

pub(super) fn record(n: u32) -> TerminalRec {
    let dir = EnvPath("/r".to_owned());
    TerminalRec {
        input_left: None,
        id: TermId::from_u32(n),
        worktree: dir.clone(),
        kind: TermKind::Shell,
        argv: Vec::new(),
        start_cwd: dir,
        last_cwd: None,
        title_user: None,
        size: (80, 24),
        state: TermState::Running,
        status: AgentStatus::default(),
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

pub(super) fn says(word: Word, msg: &str) -> AgentStatus {
    AgentStatus {
        word: Some(word),
        msg: Some(msg.to_owned()),
        ..AgentStatus::default()
    }
}

impl Fixture {
    fn report(&self, n: u32, word: Word, msg: &str) {
        self.model.set_status(&TermId::from_u32(n), &says(word, msg));
    }

    /// How long the timer thread waits after what it was told so far, if it was told anything.
    fn armed(&self) -> Option<u64> {
        let timer = self.timer.lock().unwrap();
        let arms = timer.try_iter().filter_map(|cmd| match cmd {
            Cmd::Arm(Deadline::Flush(WORKSPACE_FLUSH), at) => Some(at),
            _ => None,
        });
        arms.last()
    }

    fn write_all(&self) {
        self.clock.advance_ms(LONG_MS);
        self.model.flush_due();
        self.timer.lock().unwrap().try_iter().for_each(drop);
    }

    fn stored(&self, n: usize) -> Option<Word> {
        let doc: Workspace = serde_json::from_slice(&self.fs.get(Path::new(&file())).unwrap()).unwrap();
        doc.terminals[n - 1].status.word
    }
}

/// The timer thread writes what is due while a terminal reports a new result.
#[test]
fn a_result_beside_a_write_is_written_or_waits_for_its_own() {
    let f = fixture();
    for round in 0..ROUNDS {
        f.report(1, Word::Working, "");
        f.clock.advance_ms(DEBOUNCE_MS);
        f.timer.lock().unwrap().try_iter().for_each(drop);
        let gate = Barrier::new(2);
        thread::scope(|s| {
            s.spawn(|| {
                gate.wait();
                f.model.flush_due();
            });
            s.spawn(|| {
                gate.wait();
                f.report(2, Word::Done, "");
            });
        });
        assert!(f.stored(2) == Some(Word::Done) || f.armed().is_some(), "round {round}");
        f.report(1, Word::Done, "");
        f.report(2, Word::Working, "");
        f.write_all();
    }
}

/// Terminals report at once: a message's long wait never takes the place of a result's short one.
#[test]
fn messages_beside_a_result_leave_its_timer() {
    let f = fixture();
    (1..=TERMINALS).for_each(|n| f.report(n, Word::Working, ""));
    f.write_all();
    for round in 0..ROUNDS {
        let gate = Barrier::new(TERMINALS as usize);
        thread::scope(|s| {
            for n in 1..=TERMINALS {
                let (f, gate) = (&f, &gate);
                s.spawn(move || {
                    let word = if n == 1 && round % 2 == 0 {
                        Word::Done
                    } else {
                        Word::Working
                    };
                    let msg = if n == 1 { String::new() } else { round.to_string() };
                    gate.wait();
                    f.report(n, word, &msg);
                });
            }
        });
        let wait = f.armed().unwrap();
        assert!(wait <= DEBOUNCE_MS, "round {round}: {wait}");
        f.write_all();
    }
}

/// A write that fails is tried again, and what a failed durable change leaves waiting has its timer.
#[test]
fn a_failed_write_has_a_timer() {
    let f = fixture();
    f.report(1, Word::Working, "");
    f.write_all();
    f.report(1, Word::Working, "a");
    f.armed();
    f.fs.err_at_op(f.fs.ops());
    assert!(
        f.model
            .update(&TermId::from_u32(2), &mut |rec| rec.quiet = true)
            .is_err()
    );
    assert!(f.armed().is_some_and(|wait| wait <= DEBOUNCE_MS));
    f.report(1, Word::Done, "");
    f.clock.advance_ms(DEBOUNCE_MS);
    f.fs.err_at_op(f.fs.ops());
    f.armed();
    f.model.flush_due();
    assert_eq!(f.stored(1), Some(Word::Working));
    assert!(f.armed().is_some_and(|wait| wait <= 2 * DEBOUNCE_MS));
    f.write_all();
    assert_eq!((f.stored(1), f.armed()), (Some(Word::Done), None));
}

/// AC-SSH-64: a part of an upload that the core took before it began to end finds its terminal after the drain took the
/// model: the app hears that the connection ended, never that there is no such terminal.
#[test]
fn an_upload_under_way_finds_its_terminal_once_the_drain_took_the_model() {
    let Fixture { model, .. } = fixture();
    let (hub, model) = (Arc::clone(&model.hub), Arc::new(model));
    let root = std::env::temp_dir().join(format!("zk-drain-files-{}", std::process::id()));
    let facts = Facts {
        env: EnvId::Native,
        home: std::env::temp_dir(),
        socket: PathBuf::from("/nonexistent/core.sock"),
        bin_dir: PathBuf::new(),
        shell_dir: None,
        probe: None,
        persistence: zookeepr_proto::handshake::Persistence::Durable.into(),
        resume: None,
        files: Some(root.clone()),
    };
    let terms = Terminals::new(hub, facts, Arc::clone(&model) as Arc<dyn Records>);
    let part = |id: u32, total: Option<u64>| TerminalPutPart {
        id: TermId::from_u32(id),
        total,
        name: total.map(|_| "a.png".to_owned()),
        data: "aGk=".to_owned(),
        last: false,
    };
    let (first, unknown) = (part(1, Some(6)), part(TERMINALS + 1, Some(6)));
    let [of_first, of_unknown] = [&first, &unknown].map(|part| terms.upload_of(1, part));
    assert!(terms.put_part(1, of_first.clone(), &first).is_ok());
    let taken = model.take().expect("the drain takes it");
    assert!(terms.put_part(1, of_first, &part(1, None)).is_ok());
    let refused = terms.put_part(1, of_unknown, &unknown).expect_err("no such terminal");
    assert_eq!(refused.code, ErrorCode::TerminalNotFound);
    assert_eq!(model.terminals(), taken.workspace().terminals);
    drop(terms);
    let _ = std::fs::remove_dir_all(&root);
}
