//! Tray and close-to-tray decisions (M1.U23, D12; PLAN §Tray and login lifecycle).
//!
//! Decisions only; `ui/tray.rs` performs them and `tray_sys/` talks to the platform tray:
//!
//! - [`Lifecycle`] is the app's window/tray state machine (AC-CORE-40): closing the window with a tray host keeps
//!   the app as a tray client on the same connections; Open recreates the window; Quit exits without stopping a
//!   core; Quit and stop all terminals confirms in the window, then stops every core ([`crate::vm::close`]); with
//!   no tray host, closing the window quits (AC-TRAY-04).
//! - [`menu`] is what the icon says: its menu, its tooltip and whether an agent needs the user.
//! - [`icon`] is its pixels.

pub mod icon;
pub mod menu;

use crate::vm::close::{TrayCommand, TrayHost, TrayStep, on_tray, on_window_close};

/// The tray tooltip and SNI title (`copy.window_title`).
pub const TITLE: &str = "zookeepr";

/// What the app does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Create the main window on the existing connections (no new `events.subscribe`).
    OpenWindow,
    /// The window exists: raise and focus it.
    RaiseWindow,
    /// The window is gone: drop its views and mirrors, keep every connection, send
    /// `app.view{visible:false,focused:false}`.
    ReleaseWindow,
    /// With the window `OpenWindow` or `RaiseWindow` shows: the Quit-and-stop confirmation in it; confirming stops every core, then exits.
    ConfirmQuitStop,
    /// Exit the app; no core is stopped.
    Exit,
}

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The main window was closed (caption close, `Alt+F4`, the window manager).
    WindowClosed,
    /// A tray menu item or the icon's activation.
    Tray(TrayCommand),
    /// `app.activate` (a second launch) or `focus_requested`: show the window.
    Activate,
    /// The tray host appeared or went away.
    Host(TrayHost),
}

/// The app's window/tray state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lifecycle {
    host: TrayHost,
    window: bool,
}

impl Lifecycle {
    /// The app starts: `background` is the login launch (`--background`), which starts tray-only when a tray host
    /// exists. Without one there would be no way back to the app, so the window opens.
    pub fn start(background: bool, host: TrayHost) -> (Lifecycle, Vec<Effect>) {
        let window = !background || host == TrayHost::Absent;
        let effects = if window { vec![Effect::OpenWindow] } else { Vec::new() };
        (Lifecycle { host, window }, effects)
    }

    pub fn window_open(&self) -> bool {
        self.window
    }

    pub fn host(&self) -> TrayHost {
        self.host
    }

    pub fn on(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::WindowClosed => {
                self.window = false;
                if on_window_close(self.host).exit_app {
                    vec![Effect::Exit]
                } else {
                    vec![Effect::ReleaseWindow]
                }
            }
            Event::Activate => self.show(),
            Event::Tray(command) => match on_tray(command) {
                TrayStep::ShowWindow => self.show(),
                TrayStep::Exit => vec![Effect::Exit],
                TrayStep::Confirm => {
                    let mut effects = self.show();
                    effects.push(Effect::ConfirmQuitStop);
                    effects
                }
            },
            Event::Host(host) => {
                self.host = host;
                // Tray-only with the host gone: nothing is left to reach the app by, so it quits like a close
                // without a host (the cores keep running).
                if host == TrayHost::Absent && !self.window {
                    vec![Effect::Exit]
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn show(&mut self) -> Vec<Effect> {
        if self.window {
            vec![Effect::RaiseWindow]
        } else {
            self.window = true;
            vec![Effect::OpenWindow]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::close::TrayHost::{Absent, Present};

    /// AC-CORE-40 (a)–(e), AC-TRAY-03, AC-TRAY-04.
    #[test]
    fn close_open_quit_rules() {
        // (a) close with a host: tray-only, the window released, connections kept.
        let (mut app, start) = Lifecycle::start(false, Present);
        assert_eq!(start, [Effect::OpenWindow]);
        assert!(app.window_open());
        assert_eq!(app.on(Event::WindowClosed), [Effect::ReleaseWindow]);
        assert!(!app.window_open());
        // (b) Open recreates the window; Open again only raises it.
        assert_eq!(app.on(Event::Tray(TrayCommand::Open)), [Effect::OpenWindow]);
        assert!(app.window_open());
        assert_eq!(app.on(Event::Tray(TrayCommand::Open)), [Effect::RaiseWindow]);
        // (c) Quit exits without a stop, with or without a window.
        assert_eq!(app.on(Event::Tray(TrayCommand::Quit)), [Effect::Exit]);
        app.on(Event::WindowClosed);
        assert_eq!(app.on(Event::Tray(TrayCommand::Quit)), [Effect::Exit]);
        // (d) Quit and stop all confirms in the window, opening it from tray-only first.
        assert_eq!(
            app.on(Event::Tray(TrayCommand::QuitAndStop)),
            [Effect::OpenWindow, Effect::ConfirmQuitStop]
        );
        assert_eq!(
            app.on(Event::Tray(TrayCommand::QuitAndStop)),
            [Effect::RaiseWindow, Effect::ConfirmQuitStop],
            "it may be minimized or behind others"
        );
        // (e) no host: closing the window quits.
        let (mut bare, _) = Lifecycle::start(false, Absent);
        assert_eq!(bare.on(Event::WindowClosed), [Effect::Exit]);
    }

    #[test]
    fn activate_shows_the_window() {
        let (mut app, _) = Lifecycle::start(true, Present);
        assert_eq!(app.on(Event::Activate), [Effect::OpenWindow]);
        assert_eq!(app.on(Event::Activate), [Effect::RaiseWindow]);
    }

    /// AC-PKG-20, AC-CORE-45: the login launch is tray-only; without a host it opens the window instead.
    #[test]
    fn background_start_is_tray_only_with_a_host() {
        let (app, effects) = Lifecycle::start(true, Present);
        assert_eq!(effects, []);
        assert!(!app.window_open());
        assert_eq!(app.host(), Present);
        let (app, effects) = Lifecycle::start(true, Absent);
        assert_eq!(effects, [Effect::OpenWindow]);
        assert!(app.window_open());
        assert_eq!(app.host(), Absent);
    }

    #[test]
    fn host_changes() {
        // Tray-only and the host goes away: the app quits.
        let (mut app, _) = Lifecycle::start(true, Present);
        assert_eq!(app.on(Event::Host(Absent)), [Effect::Exit]);
        // With a window it stays; a later close quits.
        let (mut app, _) = Lifecycle::start(false, Present);
        assert_eq!(app.on(Event::Host(Absent)), []);
        assert_eq!(app.host(), Absent);
        assert_eq!(app.on(Event::WindowClosed), [Effect::Exit]);
        // A host that appears makes close-to-tray possible again.
        let (mut app, _) = Lifecycle::start(false, Absent);
        assert_eq!(app.on(Event::Host(Present)), []);
        assert_eq!(app.on(Event::WindowClosed), [Effect::ReleaseWindow]);
        // A host that appears while tray-only changes nothing.
        let (mut app, _) = Lifecycle::start(true, Present);
        assert_eq!(app.on(Event::Host(Present)), []);
        assert!(!app.window_open());
    }
}
