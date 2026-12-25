//! What `Quit and stop all terminals` says before it does it (user, 2026-12-24; D12, D41, AC-MODAL-40): how many agents
//! and other terminals end, whether the agents come back at the next start, and that the rest is lost. It offers the
//! plain Quit beside it. Without a running terminal nothing is lost, so there is no question.
//!
//! An agent counts as coming back only when that is so: its core resumes what the stop ended, and it knows the session.
//!
//! What did not stop is said in a second question ([`unstopped`]): nothing starts again before the user chose to stay.

use zookeepr_proto::msg::{TerminalInfo, TerminalKind};

use crate::vm::close::{Action, Alternate, Dialog, StopResult};
use crate::vm::status;
use crate::vm::tabs::TabStatus;

/// `copy.confirm_title_quit_stop`, `copy.confirm_action_quit_keep` and `copy.confirm_action_quit_stop`.
pub const TITLE: &str = "Quit and stop all terminals?";
pub const KEEP: &str = "Quit, keep them running";
pub const STOP: &str = "Stop all terminals";

/// One text for one, and one for several, whose count replaces `{n}`.
type Forms = [&'static str; 2];

/// `copy.confirm_quit_stop_agents`, `_working`, `_others` and `_terminals`.
const AGENTS: Forms = ["1 agent", "{n} agents"];
const WORKING: Forms = [" (working)", " ({n} working)"];
const OTHERS: Forms = ["1 other terminal", "{n} other terminals"];
const TERMINALS: Forms = ["1 terminal", "{n} terminals"];
/// `copy.confirm_quit_stop_return`, `_return_some` and `_return_none`.
const RETURN: Forms = [
    "The agent comes back with its conversation at the next start.",
    "The agents come back with their conversation at the next start.",
];
const RETURN_SOME: Forms = [
    "Only 1 of the agents comes back with its conversation at the next start.",
    "Only {n} of the agents come back with their conversation at the next start.",
];
const RETURN_NONE: Forms = [
    "The agent does not come back by itself.",
    "The agents do not come back by themselves.",
];
/// `copy.confirm_quit_stop_rest`.
const REST: &str = "Everything else running in a terminal is lost.";
const REST_ALL: &str = "Everything running in a terminal is lost.";
/// `copy.confirm_quit_stop_away`: servers that are not connected.
const AWAY: Forms = [
    "{name} is not connected: what runs there goes on.",
    "{name} are not connected: what runs there goes on.",
];
/// `copy.confirm_title_unstopped`, `copy.confirm_unstopped_silent`, `_failed`, `copy.confirm_action_quit` and `_stay`.
const TITLE_UNSTOPPED: &str = "Quit zookeepr?";
const SILENT: Forms = [
    "{name} does not answer. What runs there goes on.",
    "{name} do not answer. What runs there goes on.",
];
/// `copy.confirm_unstopped_unconfirmed`.
const UNCONFIRMED: Forms = [
    "{name} did not confirm the stop. What runs there may go on.",
    "{name} did not confirm the stop. What runs there may go on.",
];
const FAILED: &str = "Could not stop {failed}.";
const QUIT: &str = "Quit";
const STAY: &str = "Keep zookeepr open";
/// `copy.confirm_quit_stop_unknown` and `copy.confirm_quit_stop_nothing`.
const UNKNOWN: &str = "Every terminal in every environment stops and its program ends.";
const NOTHING: &str = "No terminal is running.";

/// One connected environment.
#[derive(Clone, Copy, Debug)]
pub struct Env<'a> {
    /// `None`: its core has not listed them yet.
    pub terminals: Option<&'a [TerminalInfo]>,
    /// Its core resumes at the next start what this stops.
    pub resumes: bool,
}

/// What the stop ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stake {
    agents: usize,
    /// Of `agents`: those that work.
    working: usize,
    /// Of `agents`: those that come back.
    returning: usize,
    others: usize,
    /// A connected environment has not told.
    unknown: bool,
    /// An environment is still being connected: what runs there is not known, and not stopped.
    starting: bool,
    /// The names of the servers that are not connected and where something ran when they were.
    away: Vec<String>,
}

impl Stake {
    /// What runs in the connected `envs`; `starting`: another one is still being connected.
    pub fn of<'a>(envs: impl IntoIterator<Item = Env<'a>>, starting: bool) -> Stake {
        let mut stake = Stake {
            starting,
            ..Stake::default()
        };
        for env in envs {
            stake.unknown |= env.terminals.is_none();
            for t in env.terminals.unwrap_or_default().iter().filter(|t| t.running) {
                let reported = t.status.as_ref().and_then(|s| s.status.harness.as_deref());
                if status::harness_of(t.harness.as_deref(), reported).is_none() {
                    stake.others += 1;
                    continue;
                }
                stake.agents += 1;
                stake.working += usize::from(status::shown(t.status.as_ref(), false) == Some(TabStatus::Working));
                // A shell comes back with the agent typed into it only when the core was told that one's session, a
                // spawned agent also without one, and a program that only reports as an agent does not.
                let known = t.sessions > 0 || (t.kind == TerminalKind::Command && t.harness.is_some());
                stake.returning += usize::from(env.resumes && known);
            }
        }
        stake
    }

    /// What runs on the servers `away` goes on.
    pub fn keeping(mut self, away: Vec<String>) -> Stake {
        self.away = away;
        self
    }

    /// Whether the stop ends nothing, so that there is nothing to ask.
    pub fn is_nothing(&self) -> bool {
        self.agents + self.others == 0 && !self.unknown && !self.starting
    }

    fn body(&self) -> String {
        let all = self.agents + self.others;
        if self.unknown || (self.starting && all == 0) {
            return UNKNOWN.to_owned();
        }
        if all == 0 {
            return NOTHING.to_owned();
        }
        let mut count = String::new();
        if self.agents > 0 {
            count.push_str(&form(AGENTS, self.agents));
            if self.working > 0 {
                // "(working)" says enough of the only one.
                count.push_str(&WORKING[usize::from(self.agents > 1)].replace("{n}", &self.working.to_string()));
            }
        }
        if self.others > 0 {
            let forms = if self.agents > 0 { OTHERS } else { TERMINALS };
            let joint = if self.agents > 0 { " and " } else { "" };
            count.push_str(joint);
            count.push_str(&form(forms, self.others));
        }
        let end = if all == 1 { "ends" } else { "end" };
        let agents = match self.returning {
            _ if self.agents == 0 => None,
            0 => Some(form(RETURN_NONE, self.agents)),
            n if n == self.agents => Some(form(RETURN, n)),
            n => Some(form(RETURN_SOME, n)),
        };
        let rest = if self.returning > 0 { REST } else { REST_ALL };
        match agents {
            Some(agents) => format!("{count} {end}. {agents} {rest}"),
            None => format!("{count} {end}. {rest}"),
        }
    }
}

/// `forms` about the servers `names`.
fn about(forms: Forms, names: &[String]) -> Option<String> {
    let (last, rest) = names.split_last()?;
    let all = match rest {
        [] => last.clone(),
        rest => format!("{} and {last}", rest.join(", ")),
    };
    Some(forms[usize::from(!rest.is_empty())].replace("{name}", &all))
}

fn form(forms: Forms, n: usize) -> String {
    forms[usize::from(n != 1)].replace("{n}", &n.to_string())
}

/// The dialog of the palette action `core.stop` and the tray item, about `stake`.
pub fn dialog(stake: &Stake) -> Dialog {
    Dialog {
        title: TITLE.to_owned(),
        body: match about(AWAY, &stake.away) {
            Some(away) => format!("{} {away}", stake.body()),
            None => stake.body(),
        },
        confirm: STOP.to_owned(),
        action: Action::QuitAndStop,
        alternate: Some(Box::new(Alternate {
            label: KEEP.to_owned(),
            action: Action::Quit,
        })),
        decline: None,
        option: None,
    }
}

/// The dialog after a stop that these environments, by name, did not follow or did not confirm. Everything else has
/// stopped, so Quit is what the user wanted.
pub fn unstopped(failed: &[(String, StopResult)]) -> Dialog {
    let told = failed.iter().filter_map(|(name, answer)| match answer {
        StopResult::Failed(why) => Some(format!("{name}: {}", why.trim_end_matches('.'))),
        _ => None,
    });
    let told = told.collect::<Vec<_>>().join("; ");
    let told = (!told.is_empty()).then(|| FAILED.replace("{failed}", &told));
    let named = |forms, which: &StopResult| {
        let names = failed.iter().filter(|(_, answer)| answer == which);
        about(forms, &names.map(|(name, _)| name.clone()).collect::<Vec<_>>())
    };
    let silent = named(SILENT, &StopResult::Silent);
    let unconfirmed = named(UNCONFIRMED, &StopResult::Unconfirmed);
    let body: Vec<String> = [told, silent, unconfirmed].into_iter().flatten().collect();
    Dialog {
        title: TITLE_UNSTOPPED.to_owned(),
        body: body.join(" "),
        confirm: QUIT.to_owned(),
        action: Action::Quit,
        alternate: None,
        decline: Some(Box::new(Alternate {
            label: STAY.to_owned(),
            action: Action::StayOpen,
        })),
        option: None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::vm::close::{Button, DialogState, Resolution, Subject};

    /// A running tab: `kind`, its harness, the sessions the core knows and what the agent does.
    fn tab(kind: &str, harness: Value, sessions: u32, state: &str) -> TerminalInfo {
        serde_json::from_value(json!({
            "id": "t_00000001", "title": "x", "env": "native", "cwd": "/w", "kind": kind, "harness": harness,
            "running": true, "persistence": "durable", "sessions": sessions,
            "status": {"word": state, "state": state},
        }))
        .expect("a terminal")
    }

    fn agent(state: &str) -> TerminalInfo {
        tab("command", json!("claude"), 1, state)
    }

    fn shell() -> TerminalInfo {
        TerminalInfo {
            status: None,
            ..tab("shell", Value::Null, 0, "idle")
        }
    }

    fn env(terminals: &[TerminalInfo], resumes: bool) -> Env<'_> {
        Env {
            terminals: Some(terminals),
            resumes,
        }
    }

    fn body(envs: &[Env<'_>]) -> String {
        dialog(&Stake::of(envs.iter().copied(), false)).body
    }

    #[test]
    fn it_counts_what_ends_and_says_what_comes_back() {
        let ended = TerminalInfo {
            running: false,
            ..agent("working")
        };
        let windows = [agent("working"), agent("idle"), shell(), ended];
        let ubuntu = [agent("blocked"), shell()];
        assert_eq!(
            body(&[env(&windows, true), env(&ubuntu, true)]),
            "3 agents (1 working) and 2 other terminals end. The agents come back with their conversation at the next \
             start. Everything else running in a terminal is lost."
        );
        assert_eq!(
            body(&[env(&[agent("working")], true)]),
            "1 agent (working) ends. The agent comes back with its conversation at the next start. Everything else \
             running in a terminal is lost."
        );
        assert_eq!(
            body(&[env(&[agent("done"), shell()], true)]),
            "1 agent and 1 other terminal end. The agent comes back with its conversation at the next start. Everything \
             else running in a terminal is lost."
        );
        assert_eq!(
            body(&[env(&[shell()], true)]),
            "1 terminal ends. Everything running in a terminal is lost."
        );
        assert_eq!(
            body(&[env(&[shell(), shell()], false)]),
            "2 terminals end. Everything running in a terminal is lost."
        );
    }

    /// An older core, `[resume] enabled = false`, and a session the core was not told of bring no agent back.
    #[test]
    fn it_promises_only_what_comes_back() {
        assert_eq!(
            body(&[env(&[agent("idle")], false)]),
            "1 agent ends. The agent does not come back by itself. Everything running in a terminal is lost."
        );
        assert_eq!(
            body(&[env(&[agent("working"), agent("working")], false)]),
            "2 agents (2 working) end. The agents do not come back by themselves. Everything running in a terminal is \
             lost."
        );
        let some = |envs: &[Env<'_>]| body(envs).split(". ").nth(1).expect("a sentence").to_owned();
        let (one, two) = ([agent("idle")], [agent("idle"), agent("idle")]);
        assert_eq!(
            some(&[env(&one, true), env(&two, false)]),
            "Only 1 of the agents comes back with its conversation at the next start"
        );
        assert_eq!(
            some(&[env(&one, false), env(&two, true)]),
            "Only 2 of the agents come back with their conversation at the next start"
        );
        // Typed into a shell: with its session on the record, and without.
        let typed = |sessions| tab("shell", json!("claude"), sessions, "idle");
        assert_eq!(
            some(&[env(&[typed(1)], true)]),
            "The agent comes back with its conversation at the next start"
        );
        assert_eq!(
            some(&[env(&[typed(0)], true)]),
            "The agent does not come back by itself"
        );
        // A spawned one whose session is not known yet resumes its worktree's latest.
        assert_eq!(
            some(&[env(&[tab("command", json!("codex"), 0, "idle")], true)]),
            "The agent comes back with its conversation at the next start"
        );
        // A command that reports itself as one is an agent to the user, but comes back as a shell.
        let mut reports = tab("command", Value::Null, 0, "working");
        reports.status.as_mut().expect("a status").status.harness = Some("claude".into());
        assert_eq!(
            body(&[env(&[reports], true)]),
            "1 agent (working) ends. The agent does not come back by itself. Everything running in a terminal is lost."
        );
    }

    #[test]
    fn without_a_running_terminal_nothing_is_asked() {
        let ended = [TerminalInfo {
            running: false,
            ..shell()
        }];
        let nothing = Stake::of([env(&ended, true), env(&[], false)], false);
        assert!(nothing.is_nothing() && Stake::of([], false).is_nothing());
        // The last one ended while the dialog was open.
        assert_eq!(dialog(&nothing).body, "No terminal is running.");
        assert!(!Stake::of([env(&[shell()], true)], false).is_nothing());
        // Not listed yet: no counts, and no promise.
        let unlisted = Env {
            terminals: None,
            resumes: true,
        };
        let says = "Every terminal in every environment stops and its program ends.";
        for unknown in [
            Stake::of([unlisted, env(&[agent("idle")], true)], false),
            Stake::of([unlisted], false),
            // The only core is still being connected.
            Stake::of([], true),
        ] {
            assert_eq!(dialog(&unknown).body, says);
            assert!(!unknown.is_nothing());
        }
        // Beside others that are connected it is left out, as the stop leaves it out.
        assert_eq!(
            dialog(&Stake::of([env(&[shell()], true)], true)).body,
            "1 terminal ends. Everything running in a terminal is lost."
        );
    }

    #[test]
    fn it_offers_the_plain_quit_and_starts_on_cancel() {
        let dialog = dialog(&Stake::of([env(&[shell()], true)], false));
        assert_eq!(DialogState::of(&dialog).focus(), Button::Cancel);
        assert_eq!(dialog.action_for(Resolution::Cancelled, false), None);
        assert_eq!(dialog.action_for(Resolution::Alternate, false), Some(Action::Quit));
        assert_eq!(
            dialog.action_for(Resolution::Confirmed, false),
            Some(Action::QuitAndStop)
        );
        assert_eq!(dialog.subject(), Subject::App);
    }

    /// AC-SSH-56: a server that is not connected neither asks a question nor holds one up; the question names it when
    /// there is one.
    #[test]
    fn a_server_that_is_away_is_named_and_not_counted() {
        let away = |names: &[&str]| names.iter().map(|&n| n.to_owned()).collect::<Vec<_>>();
        assert!(Stake::of([], false).keeping(away(&["Build box"])).is_nothing());
        let tabs = [shell()];
        let said = |names| dialog(&Stake::of([env(&tabs, true)], false).keeping(away(names))).body;
        assert!(said(&["Build box"]).ends_with("lost. Build box is not connected: what runs there goes on."));
        assert!(said(&["a", "b", "c"]).ends_with(" a, b and c are not connected: what runs there goes on."));
        assert!(said(&[]).ends_with("lost."));
    }

    /// AC-SSH-56.
    #[test]
    fn what_did_not_stop_is_named_and_quit_is_a_key_away() {
        use StopResult::{Failed, Silent, Unconfirmed};
        let said = |failed: &[(&str, StopResult)]| {
            let named = failed.iter().map(|(name, answer)| ((*name).to_owned(), answer.clone()));
            unstopped(&named.collect::<Vec<_>>()).body
        };
        assert_eq!(
            said(&[("cut", Silent)]),
            "cut does not answer. What runs there goes on."
        );
        assert_eq!(
            said(&[("a", Silent), ("b", Silent), ("c", Silent)]),
            "a, b and c do not answer. What runs there goes on."
        );
        assert_eq!(
            said(&[
                ("late", Unconfirmed),
                ("native", Failed("busy.".into())),
                ("cut", Silent),
                ("wsl:A", Failed("gone".into()))
            ]),
            "Could not stop native: busy; wsl:A: gone. cut does not answer. What runs there goes on. late did not \
             confirm the stop. What runs there may go on."
        );
        let dialog = unstopped(&[("cut".to_owned(), Silent)]);
        assert_eq!(DialogState::of(&dialog).focus(), Button::Confirm);
        assert_eq!(dialog.action_for(Resolution::Confirmed, false), Some(Action::Quit));
        assert_eq!(dialog.action_for(Resolution::Cancelled, false), Some(Action::StayOpen));
        assert_eq!(dialog.subject(), Subject::App);
    }

    #[test]
    fn copy_matches_the_spec() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table =
            toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
        let copy = spec["copy"].as_table().expect("[copy]");
        for (key, ours) in [
            ("confirm_title_quit_stop", TITLE),
            ("confirm_action_quit_keep", KEEP),
            ("confirm_action_quit_stop", STOP),
            ("confirm_quit_stop_unknown", UNKNOWN),
            ("confirm_quit_stop_nothing", NOTHING),
            ("confirm_title_unstopped", TITLE_UNSTOPPED),
            ("confirm_unstopped_failed", FAILED),
            ("confirm_action_quit", QUIT),
            ("confirm_action_stay", STAY),
        ] {
            assert_eq!(copy[key].as_str(), Some(ours), "copy.{key}");
        }
        for (key, ours) in [
            ("quit_stop_agents", AGENTS),
            ("quit_stop_working", WORKING),
            ("quit_stop_others", OTHERS),
            ("quit_stop_terminals", TERMINALS),
            ("quit_stop_return", RETURN),
            ("quit_stop_return_some", RETURN_SOME),
            ("quit_stop_return_none", RETURN_NONE),
            ("quit_stop_rest", [REST, REST_ALL]),
            ("quit_stop_away", AWAY),
            ("unstopped_silent", SILENT),
            ("unstopped_unconfirmed", UNCONFIRMED),
        ] {
            let theirs: Vec<&str> = copy[&format!("confirm_{key}")]
                .as_array()
                .expect("a list")
                .iter()
                .filter_map(toml::Value::as_str)
                .collect();
            assert_eq!(theirs, ours, "copy.confirm_{key}");
        }
    }
}
