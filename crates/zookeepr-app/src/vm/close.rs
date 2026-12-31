//! Close semantics: confirmation when a foreground child runs, exit-code tab outcome, window close and
//! `Quit zookeepr` (M1.U14, D12; PLAN §Tab strip, §Tray and login lifecycle; R13).
//!
//! Decisions only. `ui/close_confirm.rs` paints [`Dialog`] and `ui/root.rs` sends the requests:
//!
//! - `tab.close` (`×`, middle-click, `Ctrl+Shift+W`) asks [`tab_close`]: an idle shell closes at once, a shell with a
//!   foreground child or an agent that is working or blocked asks first (AC-TABS-13, AC-TABS-20, AC-MODAL-30). A
//!   tab whose program already exited has nothing to stop and never asks.
//! - A program that exits 0 closes its tab; any other exit keeps it with `Exited with code N` and the actions
//!   `Restart` and `Close tab` ([`on_exit`], AC-STATE-16).
//! - Closing the window destroys it and its GPU resources and keeps the tray client connected to daemon events;
//!   with no tray host it quits the app. Neither path stops a core ([`on_window_close`], AC-TRAY-01, AC-TRAY-04).
//! - `Quit zookeepr` (palette `core.stop`, tray) asks about what would be lost ([`crate::vm::quit_stop`]), sends
//!   `core.stop` to every connected core of this computer and exits once each answered ([`QuitStop`], AC-TRAY-03).

use std::collections::BTreeMap;
use std::time::Duration;

use zookeepr_proto::msg::TerminalInfo;

use crate::vm::{
    keymap::{Chord, Key},
    rail::{EnvButton, EnvState},
    status::counts_blocked,
    tabs::{Harness, TabStatus},
    trust::is_server,
};

// Copy (`ui-spec [copy]`, R13, R17).

/// `copy.confirm_title_working`.
pub const TITLE_WORKING: &str = "Close a working agent?";
/// `copy.confirm_action_close_tab`.
pub const ACTION_CLOSE_TAB: &str = "Close tab";
/// `copy.confirm_title_running`: a shell with a foreground child.
pub const TITLE_RUNNING: &str = "Close a running program?";
/// `copy.confirm_title_blocked`: an agent waiting for the user.
pub const TITLE_BLOCKED: &str = "Close an agent that waits for you?";
/// `Cancel`, left of the action in every dialog.
pub const CANCEL: &str = "Cancel";
/// The restart action of an exited tab.
pub const ACTION_RESTART: &str = "Restart";

/// What a confirmed dialog does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// `terminal.close {id, force}`: the daemon kills the process tree and removes the tab. `force` (past its
    /// busy-agent guard) once the user confirmed, or when the program already ended.
    CloseTab { id: String, force: bool },
    /// The tabs beside one close ([`crate::vm::close_others`]).
    CloseOthers(crate::vm::close_others::Others),
    /// `agent.restart {id, force: true}`: the agent ends and comes back in its conversation.
    RestartAgent { id: String },
    /// `core.stop` to every connected core of this computer, then exit ([`QuitStop`]).
    Quit,
    /// The core that a login over the network started stops, and starts again from this desktop.
    RestartHere,
    /// The app exits, every core keeps running.
    Leave,
    /// The app stays although a core did not stop ([`crate::vm::quit_stop::unstopped`]): the stopped ones are connected
    /// again.
    StayOpen,
    /// `worktree.remove` (M2.U3, `vm/remove.rs`).
    RemoveWorktree(crate::vm::remove::RemoveWorktree),
    /// `project.remove`: the project leaves the list; nothing on disk changes.
    RemoveProject(crate::vm::remove::RemoveProject),
    /// `worktree.hide`: "Remove from list" (user 2026-12-15).
    HideWorktree(crate::vm::remove::HideWorktree),
    /// A multi-line paste into a program without bracketed paste, sent once confirmed (`vm/paste.rs`).
    Paste { terminal: String, text: String },
    /// The server leaves the list, and with `uninstall` zookeepr the server first (`vm/server_remove.rs`).
    RemoveServer {
        key: zookeepr_proto::model::ServerKey,
        uninstall: bool,
    },
    /// The WSL distro leaves the list; nothing in it changes (`vm/distro_add.rs`).
    RemoveDistro { id: String },
    /// The answer to whether zookeepr may be put into the environment `id` (`vm/set_up.rs`).
    SetUp {
        id: String,
        yes: bool,
        from: crate::vm::set_up::From,
    },
    /// The answer to `Set up your agents?`, for every connected environment (`vm/setup.rs`).
    Agents(crate::vm::setup::Reply),
    /// The answer to `Update agents before they resume?`, for the harnesses it `named` (`vm/session_updates.rs`).
    UpdateFirst {
        update: bool,
        named: crate::vm::session_updates::Named,
    },
}

/// Another action between `Cancel` and the red button (`Remove from list` beside `Delete worktree`, `Quit, keep them
/// running` beside `Quit`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alternate {
    pub label: String,
    pub action: Action,
}

/// A destructive confirmation: question, one sentence, `Cancel` and the verb + object action (R13, DD9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    pub title: String,
    pub body: String,
    /// The red button's label.
    pub confirm: String,
    /// What the red button does.
    pub action: Action,
    /// The other action, when the dialog offers one.
    pub alternate: Option<Box<Alternate>>,
    /// A question rather than a destructive confirmation: its left button says this in place of `Cancel` and runs it, as
    /// Escape and the scrim do, its confirm button is not red, and the focus starts on the alternate action, or without one
    /// on this; where it asks whether to quit, or to set up what the user chose, on that.
    pub decline: Option<Box<Alternate>>,
    /// A checkbox under the sentence, off on open, that applies to the red button only (`Also delete branch x`).
    pub option: Option<Choice>,
}

/// The checkbox of a [`Dialog`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    /// The sentence while it is checked; `None`: the same.
    pub body: Option<String>,
}

impl Dialog {
    /// The sentence, with the checkbox `checked`.
    pub fn body(&self, checked: bool) -> &str {
        let ticked = self
            .option
            .as_ref()
            .filter(|_| checked)
            .and_then(|choice| choice.body.as_deref());
        ticked.unwrap_or(&self.body)
    }

    /// Why it asks, without what its buttons do: the first sentence.
    pub fn why(&self) -> &str {
        self.body.split(". ").next().unwrap_or_default()
    }

    /// What `resolution` runs, with the checkbox `checked` (it adds `--delete-branch` to a worktree delete, and takes
    /// zookeepr off a server that is removed).
    pub fn action_for(&self, resolution: Resolution, checked: bool) -> Option<Action> {
        match resolution {
            Resolution::Cancelled => self.decline.as_ref().map(|a| a.action.clone()),
            Resolution::Alternate => self.alternate.as_ref().map(|a| a.action.clone()),
            Resolution::Confirmed => Some(match &self.action {
                Action::RemoveWorktree(r) => Action::RemoveWorktree(crate::vm::remove::RemoveWorktree {
                    delete_branch: r.delete_branch || checked,
                    ..r.clone()
                }),
                Action::RemoveServer { key, uninstall } => Action::RemoveServer {
                    key: key.clone(),
                    uninstall: *uninstall || checked,
                },
                other => other.clone(),
            }),
        }
    }

    /// What the dialog asks about: once it is gone from its environment's lists, the dialog is moot and closes as
    /// Cancel.
    pub fn subject(&self) -> Subject<'_> {
        match &self.action {
            Action::CloseTab { id, .. } | Action::RestartAgent { id } | Action::Paste { terminal: id, .. } => {
                Subject::Tab(id)
            }
            Action::CloseOthers(all) => Subject::Tab(&all.kept),
            Action::RemoveWorktree(r) => Subject::Worktree(&r.id),
            Action::HideWorktree(h) => Subject::Worktree(&h.id),
            Action::RemoveProject(p) => Subject::Project(&p.id),
            Action::Quit
            | Action::RestartHere
            | Action::Leave
            | Action::StayOpen
            | Action::Agents(_)
            | Action::UpdateFirst { .. }
            | Action::RemoveServer { .. }
            | Action::RemoveDistro { .. }
            | Action::SetUp { .. } => Subject::App,
        }
    }
}

/// The thing a [`Dialog`] acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject<'a> {
    Tab(&'a str),
    Worktree(&'a str),
    Project(&'a str),
    /// Every environment (`Quit zookeepr`, the questions about agents) or a server as a whole: never gone.
    App,
}

impl Subject<'_> {
    /// Whether the subject is gone, given which tabs, worktrees and projects its environment still lists.
    pub fn gone(
        self,
        tab: impl Fn(&str) -> bool,
        worktree: impl Fn(&str) -> bool,
        project: impl Fn(&str) -> bool,
    ) -> bool {
        match self {
            Subject::Tab(id) => !tab(id),
            Subject::Worktree(id) => !worktree(id),
            Subject::Project(id) => !project(id),
            Subject::App => false,
        }
    }
}

/// What the strip knows about the tab being closed.
#[derive(Clone, Copy, Debug)]
pub struct TabFacts<'a> {
    pub id: &'a str,
    pub harness: Harness,
    /// The agent state (`None` for a plain shell, AC-TABS-12).
    pub status: Option<TabStatus>,
    /// False once the program exited (the tab shows `Exited with code N`).
    pub running: bool,
    /// The name of a program that ends with it ([`running_program`]).
    pub foreground_child: Option<&'a str>,
    /// The worktree the tab belongs to, named in the sentence.
    pub worktree: &'a str,
}

/// The program that ends with terminal `t`, which shows `harness`: the one in front of a shell or that the tab was opened for,
/// else one in its background, also behind an agent. One that has ended ends nothing more.
pub fn running_program(t: &TerminalInfo, harness: Harness) -> Option<&str> {
    let own = t.lost_program().filter(|_| harness == Harness::Shell && t.running);
    let mut programs = own.into_iter().chain(t.jobs.iter().map(String::as_str));
    programs.find(|name| !name.is_empty())
}

/// What closing a tab does first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabClose {
    /// Send the request now.
    Now(Action),
    /// Show the dialog; the request waits for its action.
    Confirm(Dialog),
}

fn close_action(id: &str, force: bool) -> Action {
    Action::CloseTab {
        id: id.to_string(),
        force,
    }
}

/// A close-tab question; its confirm forces the close.
fn ask(tab: &TabFacts<'_>, title: &str, body: String) -> Dialog {
    Dialog {
        title: title.to_string(),
        body,
        confirm: ACTION_CLOSE_TAB.to_string(),
        action: close_action(tab.id, true),
        alternate: None,
        decline: None,
        option: None,
    }
}

fn ask_working(tab: &TabFacts<'_>) -> Dialog {
    let body = format!(
        "{} is still working in {}. Closing the tab stops it.",
        tab.harness.name(),
        tab.worktree
    );
    ask(tab, TITLE_WORKING, body)
}

fn ask_blocked(tab: &TabFacts<'_>) -> Dialog {
    let body = format!(
        "{} waits for you in {}. Closing the tab stops it.",
        tab.harness.name(),
        tab.worktree
    );
    ask(tab, TITLE_BLOCKED, body)
}

/// The decision for `tab.close` (AC-TABS-13, AC-TABS-20). A close nobody confirmed is not forced: the core's busy
/// guard answers it when it knows better than the tab ([`close_refused`]). An ended program has nothing to guard.
pub fn tab_close(tab: &TabFacts<'_>) -> TabClose {
    if !tab.running {
        return TabClose::Now(close_action(tab.id, true));
    }
    let unasked = || TabClose::Now(close_action(tab.id, false));
    match (
        tab.status.filter(|_| tab.harness != Harness::Shell),
        tab.foreground_child,
    ) {
        (Some(TabStatus::Working), _) => TabClose::Confirm(ask_working(tab)),
        (Some(TabStatus::Blocked), _) => TabClose::Confirm(ask_blocked(tab)),
        (_, Some(child)) => {
            let body = format!(
                "{child} is still running in {}. Closing the tab stops it.",
                tab.worktree
            );
            TabClose::Confirm(ask(tab, TITLE_RUNNING, body))
        }
        _ => unasked(),
    }
}

/// The question after the core refused an unforced close as `busy`: the blocked agent's when the tab shows one (an
/// unseen error is blocked, D39), else the working agent's.
pub fn close_refused(tab: &TabFacts<'_>) -> Dialog {
    if tab.status.is_some_and(counts_blocked) {
        ask_blocked(tab)
    } else {
        ask_working(tab)
    }
}

/// The question after the core refused to restart the agent of `tab` (AC-RESUME-47): it works, it waits, or `why`, that
/// something runs beside it in its shell.
pub fn restart_refused(tab: &TabFacts<'_>, why: &str) -> Dialog {
    let name = tab.harness.name();
    let back = format!("Restarting stops it. {name} then comes back in the same conversation.");
    let (title, body) = match tab.status {
        Some(TabStatus::Working) => (
            "Restart a working agent?",
            format!("{name} is still working in {}. {back}", tab.worktree),
        ),
        Some(status) if counts_blocked(status) => (
            "Restart an agent that waits for you?",
            format!("{name} waits for you in {}. {back}", tab.worktree),
        ),
        _ => ("Restart the agent?", format!("{why}. {back}")),
    };
    Dialog {
        title: title.to_owned(),
        body,
        confirm: "Restart agent".to_owned(),
        action: Action::RestartAgent { id: tab.id.to_owned() },
        alternate: None,
        decline: None,
        option: None,
    }
}

// Dialog keys and focus (AC-MODAL-28, AC-MODAL-29, AC-KEY-08).

/// The buttons, left to right; `Cancel` has focus on open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Cancel,
    /// [`Dialog::alternate`], when there is one.
    Alternate,
    Confirm,
    /// The [`Dialog::option`] checkbox, after the buttons in the Tab order.
    Option,
}

/// Keys a dialog consumes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKey {
    Enter,
    Escape,
    /// `Tab`.
    Next,
    /// `Shift+Tab`.
    Prev,
    Left,
    Right,
    /// `Space`: toggles the checkbox, else as Enter.
    Space,
}

impl DialogKey {
    /// The dialog key a chord is; every other chord is ignored while a dialog is open (it is modal).
    pub fn from_chord(chord: Chord) -> Option<DialogKey> {
        let plain = chord == Chord::bare(chord.key);
        match chord.key {
            Key::Enter if plain => Some(DialogKey::Enter),
            Key::Escape if plain => Some(DialogKey::Escape),
            Key::Left if plain => Some(DialogKey::Left),
            Key::Right if plain => Some(DialogKey::Right),
            Key::Space if plain => Some(DialogKey::Space),
            Key::Tab if plain => Some(DialogKey::Next),
            Key::Tab if chord.shift && !chord.ctrl && !chord.alt => Some(DialogKey::Prev),
            _ => None,
        }
    }
}

/// How a dialog ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// Closed without running anything but [`Dialog::decline`]; focus returns to the invoker (AC-KEY-07).
    Cancelled,
    /// The red button ran its action.
    Confirmed,
    /// The alternate button ran [`Dialog::alternate`]'s action.
    Alternate,
}

const TWO: [Button; 2] = [Button::Cancel, Button::Confirm];
const THREE: [Button; 3] = [Button::Cancel, Button::Alternate, Button::Confirm];
const TWO_OPTION: [Button; 3] = [Button::Cancel, Button::Confirm, Button::Option];
const THREE_OPTION: [Button; 4] = [Button::Cancel, Button::Alternate, Button::Confirm, Button::Option];

/// The focus of an open dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DialogState {
    focus: Button,
    alternate: bool,
    option: bool,
    checked: bool,
}

impl Default for DialogState {
    fn default() -> Self {
        DialogState {
            focus: Button::Cancel,
            alternate: false,
            option: false,
            checked: false,
        }
    }
}

impl DialogState {
    /// The state of `dialog`: three buttons when it has an alternate action.
    pub fn of(dialog: &Dialog) -> Self {
        DialogState {
            focus: match &dialog.decline {
                Some(_) if dialog.alternate.is_some() => Button::Alternate,
                Some(_) if dialog.action == Action::Leave => Button::Confirm,
                Some(_) if matches!(&dialog.action, Action::SetUp { from, .. } if from.expected()) => Button::Confirm,
                _ => Button::Cancel,
            },
            alternate: dialog.alternate.is_some(),
            option: dialog.option.is_some(),
            checked: false,
        }
    }

    /// Whether the checkbox is checked.
    pub fn checked(&self) -> bool {
        self.checked
    }

    /// A click on the checkbox: it takes focus and toggles.
    pub fn toggle(&mut self) {
        self.focus = Button::Option;
        self.checked = !self.checked;
    }

    pub fn focus(&self) -> Button {
        self.focus
    }

    /// The button row, left to right.
    fn buttons(&self) -> &'static [Button] {
        if self.alternate { &THREE } else { &TWO }
    }

    /// The Tab order: the buttons, then the checkbox.
    fn ring(&self) -> &'static [Button] {
        match (self.alternate, self.option) {
            (false, false) => &TWO,
            (true, false) => &THREE,
            (false, true) => &TWO_OPTION,
            (true, true) => &THREE_OPTION,
        }
    }

    /// Tab and Shift+Tab walk the buttons and the checkbox, wrapping; the arrows move along the buttons and stop
    /// at the ends; Enter or Space activates the focused button or toggles the checkbox; Escape cancels.
    pub fn handle(&mut self, key: DialogKey) -> Option<Resolution> {
        let (ring, row) = (self.ring(), self.buttons());
        let n = ring.len();
        let at = ring.iter().position(|b| *b == self.focus).unwrap_or_default();
        let in_row = row.iter().position(|b| *b == self.focus);
        self.focus = match (key, in_row) {
            (DialogKey::Escape, _) => return Some(Resolution::Cancelled),
            (DialogKey::Enter | DialogKey::Space, None) => {
                self.checked = !self.checked;
                return None;
            }
            (DialogKey::Enter | DialogKey::Space, Some(_)) => return Some(self.activate(self.focus)),
            (DialogKey::Next, _) => ring[(at + 1) % n],
            (DialogKey::Prev, _) => ring[(at + n - 1) % n],
            (DialogKey::Left, Some(i)) => row[i.saturating_sub(1)],
            (DialogKey::Right, Some(i)) => row[(i + 1).min(row.len() - 1)],
            (DialogKey::Left | DialogKey::Right, None) => self.focus,
        };
        None
    }

    /// A click on a button (it takes focus and activates).
    pub fn activate(&mut self, button: Button) -> Resolution {
        self.focus = button;
        match button {
            Button::Cancel => Resolution::Cancelled,
            Button::Alternate => Resolution::Alternate,
            Button::Confirm => Resolution::Confirmed,
            // Not a button; the view calls [`DialogState::toggle`] for it.
            Button::Option => Resolution::Cancelled,
        }
    }
}

// Exit.

/// What a program's exit does to its tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExitOutcome {
    /// Exit 0: send `terminal.close`.
    CloseTab,
    /// Any other exit: the tab stays and shows the banner.
    Keep(ExitedBanner),
}

/// `Exited with code N` and its actions (AC-STATE-16).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitedBanner {
    pub text: String,
    pub actions: [&'static str; 2],
}

/// The outcome of an exit; `None` is an exit without a code (a signal).
pub fn on_exit(code: Option<i32>) -> ExitOutcome {
    if code == Some(0) {
        return ExitOutcome::CloseTab;
    }
    ExitOutcome::Keep(ExitedBanner {
        text: code.map_or_else(|| "Exited.".to_string(), |c| format!("Exited with code {c}.")),
        actions: [ACTION_RESTART, ACTION_CLOSE_TAB],
    })
}

// Window, tray.

/// Whether a tray host exists (Linux may have none; Windows always has the notification area).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayHost {
    Present,
    Absent,
}

/// What closing the main window does (D12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowClose {
    /// The window is destroyed.
    pub destroy_window: bool,
    /// Its renderer, sprite and glyph atlases and GPU device go with it (AC-TRAY-01).
    pub release_gpu: bool,
    /// The process stays as a tray client that keeps receiving daemon events.
    pub keep_events: bool,
    /// The app exits (no tray host).
    pub exit_app: bool,
    /// Cores are stopped. Never: only `Quit zookeepr` does that.
    pub stop_cores: bool,
}

pub fn on_window_close(tray: TrayHost) -> WindowClose {
    let present = tray == TrayHost::Present;
    WindowClose {
        destroy_window: true,
        release_gpu: true,
        keep_events: present,
        exit_app: !present,
        stop_cores: false,
    }
}

/// A tray menu item (AC-TRAY-02).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    Open,
    Quit,
}

/// What a tray item does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayStep {
    /// Create the window (or raise it) with the previous selection (AC-TRAY-03).
    ShowWindow,
    /// Quit, after the question about what would be lost, if anything is.
    Quit,
}

pub fn on_tray(command: TrayCommand) -> TrayStep {
    match command {
        TrayCommand::Open => TrayStep::ShowWindow,
        TrayCommand::Quit => TrayStep::Quit,
    }
}

// Quit zookeepr.

/// How one core answered `core.stop`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopResult {
    /// `{stopped, terminals}`.
    Stopped,
    /// The core was already gone: nothing is left to stop.
    Unreachable,
    /// The core refused or errored; its terminals may still run.
    Failed(String),
    /// It said nothing for [`STOP_ANSWERS`], or its link ended before it was sent the stop: what runs there may go on.
    Unconfirmed,
}

/// How long the app waits for a core's answer to the stop before it asks what to do.
pub const STOP_ANSWERS: Duration = Duration::from_secs(5);
/// How long `Quit zookeepr` waits to hear which programs run; what is not known then is asked about.
pub const QUIT_READS: Duration = Duration::from_secs(2);

/// Why an environment did not stop when its `core.stop` could not be sent.
pub const NOT_SENT: &str = "no connection to its core, so no stop was sent";

/// Where the stop of `Quit zookeepr` stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuitProgress {
    /// Some core has not answered.
    Waiting,
    /// Every core is stopped or gone: exit the app.
    Exit,
    /// No answer is waited for any more, and these environments did not stop, or not for sure: the user says whether the
    /// app stays.
    Failed(Vec<(String, StopResult)>),
}

/// Whether `Quit zookeepr` stops the core of `env`: a connected one of this computer. What runs on a server goes on
/// without it (user, 2026-12-26), and a stopped distro has no core and is never started to be stopped (D37).
pub fn stops_with_quit(env: &EnvButton) -> bool {
    env.state == EnvState::Connected && !is_server(&env.id)
}

/// `core.stop` to every core that quitting stops, then exit (D12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuitStop {
    answers: BTreeMap<String, Option<StopResult>>,
    asked: bool,
}

impl QuitStop {
    /// Starts the stop: `send` submits `core.stop` to each environment that [`stops_with_quit`]. One it cannot send
    /// ends that environment's part at once, as not stopped: no answer would ever come.
    pub fn start(envs: &[EnvButton], mut send: impl FnMut(&str) -> bool) -> QuitStop {
        QuitStop {
            answers: envs
                .iter()
                .filter(|e| stops_with_quit(e))
                .map(|e| {
                    let unsent = (!send(&e.id)).then(|| StopResult::Failed(NOT_SENT.to_owned()));
                    (e.id.clone(), unsent)
                })
                .collect(),
            asked: false,
        }
    }

    /// Whether the user was asked about what did not stop; from now on he was.
    pub fn ask(&mut self) -> bool {
        std::mem::replace(&mut self.asked, true)
    }

    /// Records an answer; an environment that is not a target is ignored.
    pub fn record(&mut self, env: &str, result: StopResult) -> QuitProgress {
        if let Some(slot) = self.answers.get_mut(env) {
            *slot = Some(result);
        }
        self.progress()
    }

    /// The environments that have not answered.
    pub fn waiting(&self) -> impl Iterator<Item = &str> {
        let open = self.answers.iter().filter(|(_, answer)| answer.is_none());
        open.map(|(env, _)| env.as_str())
    }

    pub fn progress(&self) -> QuitProgress {
        if self.answers.values().any(Option::is_none) {
            return QuitProgress::Waiting;
        }
        let ended = |answer: &StopResult| matches!(answer, StopResult::Stopped | StopResult::Unreachable);
        let answers = self
            .answers
            .iter()
            .filter_map(|(env, answer)| Some((env, answer.as_ref()?)));
        let failed = answers.filter(|(_, answer)| !ended(answer));
        let failed: Vec<_> = failed.map(|(env, answer)| (env.clone(), answer.clone())).collect();
        if failed.is_empty() {
            QuitProgress::Exit
        } else {
            QuitProgress::Failed(failed)
        }
    }
}

#[cfg(test)]
#[path = "close_tests.rs"]
mod tests;
