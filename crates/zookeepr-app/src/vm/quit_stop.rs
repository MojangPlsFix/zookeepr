//! What `Quit zookeepr` asks before it stops this computer's cores (user, 2026-12-26; D12, D41, AC-MODAL-40): what does not
//! come back as it was at the next start. Idle agents that come back and shells at their prompt are no reason to ask, so
//! it then quits at once. The question offers the way out that keeps everything running beside the stop.
//!
//! An agent counts as coming back only when that is so: its core resumes what the stop ended, and it knows the session.
//! A server is never stopped: what runs there goes on.
//!
//! What did not stop is said in a second question ([`unstopped`]): nothing starts again before the user chose to stay.

use std::collections::BTreeSet;

use zookeepr_proto::msg::{TerminalInfo, TerminalKind};

use crate::vm::close::{Action, Alternate, Dialog, StopResult, stops_with_quit};
use crate::vm::rail::EnvButton;
use crate::vm::status::{self, counts_blocked};
use crate::vm::tabs::{TabStatus, short_name};

/// `copy.confirm_title_quit`, `copy.confirm_action_quit_keep` and `copy.confirm_action_quit`.
pub const TITLE: &str = "Quit zookeepr?";
pub const KEEP: &str = "Quit, keep them running";
pub const QUIT: &str = "Quit";

/// One text for one, and one for several, whose count replaces `{n}`.
type Forms = [&'static str; 2];

/// `copy.confirm_quit_interrupted`: agents that come back, but were at work or wait for the user.
const INTERRUPTED: Forms = [
    "1 agent stops in the middle of its work. It comes back with its conversation.",
    "{n} agents stop in the middle of their work. They come back with their conversation.",
];
/// `copy.confirm_quit_agents`, `_programs` and `_names`: what `{what}` of [`ENDS`] is made of.
const AGENTS: Forms = ["1 agent", "{n} agents"];
const PROGRAMS: Forms = ["1 program", "{n} programs"];
const NAMES: &str = " ({names})";
/// `copy.confirm_quit_ends`.
const ENDS: Forms = [
    "{what} ends and does not come back by itself.",
    "{what} end and do not come back by themselves.",
];
/// `copy.confirm_quit_rest`, `_servers`, `_unknown` and `_nothing`.
const REST: &str = "Everything else comes back at the next start.";
const SERVERS: &str = "What runs on your servers goes on.";
const UNKNOWN: &str =
    "zookeepr does not know yet what runs here. Running programs end and do not come back by themselves.";
const NOTHING: &str = "Nothing is lost any more.";
/// `limits.quit_names`: more programs than these are only counted.
const NAMED: usize = 3;
/// `limits.quit_name_max_chars`.
const NAME_MAX_CHARS: usize = 24;
/// `copy.confirm_unstopped_unconfirmed`, `_failed` and `copy.confirm_action_stay`.
const UNCONFIRMED: &str = "{name} did not confirm the stop. What runs there may go on.";
const FAILED: &str = "Could not stop {failed}.";
const STAY: &str = "Keep zookeepr open";

/// The environments that still read which programs run, before `Quit zookeepr` decides whether to ask.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reads(BTreeSet<String>);

impl Reads {
    /// `read` asks one environment that quitting stops; one it cannot ask is not waited for.
    pub fn start(envs: &[EnvButton], mut read: impl FnMut(&str) -> bool) -> Reads {
        let asked = envs.iter().filter(|env| stops_with_quit(env) && read(&env.id));
        Reads(asked.map(|env| env.id.clone()).collect())
    }

    /// `env` answered, or never will.
    pub fn done(&mut self, env: &str) {
        self.0.remove(env);
    }

    pub fn is_done(&self) -> bool {
        self.0.is_empty()
    }
}

/// One connected environment of this computer.
#[derive(Clone, Copy, Debug)]
pub struct Env<'a> {
    /// `None`: its core has not listed them yet.
    pub terminals: Option<&'a [TerminalInfo]>,
    /// Its core resumes at the next start what this stops.
    pub resumes: bool,
}

/// What quitting ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stake {
    /// Agents that come back, in the middle of a turn.
    interrupted: usize,
    /// Agents that do not come back by themselves.
    agents: usize,
    /// The programs that do not, by name.
    programs: Vec<String>,
    /// Something else runs, and all of it comes back.
    rest: bool,
    /// A connected environment has not told.
    unknown: bool,
    /// Something runs on a server.
    servers: bool,
}

impl Stake {
    /// What runs in the connected `envs` of this computer; `starting`: another one is still being connected, so what runs
    /// there is not known, and not stopped.
    pub fn of<'a>(envs: impl IntoIterator<Item = Env<'a>>, starting: bool) -> Stake {
        let mut stake = Stake::default();
        let (mut rest, mut returns, mut runs) = (false, true, false);
        for env in envs {
            stake.unknown |= env.terminals.is_none();
            for t in env.terminals.unwrap_or_default().iter().filter(|t| t.running) {
                runs = true;
                let reported = t.status.as_ref().and_then(|s| s.status.harness.as_deref());
                let agent = status::harness_of(t.harness.as_deref(), reported).is_some();
                // A shell comes back with the agent typed into it only when the core was told that one's session, a
                // spawned agent also without one, and any program that told how it is resumed.
                let known = t.sessions > 0 || (t.kind == TerminalKind::Command && t.harness.is_some()) || t.resumable;
                let back = env.resumes && known;
                let front = t.foreground.as_deref().filter(|name| !name.is_empty());
                if agent && !back {
                    stake.agents += 1;
                } else if agent && in_a_turn(t) {
                    stake.interrupted += 1;
                } else if !agent && !back && (front.is_some() || t.kind != TerminalKind::Shell) {
                    stake
                        .programs
                        .push(short_name(front.unwrap_or(&t.title), NAME_MAX_CHARS));
                } else {
                    rest = true;
                    returns &= env.resumes;
                }
            }
        }
        stake.unknown |= starting && !runs;
        stake.rest = rest && returns;
        stake
    }

    /// Whether something runs on a server, which goes on.
    pub fn beside(mut self, servers: bool) -> Stake {
        self.servers = servers;
        self
    }

    /// Whether everything comes back as it was, so that there is nothing to ask.
    pub fn is_nothing(&self) -> bool {
        self.interrupted + self.agents + self.programs.len() == 0 && !self.unknown
    }

    fn body(&self) -> String {
        let mut said = Vec::new();
        if self.unknown {
            said.push(UNKNOWN.to_owned());
        } else if self.is_nothing() {
            said.push(NOTHING.to_owned());
        } else {
            if self.interrupted > 0 {
                said.push(form(INTERRUPTED, self.interrupted));
            }
            let programs = self.programs.len();
            let mut what = Vec::new();
            if self.agents > 0 {
                what.push(form(AGENTS, self.agents));
            }
            if programs > 0 {
                let named = programs <= NAMED && self.programs.iter().all(|name| !name.is_empty());
                let names = if named {
                    NAMES.replace("{names}", &self.programs.join(", "))
                } else {
                    String::new()
                };
                what.push(form(PROGRAMS, programs) + &names);
            }
            if !what.is_empty() {
                let ends = ENDS[usize::from(self.agents + programs > 1)];
                said.push(ends.replace("{what}", &what.join(" and ")));
            }
            if self.rest {
                said.push(REST.to_owned());
            }
        }
        if self.servers {
            said.push(SERVERS.to_owned());
        }
        said.join(" ")
    }
}

/// Whether the agent in `t` works, or waits for the user's answer in the middle of it.
fn in_a_turn(t: &TerminalInfo) -> bool {
    let shown = status::shown(t.status.as_ref(), false);
    shown.is_some_and(|shown| shown == TabStatus::Working || counts_blocked(shown))
}

fn form(forms: Forms, n: usize) -> String {
    forms[usize::from(n != 1)].replace("{n}", &n.to_string())
}

/// The question of `Quit zookeepr` about `stake`.
pub fn dialog(stake: &Stake) -> Dialog {
    Dialog {
        title: TITLE.to_owned(),
        body: stake.body(),
        confirm: QUIT.to_owned(),
        action: Action::Quit,
        alternate: Some(Box::new(Alternate {
            label: KEEP.to_owned(),
            action: Action::Leave,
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
    let mut body = Vec::new();
    if !told.is_empty() {
        body.push(FAILED.replace("{failed}", &told));
    }
    let silent = failed.iter().filter(|(_, answer)| *answer == StopResult::Unconfirmed);
    let silent: Vec<&str> = silent.map(|(name, _)| name.as_str()).collect();
    if let Some((last, rest)) = silent.split_last() {
        let and = if rest.is_empty() { "" } else { " and " };
        body.push(UNCONFIRMED.replace("{name}", &format!("{}{and}{last}", rest.join(", "))));
    }
    Dialog {
        title: TITLE.to_owned(),
        body: body.join(" "),
        confirm: QUIT.to_owned(),
        action: Action::Leave,
        alternate: None,
        decline: Some(Box::new(Alternate {
            label: STAY.to_owned(),
            action: Action::StayOpen,
        })),
        option: None,
    }
}

#[cfg(test)]
#[path = "quit_stop_tests.rs"]
mod tests;
