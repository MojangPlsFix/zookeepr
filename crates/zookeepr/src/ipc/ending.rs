//! Whether the computer or the login ends, and which login this is: asks the system (a file in tests) for the rules of
//! [`crate::core::ending`], and keeps what they leave as an error.

use serde::Deserialize;

use super::daemon::hook;
use super::platform;
use crate::core::boot::BOOT_ID_HOOK;
use crate::core::ending::Loss;

/// The boot hook's file also stands in for the login and for a system that stops.
#[derive(Deserialize)]
struct Hooked {
    id: String,
    #[serde(default)]
    login: String,
    #[serde(default)]
    ending: bool,
}

fn hooked() -> Option<Hooked> {
    let text = std::fs::read_to_string(hook(BOOT_ID_HOOK)?).ok()?;
    serde_json::from_str(&text).ok()
}

/// A name for the running boot and login; empty when the system does not say.
pub(crate) fn session() -> String {
    hooked().map_or_else(platform::sys_session, |it| format!("{} {}", it.id, it.login))
}

/// Whether the system says that it, or the login this core lives in, stops. No is no promise: not every system says it.
pub(crate) fn ending() -> bool {
    hooked().map_or_else(platform::sys_ending, |it| it.ending)
}

/// [`ending`] where the answer costs nothing: on Windows. On Linux it would start a program, and there the core is told
/// itself (`term`'s `Told`).
pub(crate) fn ending_told() -> bool {
    cfg!(windows) && ending()
}

/// Keeps each of `losses` as an error, unless the end of its login explains it.
pub(crate) fn judge(losses: Vec<Loss>) {
    if losses.is_empty() {
        return;
    }
    let session = session();
    for loss in losses {
        if loss.explained(&session, platform::sys_unit_ended) {
            tracing::info!(
                at_ms = loss.error.last_ms,
                "the lost PTY holder ended with its login: no error"
            );
        } else {
            tracing::warn!(
                at_ms = loss.error.last_ms,
                "the lost PTY holder did not end with its login: kept as an error"
            );
            crate::errors::keep(loss.error);
        }
    }
}
