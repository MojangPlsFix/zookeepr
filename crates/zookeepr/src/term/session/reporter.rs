//! Turns what a session's VT reports into sink events ([`Sink`]), coalesced and quiet while a replay runs.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::notify::Notify;
use zookeepr_vt::{Hooks, Notification, PromptKind, ReportedCwd, SemanticPrompt};

use super::{Clock, Mark, Sink, VtEvent};
use crate::files::here::Here;
use crate::files::path::is_share;
use crate::term::coalesce::{self, Coalescer, Copy};
use crate::term::signals::Signals;

/// Turns VT reports into sink events. Owned by the VT's hooks and the session, never by [`Shared`] (whose VT owns
/// the hooks), so there is no reference cycle.
pub(super) struct Reporter {
    pub(super) terminal: TerminalId,
    pub(super) sink: Arc<dyn Sink>,
    pub(super) clock: Arc<dyn Clock>,
    pub(super) state: Mutex<Reported>,
    /// A replay of output that was answered long ago: query replies are dropped and only the title and cwd are
    /// reported.
    pub(super) quiet: Arc<AtomicBool>,
    pub(super) signals: Arc<Signals>,
}

#[derive(Default)]
pub(super) struct Reported {
    pub(super) coalescer: Coalescer,
    /// The latest reported cwd (also while its coalesced event is pending); `None` until a report or after a reset.
    pub(super) cwd: Option<String>,
}

impl Reporter {
    pub(super) fn poke(&self) {
        if self.signals.waited() {
            self.sink.changed();
        }
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, Reported> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `hooks` with the reporting hooks set to this reporter.
    pub(super) fn hooks(self: &Arc<Reporter>, hooks: Hooks) -> Hooks {
        let this = Arc::clone(self);
        let title = move |title: &str| {
            let due = this.lock().coalescer.title(title, this.clock.now());
            this.schedule(due);
        };
        let this = Arc::clone(self);
        let cwd = move |cwd: ReportedCwd| this.cwd(cwd);
        let this = Arc::clone(self);
        let mark = move |mark: SemanticPrompt<'_>| {
            // A right, continuation or secondary prompt is drawn as part of the one that stands: nothing new began.
            let part = match mark {
                SemanticPrompt::PromptStart(kind) => kind != PromptKind::Primary,
                SemanticPrompt::CommandEnd { exit_code } => exit_code == Some(RIGHT_PROMPT),
                _ => false,
            };
            if !part {
                let runs = match &mark {
                    SemanticPrompt::OutputStart { command } if !command.is_empty() => {
                        Some(command.clone().into_owned())
                    }
                    _ => None,
                };
                this.emit(VtEvent::Mark(Mark::from(mark)));
                if let Some(runs) = runs {
                    this.signals.runs(&runs);
                }
            }
        };
        let this = Arc::clone(self);
        let notify = move |note: Notification<'_>| {
            this.emit(VtEvent::Notify(Notify {
                terminal: Some(this.terminal.clone()),
                title: (!note.title.is_empty()).then(|| note.title.into_owned()),
                body: note.body.into_owned(),
            }));
        };
        let this = Arc::clone(self);
        let clipboard = move |text: &str| this.copied(text);
        let this = Arc::clone(self);
        let reset = move || {
            let now = this.clock.now();
            let due = {
                let mut state = this.lock();
                state.cwd = None;
                state.coalescer.title("", now)
            };
            this.schedule(due);
        };
        hooks
            .on_clipboard(clipboard)
            .on_title(title)
            .on_cwd(cwd)
            .on_semantic_prompt(mark)
            .on_notification(notify)
            .on_reset(reset)
    }

    /// A program's write of the clipboard. None of a replay: its time is long past, and the clipboard holds what came
    /// after.
    fn copied(&self, text: &str) {
        if self.quiet.load(Ordering::Acquire) {
            return;
        }
        let now = self.clock.now();
        let copy = self.lock().coalescer.copy(text.to_owned(), now);
        match copy {
            Copy::Now(text) => self.emit(VtEvent::Clipboard(text)),
            Copy::Due(at) => self.schedule(Some(at)),
            Copy::Held => {}
        }
    }

    fn cwd(&self, cwd: ReportedCwd) {
        if !coalesce::is_local_host(cwd.host.as_deref(), &HOSTNAME) {
            return;
        }
        // Any text in a terminal can report a folder, and a new terminal is started in it: for one on a share Windows would
        // sign in to whatever computer a printed file names, by a link too. Where the program is, is then asked of the system.
        // Looked at once for each folder, not at every prompt: on a drive of the network each part of the path is a question.
        if cfg!(windows) && self.lock().cwd.as_ref() != Some(&cwd.path) {
            let away = is_share(&cwd.path) || Here::named(Path::new(&cwd.path)).is_err();
            if away {
                self.lock().cwd = None;
                return;
            }
        }
        let now = self.clock.now();
        let due = {
            let mut state = self.lock();
            let due = state.coalescer.cwd(&cwd.path, now);
            state.cwd = Some(cwd.path);
            due
        };
        self.schedule(due);
    }

    pub(super) fn output(&self) {
        if self.sink.prompt_stands() {
            self.emit(VtEvent::Mark(Mark::PromptStart));
            self.emit(VtEvent::Mark(Mark::InputStart));
        }
        let now = self.clock.now();
        if self.lock().coalescer.output(now) {
            self.emit(VtEvent::Activity);
        }
    }

    pub(super) fn schedule(&self, due: Option<Instant>) {
        if let Some(at) = due {
            self.sink.flush_at(&self.terminal, at);
        }
    }

    pub(super) fn emit(&self, event: VtEvent) {
        if self.quiet.load(Ordering::Acquire) && !matches!(event, VtEvent::Title(_) | VtEvent::Cwd(_)) {
            return;
        }
        if let VtEvent::Mark(mark) = event {
            if !self.sink.is_shells(mark) {
                return;
            }
            if let Some(state) = self.signals.mark(mark, self.sink.now_ms()) {
                let due = self.lock().coalescer.command(state, self.clock.now());
                self.schedule(due);
            }
            // Before the prompt behind it, which ends what is known of an agent there.
            if let Some(ran) = self.signals.ran() {
                self.sink.event(&self.terminal, VtEvent::Ran(ran));
            }
            self.poke();
        }
        self.sink.event(&self.terminal, event);
    }
}

/// The exit code with which the scripts for zsh and fish begin a right prompt: as output, for no other mark leaves the row
/// what it is. No program ends with it.
const RIGHT_PROMPT: i32 = -133;

impl From<SemanticPrompt<'_>> for Mark {
    fn from(mark: SemanticPrompt<'_>) -> Mark {
        match mark {
            SemanticPrompt::PromptStart(_) => Mark::PromptStart,
            SemanticPrompt::InputStart => Mark::InputStart,
            SemanticPrompt::OutputStart { .. } => Mark::OutputStart,
            SemanticPrompt::CommandEnd { exit_code } => Mark::CommandEnd { exit_code },
        }
    }
}

/// This machine's name, for telling local OSC 7 reports from remote ones; empty when unreadable (then only
/// host-less and `localhost` reports count).
static HOSTNAME: LazyLock<String> = LazyLock::new(crate::pty::hostname);
