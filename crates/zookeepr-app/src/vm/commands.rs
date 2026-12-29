//! How the commands of the tabs without an agent go, by the marks of their shells (AC-TABS-41). It shows as an agent's state
//! does, by the same signs: working while one runs, then done or failed until the user has seen it.
//!
//! The core tells how a terminal's last command stands; what of it is news is the app's to know: what ended before it
//! connected, or before the user's eyes, is none. A program's own tab says by being there that it runs, so it has only an end.

use std::collections::BTreeMap;

use zookeepr_proto::msg::{TerminalInfo, TerminalKind};
use zookeepr_proto::terminal::CommandState;

use crate::vm::tabs::TabStatus;

/// What a shell says of a program that Ctrl+C ended (128 + SIGINT), and Windows of one (`STATUS_CONTROL_C_EXIT`).
const STOPPED_BY_USER: [i32; 2] = [130, 0xc000_013a_u32 as i32];
/// `motion.command_arc_ms`: a command shows that it runs from then on. One that is done sooner shows only its end.
pub const ARC_MS: u64 = 1_000;

/// How a terminal's command stands now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Now {
    Runs,
    /// The program of its own tab.
    Lives,
    /// With its exit code; `None` without a command, where the shell does not say how it ended, and for one the user
    /// stopped himself: that neither worked nor failed.
    Ended(Option<i32>),
}

impl Now {
    fn of(t: &TerminalInfo) -> Now {
        if t.agent().is_some() {
            return Now::Ended(None);
        }
        let code = match (t.kind, t.running, t.command) {
            (TerminalKind::Command, true, _) => return Now::Lives,
            (TerminalKind::Command, false, _) => t.exit_code,
            (TerminalKind::Shell, true, Some(CommandState::Running)) => return Now::Runs,
            (TerminalKind::Shell, true, Some(CommandState::Ended { code })) => code,
            _ => None,
        };
        Now::Ended(code.filter(|code| !STOPPED_BY_USER.contains(code)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Command {
    now: Now,
    /// When the arc of one that runs is due; `None` once it shows, and for all others.
    due: Option<u64>,
    /// It ended and nobody looked.
    news: bool,
}

/// The commands of one environment's terminals.
#[derive(Debug, Default)]
pub struct Commands {
    of: BTreeMap<String, Command>,
    /// The terminal before the user's eyes.
    seen: Option<String>,
}

impl Commands {
    /// The core says at `at` how `t` is.
    pub fn told(&mut self, t: &TerminalInfo, at: u64) {
        let (id, now) = (t.id.as_str(), Now::of(t));
        let before = self.of.get(id);
        if before.is_some_and(|before| before.now == now) {
            return;
        }
        let ended = matches!(now, Now::Ended(Some(_)));
        let command = Command {
            now,
            due: (now == Now::Runs).then_some(at + ARC_MS),
            news: ended && before.is_some() && self.seen.as_deref() != Some(id),
        };
        self.of.insert(id.to_owned(), command);
    }

    /// The core listed its terminals: `listed` are all there are.
    pub fn listed(&mut self, listed: &[TerminalInfo], at: u64) {
        self.of.retain(|id, _| listed.iter().any(|t| t.id.as_str() == id));
        for t in listed {
            self.told(t, at);
        }
    }

    pub fn forget(&mut self, id: &str) {
        self.of.remove(id);
    }

    /// The user looks at terminal `id`, or at none. True when that takes a sign away.
    pub fn look(&mut self, id: Option<&str>) -> bool {
        if self.seen.as_deref() != id {
            self.seen = id.map(str::to_owned);
        }
        let command = id.and_then(|id| self.of.get_mut(id));
        command.is_some_and(|command| std::mem::take(&mut command.news))
    }

    /// The arcs that are due at `at` show. True when there is one.
    pub fn release(&mut self, at: u64) -> bool {
        let mut any = false;
        for command in self.of.values_mut() {
            any |= command.due.take_if(|due| *due <= at).is_some();
        }
        any
    }

    /// When the next arc is due.
    pub fn next_due(&self) -> Option<u64> {
        self.of.values().filter_map(|command| command.due).min()
    }

    /// What tab `id` shows, and the second line of the sign's tooltip (`copy.tab_exit_code`).
    pub fn sign(&self, id: &str) -> Option<(TabStatus, Option<String>)> {
        let command = self.of.get(id)?;
        match command.now {
            Now::Runs if command.due.is_none() => Some((TabStatus::Working, None)),
            Now::Ended(Some(0)) if command.news => Some((TabStatus::Done, None)),
            Now::Ended(Some(code)) if command.news => Some((TabStatus::Error, Some(format!("Exit code {code}")))),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn terminal(more: Value) -> TerminalInfo {
        let mut info = json!({
            "id": "t_00000001", "title": "sh", "env": "native", "cwd": "/w", "worktree": "/w", "kind": "shell",
            "running": true, "persistence": "durable",
        });
        let more = more.as_object().expect("a map").clone();
        info.as_object_mut().expect("a map").extend(more);
        serde_json::from_value(info).expect("a terminal")
    }

    fn runs() -> TerminalInfo {
        terminal(json!({"command": {"state": "running"}}))
    }

    fn ended(code: i32) -> TerminalInfo {
        terminal(json!({"command": {"state": "ended", "code": code}}))
    }

    /// What the tab shows after the core told all of `said`, a second and more apart.
    fn after(said: &[TerminalInfo]) -> Option<(TabStatus, Option<String>)> {
        let mut commands = Commands::default();
        for (at, t) in (0..).step_by(ARC_MS as usize).zip(said) {
            commands.release(at);
            commands.told(t, at);
        }
        commands.release(said.len() as u64 * ARC_MS);
        commands.sign("t_00000001")
    }

    #[test]
    fn a_command_shows_as_an_agent_does() {
        // AC-TABS-41
        let failed = |code: i32| Some((TabStatus::Error, Some(format!("Exit code {code}"))));
        assert_eq!(after(&[terminal(json!({}))]), None, "nothing was run yet");
        assert_eq!(after(&[runs()]), Some((TabStatus::Working, None)));
        assert_eq!(after(&[runs(), ended(0)]), Some((TabStatus::Done, None)));
        assert_eq!(after(&[runs(), ended(3)]), failed(3));
        assert_eq!(after(&[ended(0), ended(3)]), failed(3), "one too quick to be told of");
        for stopped in [130, -1_073_741_510] {
            assert_eq!(after(&[runs(), ended(stopped)]), None, "Ctrl+C");
        }
        assert_eq!(after(&[runs(), terminal(json!({"command": {"state": "ended"}}))]), None);
        assert_eq!(after(&[runs(), terminal(json!({"command": {"state": "newer"}}))]), None);
        let agent = json!({"harness": "claude", "command": {"state": "running"}});
        assert_eq!(after(&[terminal(agent)]), None, "an agent has its own state");
        let own = |more: Value| {
            let mut t = terminal(more);
            t.kind = TerminalKind::Command;
            t
        };
        assert_eq!(after(&[own(json!({}))]), None);
        let gone = own(json!({"running": false, "exit_code": 2}));
        assert_eq!(after(&[own(json!({})), gone.clone()]), failed(2));
        assert_eq!(after(&[gone]), None, "it ended before the app came");
    }

    #[test]
    fn a_quick_command_shows_no_arc() {
        let mut commands = Commands::default();
        commands.told(&runs(), 100);
        assert_eq!(commands.next_due(), Some(1_100));
        assert!(!commands.release(1_099) && commands.sign("t_00000001").is_none());
        commands.told(&runs(), 1_099);
        assert!(commands.release(1_100) && commands.sign("t_00000001").is_some());
        assert_eq!(commands.next_due(), None);
        commands.told(&ended(0), 1_200);
        commands.told(&runs(), 1_300);
        commands.told(&ended(0), 1_400);
        assert_eq!(commands.next_due(), None, "it is over");
    }

    #[test]
    fn a_result_goes_once_it_was_seen() {
        let mut commands = Commands::default();
        commands.told(&ended(0), 0);
        assert_eq!(commands.sign("t_00000001"), None, "from before the app came");
        commands.told(&runs(), 0);
        commands.told(&ended(0), 0);
        assert!(!commands.look(Some("t_00000002")) && commands.sign("t_00000001").is_some());
        assert!(commands.look(Some("t_00000001")) && commands.sign("t_00000001").is_none());
        commands.told(&runs(), 0);
        commands.told(&ended(1), 0);
        assert_eq!(commands.sign("t_00000001"), None, "it ended before his eyes");
        commands.look(None);
        assert_eq!(commands.sign("t_00000001"), None);
        commands.told(&runs(), 0);
        commands.told(&ended(1), 0);
        assert!(commands.sign("t_00000001").is_some());
        commands.listed(&[], 0);
        commands.listed(&[ended(1)], 0);
        assert_eq!(commands.sign("t_00000001"), None, "another terminal");
    }
}
