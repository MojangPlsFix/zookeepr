//! Codex panes' session ids (M3.A7, D40): a Unix Codex agent gets a token of its own in `OSC7577_TOKEN`, and its
//! OSC 7577 saved-chat registrations, authenticated by that token, the daemon's clock and a `pid` that is the
//! pane's program or runs below it, store the validated thread UUID on its record. The decisions live in
//! [`crate::agent::codex_id`]; the token never leaves the daemon and is never logged or persisted.

use std::ffi::OsString;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::TermKind;
use zookeepr_vt::{Hooks, UnknownOsc};

use super::report::Report;
use super::spawn::Os;
use super::{PROC, lock};
use crate::agent::codex_id::{self, Pane};
use crate::agent::harness::Harness;

/// One Codex pane's token and registrations.
pub(super) struct Watch {
    token: String,
    /// The pane's direct program, once spawned.
    root: OnceLock<u32>,
    pane: Mutex<Pane>,
}

/// The watch of a terminal recorded as `agent`, with its token added to `env`: Codex on Unix only (Codex reports
/// from eligible Unix launches only), and none without a random source.
pub(super) fn arm(agent: Option<&TermKind>, env: &mut Vec<(OsString, OsString)>) -> Option<Arc<Watch>> {
    let codex = matches!(agent, Some(TermKind::Agent { harness, .. }) if harness == Harness::Codex.key());
    if !codex || Os::HOST != Os::Unix {
        return None;
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .inspect_err(|err| tracing::warn!(%err, "no random source; this Codex pane's session id is not captured"))
        .ok()?;
    let token = codex_id::token(bytes);
    env.push((codex_id::TOKEN_VAR.into(), token.clone().into()));
    Some(Arc::new(Watch {
        token,
        root: OnceLock::new(),
        pane: Mutex::default(),
    }))
}

impl Watch {
    /// `hooks` with the unknown-OSC hook storing terminal `id`'s registrations through `sink`.
    pub(super) fn hooks(self: &Arc<Watch>, hooks: Hooks, sink: Arc<Report>, id: TerminalId) -> Hooks {
        let watch = Arc::clone(self);
        hooks.on_unknown_osc(move |osc: UnknownOsc<'_>| {
            if osc.code == codex_id::OSC
                && let Some(thread) = watch.take(osc.payload)
            {
                sink.session(&id, &thread);
            }
        })
    }

    /// The pane's program runs as `pid`.
    pub(super) fn started(&self, pid: u32) {
        // Set once, right after the spawn.
        let _ = self.root.set(pid);
    }

    /// The thread a registration from this pane names.
    fn take(&self, payload: &[u8]) -> Option<String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let report = codex_id::authenticate(payload, &self.token, now)?;
        let from_pane = codex_id::descends(report.pid, *self.root.get()?, parent);
        lock(&self.pane).take(report, from_pane)
    }
}

/// A process's parent, from `/proc`.
fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("{PROC}/{pid}/stat")).ok()?;
    codex_id::stat_parent(&stat)
}
