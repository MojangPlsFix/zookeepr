//! What `Quit zookeepr` asks before it stops this computer's cores (user, 2026-12-26; D12, D41, AC-MODAL-40): what does not
//! come back as it was at the next start. Idle agents that come back and shells at their prompt are no reason to ask, so
//! it then quits at once. The question offers the way out that keeps everything running beside the stop.
//!
//! An agent counts as coming back only when that is so: its core resumes what the stop ended, and it knows the session.
//! A server is never stopped: what runs there goes on.
//!
//! What did not stop is said in a second question ([`unstopped`]): nothing starts again before the user chose to stay.

use std::collections::BTreeSet;

use zookeepr_proto::msg::{Lost, TerminalInfo, TerminalKind};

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
/// `copy.confirm_quit_unsure`: agents that come back and never said what they do.
const UNSURE: Forms = [
    "1 agent may be in the middle of its work. It comes back with its conversation.",
    "{n} agents may be in the middle of their work. They come back with their conversation.",
];
/// `copy.confirm_quit_jobs`: shells of a core that does not tell what runs in their background.
const JOBS: Forms = [
    "1 shell may have programs in its background, which end.",
    "{n} shells may have programs in their background, which end.",
];
/// `copy.confirm_quit_agents`, `_programs` and `_names`: what `{what}` of [`ENDS`] is made of.
const AGENTS: Forms = ["1 agent", "{n} agents"];
const PROGRAMS: Forms = ["1 program", "{n} programs"];
const NAMES: &str = " ({names})";
/// `copy.confirm_quit_names_more`: the names of the first ones, and how many others there are.
const NAMES_MORE: &str = " ({names} and {n} more)";
/// `copy.confirm_quit_ends`.
const ENDS: Forms = [
    "{what} ends and does not come back by itself.",
    "{what} end and do not come back by themselves.",
];
/// `copy.confirm_quit_rest`, `_servers`, `_unknown`, `_starting` and `_nothing`.
const REST: &str = "Everything else comes back.";
const SERVERS: &str = "What runs on your servers goes on.";
const UNKNOWN: &str =
    "zookeepr does not know yet what runs here. Running programs end and do not come back by themselves.";
const STARTING: &str = "zookeepr is still connecting. What runs where it is not connected yet goes on.";
const NOTHING: &str = "Nothing is lost any more.";
/// `limits.quit_names`: more agents or programs than these are counted behind them.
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
    /// The terminals, and the names of what runs outside them and ends too (`terminal.detached`). `None`: its core has not
    /// told what runs, or not since it was asked.
    pub programs: Option<(&'a [TerminalInfo], &'a [String])>,
    /// Its core resumes at the next start what this stops.
    pub resumes: bool,
    /// Its core tells what runs in the background of a shell ([`TerminalInfo::jobs`]).
    pub tells_jobs: bool,
}

/// What quitting ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stake {
    /// Agents that come back, in the middle of a turn.
    interrupted: usize,
    /// Agents that come back and never said what they do.
    unsure: usize,
    /// Agents that do not come back by themselves, by their tabs' titles.
    agents: Vec<String>,
    /// The programs that do not, by name.
    programs: Vec<String>,
    /// Shells, also under an agent, that may run something in the background, of a core that does not tell.
    untold: usize,
    /// Something else runs, and all of it comes back.
    rest: bool,
    /// A connected environment has not told.
    unknown: bool,
    /// Nothing runs where it is connected, and another environment is still being connected. That one is not stopped.
    starting: bool,
    /// Something runs on a server.
    servers: bool,
}

impl Stake {
    /// What runs in the connected `envs` of this computer; `starting`: another one is still being connected.
    pub fn of<'a>(envs: impl IntoIterator<Item = Env<'a>>, starting: bool) -> Stake {
        let mut stake = Stake::default();
        let (mut rest, mut returns, mut runs) = (false, true, false);
        for env in envs {
            stake.unknown |= env.programs.is_none();
            let (terminals, detached) = env.programs.unwrap_or_default();
            runs |= !detached.is_empty();
            let named = detached.iter().map(|name| short_name(name, NAME_MAX_CHARS));
            stake.programs.extend(named);
            for t in terminals.iter().filter(|t| t.running) {
                runs = true;
                let agent = t.agent().is_some();
                match t.lost(env.resumes) {
                    Some(Lost::Agent(_)) => stake.agents.push(short_name(&t.title, NAME_MAX_CHARS)),
                    Some(Lost::Program(name)) => stake.programs.push(short_name(name, NAME_MAX_CHARS)),
                    None if agent && t.status.is_none() => stake.unsure += 1,
                    None if agent && in_a_turn(t) => stake.interrupted += 1,
                    None => {
                        rest = true;
                        // A tab opened for a client of tmux or screen does not come back; its sessions go on.
                        returns &= env.resumes && (agent || t.kind == TerminalKind::Shell);
                    }
                }
                // Whatever is in front.
                stake
                    .programs
                    .extend(t.jobs.iter().map(|name| short_name(name, NAME_MAX_CHARS)));
                stake.untold += usize::from(t.kind == TerminalKind::Shell && !env.tells_jobs);
            }
        }
        stake.starting = starting && !runs && !stake.unknown;
        stake.rest = rest && returns && !stake.unknown;
        stake
    }

    /// Whether something runs on a server, which goes on.
    pub fn beside(mut self, servers: bool) -> Stake {
        self.servers = servers;
        self
    }

    /// Whether everything comes back as it was, so that there is nothing to ask.
    pub fn is_nothing(&self) -> bool {
        self.interrupted + self.unsure + self.agents.len() + self.programs.len() + self.untold == 0
            && !self.unknown
            && !self.starting
    }

    fn body(&self) -> String {
        let mut said = Vec::new();
        if self.is_nothing() {
            said.push(NOTHING.to_owned());
        } else {
            if self.unknown {
                said.push(UNKNOWN.to_owned());
            }
            if self.starting {
                said.push(STARTING.to_owned());
            }
            for (forms, n) in [(INTERRUPTED, self.interrupted), (UNSURE, self.unsure)] {
                if n > 0 {
                    said.push(form(forms, n));
                }
            }
            let ending = [(AGENTS, &self.agents), (PROGRAMS, &self.programs)];
            let ending = ending.into_iter().filter(|(_, names)| !names.is_empty());
            let what: Vec<String> = ending
                .map(|(forms, names)| form(forms, names.len()) + &named(names))
                .collect();
            if !what.is_empty() {
                let ends = ENDS[usize::from(self.agents.len() + self.programs.len() > 1)];
                said.push(ends.replace("{what}", &what.join(" and ")));
            }
            if self.untold > 0 {
                said.push(form(JOBS, self.untold));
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
    let shown = status::close_status(t.status.as_ref(), false);
    shown.is_some_and(|shown| shown == TabStatus::Working || counts_blocked(shown))
}

fn form(forms: Forms, n: usize) -> String {
    forms[usize::from(n != 1)].replace("{n}", &n.to_string())
}

/// The first of `names` in parentheses, and how many more there are; one without a name is only counted.
fn named(names: &[String]) -> String {
    let shown = names.iter().filter(|name| !name.is_empty());
    let shown: Vec<&str> = shown.take(NAMED).map(String::as_str).collect();
    match (shown.len(), names.len() - shown.len()) {
        (0, _) => String::new(),
        (_, 0) => NAMES.replace("{names}", &shown.join(", ")),
        (_, more) => NAMES_MORE
            .replace("{names}", &shown.join(", "))
            .replace("{n}", &more.to_string()),
    }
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

/// `copy.confirm_title_restart_here` and `copy.confirm_action_restart_here`.
pub const RESTART_TITLE: &str = "Restart zookeepr here?";
pub const RESTART: &str = "Restart";

/// The question before a core starts again from this desktop (`vm/network_login.rs`), about what does not come back.
pub fn restart_dialog(stake: &Stake) -> Dialog {
    Dialog {
        title: RESTART_TITLE.to_owned(),
        body: stake.body(),
        confirm: RESTART.to_owned(),
        action: Action::RestartHere,
        alternate: None,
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
