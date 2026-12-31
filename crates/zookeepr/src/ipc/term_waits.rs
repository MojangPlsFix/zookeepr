//! The answers of the terminal verbs that wait: a message held while the user has an unfinished line in the
//! terminal, and `terminal wait`. Both wait like `agent wait`: on the hub's pulse, with the timeout on the daemon
//! clock and an end when their client leaves; an idle wait costs no work.

use std::thread;
use std::time::Duration;

use serde_json::Value;
use zookeepr_proto::agent::WAIT_TIMEOUT_MAX_S;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::terminal::{SEND_HOLD_S, TerminalWait, TerminalWaited, WaitedFor};

use super::hub::{ClientId, Waiter};
use super::server::Shared;
use crate::term::control;
use crate::term::signals::{AGAIN_MS, SEEN_MS, TAKEN_MS};
use crate::term::waiting::Over;

/// Logged (debug) once a message waits for the user's line: tests wait for it before they type on.
const HELD: &str = "message held for the user's line";
/// Logged (debug) once a `terminal wait` watches its terminal.
const WATCHING: &str = "terminal wait watching";

/// The default `terminal.wait` timeout, as the CLI's `agent wait`'s.
const WAIT_DEFAULT_S: u64 = 110;

/// Asks `check` after every change until it answers, at the latest when `timeout_s` passed on the daemon clock
/// (`check(true)` must answer). Without an answer it may name the wall time at which to ask again though nothing
/// changed. A client that leaves ends the wait: nothing it asked for happens later.
fn until<T>(
    shared: &Shared,
    client: ClientId,
    id: &TerminalId,
    timeout_s: u64,
    mut check: impl FnMut(bool) -> Result<T, Option<u64>>,
) -> Result<T, ErrorBody> {
    let left = || ErrorBody::new(ErrorCode::Unavailable, "the client that waited left");
    let clock = &shared.clock;
    let deadline = clock.mono_ms().saturating_add(timeout_s * 1000);
    let waiter = shared
        .hub
        .wait_begin(Waiter::new(client, vec![id.clone()], deadline))
        .ok_or_else(left)?;
    let waited = loop {
        let seen = shared.hub.pulse.now();
        if waiter.take().1 {
            break Err(left());
        }
        let now = clock.mono_ms();
        let again = match check(now >= deadline) {
            Ok(over) => break Ok(over),
            Err(again) => again.map(|at| now.saturating_add(at.saturating_sub(clock.wall_ms()).max(1))),
        };
        if let Some(at) = again {
            shared.hub.wait_at(&waiter, at);
        }
        let next = again.map_or(deadline, |at| at.min(deadline));
        // A virtual clock moves only with `test.clock`, which fires the deadline.
        let limit = (!clock.is_virtual()).then(|| Duration::from_millis(next.saturating_sub(now)));
        shared.hub.pulse.wait_past(seen, limit);
    };
    shared.hub.wait_end(&waiter);
    waited
}

/// `attempt`, again each time the user sends or clears the line that held it back ([`control::held_refusal`]), and while
/// the agent still starts ([`control::starting_refusal`]) or has not taken the message before
/// ([`control::pending_refusal`]), for [`SEND_HOLD_S`]; then that refusal.
pub fn deliver<T>(
    shared: &Shared,
    client: ClientId,
    id: &TerminalId,
    from: Option<&TerminalId>,
    mut attempt: impl FnMut() -> Result<T, ErrorBody>,
) -> Result<T, ErrorBody> {
    let held = control::held_refusal();
    let others = [control::starting_refusal(), control::pending_refusal()];
    let is_held = |result: &Result<T, ErrorBody>| matches!(result, Err(err) if *err == held);
    let waits = |result: &Result<T, ErrorBody>| is_held(result) || matches!(result, Err(err) if others.contains(err));
    let first = attempt();
    if !waits(&first) {
        return first;
    }
    let signals = shared.terminals.signals(id)?;
    let _watching = signals.watch_line();
    // Shown in the app while it waits for his line.
    let name = || shared.terminals.holding(id, from);
    let mut named = is_held(&first).then(name).transpose()?;
    tracing::debug!(terminal = %id, "{HELD}");
    until(shared, client, id, SEND_HOLD_S, |timed_out| {
        // The program takes the Enter that just freed the line before the text follows it, and one that writes without end
        // wakes this no more often.
        thread::sleep(control::ENTER_DELAY);
        let result = attempt();
        if is_held(&result) && named.is_none() {
            named = name().ok();
        }
        if timed_out || !waits(&result) {
            Ok(result)
        } else {
            Err(shared.terminals.line_due(id))
        }
    })?
}

/// What is known of the message `sent` says was typed into terminal `id`: an agent that took it adds `taken`. One whose
/// text still stands in the agent's input after [`TAKEN_MS`], of which nothing was seen after [`SEEN_MS`], or that the agent's
/// first question overtook, was not sent off.
pub fn taken(shared: &Shared, client: ClientId, id: &TerminalId, mut sent: Value) -> Result<Value, ErrorBody> {
    if shared.terminals.fate(id).is_none() {
        return Ok(sent);
    }
    let signals = shared.terminals.signals(id)?;
    let _watching = signals.watch();
    let clock = &shared.clock;
    let since = clock.mono_ms();
    let mut again = false;
    let told = until(shared, client, id, SEEN_MS / 1000, |timed_out| {
        let waited = if timed_out {
            SEEN_MS
        } else {
            clock.mono_ms().saturating_sub(since)
        };
        let Some((fate, first)) = shared.terminals.fate(id) else {
            return Ok(Ok(false));
        };
        if waited >= AGAIN_MS && !std::mem::replace(&mut again, waited >= AGAIN_MS) {
            shared.terminals.enter_again(id);
        }
        let next = [AGAIN_MS, TAKEN_MS].into_iter().find(|at| *at > waited);
        fate.verdict(first, waited)
            .ok_or(next.map(|at| clock.wall_ms().saturating_add(at - waited)))
    })?;
    shared.terminals.followed(id);
    if told? {
        sent["taken"] = true.into();
    }
    Ok(sent)
}

/// `terminal.wait`.
pub fn wait(shared: &Shared, client: ClientId, params: &TerminalWait) -> Result<TerminalWaited, ErrorBody> {
    let timeout_s = params.timeout_s.unwrap_or(WAIT_DEFAULT_S).min(WAIT_TIMEOUT_MAX_S);
    let wait = shared.terminals.start_wait(params)?;
    tracing::debug!(terminal = %params.id, "{WATCHING}");
    let over = until(shared, client, &params.id, timeout_s, |timed_out| {
        let (over, again) = wait.over(shared.clock.wall_ms());
        if timed_out || over.is_some() {
            Ok(over)
        } else {
            Err(again)
        }
    })?;
    let mut waited = TerminalWaited {
        terminal: params.id.clone(),
        reason: None,
        exit_code: None,
        signal: None,
        timed_out: over.is_none(),
    };
    if let Some(over) = over {
        let (reason, code, signal) = match over {
            Over::Command(code) => (WaitedFor::Command, code, None),
            Over::Idle(code) => (WaitedFor::Idle, code, None),
            Over::Exit(exit) => (WaitedFor::Exit, exit.code, exit.signal),
            Over::Text => (WaitedFor::Text, None, None),
        };
        (waited.reason, waited.exit_code, waited.signal) = (Some(reason), code, signal);
    }
    Ok(waited)
}
