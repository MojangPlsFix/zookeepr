//! Terminals a PTY holder keeps across core restarts (PLAN §PTY holder): a starting core adopts the ones whose
//! record is running, a holder that dies leaves its terminals lost for auto-resume, and a planned restart hands every
//! screen and pending input over.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, TermKind, TermState, Word};
use zookeepr_proto::msg::{Display, Settings, TerminalKind};
use zookeepr_proto::terminal::CommandState;
use zookeepr_vt::Hooks;

use super::report::{self, Report};
use super::{
    Entry, Info, PROC, Session, Sink, Terminals, VtEvent, colors, flush_due, lock, owned, program, program_name,
};
use crate::agent::harness::{Harness, captures_session};
use crate::agent::options;
use crate::agent::relaunch_sys;
use crate::core::holder::{self as rules, Adopt};
use crate::core::holder_proto::Screen;
use crate::ipc::holder::link::Held;
use crate::pty::{self, Foreground, Processes};
use crate::status::attention::Marks;
use crate::term::own_marks::OwnMarks;

/// How long a handover waits for the sessions' queued input to reach the holder.
const INPUT_DRAIN: Duration = Duration::from_secs(2);

/// The harness of the agent that reported `status` in a shell and whose session nobody told, while its program is the one in
/// front of the shell (`front`, read only when the status names an agent: on Windows it lists every process). The
/// program is the harness's own or node or bun running its script (an npm shim). An agent that ended while no core ran
/// is none, and the status it left is no other's.
pub(super) fn still_in_front(status: &AgentStatus, front: impl FnOnce() -> Option<Foreground>) -> Option<String> {
    let harness = status.app.as_deref().and_then(Harness::from_app)?;
    let front = front()?;
    let runs = harness.is_program(&front.comm) || options::arguments(harness, &front.cmdline).is_some();
    runs.then(|| harness.key().to_owned())
}

/// Whether the agent of `status` took a turn, by what a core that crashed left.
fn took_a_turn(status: &AgentStatus) -> bool {
    match status.word {
        Some(Word::Working) => true,
        Some(Word::Blocked) => !status.asked_first,
        _ => status.result().is_some(),
    }
}

impl Terminals {
    /// Adopts `held` at the daemon start when its record is running (it shows again with the program it runs, its
    /// screen rebuilt as [`Held::replay`] says; `safe_mode` replays no tail); otherwise it is killed and released.
    /// A resume launch it came from has recovered ([`rules::settle_adopted`]). An adoption that fails applies the end
    /// the holder reported, if it did, by the ordinary exit rules; with the holder dead it leaves the terminal lost,
    /// for the start's auto-resume to plan. Otherwise the program still runs in its holder: the error stops the
    /// start, which must not run it a second time.
    pub fn adopt(
        &self,
        held: Held,
        settings: &Settings,
        display: Option<&Display>,
        safe_mode: bool,
    ) -> Result<(), String> {
        let rec = held.name.parse::<TerminalId>().ok().and_then(|id| self.persisted(&id));
        let Some(mut rec) = rec.filter(|rec| rules::adopt(Some(&rec.state)) == Adopt::Adopt) else {
            tracing::info!(terminal = %held.name, "held terminal has no running record; ending it");
            held.discard();
            return Ok(());
        };
        let id = rec.id.clone();
        // A record without its run's identity (an earlier Windows build kept none) takes the held program's while
        // its holder says it runs: a later loss resumes only the records of the run the terminal record names.
        let identity = rec
            .pid_start
            .is_none()
            .then(|| program::run(held.pid))
            .flatten()
            .filter(|_| held.end().get().is_none());
        if (rules::settle_adopted(&mut rec) || identity.is_some())
            && let Err(err) = self.records.update(&id, &mut |stored| {
                rules::settle_adopted(stored);
                stored.pid_start = stored.pid_start.or(identity);
            })
        {
            tracing::warn!(terminal = %id, error = %err.message, "cannot update an adopted terminal's record");
        }
        // A command's tab that came back holds a shell: it is one, whatever its record keeps to say the command again.
        let shell = match &rec.kind {
            TermKind::Shell => true,
            TermKind::Command { argv } => !launches(argv, &rec.argv),
            TermKind::Agent { .. } | TermKind::Unknown => false,
        };
        let (program, harness) = match &rec.kind {
            TermKind::Agent { harness, .. } => (harness.clone(), Some(harness.clone())),
            _ => {
                let argv: Vec<OsString> = rec.argv.iter().map(OsString::from).collect();
                (
                    program_name(&argv),
                    match &rec.typed_agent {
                        Some(typed) => Some(typed.harness.clone()),
                        None if shell => still_in_front(&rec.status, || {
                            pty::foreground_of(held.pid, Path::new(PROC), &Processes::default()).ok()
                        }),
                        None => None,
                    },
                )
            }
        };
        // A shell adopted without its hand-typed agent runs no harness its status may still name (a
        // record from before the prompt's return cleared it): that status goes (Agent decisions 2026-12-20).
        if shell
            && report::settle(&mut rec.status, false, harness.as_deref(), self.host.wall_ms())
            && let Err(err) = self
                .records
                .update(&id, &mut |stored| stored.status.clone_from(&rec.status))
        {
            tracing::warn!(terminal = %id, error = %err.message, "cannot clear an adopted shell's stale status");
        }
        let info = Arc::new(Mutex::new(Info {
            user_title: rec.title_user.clone(),
            label: rec.program.clone(),
            pinned: rec.pinned,
            style: rec.style.clone(),
            vt_title: String::new(),
            console: rec
                .argv
                .first()
                .and_then(|program| pty::console_title(program.as_ref())),
            program,
            cwd: rec.last_cwd.as_ref().unwrap_or(&rec.start_cwd).0.clone(),
            worktree: rec.worktree.0.clone(),
            kind: match rec.kind {
                TermKind::Unknown => TerminalKind::Unknown,
                _ if shell => TerminalKind::Shell,
                _ => TerminalKind::Command,
            },
            harness,
            exit: None,
            state: None,
            removed: false,
            suspended: false,
            flush: None,
            status: rec.status.clone(),
            marks: Marks {
                quiet: rec.quiet,
                unread_hold: rec.unread_hold,
                attention_ms: None,
            },
            last_active_ms: self.host.wall_ms(),
            command: None,
            typed: rec.typed_agent.clone(),
            sessions: u32::from(rec.typed_agent.is_some() || super::records::holds_session(&rec.kind)),
            prompt_back: false,
            held: Vec::new(),
        }));
        let key = {
            let mut inner = self.lock();
            inner.last_key += 1;
            inner.last_key
        };
        let captures = matches!(&rec.kind, TermKind::Agent { harness, .. } if captures_session(harness));
        let program = program::adopt(&self.facts, &id, captures, held.pid);
        let sink = Arc::new(Report {
            key,
            info: Arc::clone(&info),
            host: Arc::clone(&self.host),
            records: Arc::clone(&self.records),
            running: Arc::clone(&self.running),
            facts: self.facts.clone(),
            watch: self.watch.get().cloned(),
            program: program.clone(),
            told: Arc::clone(&self.told),
            signals: OnceLock::new(),
            own_marks: Mutex::new(OwnMarks::adopted()),
        });
        self.running.fetch_add(1, Ordering::AcqRel);
        let quiet = Arc::new(AtomicBool::new(false));
        let hooks = Hooks::new().on_program_status({
            let (sink, id, quiet) = (Arc::clone(&sink), id.clone(), Arc::clone(&quiet));
            move |status| {
                if !quiet.load(Ordering::Acquire) {
                    sink.event(&id, VtEvent::Status(owned(status)));
                }
            }
        });
        // Reports in old output rebuilt quietly were taken by an earlier core; the gap's are new.
        let hooks = match &program {
            Some(watch) => watch.hooks(hooks, Arc::clone(&sink), id.clone(), Some(Arc::clone(&quiet))),
            None => hooks,
        };
        let as_sink = Arc::clone(&sink) as Arc<dyn Sink>;
        let end = held.end();
        let session = match Session::adopt(id.clone(), held, settings.scrollback, hooks, as_sink, quiet, safe_mode) {
            Ok(session) => session,
            Err(err) => {
                // A holder that ended meanwhile is judged on its own.
                if err.kind() == io::ErrorKind::NotConnected {
                    tracing::warn!(terminal = %id, %err, "a held terminal ended with its holder");
                } else {
                    tracing::error!(terminal = %id, %err, "cannot adopt a held terminal");
                }
                if let Some(exit) = end.get() {
                    // It ended on its own: that end counts as any other does, the live count with it.
                    sink.exited(&id, *exit);
                    return Ok(());
                }
                self.running.fetch_sub(1, Ordering::AcqRel);
                // Another terminal's change may have recorded the count with this one in it.
                self.host.set_live(&self.running);
                if err.kind() == io::ErrorKind::NotConnected {
                    self.mark_lost(&[id.as_str().to_owned()]);
                    return Ok(());
                }
                return Err(format!(
                    "cannot adopt terminal {id} ({err}); its program runs on in the PTY holder. Try again"
                ));
            }
        };
        let _ = sink.signals.set(Arc::clone(session.signals()));
        // As the core before left it.
        let shell_waits =
            rec.kind == TermKind::Shell && session.foreground(Path::new(PROC), &Processes::default()).is_none();
        let reads = super::send::reads(&lock(&info));
        let worked = took_a_turn(&rec.status);
        session.signals().restore(
            &session.vt(),
            reads,
            rec.input_left,
            worked,
            shell_waits,
            self.host.wall_ms(),
        );
        // How an earlier one ended is not known any more.
        let running = session.signals().lock().commands.running();
        lock(&info).command = running.then_some(CommandState::Running);
        self.host.set_live(&self.running);
        if let Some(display) = display
            && let Err(err) = session.vt().set_colors(&colors(display))
        {
            tracing::warn!(terminal = %id, %err, "cannot apply the display colours");
        }
        tracing::info!(terminal = %id, pid = session.pid(), "adopted a held terminal");
        let entry = Arc::new(Entry {
            key,
            id,
            session,
            info,
            program,
            seen: Default::default(),
        });
        self.insert(Arc::clone(&entry));
        report::publish(&*self.host, &entry.id, &lock(&entry.info), &self.facts);
        flush_due(&entry, Some(Instant::now()));
        Ok(())
    }

    /// Terminals `names` were lost (with their PTY holder, or in a failed adoption): their running records become
    /// `lost` (durably), their turns over, before any session of theirs ends, so that end keeps the state and
    /// auto-resume plans them.
    pub fn mark_lost(&self, names: &[String]) {
        for name in names {
            let Ok(id) = name.parse::<TerminalId>() else { continue };
            let marked = self.records.update(&id, &mut |rec| {
                if rec.state == TermState::Running {
                    super::told::lose(rec);
                }
            });
            if let Err(err) = marked {
                tracing::error!(terminal = %id, error = %err.message, "cannot record a lost terminal");
            }
        }
    }

    /// At the start, once the held terminals were adopted and before anything resumes: removes the launch files no
    /// live terminal needs. An adopted shell whose rc file had not run its `__resume` yet keeps its own. What the core
    /// before said of the user's lines goes too: a crash of this one leaves no word of them.
    pub fn sweep_launches(&self) {
        let spent = self.records.update_all(&mut |rec| rec.input_left.take().is_some());
        if let Err(err) = spent {
            tracing::warn!(error = %err.message, "cannot forget the lines of the core before");
        }
        if let Some(resume) = &self.facts.resume {
            let live: Vec<TerminalId> = self.lock().entries.iter().map(|entry| entry.id.clone()).collect();
            relaunch_sys::sweep(&resume.dir, &|terminal| live.iter().any(|id| id.as_str() == terminal));
        }
        // The OSC 7577 records of every terminal that still has a record stay: a lost one resumes from them.
        let known = self.records.terminals();
        program::sweep(&self.facts, &|terminal| {
            known.iter().any(|rec| rec.id.as_str() == terminal)
        });
    }

    /// A planned restart's handover: every session's queued input and replies reach the holder first.
    pub fn drain_input(&self) {
        let deadline = Instant::now() + INPUT_DRAIN;
        let entries = self.lock().entries.clone();
        let mut lines = Vec::new();
        for entry in entries {
            if !entry.session.input_drained(deadline) {
                tracing::warn!(terminal = %entry.id, "input still queued at the handover");
            }
            let reads = super::send::reads(&lock(&entry.info));
            let left = {
                let vt = entry.session.vt();
                let mut state = entry.session.signals().lock();
                state.reads(reads);
                state.left(&vt, self.host.wall_ms())
            };
            lines.push((entry.id.clone(), left));
        }
        let kept = self.records.update_all(&mut |rec| {
            let line = lines.iter().find(|(id, _)| *id == rec.id);
            rec.input_left = line.map(|(_, left)| *left);
            line.is_some()
        });
        if let Err(err) = kept {
            tracing::warn!(error = %err.message, "cannot keep the user's lines");
        }
    }

    /// The exact screen of live terminal `name` for the handover.
    pub fn handover_screen(&self, name: &str) -> Option<Screen> {
        let id = name.parse::<TerminalId>().ok()?;
        let entry = self.find(&id).ok()?;
        entry.session.handover_screen()
    }
}

/// Whether `launched` is `command` as it was started: its program, found on `PATH`, with its arguments.
fn launches(command: &[String], launched: &[String]) -> bool {
    let stem = |argv: &[String]| {
        let file = argv.first().and_then(|program| Path::new(program).file_stem());
        file.map(|stem| stem.to_string_lossy().to_lowercase())
    };
    command.len() == launched.len()
        && command.iter().skip(1).eq(launched.iter().skip(1))
        && stem(command) == stem(launched)
}
