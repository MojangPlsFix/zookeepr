//! A model of an agent, two senders and the user in random order: no message is lost without a word, doubled, joined with
//! another or answers a question.

use std::collections::VecDeque;
use std::time::Duration;

use zookeepr_vt::Hooks;

use super::*;
use crate::term::signals::Signals;

const TICK: u64 = 50;
const T0: u64 = 1_000_000;
/// How many orders are tried; `MODEL_SEEDS=0..200000` tries others.
const SEEDS: u64 = 100;
const PASTE: &str = "\x1b[200~";

fn composer(around: &Around) -> Look {
    match around.before.strip_prefix("> ") {
        Some("") if around.rest.is_empty() => Look::Empty,
        Some(_) => Look::Text,
        None => Look::Unknown,
    }
}

const AGENT: Reads = Reads::Agent(Some(composer));

struct Random(u64);

impl Random {
    fn below(&mut self, end: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % end
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// Codex at its worst: it reads rarely while it starts, takes an Enter that came with the text for a part of that, and may
/// ask its question long after its first composer.
struct Agent {
    vt: Terminal,
    signals: Signals,
    /// What was written to it and not read.
    keys: VecDeque<String>,
    draft: String,
    /// When it shows its composer, when its question comes, when the user answers that, and until when it reads rarely.
    composer_at: u64,
    asks_at: Option<u64>,
    answered_at: u64,
    slow_until: u64,
    asking: bool,
    /// It tells that it asks (Codex, Claude), or not (Copilot).
    reports: bool,
    drew: bool,
    turns: Vec<String>,
    answered_by_a_message: bool,
}

impl Agent {
    fn draw(&mut self, now: u64) {
        let screen = if self.asking {
            "Trust this folder?\r\n\u{276f} 1. Yes\r\n  2. No\r\n".to_owned()
        } else {
            format!("{}\r\n> {}", self.turns.last().map_or("", String::as_str), self.draft)
        };
        let bytes = format!("\x1b[?2004h\x1b[2J\x1b[H{screen}");
        self.vt.write(bytes.as_bytes());
        self.signals.output(&self.vt, bytes.as_bytes(), now);
        self.drew = true;
    }

    fn blocked(&self) -> bool {
        self.asking && self.reports
    }

    fn step(&mut self, now: u64, random: &mut Random) {
        if now < self.composer_at || (now < self.slow_until && !random.one_in(40)) {
            return;
        }
        let (keys, before) = (std::mem::take(&mut self.keys), (self.asking, self.draft.clone()));
        let together = keys.len() > 1;
        for key in keys {
            match key.strip_prefix(PASTE) {
                _ if self.asking => self.answered_by_a_message = true,
                Some(text) => self.draft += text,
                None if together => {}
                None if self.draft.is_empty() => {}
                None => {
                    self.turns.push(std::mem::take(&mut self.draft));
                    self.signals.lock().works();
                    self.signals.turn_began(now);
                }
            }
        }
        if self.asks_at.is_some_and(|at| now >= at) {
            self.asking = now < self.answered_at;
            if !self.asking {
                self.asks_at = None;
            } else if !before.0 && self.reports {
                self.signals.turn_began(now);
            }
        }
        if before != (self.asking, self.draft.clone()) || now < self.composer_at + TICK {
            self.draw(now);
        }
    }
}

enum Sending {
    Tries {
        until: u64,
    },
    /// The next part, and since when that is asked for.
    Types {
        part: usize,
        since: u64,
    },
    Waits {
        since: u64,
        again: bool,
    },
    /// `Err(true)`: refused, and nothing was typed.
    Heard(Result<bool, bool>),
}

struct Message {
    text: String,
    starts: u64,
    state: Sending,
}

impl Message {
    fn step(&mut self, agent: &mut Agent, now: u64) {
        let blocked = agent.blocked();
        let mut state = agent.signals.lock();
        let vt = &agent.vt;
        self.state = match self.state {
            Sending::Tries { until } if now >= self.starts => {
                state.reads(AGENT);
                match state.refuses(vt, now, true, Some(Sender::Message)) {
                    _ if blocked => Sending::Heard(Err(true)),
                    Some(refused) if refused == control::question_refusal() || now >= until => {
                        Sending::Heard(Err(true))
                    }
                    Some(_) => return,
                    None => {
                        state.message = state.message(vt);
                        state.line.clear();
                        state.typed_for = true;
                        state.enters(vt, &self.text, now);
                        Sending::Types { part: 0, since: now }
                    }
                }
            }
            // The second part comes a moment behind the first.
            Sending::Types { part, since } if now >= since => {
                let may = if blocked {
                    May::Stop
                } else {
                    state.may(vt, part > 0, Duration::from_millis(now - since))
                };
                match may {
                    May::Later => return,
                    May::Stop => {
                        state.stopped(part > 0);
                        Sending::Heard(Err(part == 0))
                    }
                    May::Go if part == 0 => {
                        agent.keys.push_back(format!("{PASTE}{}", self.text));
                        Sending::Types {
                            part: 1,
                            since: now + 2 * TICK,
                        }
                    }
                    May::Go => {
                        agent.keys.push_back("\r".to_owned());
                        Sending::Waits {
                            since: now,
                            again: false,
                        }
                    }
                }
            }
            Sending::Waits { since, again: false } if now - since >= AGAIN_MS => {
                if !blocked && state.stands_alone(vt) {
                    agent.keys.push_back("\r".to_owned());
                }
                Sending::Waits { since, again: true }
            }
            Sending::Waits { since, .. } => {
                let first = state.is_first();
                let told = match state.fate(vt, blocked) {
                    Some(fate) => fate.verdict(first, now - since),
                    None => Some(Ok(false)),
                };
                let Some(told) = told else { return };
                state.was_told();
                Sending::Heard(told.map_err(|_| false))
            }
            _ => return,
        };
    }

    /// The core goes away: the sender hears that the message may have gone in, once anything of it may have.
    fn cut(&mut self) {
        if matches!(self.state, Sending::Types { .. } | Sending::Waits { .. }) {
            self.state = Sending::Heard(Err(false));
        }
    }
}

fn run(seed: u64) {
    let mut random = Random(seed);
    let composer_at = T0 + random.below(4_000);
    let asks_at = random.one_in(2).then(|| composer_at + random.below(4_000));
    let mut agent = Agent {
        vt: Terminal::new(32, 5, Hooks::new()).unwrap(),
        signals: Signals::default(),
        keys: VecDeque::new(),
        draft: String::new(),
        composer_at,
        asks_at,
        answered_at: asks_at.unwrap_or(0) + 3_000 + random.below(9_000),
        slow_until: composer_at + random.below(9_000),
        asking: false,
        reports: random.one_in(2),
        drew: false,
        turns: Vec::new(),
        answered_by_a_message: false,
    };
    agent.signals.lock().reads(AGENT);
    let restart_at = random.one_in(3).then(|| T0 + random.below(20_000));
    let mut messages: Vec<Message> = (0..3)
        .map(|n| {
            let starts = T0 + random.below(12_000);
            Message {
                text: format!("message-{n}"),
                starts,
                state: Sending::Tries { until: starts + 25_000 },
            }
        })
        .collect();
    let mut restarted = false;
    for now in (T0..T0 + 100_000).step_by(TICK as usize) {
        if !restarted && restart_at.is_some_and(|at| now >= at) {
            restarted = true;
            messages.iter_mut().for_each(Message::cut);
            let left = agent.signals.lock().left(&agent.vt, now);
            agent.signals = Signals::default();
            agent.signals.restore(&agent.vt, AGENT, Some(left), false, false, now);
        }
        agent.step(now, &mut random);
        // Nothing else changes what they see but the time.
        if std::mem::take(&mut agent.drew) || now.is_multiple_of(5 * TICK) {
            for message in &mut messages {
                message.step(&mut agent, now);
            }
        }
        let heard = messages
            .iter()
            .all(|message| matches!(message.state, Sending::Heard(_)));
        let settled = agent.keys.is_empty() && agent.asks_at.is_none();
        if heard && settled && (restarted || restart_at.is_none()) {
            break;
        }
    }
    // What stands there goes with the next Enter, whoever presses it.
    agent.turns.push(std::mem::take(&mut agent.draft));
    assert!(!agent.answered_by_a_message, "seed {seed}: a question was answered");
    for Message { text, state, .. } in &messages {
        let whole = agent.turns.iter().filter(|turn| *turn == text).count();
        let within = agent.turns.iter().filter(|turn| turn.contains(text.as_str())).count();
        let Sending::Heard(heard) = state else {
            panic!("seed {seed}: {text} was never answered");
        };
        assert_eq!(whole, within, "seed {seed}: {text} was joined: {:?}", agent.turns);
        match heard {
            Ok(_) => assert_eq!(whole, 1, "seed {seed}: {text} was lost: {:?}", agent.turns),
            Err(true) => assert_eq!(whole, 0, "seed {seed}: {text} went in and was refused"),
            Err(false) => assert!(whole <= 1, "seed {seed}: {text} was doubled"),
        }
    }
}

#[test]
fn no_message_is_lost_without_a_word_joined_or_answers_a_question() {
    let part = |n: usize| {
        let seeds = std::env::var("MODEL_SEEDS").ok()?;
        seeds.split("..").nth(n)?.parse().ok()
    };
    let seeds: std::ops::Range<u64> = part(0).unwrap_or(0)..part(1).unwrap_or(SEEDS);
    let bad: Vec<_> = seeds
        .filter(|seed| std::panic::catch_unwind(|| run(*seed)).is_err())
        .collect();
    assert!(bad.is_empty(), "{} {bad:?}", bad.len());
}
