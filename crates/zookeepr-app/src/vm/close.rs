//! Close semantics: confirmation when a foreground child runs, exit-code tab outcome, window close and
//! quit-and-stop (M1.U14, D12; PLAN §Tab strip, §Tray and login lifecycle; R13).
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
//! - `Quit and stop all terminals` (palette `core.stop`, tray) confirms, then sends `core.stop` to every connected
//!   core and exits once each answered ([`QuitStop`], AC-TRAY-03).

use std::collections::BTreeMap;

use crate::vm::{
    keymap::{Chord, Key},
    rail::{EnvButton, EnvState},
    tabs::{Harness, TabStatus},
};

// Copy (`ui-spec [copy]`, R13, R17).

/// `copy.confirm_title_working`.
pub const TITLE_WORKING: &str = "Close a working agent?";
/// `copy.confirm_action_close_tab`.
pub const ACTION_CLOSE_TAB: &str = "Close tab";
/// `copy.confirm_title_running`: a shell with a foreground child.
pub const TITLE_RUNNING: &str = "Close a running program?";
/// `copy.confirm_title_blocked`: an agent waiting for the user.
pub const TITLE_BLOCKED: &str = "Close a blocked agent?";
/// `copy.confirm_title_quit_stop`, `copy.confirm_body_quit_stop`, `copy.confirm_action_quit_stop`.
pub const TITLE_QUIT_STOP: &str = "Quit and stop all terminals?";
pub const BODY_QUIT_STOP: &str = "Every terminal in every environment stops and its program ends.";
pub const ACTION_QUIT_STOP: &str = "Stop all terminals";
/// `Cancel`, left of the action in every dialog.
pub const CANCEL: &str = "Cancel";
/// The restart action of an exited tab.
pub const ACTION_RESTART: &str = "Restart";

/// What a confirmed dialog does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// `terminal.close {id}`: the daemon kills the process tree and removes the tab.
    CloseTab { id: String },
    /// `core.stop` to every connected core, then exit ([`QuitStop`]).
    QuitAndStop,
    /// `worktree.remove` (M2.U3, `vm/remove.rs`).
    RemoveWorktree(crate::vm::remove::RemoveWorktree),
    /// `project.remove {id}`: the project leaves the list; nothing on disk changes.
    RemoveProject { id: String, name: String },
    /// `worktree.hide`: "Remove from list" (user 2026-12-15).
    HideWorktree(crate::vm::remove::HideWorktree),
}

/// A second destructive action between `Cancel` and the red button (`Remove from list` beside `Delete worktree`).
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
    /// A checkbox under the sentence, off on open, that applies to the red button only (`Also delete branch x`).
    pub option: Option<String>,
}

impl Dialog {
    /// What `resolution` runs, with the checkbox `checked` (it adds `--delete-branch` to a worktree delete).
    pub fn action_for(&self, resolution: Resolution, checked: bool) -> Option<Action> {
        match resolution {
            Resolution::Cancelled => None,
            Resolution::Alternate => self.alternate.as_ref().map(|a| a.action.clone()),
            Resolution::Confirmed => Some(match &self.action {
                Action::RemoveWorktree(r) => Action::RemoveWorktree(crate::vm::remove::RemoveWorktree {
                    delete_branch: r.delete_branch || checked,
                    ..r.clone()
                }),
                other => other.clone(),
            }),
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
    /// The name of the program a shell is running in the foreground, when it is not the shell itself.
    pub foreground_child: Option<&'a str>,
    /// The worktree the tab belongs to, named in the sentence.
    pub worktree: &'a str,
}

/// What closing a tab does first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabClose {
    /// Send the request now.
    Now(Action),
    /// Show the dialog; the request waits for its action.
    Confirm(Dialog),
}

fn close_action(id: &str) -> Action {
    Action::CloseTab { id: id.to_string() }
}

/// The decision for `tab.close` (AC-TABS-13, AC-TABS-20).
pub fn tab_close(tab: &TabFacts<'_>) -> TabClose {
    let confirm = |title: &str, body: String| {
        TabClose::Confirm(Dialog {
            title: title.to_string(),
            body,
            confirm: ACTION_CLOSE_TAB.to_string(),
            action: close_action(tab.id),
            alternate: None,
            option: None,
        })
    };
    if !tab.running {
        return TabClose::Now(close_action(tab.id));
    }
    let name = tab.harness.name();
    match (tab.harness, tab.status) {
        (Harness::Shell, _) => match tab.foreground_child.filter(|c| !c.is_empty()) {
            Some(child) => confirm(
                TITLE_RUNNING,
                format!(
                    "{child} is still running in {}. Closing the tab stops it.",
                    tab.worktree
                ),
            ),
            None => TabClose::Now(close_action(tab.id)),
        },
        (_, Some(TabStatus::Working)) => confirm(
            TITLE_WORKING,
            format!("{name} is still working in {}. Closing the tab stops it.", tab.worktree),
        ),
        (_, Some(TabStatus::Blocked)) => confirm(
            TITLE_BLOCKED,
            format!(
                "{name} is waiting for input in {}. Closing the tab stops it.",
                tab.worktree
            ),
        ),
        _ => TabClose::Now(close_action(tab.id)),
    }
}

/// The dialog of the palette action `core.stop` and the tray item `Quit and stop all terminals`.
pub fn quit_stop_dialog() -> Dialog {
    Dialog {
        title: TITLE_QUIT_STOP.to_string(),
        body: BODY_QUIT_STOP.to_string(),
        confirm: ACTION_QUIT_STOP.to_string(),
        action: Action::QuitAndStop,
        alternate: None,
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
    /// Closed without running anything; focus returns to the invoker (AC-KEY-07).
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
            focus: Button::Cancel,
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
        text: code.map_or_else(|| "Exited".to_string(), |c| format!("Exited with code {c}")),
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
    /// Cores are stopped. Never: only `Quit and stop all terminals` does that.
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
    QuitAndStop,
}

/// What a tray item does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayStep {
    /// Create the window (or raise it) with the previous selection (AC-TRAY-03).
    ShowWindow,
    /// Exit the app; no core is stopped.
    Exit,
    /// Confirm in the window first; `show_window` when none is open.
    Confirm { show_window: bool, dialog: Dialog },
}

pub fn on_tray(command: TrayCommand, window_open: bool) -> TrayStep {
    match command {
        TrayCommand::Open => TrayStep::ShowWindow,
        TrayCommand::Quit => TrayStep::Exit,
        TrayCommand::QuitAndStop => TrayStep::Confirm {
            show_window: !window_open,
            dialog: quit_stop_dialog(),
        },
    }
}

// Quit and stop all terminals.

/// How one core answered `core.stop`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopResult {
    /// `{stopped, terminals}`.
    Stopped,
    /// The core was already gone: nothing is left to stop.
    Unreachable,
    /// The core refused or errored; its terminals may still run.
    Failed(String),
}

/// Where a quit-and-stop stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuitProgress {
    /// Some core has not answered.
    Waiting,
    /// Every core is stopped or gone: exit the app.
    Exit,
    /// Every core answered and these environments (with the reason) did not stop: stay open and say so.
    Failed(Vec<(String, String)>),
}

/// `core.stop` to every connected core, then exit (D12). Stopped distros have no core and are never started to
/// be stopped (D37).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuitStop {
    answers: BTreeMap<String, Option<StopResult>>,
}

impl QuitStop {
    /// The environments to stop: those whose core is connected.
    pub fn new(envs: &[EnvButton]) -> QuitStop {
        QuitStop {
            answers: envs
                .iter()
                .filter(|e| e.state == EnvState::Connected)
                .map(|e| (e.id.clone(), None))
                .collect(),
        }
    }

    /// The environments that get a `core.stop`, in id order.
    pub fn targets(&self) -> Vec<&str> {
        self.answers.keys().map(String::as_str).collect()
    }

    /// Records an answer; an environment that is not a target is ignored.
    pub fn record(&mut self, env: &str, result: StopResult) -> QuitProgress {
        if let Some(slot) = self.answers.get_mut(env) {
            *slot = Some(result);
        }
        self.progress()
    }

    pub fn progress(&self) -> QuitProgress {
        if self.answers.values().any(Option::is_none) {
            return QuitProgress::Waiting;
        }
        let failed: Vec<(String, String)> = self
            .answers
            .iter()
            .filter_map(|(env, answer)| match answer {
                Some(StopResult::Failed(why)) => Some((env.clone(), why.clone())),
                _ => None,
            })
            .collect();
        if failed.is_empty() {
            QuitProgress::Exit
        } else {
            QuitProgress::Failed(failed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::rail::{EnvIcon, Tooltip};

    fn facts<'a>(harness: Harness, status: Option<TabStatus>, child: Option<&'a str>) -> TabFacts<'a> {
        TabFacts {
            id: "t_1",
            harness,
            status,
            running: true,
            foreground_child: child,
            worktree: "Login rework",
        }
    }

    fn confirm(decision: TabClose) -> Dialog {
        match decision {
            TabClose::Confirm(d) => d,
            other => panic!("expected a confirmation, got {other:?}"),
        }
    }

    fn close_now() -> TabClose {
        TabClose::Now(Action::CloseTab { id: "t_1".into() })
    }

    #[test]
    fn idle_shell_closes_at_once_and_shell_child_asks() {
        assert_eq!(tab_close(&facts(Harness::Shell, None, None)), close_now());
        assert_eq!(tab_close(&facts(Harness::Shell, None, Some(""))), close_now());
        let d = confirm(tab_close(&facts(Harness::Shell, None, Some("nvim"))));
        assert_eq!(d.title, "Close a running program?");
        assert_eq!(
            d.body,
            "nvim is still running in Login rework. Closing the tab stops it."
        );
        assert_eq!(d.confirm, "Close tab");
        assert_eq!(d.action, Action::CloseTab { id: "t_1".into() });
    }

    #[test]
    fn working_and_blocked_agents_ask_with_the_mockup_copy() {
        let d = confirm(tab_close(&facts(Harness::Codex, Some(TabStatus::Working), None)));
        assert_eq!(d.title, "Close a working agent?");
        assert_eq!(
            d.body,
            "Codex is still working in Login rework. Closing the tab stops it."
        );
        assert_eq!(d.confirm, "Close tab");
        let d = confirm(tab_close(&facts(Harness::Claude, Some(TabStatus::Blocked), None)));
        assert_eq!(d.title, "Close a blocked agent?");
        assert_eq!(
            d.body,
            "Claude Code is waiting for input in Login rework. Closing the tab stops it."
        );
        for status in [
            None,
            Some(TabStatus::Idle),
            Some(TabStatus::Done),
            Some(TabStatus::Error),
            Some(TabStatus::Resuming),
        ] {
            assert_eq!(tab_close(&facts(Harness::Omp, status, None)), close_now(), "{status:?}");
        }
        // A foreground child of an agent tab is the agent's own business.
        assert_eq!(tab_close(&facts(Harness::Pi, None, Some("node"))), close_now());
    }

    #[test]
    fn an_exited_tab_never_asks() {
        let mut shell = facts(Harness::Shell, None, Some("nvim"));
        shell.running = false;
        assert_eq!(tab_close(&shell), close_now());
        let mut agent = facts(Harness::Codex, Some(TabStatus::Working), None);
        agent.running = false;
        assert_eq!(tab_close(&agent), close_now());
    }

    #[test]
    fn quit_stop_dialog_has_the_destructive_structure() {
        let d = quit_stop_dialog();
        assert_eq!(d.title, "Quit and stop all terminals?");
        assert_eq!(
            d.body,
            "Every terminal in every environment stops and its program ends."
        );
        assert_eq!(d.confirm, "Stop all terminals");
        assert_eq!(d.action, Action::QuitAndStop);
    }

    #[test]
    fn dialog_focus_and_keys() {
        let mut s = DialogState::default();
        assert_eq!(s.focus(), Button::Cancel);
        // Enter on the default keeps the tab (AC-MODAL-28).
        assert_eq!(s.clone().handle(DialogKey::Enter), Some(Resolution::Cancelled));
        assert_eq!(s.handle(DialogKey::Escape), Some(Resolution::Cancelled));
        // Tab moves to the action, Enter confirms.
        assert_eq!(s.handle(DialogKey::Next), None);
        assert_eq!(s.focus(), Button::Confirm);
        assert_eq!(s.clone().handle(DialogKey::Enter), Some(Resolution::Confirmed));
        assert_eq!(s.handle(DialogKey::Escape), Some(Resolution::Cancelled));
        // Tab and Shift+Tab wrap; the arrows stop at the ends.
        s.handle(DialogKey::Next);
        assert_eq!(s.focus(), Button::Cancel);
        s.handle(DialogKey::Prev);
        assert_eq!(s.focus(), Button::Confirm);
        s.handle(DialogKey::Prev);
        assert_eq!(s.focus(), Button::Cancel);
        s.handle(DialogKey::Left);
        assert_eq!(s.focus(), Button::Cancel);
        s.handle(DialogKey::Right);
        assert_eq!(s.focus(), Button::Confirm);
        s.handle(DialogKey::Right);
        assert_eq!(s.focus(), Button::Confirm);
        s.handle(DialogKey::Left);
        assert_eq!(s.focus(), Button::Cancel);
        // Clicks.
        assert_eq!(s.activate(Button::Confirm), Resolution::Confirmed);
        assert_eq!(s.focus(), Button::Confirm);
        assert_eq!(s.activate(Button::Cancel), Resolution::Cancelled);
        assert_eq!(s.focus(), Button::Cancel);
        // Without an alternate action the state has two buttons.
        assert_eq!(DialogState::of(&quit_stop_dialog()), DialogState::default());
    }

    #[test]
    fn three_button_dialog_walks_cancel_alternate_confirm() {
        let mut dialog = quit_stop_dialog();
        dialog.alternate = Some(Box::new(Alternate {
            label: "Other".into(),
            action: Action::QuitAndStop,
        }));
        let mut s = DialogState::of(&dialog);
        assert_eq!(s.focus(), Button::Cancel);
        let walk = |s: &mut DialogState, key| {
            assert_eq!(s.handle(key), None);
            s.focus()
        };
        assert_eq!(walk(&mut s, DialogKey::Next), Button::Alternate);
        assert_eq!(walk(&mut s, DialogKey::Next), Button::Confirm);
        assert_eq!(walk(&mut s, DialogKey::Next), Button::Cancel);
        assert_eq!(walk(&mut s, DialogKey::Prev), Button::Confirm);
        assert_eq!(walk(&mut s, DialogKey::Prev), Button::Alternate);
        assert_eq!(walk(&mut s, DialogKey::Left), Button::Cancel);
        assert_eq!(walk(&mut s, DialogKey::Left), Button::Cancel);
        assert_eq!(walk(&mut s, DialogKey::Right), Button::Alternate);
        assert_eq!(s.clone().handle(DialogKey::Enter), Some(Resolution::Alternate));
        assert_eq!(walk(&mut s, DialogKey::Right), Button::Confirm);
        assert_eq!(walk(&mut s, DialogKey::Right), Button::Confirm);
        assert_eq!(s.activate(Button::Alternate), Resolution::Alternate);
        assert_eq!(s.focus(), Button::Alternate);
    }

    #[test]
    fn checkbox_follows_the_buttons_and_toggles() {
        let mut dialog = quit_stop_dialog();
        dialog.option = Some("Also".into());
        let mut s = DialogState::of(&dialog);
        assert!(!s.checked());
        let walk = |s: &mut DialogState, key| {
            assert_eq!(s.handle(key), None);
            s.focus()
        };
        assert_eq!(walk(&mut s, DialogKey::Next), Button::Confirm);
        assert_eq!(walk(&mut s, DialogKey::Next), Button::Option);
        // The arrows stay on the checkbox; Space and Enter toggle it.
        assert_eq!(walk(&mut s, DialogKey::Left), Button::Option);
        assert_eq!(walk(&mut s, DialogKey::Right), Button::Option);
        assert_eq!(walk(&mut s, DialogKey::Space), Button::Option);
        assert!(s.checked());
        assert_eq!(walk(&mut s, DialogKey::Enter), Button::Option);
        assert!(!s.checked());
        assert_eq!(walk(&mut s, DialogKey::Next), Button::Cancel);
        assert_eq!(walk(&mut s, DialogKey::Prev), Button::Option);
        assert_eq!(s.handle(DialogKey::Escape), Some(Resolution::Cancelled));
        // Space on a button activates it.
        assert_eq!(walk(&mut s, DialogKey::Prev), Button::Confirm);
        assert_eq!(s.handle(DialogKey::Space), Some(Resolution::Confirmed));
        s.toggle();
        assert_eq!((s.focus(), s.checked()), (Button::Option, true));
        assert_eq!(s.activate(Button::Option), Resolution::Cancelled);
        // With an alternate: Cancel, alternate, action, checkbox.
        dialog.alternate = Some(Box::new(Alternate {
            label: "Other".into(),
            action: Action::QuitAndStop,
        }));
        let mut s = DialogState::of(&dialog);
        assert_eq!(walk(&mut s, DialogKey::Prev), Button::Option);
        assert_eq!(walk(&mut s, DialogKey::Prev), Button::Confirm);
        assert_eq!(walk(&mut s, DialogKey::Prev), Button::Alternate);
        // Other dialogs' actions ignore the checkbox.
        assert_eq!(
            dialog.action_for(Resolution::Confirmed, true),
            Some(Action::QuitAndStop)
        );
    }

    #[test]
    fn dialog_key_from_chord_is_exact() {
        let c = |t: &str| Chord::parse(t).unwrap_or_else(|| panic!("chord {t}"));
        assert_eq!(DialogKey::from_chord(c("Enter")), Some(DialogKey::Enter));
        assert_eq!(DialogKey::from_chord(c("Escape")), Some(DialogKey::Escape));
        assert_eq!(DialogKey::from_chord(c("Tab")), Some(DialogKey::Next));
        assert_eq!(DialogKey::from_chord(c("Shift+Tab")), Some(DialogKey::Prev));
        assert_eq!(DialogKey::from_chord(c("Left")), Some(DialogKey::Left));
        assert_eq!(DialogKey::from_chord(c("Right")), Some(DialogKey::Right));
        assert_eq!(DialogKey::from_chord(c("Space")), Some(DialogKey::Space));
        assert_eq!(DialogKey::from_chord(c("Ctrl+Space")), None);
        for other in [
            "Ctrl+Enter",
            "Shift+Enter",
            "Alt+Escape",
            "Ctrl+Tab",
            "Ctrl+Shift+Tab",
            "Alt+Shift+Tab",
            "Ctrl+Shift+W",
            "Ctrl+Left",
            "Shift+Right",
            "Up",
            "Down",
            "A",
        ] {
            assert_eq!(DialogKey::from_chord(c(other)), None, "{other}");
        }
    }

    #[test]
    fn exit_zero_closes_other_exits_stay() {
        assert_eq!(on_exit(Some(0)), ExitOutcome::CloseTab);
        for (code, text) in [
            (Some(1), "Exited with code 1"),
            (Some(-1), "Exited with code -1"),
            (None, "Exited"),
        ] {
            assert_eq!(
                on_exit(code),
                ExitOutcome::Keep(ExitedBanner {
                    text: text.into(),
                    actions: ["Restart", "Close tab"],
                })
            );
        }
    }

    #[test]
    fn window_close_destroys_and_keeps_the_tray_client() {
        let with_tray = on_window_close(TrayHost::Present);
        assert!(with_tray.destroy_window && with_tray.release_gpu);
        assert!(with_tray.keep_events && !with_tray.exit_app && !with_tray.stop_cores);
        let without = on_window_close(TrayHost::Absent);
        assert!(without.destroy_window && without.release_gpu);
        assert!(!without.keep_events && without.exit_app && !without.stop_cores);
    }

    #[test]
    fn tray_items() {
        assert_eq!(on_tray(TrayCommand::Open, false), TrayStep::ShowWindow);
        assert_eq!(on_tray(TrayCommand::Open, true), TrayStep::ShowWindow);
        assert_eq!(on_tray(TrayCommand::Quit, true), TrayStep::Exit);
        assert_eq!(on_tray(TrayCommand::Quit, false), TrayStep::Exit);
        for (window_open, show_window) in [(true, false), (false, true)] {
            assert_eq!(
                on_tray(TrayCommand::QuitAndStop, window_open),
                TrayStep::Confirm {
                    show_window,
                    dialog: quit_stop_dialog()
                }
            );
        }
    }

    fn env(id: &str, state: EnvState) -> EnvButton {
        EnvButton {
            id: id.into(),
            name: id.into(),
            icon: EnvIcon::Linux,
            state,
            selected: false,
            blocked: 0,
            tooltip: Tooltip {
                title: id.into(),
                note: None,
            },
        }
    }

    #[test]
    fn quit_stop_targets_connected_cores_and_waits_for_every_answer() {
        let envs = [
            env("wsl:Ubuntu", EnvState::Connected),
            env("wsl:Arch", EnvState::Stopped),
            env("native", EnvState::Connected),
            env("wsl:Debian", EnvState::Starting),
        ];
        let mut q = QuitStop::new(&envs);
        assert_eq!(q.targets(), ["native", "wsl:Ubuntu"]);
        assert_eq!(q.progress(), QuitProgress::Waiting);
        // Answers for other environments change nothing.
        assert_eq!(q.record("wsl:Arch", StopResult::Stopped), QuitProgress::Waiting);
        assert_eq!(q.record("native", StopResult::Stopped), QuitProgress::Waiting);
        assert_eq!(q.record("wsl:Ubuntu", StopResult::Unreachable), QuitProgress::Exit);
    }

    #[test]
    fn quit_stop_reports_failures_only_after_everyone_answered() {
        let envs = [
            env("native", EnvState::Connected),
            env("wsl:Ubuntu", EnvState::Connected),
        ];
        let mut q = QuitStop::new(&envs);
        assert_eq!(
            q.record("native", StopResult::Failed("busy".into())),
            QuitProgress::Waiting
        );
        assert_eq!(
            q.record("wsl:Ubuntu", StopResult::Stopped),
            QuitProgress::Failed(vec![("native".into(), "busy".into())])
        );
        // No connected core: nothing to wait for.
        assert_eq!(
            QuitStop::new(&[env("wsl:Arch", EnvState::Stopped)]).progress(),
            QuitProgress::Exit
        );
        assert_eq!(QuitStop::new(&[]).progress(), QuitProgress::Exit);
    }

    /// The dialog copy is the spec's `[copy]` (accepted by the user on 2026-12-14).
    #[test]
    fn copy_matches_the_spec() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table =
            toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
        let copy = spec["copy"].as_table().expect("[copy]");
        for (key, ours) in [
            ("confirm_title_working", TITLE_WORKING),
            ("confirm_action_close_tab", ACTION_CLOSE_TAB),
            ("confirm_title_running", TITLE_RUNNING),
            ("confirm_title_blocked", TITLE_BLOCKED),
            ("confirm_title_quit_stop", TITLE_QUIT_STOP),
            ("confirm_body_quit_stop", BODY_QUIT_STOP),
            ("confirm_action_quit_stop", ACTION_QUIT_STOP),
        ] {
            assert_eq!(copy[key].as_str(), Some(ours), "copy.{key}");
        }
    }
}
