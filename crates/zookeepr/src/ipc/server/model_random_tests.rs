//! The rule of `workspace.json` under random changes, failing writes and timers: the file holds what the model
//! holds, or a timer is armed that writes it, no later than its kind of change may wait.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};

use zookeepr_proto::model::EnvId;

use super::flush_tests::{file, record, says};
use super::*;
use crate::core::timer::Cmd;
use crate::git::search::Search;
use crate::ipc::clock::DaemonClock;
use crate::ipc::hub::{Deadline, IdleHook};
use crate::model::Workspace;
use crate::store::memfs::MemFs;
use crate::store::{Clock, DEBOUNCE_MS, Env, to_bytes};

const TERMINALS: u32 = 3;
const MESSAGE_MS: u64 = 60_000;
/// A publication has fewer file operations.
const OPS: u64 = 12;

/// A clock that goes on whenever somebody looks at it.
struct Ticking {
    now: AtomicU64,
    tick: u64,
}

impl Clock for Ticking {
    fn mono_ms(&self) -> u64 {
        self.now.fetch_add(self.tick, Ordering::SeqCst)
    }
    fn unix_secs(&self) -> u64 {
        0
    }
}

/// Small and seeded: a failure names its walk.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

struct Walk {
    model: Model,
    fs: Arc<MemFs>,
    clock: Arc<Ticking>,
    told: Receiver<Cmd<Deadline>>,
    /// When the timer thread fires.
    timer: Option<u64>,
    /// By when the file has to be written, while it is behind.
    due: Option<u64>,
    dice: Dice,
    steps: Vec<String>,
}

impl Walk {
    fn new(seed: u64) -> Walk {
        let fs = MemFs::new();
        let clock = Arc::new(Ticking {
            now: AtomicU64::new(1),
            tick: seed % 3,
        });
        let mut ws = Workspace::new(EnvId::Native, false);
        ws.terminals = (1..=TERMINALS).map(record).collect();
        fs.put(&file(), &to_bytes(&ws).unwrap());
        let env = Env {
            fs: fs.clone(),
            clock: clock.clone(),
            pid: 77,
        };
        let ids: Box<dyn FnMut() -> u32 + Send> = Box::new(|| 7);
        let (projects, _) = Service::open(env, file(), EnvId::Native, false, ids).unwrap();
        let (timer, told) = mpsc::channel();
        let hook = IdleHook {
            clock: Arc::new(DaemonClock::virtual_at(0)),
            timer,
        };
        let model = Model::new(
            Arc::new(Hub::with_idle(hook, 1, 0)),
            Arc::new(Git::new(Search::new(None, false, Box::new(|| None)), true)),
        );
        *model.lock() = Some(projects);
        Walk {
            model,
            fs,
            clock,
            told,
            timer: None,
            due: None,
            dice: Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
            steps: Vec::new(),
        }
    }

    fn now(&self) -> u64 {
        self.clock.now.load(Ordering::SeqCst)
    }

    fn word(&self, id: &TermId) -> Option<Word> {
        let guard = self.model.lock();
        let mut all = guard.as_ref().unwrap().workspace().terminals.iter();
        all.find(|rec| rec.id == *id).unwrap().status.word
    }

    fn in_file(&self) -> bool {
        let guard = self.model.lock();
        let bytes = to_bytes(guard.as_ref().unwrap().workspace()).unwrap();
        self.fs.get(Path::new(&file())) == Some(bytes)
    }

    /// The timer thread's commands so far.
    fn listen(&mut self) {
        for cmd in self.told.try_iter() {
            if let Cmd::Arm(Deadline::Flush(WORKSPACE_FLUSH), wait) = cmd {
                self.timer = Some(self.clock.now.load(Ordering::SeqCst) + wait);
            }
        }
    }

    fn fire(&mut self) {
        self.timer = None;
        self.model.flush_due();
    }

    fn step(&mut self) {
        let id = TermId::from_u32(1 + self.dice.below(u64::from(TERMINALS)) as u32);
        let n = self.dice.below(1_000);
        if self.dice.below(3) == 0 {
            let op = self.dice.below(OPS) as usize;
            self.fs.err_at_op(self.fs.ops() + op);
            self.steps.push(format!("fault in {op}"));
        }
        let was = self.word(&id);
        let mut may_wait = MESSAGE_MS;
        let what = self.dice.below(7);
        self.steps.push(format!("{what} {id} {n} at {}", self.now()));
        match what {
            0 => {
                let word = [Word::Working, Word::Blocked, Word::Done][n as usize % 3];
                if was != Some(word) {
                    may_wait = DEBOUNCE_MS;
                }
                self.model.set_status(&id, &says(word, "x"));
            }
            1 => {
                let says = AgentStatus {
                    word: was,
                    msg: Some(n.to_string()),
                    ..AgentStatus::default()
                };
                self.model.set_status(&id, &says);
            }
            2 => {
                may_wait = DEBOUNCE_MS;
                self.model.set_cwd(&id, &format!("/r/{n}"));
            }
            3 => drop(self.model.update(&id, &mut |rec| rec.quiet = !rec.quiet)),
            // As the git refresh does: on the model itself.
            4 => {
                let mut guard = self.model.lock();
                let _ = guard
                    .as_mut()
                    .unwrap()
                    .update_terminal(&id, |rec| rec.size = (n as u16, 24));
            }
            5 => {
                // Sleeps, but not past the timer.
                let to = self.now() + n;
                let to = self.timer.map_or(to, |at| to.min(at));
                self.clock.now.fetch_max(to, Ordering::SeqCst);
            }
            _ => {
                if let Some(at) = self.timer {
                    // As much as a ms early: the timer thread's clock is not the writer's.
                    self.clock.now.fetch_max(at.saturating_sub(1), Ordering::SeqCst);
                    self.fire();
                }
            }
        }
        self.listen();
        if self.timer.is_some_and(|at| at <= self.now()) {
            self.fire();
            self.listen();
        }
        self.check(may_wait);
    }

    fn check(&mut self, may_wait: u64) {
        if self.in_file() {
            self.due = None;
            return;
        }
        let latest = self.now() + may_wait;
        let due = self.due.get_or_insert(latest);
        *due = (*due).min(latest).max(self.clock.now.load(Ordering::SeqCst));
        // A write that fails is tried again after another window.
        let allowed = *due + DEBOUNCE_MS;
        assert!(
            self.timer.is_some_and(|at| at <= allowed),
            "behind until {allowed}, timer {:?}: {:#?}",
            self.timer,
            self.steps
        );
    }

    /// The core's end, whose write may fail once.
    fn close(mut self) {
        let projects = self.model.lock().take().unwrap();
        self.fs.err_at_op(self.fs.ops() + self.dice.below(OPS) as usize);
        if projects.flush().is_err() {
            projects.flush().unwrap();
        }
        let bytes = to_bytes(projects.workspace()).unwrap();
        assert_eq!(self.fs.get(Path::new(&file())), Some(bytes), "{:#?}", self.steps);
    }
}

#[test]
fn every_change_is_in_the_file_or_has_its_timer() {
    for seed in 1..=400 {
        let mut walk = Walk::new(seed);
        for _ in 0..40 {
            walk.step();
        }
        walk.close();
    }
}
