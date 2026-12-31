//! The start of an environment's link: the attempt and its deadline, and what goes to the core first.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use serde_json::json;
use zookeepr_proto::msg::EVENTS_SUBSCRIBE;

use super::{EnvConn, Pending};
use crate::conn::{Before, Inbox, Incoming, Item, Launch, Link, THREAD_STACK, Wire};
use crate::vm::conn_state::Phase;
use crate::vm::server::End;
use crate::vm::trust::is_server;

/// Whether zookeepr may be put on a server where it is not (`vm/set_up.rs`).
#[derive(Debug, Default)]
pub(super) struct SetUp {
    /// The current link waits for the user's answer.
    pub(super) asks: bool,
    /// He said yes, for the next link too, until one has its core.
    agreed: bool,
}

impl EnvConn {
    /// Whether the link waits until the user says whether zookeepr may be put there.
    pub fn asks_set_up(&self) -> bool {
        self.set_up.asks
    }

    /// The user's answer: to the link that waits for it, else for the next one.
    pub fn answer_set_up(&mut self, yes: bool) {
        self.set_up.agreed = yes;
        if std::mem::take(&mut self.set_up.asks)
            && let Some(link) = &self.link
        {
            link.answer_set_up(yes);
        }
    }

    /// Whether the link is subscribed and the core's first lists arrived: only then does the app get the core's
    /// events and app-only requests (`focus_requested`), which a core drops while no subscribed app is attached.
    /// The `welcome` (phase `Connected`) comes before both.
    pub fn listed(&self) -> bool {
        self.link.is_some()
            && self.state.phase() == Phase::Connected
            && self.upgrade.connects()
            && !self.pending.values().any(|p| {
                matches!(
                    p,
                    Pending::Subscribe
                        | Pending::TerminalList
                        | Pending::ProjectList
                        | Pending::WorktreeList { project: None }
                )
            })
    }

    /// The next attempt's launch. One that no user started does not install zookeepr again where it was before.
    pub(super) fn next_launch(&self) -> Option<Launch> {
        let mut launch = self.spec.launch.clone()?;
        let known = self.was_at.is_some() && self.was_at == self.address();
        if let Some(Before::Server(ssh)) = launch.deploy.as_mut() {
            ssh.known = known && !ssh.asking;
            ssh.agreed = self.set_up.agreed;
        }
        Some(launch)
    }

    /// Spawns the bridge (one attempt at `now`) and says `hello`. A spawn failure is a lost link; the caller
    /// schedules the next attempt with [`ConnState::retry_at`].
    pub fn connect(&mut self, inbox: &Inbox, now: u64) -> Result<(), String> {
        let Some(launch) = self.next_launch() else {
            return Err(format!("{} is not deployed", self.spec.id));
        };
        self.link_no += 1;
        self.answered = false;
        self.link_build = None;
        self.state.attempt(now);
        self.state.set_asked(launch.asks());
        match Link::spawn(&launch, inbox, self.index, self.link_no) {
            Ok(link) => {
                link.wire.hello_app(&self.spec.id);
                self.link = Some(link);
                if !launch.times_itself() {
                    self.watch(inbox, now);
                }
                Ok(())
            }
            Err(err) => {
                let why = format!("cannot start {}: {err}", launch.program.display());
                if is_server(&self.spec.id) {
                    self.state.ended_by(End::Ssh(why.clone()));
                }
                self.state.lost(now);
                Err(why)
            }
        }
    }

    /// Queues [`Item::NoWelcome`] for the current link at the attempt's connect deadline, unless the attempt is
    /// answered or over first (then the thread ends at once). A thread rather than a UI timer: a cancelled timer
    /// still wakes the idle app once it elapses (AC-BUD idle wakeups).
    pub(super) fn watch(&mut self, inbox: &Inbox, now: u64) {
        let Some(at) = self.state.welcome_deadline() else {
            return;
        };
        let (tx, rx) = mpsc::channel::<()>();
        let wait = Duration::from_millis(at.saturating_sub(now));
        let item = Incoming {
            env: self.index,
            link: self.link_no,
            item: Item::NoWelcome,
        };
        let inbox = inbox.clone();
        let spawned = thread::Builder::new()
            .name(format!("zk-conn-d{}", self.index))
            .stack_size(THREAD_STACK)
            .spawn(move || {
                if rx.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
                    inbox.push(item);
                }
            });
        match spawned {
            Ok(_) => self.watchdog = Some(tx),
            Err(err) => tracing::error!(%err, "a connection has no deadline"),
        }
    }

    /// Uses an already running link (tests drive the wire directly).
    pub fn adopt(&mut self, wire: Wire, now: u64) -> u64 {
        self.link_no += 1;
        self.answered = false;
        self.link_build = None;
        self.state.attempt(now);
        wire.hello_app(&self.spec.id);
        self.link = Some(Link::adopted(wire));
        self.link_no
    }

    /// After `welcome` (or a refused silent restart): `core.settings`, `display.set`, then `events.subscribe`.
    pub(super) fn connect_sequence(&mut self) {
        self.send_preferences();
        self.request(EVENTS_SUBSCRIBE, json!({}), Pending::Subscribe);
    }
}
