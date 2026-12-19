//! Codex's side of the session hook: Codex runs a user hook from `hooks.json` only once it is trusted, recorded in
//! `config.toml` as `[hooks.state."<hooks.json path>:session_start:<group>:<handler>"] trusted_hash = "sha256:…"`,
//! the SHA-256 of the hook's normalised definition (verified against `codex app-server` `hooks/list`, Codex
//! 0.177.4; atuin does the same). The user asked for the hook by keeping `[resume] harness_hooks` on, so the daemon
//! records its own hook as trusted, keeps `[features] hooks = true` (older Codex releases default it off) unless
//! the user turned hooks off, and removes only its own trust on uninstall. Pure: `config.toml` text in, text out.

use std::path::Path;

use sha2::{Digest, Sha256};
use toml_edit::{DocumentMut, Item, Table, value};

use super::{MATCHER, TIMEOUT_S};

/// The event as Codex's trust keys and hashes name it.
const EVENT: &str = "session_start";

/// What Codex trusts our hook `command` by: the SHA-256 of `{"event_name", "hooks": [{"async", "command",
/// "timeout", "type"}], "matcher"}`, keys sorted, compact.
pub fn hash(command: &str) -> String {
    let text = format!(
        r#"{{"event_name":"{EVENT}","hooks":[{{"async":false,"command":{},"timeout":{TIMEOUT_S},"type":"command"}}],"matcher":{}}}"#,
        serde_json::Value::from(command),
        serde_json::Value::from(MATCHER),
    );
    let digest = Sha256::digest(text.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

/// The trust key of the handler at (`group`, `handler`) of `hooks.SessionStart` in `hooks_json` (the path with the
/// Codex home's symlinks resolved).
pub fn key(hooks_json: &Path, (group, handler): (usize, usize)) -> String {
    format!("{}:{EVENT}:{group}:{handler}", hooks_json.display())
}

/// A `config.toml` the trust cannot be recorded in: not TOML, or its `hooks` or `hooks.state` is no table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unusable;

/// A table Codex can write keys into without making it explicit.
fn implicit() -> Item {
    let mut table = Table::new();
    table.set_implicit(true);
    Item::Table(table)
}

/// `config` (Codex's `config.toml`, empty when there is none) with `trusted` ((key, hash) pairs) recorded as
/// trusted and the trust of `gone` keys removed, and `[features] hooks = true` unless `hooks` is set already;
/// `Ok(None)` when nothing changes. A file that is not TOML, or whose `hooks` or `hooks.state` is no table, is
/// refused and left alone.
pub fn trust(config: &str, trusted: &[(String, String)], gone: &[String]) -> Result<Option<String>, Unusable> {
    let mut doc: DocumentMut = config.parse().map_err(|_| Unusable)?;
    let features = doc
        .entry("features")
        .or_insert_with(implicit)
        .as_table_like_mut()
        .ok_or(Unusable)?;
    if features.get("hooks").is_none() {
        features.insert("hooks", value(true));
    }
    let hooks = doc
        .entry("hooks")
        .or_insert_with(implicit)
        .as_table_like_mut()
        .ok_or(Unusable)?;
    let state = hooks
        .entry("state")
        .or_insert_with(implicit)
        .as_table_like_mut()
        .ok_or(Unusable)?;
    for key in gone.iter().filter(|key| !trusted.iter().any(|(k, _)| k == *key)) {
        state.remove(key);
    }
    for (key, hash) in trusted {
        let entry = state
            .entry(key)
            .or_insert_with(|| Item::Table(Table::new()))
            .as_table_like_mut()
            .ok_or(Unusable)?;
        if entry.get("trusted_hash").and_then(Item::as_str) != Some(hash.as_str()) {
            entry.insert("trusted_hash", value(hash.as_str()));
        }
    }
    let out = doc.to_string();
    Ok((out != config).then_some(out))
}

/// `config` without the trust of `ours` ((key, hash) of our hooks where they were before their removal), where
/// the recorded hash is still that one; `Ok(None)` when nothing changes. The `[features] hooks` setting stays: it
/// may be the user's.
pub fn untrust(config: &str, ours: &[(String, String)]) -> Result<Option<String>, Unusable> {
    let mut doc: DocumentMut = config.parse().map_err(|_| Unusable)?;
    let Some(state) = doc
        .get_mut("hooks")
        .and_then(Item::as_table_like_mut)
        .and_then(|hooks| hooks.get_mut("state"))
        .and_then(Item::as_table_like_mut)
    else {
        return Ok(None);
    };
    let mut changed = false;
    for (key, hash) in ours {
        let recorded = state
            .get(key)
            .and_then(Item::as_table_like)
            .and_then(|entry| entry.get("trusted_hash"))
            .and_then(Item::as_str)
            == Some(hash.as_str());
        if recorded {
            state.remove(key);
            changed = true;
        }
    }
    Ok(changed.then(|| doc.to_string()))
}

#[cfg(test)]
#[path = "codex_tests.rs"]
mod tests;
