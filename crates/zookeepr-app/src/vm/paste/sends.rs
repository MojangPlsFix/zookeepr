//! The pastes and drops on their way to servers (AC-SSH-64, AC-SSH-87): whose turn it is, what an answer or `Cancel` means,
//! and the line over the terminal. A server gets one after the other. Pure; `ui/root/send.rs` reads, sends and draws.

use std::collections::{HashMap, VecDeque};

use super::send;

/// How long after the paste its line shows, in ms.
pub const TELL_AFTER_MS: u64 = 500;

/// Where one paste is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Others to that server come first.
    Waits,
    /// Its files are being opened, or its next part read; `sent`: the core has some of it.
    Reads { sent: bool },
    /// The core has not answered a part; `last`: with it everything is there.
    Asks { last: bool },
    /// Given up. The next one waits for the answers that are still out, so that it takes none of them for its own.
    Ends { answers: u8 },
}

/// One paste or drop; `W` is what the UI keeps for it.
struct Sending<W> {
    id: u64,
    tab: String,
    names: Vec<String>,
    /// The file that is being sent, and how much of all of them.
    at: usize,
    percent: u64,
    since_ms: u64,
    state: State,
    work: W,
}

/// What is to be done now.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Nothing,
    /// Open the files of paste `.0`.
    Open(u64),
    /// Read the next part of paste `.0`.
    Read(u64),
    /// The core has a part of a paste for this tab that nobody wants: it is told to drop it ([`Sends::dropping`]).
    Drop {
        tab: String,
    },
}

/// How a paste ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Over<W> {
    /// Everything is there, at these paths.
    Sent {
        tab: String,
        what: String,
        paths: Vec<String>,
        work: W,
    },
    /// It failed for this reason; `begun`: the core had some of it.
    Failed {
        tab: String,
        what: String,
        why: String,
        begun: bool,
    },
}

/// The line over a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// `text` and how much of it is there; `Cancel`.
    Sending { text: String, percent: Option<u64> },
    /// Why nothing was typed; `Dismiss`.
    Failed(String),
}

/// The pastes of every server.
pub struct Sends<W> {
    next: u64,
    /// By environment id; the first of each has its turn.
    queues: HashMap<String, VecDeque<Sending<W>>>,
    /// By tab: why its last paste failed, until he dismisses it.
    failed: HashMap<String, String>,
}

impl<W> Default for Sends<W> {
    fn default() -> Self {
        Sends {
            next: 0,
            queues: HashMap::new(),
            failed: HashMap::new(),
        }
    }
}

impl<W> Sends<W> {
    /// A paste of files called `names` into `tab` of environment `env`.
    pub fn push(&mut self, env: &str, tab: &str, names: Vec<String>, work: W, now_ms: u64) -> Next {
        self.failed.remove(tab);
        self.next += 1;
        self.queues.entry(env.to_owned()).or_default().push_back(Sending {
            id: self.next,
            tab: tab.to_owned(),
            names,
            at: 0,
            percent: 0,
            since_ms: now_ms,
            state: State::Waits,
            work,
        });
        self.turn(env)
    }

    /// The first paste to `env` starts if it waits for that.
    pub fn turn(&mut self, env: &str) -> Next {
        match self.queues.get_mut(env).and_then(VecDeque::front_mut) {
            Some(first) if first.state == State::Waits => {
                first.state = State::Reads { sent: false };
                Next::Open(first.id)
            }
            _ => Next::Nothing,
        }
    }

    /// What the UI keeps for paste `id` while it is being read; `None` once it was given up.
    pub fn reading(&mut self, env: &str, id: u64) -> Option<(&str, &mut W)> {
        let first = self.queues.get_mut(env)?.front_mut()?;
        let reads = matches!(first.state, State::Reads { .. });
        (first.id == id && reads).then_some((first.tab.as_str(), &mut first.work))
    }

    /// A part of the first paste to `env` goes out: of its file `at`, up to `percent` of all.
    pub fn asked(&mut self, env: &str, at: usize, percent: u64, last: bool) {
        if let Some(first) = self.queues.get_mut(env).and_then(VecDeque::front_mut) {
            (first.at, first.percent) = (at, percent);
            first.state = State::Asks { last };
        }
    }

    /// The core of `env` answered a part for `tab`, or its connection ended.
    pub fn answered(&mut self, env: &str, tab: &str, result: Result<Vec<String>, String>) -> (Next, Option<Over<W>>) {
        let nothing = (Next::Nothing, None);
        let Some(queue) = self.queues.get_mut(env) else {
            return nothing;
        };
        let Some(first) = queue.front_mut().filter(|first| first.tab == tab) else {
            return nothing;
        };
        match (first.state, result) {
            (State::Ends { answers }, _) if answers > 1 => {
                first.state = State::Ends { answers: answers - 1 };
                nothing
            }
            (State::Ends { .. }, _) => {
                queue.pop_front();
                (self.turn(env), None)
            }
            (State::Asks { last: false }, Ok(_)) => {
                first.state = State::Reads { sent: true };
                (Next::Read(first.id), None)
            }
            (State::Asks { .. }, Ok(paths)) => {
                let over = queue.pop_front().map(|done| Over::Sent {
                    what: send::what(&done.names),
                    tab: done.tab,
                    paths,
                    work: done.work,
                });
                (self.turn(env), over)
            }
            (State::Asks { .. }, Err(why)) => {
                let over = queue.pop_front().map(|over| over.failed(why, true));
                (self.turn(env), over)
            }
            // Nobody asked.
            (State::Waits | State::Reads { .. }, _) => nothing,
        }
    }

    /// Paste `id`, which is being read, cannot go on: `why`. The core may have to drop the start of it.
    pub fn stopped(&mut self, env: &str, id: u64, why: String) -> (Next, Option<Over<W>>)
    where
        W: Default,
    {
        if self.reading(env, id).is_none() {
            return (Next::Nothing, None);
        }
        let Some(first) = self.queues.get_mut(env).and_then(VecDeque::front_mut) else {
            return (Next::Nothing, None);
        };
        let begun = first.state == State::Reads { sent: true };
        let over = Over::Failed {
            tab: first.tab.clone(),
            what: send::what(&first.names),
            why,
            begun,
        };
        (self.give_up(env, 0), Some(over))
    }

    /// The connection to `env` ended with the reason `why`. A part that was out is answered with it; the paste whose next
    /// part is only being read would go on over the next connection, whose core knows nothing of it.
    pub fn lost(&mut self, env: &str, why: &str) -> (Next, Option<Over<W>>) {
        let Some(queue) = self.queues.get_mut(env) else {
            return (Next::Nothing, None);
        };
        let over = queue.pop_front_if(|first| first.state == State::Reads { sent: true });
        let over = over.map(|over| over.failed(why.to_owned(), true));
        (self.turn(env), over)
    }

    /// He gives up the paste whose line `tab` shows, or its message. `None` when it shows none.
    pub fn cancel(&mut self, tab: &str) -> Option<(String, Next)>
    where
        W: Default,
    {
        if self.failed.remove(tab).is_some() {
            return None;
        }
        let shown = |sending: &Sending<W>| sending.tab == tab && !matches!(sending.state, State::Ends { .. });
        let (env, at) = self
            .queues
            .iter()
            .find_map(|(env, queue)| Some((env.clone(), queue.iter().position(shown)?)))?;
        let next = self.give_up(&env, at);
        Some((env, next))
    }

    /// The environment of a paste whose tab is not among `listed`, the terminals there are; the first of them.
    pub fn orphan(&self, listed: impl Fn(&str) -> bool) -> Option<String> {
        let lost = |sending: &&Sending<W>| !matches!(sending.state, State::Ends { .. }) && !listed(&sending.tab);
        self.queues
            .values()
            .flatten()
            .find(lost)
            .map(|sending| sending.tab.clone())
    }

    /// Paste `at` of `env`'s queue goes, at once or with the last answer that is out.
    fn give_up(&mut self, env: &str, at: usize) -> Next
    where
        W: Default,
    {
        let Some(queue) = self.queues.get_mut(env) else {
            return Next::Nothing;
        };
        let Some(sending) = queue.get_mut(at) else {
            return Next::Nothing;
        };
        // What it was reading ends with it.
        sending.work = W::default();
        match sending.state {
            State::Waits | State::Reads { sent: false } => {
                queue.remove(at);
                self.turn(env)
            }
            State::Reads { sent: true } | State::Asks { last: false } => {
                let answers = u8::from(sending.state == State::Asks { last: false });
                sending.state = State::Ends { answers };
                Next::Drop {
                    tab: sending.tab.clone(),
                }
            }
            State::Asks { last: true } => {
                sending.state = State::Ends { answers: 1 };
                Next::Nothing
            }
            State::Ends { .. } => Next::Nothing,
        }
    }

    /// The core of `env` is told to drop what it has ([`Next::Drop`]), or cannot be, since the connection is gone.
    pub fn dropping(&mut self, env: &str, told: bool) -> Next {
        let Some(queue) = self.queues.get_mut(env) else {
            return Next::Nothing;
        };
        let Some(first) = queue.front_mut() else {
            return Next::Nothing;
        };
        let State::Ends { answers } = &mut first.state else {
            return Next::Nothing;
        };
        *answers += u8::from(told);
        if *answers == 0 {
            queue.pop_front();
        }
        self.turn(env)
    }

    /// `tab` shows why its paste failed.
    pub fn fail(&mut self, tab: &str, text: String) {
        self.failed.insert(tab.to_owned(), text);
    }

    /// The line over `tab`, whose server is called `server`.
    pub fn line(&self, tab: &str, server: &str, now_ms: u64) -> Option<Line> {
        if let Some(text) = self.failed.get(tab) {
            return Some(Line::Failed(text.clone()));
        }
        let shown = |sending: &&Sending<W>| sending.tab == tab && !matches!(sending.state, State::Ends { .. });
        let sending = self.queues.values().find_map(|queue| queue.iter().find(shown))?;
        if now_ms.saturating_sub(sending.since_ms) < TELL_AFTER_MS {
            return None;
        }
        Some(if sending.state == State::Waits {
            Line::Sending {
                text: send::waits(&send::what(&sending.names), server),
                percent: None,
            }
        } else {
            Line::Sending {
                text: send::sending(&sending.names, sending.at, server),
                percent: Some(sending.percent),
            }
        })
    }
}

impl<W> Sending<W> {
    fn failed(self, why: String, begun: bool) -> Over<W> {
        Over::Failed {
            what: send::what(&self.names),
            tab: self.tab,
            why,
            begun,
        }
    }
}

#[cfg(test)]
#[path = "sends_tests.rs"]
mod tests;
