//! A terminal's sink (the registry's `Report`): what the session reports becomes record updates and events.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::{AgentStatus, TermKind, TermState, TerminalRec, Word};
use zookeepr_proto::msg::{EventBody, InputRejected, TerminalInfo, TerminalKind};
use zookeepr_proto::notify::{Attention, ClipboardWrite, CommandEnded};

use super::super::own_marks::OwnMarks;
use super::super::ran::Ran;
use super::super::session::{Mark, Sink, VtEvent};
use super::super::signals::Signals;
use super::super::{Facts, Host, Records, Watch};
use super::told::{self, Told};
use super::{Info, lock, record, upsert};
use crate::agent::harness::{self, Harness};
use crate::core::ending::ended_by_windows;
use crate::pty::Exit;
use crate::resume;
use crate::status::attention::{self, Marks};
use crate::status::{self, Event};

/// A terminal's sink: input refusals, notifications and activity become events; the end, title and cwd update
/// its record (published as an `upsert`).
pub(super) struct Report {
    pub(super) key: u64,
    pub(super) info: Arc<Mutex<Info>>,
    pub(super) host: Arc<dyn Host>,
    pub(super) records: Arc<dyn Records>,
    pub(super) running: Arc<AtomicU32>,
    pub(super) facts: Facts,
    /// The auto-resume engine, if connected.
    pub(super) watch: Option<Arc<dyn Watch>>,
    /// The terminal's OSC 7577 records, when it has a token.
    pub(super) program: Option<Arc<super::program::Watch>>,
    pub(super) told: Arc<Told>,
    /// Its session's, once there is one.
    pub(super) signals: OnceLock<Arc<Signals>>,
    pub(super) own_marks: Mutex<OwnMarks>,
}

impl Report {
    /// Updates the record with `change` and publishes it, unless the tab was removed.
    fn update(&self, terminal: &TerminalId, change: impl FnOnce(&mut Info)) {
        let mut info = lock(&self.info);
        change(&mut info);
        if !info.removed {
            publish(&*self.host, terminal, &info, &self.facts);
        }
    }

    /// Applies a status `event`; a change is persisted and published, a result the user watches is seen at once,
    /// and an attention it raises (M3.A11) goes to the attached app after the `status` event. A shell tab's harness is the one its latest root
    /// report's `app` names (a hand-typed agent, AC-AGENT-21); its record's kind stays a shell's, and its record
    /// keeps the agent's session its hook reported ([`super::Terminals::typed_report`], D41) until the prompt
    /// returns (OSC 133 A): the agent ended while the daemon watched. A shell tab's agent that is gone takes its
    /// status along ([`settle`]) in the same `status` event.
    fn status(&self, terminal: &TerminalId, event: Event<'_>) {
        let now = self.host.wall_ms();
        let mut info = lock(&self.info);
        // A suspended agent's last words (its shell's prompt, a harness that says goodbye) end nothing: it comes back.
        if info.removed || (info.suspended && event != Event::Exited) {
            return;
        }
        // The prompt's return: a program that reported may have ended (its record goes after the exit grace).
        if event == Event::PromptStart
            && let Some(program) = &self.program
        {
            super::program::check(program, &*self.host, self.key, info.flush);
        }
        info.prompt_back = returned(event, info.prompt_back);
        let shell = info.kind == TerminalKind::Shell;
        let Info {
            status, marks, harness, ..
        } = &mut *info;
        let held = marks.unread_hold;
        let app = match event {
            Event::Report(report) if !report.app.is_empty() => Some(report.app),
            _ => status.app.as_deref(),
        };
        let reports_done = harness::reports_done(app);
        let turns = |status: &AgentStatus| matches!(status.word, Some(Word::Working | Word::Blocked));
        let resting = !turns(status);
        let applied = attention::apply(status, event, reports_done, || self.host.watched(terminal), marks, now);
        if let Some(signals) = self.signals.get() {
            if status.word == Some(Word::Working) {
                signals.lock().works();
            }
            if resting && turns(status) && signals.turn_began(now) {
                self.host.wake();
            }
        }
        if held && !marks.unread_hold {
            store_release(&*self.records, terminal);
        }
        let harness = shell.then(|| shell_harness(event, status.app.as_deref(), harness.as_deref()));
        let settled = harness
            .as_ref()
            .is_some_and(|harness| settle(status, event == Event::PromptStart, harness.as_deref(), now));
        if applied.changed || settled {
            status_changed(terminal, status, &*self.host, &*self.records);
            if let Some(reason) = applied.attention {
                self.host.to_apps(&EventBody::Attention(Attention {
                    terminal: terminal.clone(),
                    reason,
                }));
            }
        }
        let Some(harness) = harness else {
            return;
        };
        let held = info.typed.is_some();
        // An agent that quit with the core comes back in its shell.
        let ended = event == Event::PromptStart
            && held
            && told::running(&*self.records, terminal).is_none_or(|rec| !self.ends_with_the_core(&rec, None));
        if ended {
            match self.records.update(terminal, &mut |rec| rec.typed_agent = None) {
                Ok(()) => info.typed = None,
                Err(err) => tracing::warn!(%terminal, error = %err.message, "cannot forget the hand-typed agent"),
            }
        }
        if harness != info.harness || held != info.typed.is_some() {
            info.harness = harness;
            self.host.publish(&upsert(&record(terminal, &info, &self.facts)));
        }
    }

    /// A spawned agent the user quit (Agent decisions 2026-12-21, retest 5, [`quits_to_shell`]): its record becomes a shell's,
    /// `pending` without the agent's status, session or OSC 7577 records, and the resume engine starts a login shell
    /// in its cwd at once, in the same tab. Nothing announces the exit: a tab that ended with 0 would close. Returns
    /// whether it did (never without a resume engine, nor once a user stop or a close took the record).
    fn quit_to_shell(&self, terminal: &TerminalId, exit: Exit) -> bool {
        let Some(watch) = &self.watch else {
            return false;
        };
        let now = self.host.wall_ms();
        let mut shelled = None;
        let updated = self.records.update(terminal, &mut |rec| {
            if quits_to_shell(rec, exit.code) {
                to_shell(rec, now);
                shelled = Some(rec.status.clone());
            }
        });
        let Some(status) = shelled.filter(|_| updated.is_ok()) else {
            return false;
        };
        if let Some(program) = &self.program {
            program.forget();
        }
        {
            let mut info = lock(&self.info);
            info.exit = Some(exit);
            info.state = Some(TermState::Pending);
            info.harness = None;
            info.typed = None;
            info.marks = Marks {
                attention_ms: info.marks.attention_ms,
                ..Marks::default()
            };
            info.status = status;
            if !info.removed {
                status_changed(terminal, &info.status, &*self.host, &*self.records);
                self.host.publish(&upsert(&record(terminal, &info, &self.facts)));
            }
        }
        watch.requeue(terminal);
        true
    }

    /// Whether the program in `rec`'s terminal (`exit`), or the agent typed into it, ends because this core ends too: the
    /// computer shuts down or the user logs out ([`Told`]).
    fn ends_with_the_core(&self, rec: &TerminalRec, exit: Option<Exit>) -> bool {
        exit.is_some_and(|exit| ended_by_windows(exit.code))
            || crate::ipc::ending::ending_told()
            || self.told.ends(rec, self.host.wall_ms())
    }

    /// A long command is over: the apps are told unless the user has its tab in front of him. An agent has its own notices, also
    /// one that never reported.
    fn command_ended(&self, terminal: &TerminalId, ran: Ran) {
        {
            let info = lock(&self.info);
            if info.removed || info.kind != TerminalKind::Shell || info.harness.is_some() {
                return;
            }
        }
        if ran.program().is_some_and(is_agent_program) || self.host.watched(terminal) {
            return;
        }
        self.host.to_apps(&EventBody::CommandEnded(CommandEnded {
            terminal: terminal.clone(),
            command: ran.command,
            ms: ran.ms,
            code: ran.code,
        }));
    }

    /// The pane reported its harness session id (Codex, M3.A7): stored durably unless the tab was removed.
    pub(super) fn session(&self, terminal: &TerminalId, session: &str) {
        let mut info = lock(&self.info);
        if info.removed || info.suspended {
            return;
        }
        self.records.set_session(terminal, session);
        // As on the record: what its hook said of another session before is over.
        info.typed = info.typed.take().filter(|typed| typed.session_id == session);
        info.sessions = info.sessions.saturating_add(1);
        self.host.publish(&upsert(&record(terminal, &info, &self.facts)));
    }
}

/// Whether `program` is the one of a harness.
fn is_agent_program(program: &str) -> bool {
    harness::supported().any(|harness| harness.is_program(program))
}

/// Whether the end of `rec`'s program with exit `code` leaves its tab to a login shell (Agent decisions 2026-12-21, retest 5):
/// a spawned agent that still ran and quit cleanly (exit 0: the user's `/exit`), as a hand-typed one leaves its
/// shell. A crash, a signal or a non-zero exit keeps the exited tab with its actions (D41, AC-STATE-16), and a
/// record a user stop already took keeps that.
pub(super) fn quits_to_shell(rec: &TerminalRec, code: Option<i32>) -> bool {
    matches!(rec.kind, TermKind::Agent { .. }) && rec.state == TermState::Running && code == Some(0)
}

/// The record of a spawned agent that [`quits_to_shell`] at `now_ms`: a shell's, queued to start (`pending`), with
/// no retry, session or ambiguity label, and none of the agent's status ([`status::lost`]).
pub(super) fn to_shell(rec: &mut TerminalRec, now_ms: u64) {
    rec.kind = TermKind::Shell;
    rec.state = TermState::Pending;
    rec.retry = None;
    rec.session_ambiguous = false;
    rec.typed_agent = None;
    rec.quiet = false;
    rec.unread_hold = false;
    status::lost(&mut rec.status, now_ms);
}

/// The harness a shell tab shows after `event`: a report names it by its latest root `app`; the prompt's return
/// (OSC 133 A) ends the hand-typed agent, whatever result the status record still retains for the user; any other
/// event leaves it as it was.
fn shell_harness(event: Event<'_>, app: Option<&str>, current: Option<&str>) -> Option<String> {
    match event {
        Event::Report(_) => app.and_then(Harness::from_app).map(|h| h.key().to_owned()),
        Event::PromptStart => None,
        Event::Exited | Event::Seen => current.map(str::to_owned),
    }
}

/// Whether the prompt has returned since the latest root report, after `event` (`before`: until then): the program
/// that reported has ended then, whatever its `app` (none, or one outside the harness table).
fn returned(event: Event<'_>, before: bool) -> bool {
    match event {
        Event::PromptStart => true,
        Event::Report(report) => before && !report.id.is_empty(),
        Event::Exited | Event::Seen => before,
    }
}

/// A shell tab's status after its prompt returned (`prompt`) or another change, the tab now running `harness`
/// (Agent decisions 2026-12-20): once its agent is gone ([`status::agent_gone`]), what that agent reported leaves
/// the tab ([`status::forget_agent`]). Returns whether `status` changed.
pub(super) fn settle(status: &mut AgentStatus, prompt: bool, harness: Option<&str>, now_ms: u64) -> bool {
    let names = status.app.as_deref().and_then(Harness::from_app).is_some();
    status::agent_gone(prompt, harness.is_some(), names) && status::forget_agent(status, now_ms)
}

/// The program's title is `title`: none where a shell put back the one its console was started with, before which Windows
/// writes `Administrator: ` in an elevated one, in its own language.
fn titled(info: &mut Info, title: String) {
    let first = info.console.as_deref().and_then(|console| title.strip_suffix(console));
    let first = first.is_some_and(|before| before.is_empty() || before.ends_with(": "));
    info.vt_title = if first { String::new() } else { title };
}

/// Clears terminal `id`'s held "unread" mark in its record.
pub(super) fn store_release(records: &dyn Records, id: &TerminalId) {
    if let Err(err) = records.update(id, &mut |rec| rec.unread_hold = false) {
        tracing::warn!(terminal = %id, error = %err.message, "cannot release the unread mark");
    }
}

/// Terminal `id`'s latest result was looked at (D39) at `now_ms`, unless it is marked unread and its tab was not
/// left since; a shell tab whose agent is gone (its prompt returned since the report, [`returned`]) then drops its
/// status ([`settle`]). Returns whether `info.status` changed.
pub(super) fn seen(info: &mut Info, now_ms: u64) -> bool {
    if info.marks.unread_hold {
        return false;
    }
    let seen = status::apply(&mut info.status, Event::Seen, true, now_ms);
    let shell = info.kind == TerminalKind::Shell;
    let settled = shell && settle(&mut info.status, info.prompt_back, info.harness.as_deref(), now_ms);
    seen || settled
}

/// Publishes terminal `id`'s record read from `info`, whose lock the caller holds, and returns it: concurrent
/// updates (the timer's flush, the listing's first record) reach subscribers in the order the info changed.
pub(super) fn publish(host: &dyn Host, id: &TerminalId, info: &Info, facts: &Facts) -> TerminalInfo {
    let record = record(id, info, facts);
    host.publish(&upsert(&record));
    record
}

/// Persists terminal `id`'s changed status, then publishes its `status` event.
pub(super) fn status_changed(id: &TerminalId, status: &AgentStatus, host: &dyn Host, records: &dyn Records) {
    records.set_status(id, status);
    host.publish(&EventBody::Status {
        terminal: id.clone(),
        status: serde_json::to_value(status::view(status)).unwrap_or_default(),
    });
}

impl Sink for Report {
    fn changed(&self) {
        self.host.wake();
    }

    fn is_shells(&self, mark: Mark) -> bool {
        let (agent, shell) = {
            let info = lock(&self.info);
            let agent = info.harness.as_deref().and_then(Harness::from_key);
            (agent, info.kind == TerminalKind::Shell)
        };
        let zones = agent.and_then(|agent| agent.spec().zones);
        lock(&self.own_marks).is_shells(mark, zones) && (shell || agent.is_none())
    }

    fn prompt_stands(&self) -> bool {
        lock(&self.own_marks).prompt_stands() && lock(&self.info).kind == TerminalKind::Shell
    }

    fn input_rejected(&self, rejected: InputRejected) {
        self.host.publish(&EventBody::InputRejected(rejected));
    }

    /// The exit is on disk before it is announced (AC-PERSIST-15), and the announcement carries the record's
    /// stored state. A failed early resume attempt is `backoff` (or `stopped{resume_failed}`) with its retry count
    /// instead; any other end clears the retry count. A program that ended with the core is `lost`. The
    /// record's status ends before the exit is announced, so once the info holds the exit this sink touches the
    /// record no more (a resume may then replace the terminal); the retry is scheduled after that, only once the
    /// record holds it, and only for this launch (never for its replacement).
    fn exited(&self, terminal: &TerminalId, exit: Exit) {
        // As after a reboot, the terminal of a program that ended with the core is lost and comes back at the next start.
        // Nothing starts now, and no attempt failed.
        let running = told::running(&*self.records, terminal);
        let lost = running
            .as_ref()
            .is_some_and(|rec| self.ends_with_the_core(rec, Some(exit)));
        // Classified before the live count drops: a failed attempt is pending work from the same moment on.
        let prev = running.and_then(|rec| rec.retry);
        let failed = match &self.watch {
            Some(watch) if !lost => watch.exited(terminal, (exit.code, exit.signal), prev.as_ref()),
            _ => None,
        };
        let retry = failed.as_ref().map(|(retry, _)| retry);
        let end = if lost {
            tracing::info!(%terminal, "the program ended with the computer or the login");
            TermState::Lost
        } else {
            TermState::Exited { code: exit.code }
        };
        // Keep the terminal counted until its replacement shell is queued; an idle restart must see one or the other.
        let shelled = failed.is_none() && !lost && self.quit_to_shell(terminal, exit);
        self.running.fetch_sub(1, Ordering::AcqRel);
        self.host.set_live(&self.running);
        if shelled {
            return;
        }
        // Whether the record took this end (a user stop or a newer start keeps its own).
        let mut took = false;
        let ended = if retry.is_none() && prev.is_none() {
            self.records.end(terminal, end)
        } else {
            self.records.update(terminal, &mut |rec| {
                took = rec.state == TermState::Running;
                if took {
                    rec.state = retry.map_or(end.clone(), resume::retry::state);
                    rec.retry = retry.cloned();
                }
            })
        };
        // It may have been closed meanwhile.
        if let Err(err) = &ended
            && err.code != ErrorCode::TerminalNotFound
        {
            tracing::error!(%terminal, error = %err.message, "cannot record the exit");
        }
        self.status(terminal, Event::Exited);
        // What the record holds now: this end, or the user stop that kept its own.
        let stored = self.records.terminals().into_iter().find(|rec| rec.id == *terminal);
        // An ended, stopped or removed terminal resumes nothing: its OSC 7577 records go. A lost one keeps them, also
        // once the stopping daemon has given its records back, and a newer start that took the record already has its own.
        if let Some(program) = &self.program
            && stored.as_ref().map_or(!program.held(), |rec| {
                matches!(rec.state, TermState::Exited { .. } | TermState::Stopped { .. })
            })
        {
            program.forget();
        }
        {
            let mut info = lock(&self.info);
            info.exit = Some(exit);
            info.state = stored.map(|rec| rec.state);
            if !info.removed {
                self.host.publish(&upsert(&record(terminal, &info, &self.facts)));
            }
        }
        if let (Some(watch), Some((retry, launch))) = (&self.watch, &failed) {
            // Not recorded as a failed attempt (a user stop came first): nothing is retried in this run.
            watch.settle(terminal, *launch, (took && ended.is_ok()).then_some(retry));
        }
    }

    fn event(&self, terminal: &TerminalId, event: VtEvent) {
        match event {
            VtEvent::Title(title) => self.update(terminal, |info| titled(info, title)),
            VtEvent::Cwd(cwd) => {
                self.records.set_cwd(terminal, &cwd);
                self.update(terminal, |info| info.cwd = cwd);
            }
            VtEvent::Command(state) => self.update(terminal, |info| info.command = Some(state)),
            VtEvent::Ran(ran) => self.command_ended(terminal, ran),
            VtEvent::Notify(notify) => self.host.publish(&EventBody::Notify(notify)),
            VtEvent::Clipboard(text) => self.host.to_current_app(&EventBody::Clipboard(ClipboardWrite {
                terminal: terminal.clone(),
                text,
            })),
            VtEvent::Activity => {
                lock(&self.info).last_active_ms = self.host.wall_ms();
                if let Some(watch) = &self.watch {
                    watch.output(terminal);
                }
                self.host.publish(&EventBody::Activity {
                    terminal: terminal.clone(),
                });
            }
            // A finished command may have changed the worktree's git status (M2.G5).
            VtEvent::Mark(Mark::CommandEnd { .. }) => self.records.command_finished(terminal),
            VtEvent::Mark(Mark::PromptStart) => self.status(terminal, Event::PromptStart),
            VtEvent::Status(report) => self.status(terminal, Event::Report(status::Report::from_vt(&report))),
            VtEvent::Mark(_) => {}
        }
    }

    fn flush_at(&self, _terminal: &TerminalId, at: Instant) {
        lock(&self.info).flush = Some(at);
        self.host.flush_at(self.key, at);
    }

    fn now_ms(&self) -> u64 {
        self.host.wall_ms()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_returned_prompt_ends_the_hand_typed_agent_even_with_a_retained_result() {
        // AC-AGENT-21: the retained `app` of a finished result must not keep `agent send` pointed at the shell.
        assert_eq!(
            shell_harness(Event::PromptStart, Some("claude-code"), Some("claude")),
            None
        );
        assert_eq!(
            shell_harness(Event::Seen, Some("claude-code"), None),
            None,
            "a stale app never revives the harness"
        );
        assert_eq!(
            shell_harness(Event::Seen, Some("claude-code"), Some("claude")).as_deref(),
            Some("claude")
        );
    }

    #[test]
    fn a_shell_tab_drops_the_status_of_an_agent_that_is_gone() {
        // AC-AGENT-48: the prompt's return ends any program's status; otherwise only a table harness the tab no
        // longer runs (a legacy record, an adopted shell without its session) is known to be gone.
        let idle = |app: &str| AgentStatus {
            word: Some(zookeepr_proto::model::Word::Idle),
            app: Some(app.to_owned()),
            seq: 4,
            ..AgentStatus::default()
        };
        let mut aider = idle("aider");
        assert!(settle(&mut aider, true, None, 70));
        assert_eq!((aider.word, aider.app, aider.since_ms), (None, None, 70));
        let mut aider = idle("aider");
        assert!(!settle(&mut aider, false, None, 70));
        let mut claude = idle("claude-code");
        assert!(!settle(&mut claude, false, Some("claude"), 70), "it runs");
        assert!(settle(&mut claude, false, None, 70));
        assert_eq!(claude.app, None);
    }

    fn shell(status: AgentStatus) -> Info {
        Info {
            held: Vec::new(),
            user_title: None,
            label: None,
            vt_title: String::new(),
            console: None,
            program: "sh".to_owned(),
            cwd: String::new(),
            worktree: String::new(),
            kind: TerminalKind::Shell,
            harness: None,
            exit: None,
            state: None,
            removed: false,
            suspended: false,
            flush: None,
            status,
            marks: Marks::default(),
            last_active_ms: 0,
            typed: None,
            sessions: 0,
            prompt_back: false,
            pinned: false,
            style: Default::default(),
            command: None,
        }
    }

    #[test]
    fn a_console_that_has_its_first_title_again_has_none_of_the_program() {
        let mut info = shell(AgentStatus::default());
        titled(&mut info, "sh".to_owned());
        assert_eq!(info.vt_title, "sh", "without a console the program said so");
        info.console = Some("pwsh".to_owned());
        for (title, shown) in [
            ("pwsh in shop", "pwsh in shop"),
            // The tab has the name of its program or its entry.
            ("pwsh", ""),
            ("my-pwsh", "my-pwsh"),
            ("Administrator: pwsh", ""),
        ] {
            titled(&mut info, title.to_owned());
            assert_eq!(info.vt_title, shown);
        }
    }

    /// AC-AGENT-48: an OSC 7501 program with no `app`, or one outside the harness table, ended with an unseen
    /// result; once the prompt returned, looking at the result clears it, as for a table harness. While the
    /// prompt has not returned the program may still run, so its seen result stays.
    #[test]
    fn a_seen_result_of_an_unnamed_program_goes_once_the_prompt_returned() {
        use zookeepr_proto::model::Word;
        for app in [None, Some("aider")] {
            let done = AgentStatus {
                word: Some(Word::Done),
                app: app.map(str::to_owned),
                completion_gen: 1,
                seq: 3,
                ..AgentStatus::default()
            };
            let mut running = shell(done.clone());
            assert!(seen(&mut running, 80));
            assert_eq!((running.status.word, running.status.seen_gen), (Some(Word::Done), 1));
            let mut ended = shell(done);
            ended.prompt_back = returned(Event::PromptStart, false);
            assert!(seen(&mut ended, 90));
            let status = &ended.status;
            assert_eq!((status.word, status.app.as_deref(), status.seen_gen), (None, None, 1));
        }
    }

    #[test]
    fn a_root_report_after_the_prompt_starts_a_program_again() {
        let report = |id| {
            Event::Report(status::Report {
                word: None,
                kind: None,
                id,
                app: "",
                msg: "",
            })
        };
        assert!(returned(Event::PromptStart, false));
        assert!(!returned(report(""), true));
        assert!(returned(report("sub"), true), "a child report");
        assert!(!returned(report("sub"), false));
        for event in [Event::Exited, Event::Seen] {
            assert!(returned(event, true));
            assert!(!returned(event, false));
        }
    }
}
