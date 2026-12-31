//! The session hooks (D41, User decisions 2026-12-19; like Herdr TUI's `src/integration`): of the harnesses the user
//! set up ([`super::setup`]), each environment's daemon keeps, in that environment's harness config dirs, a
//! `SessionStart` hook (Claude Code `settings.json`, Codex `hooks.json` with its trust in `config.toml`) or an
//! extension (omp, Pi) or a plugin (OpenCode) or a file of hooks (Copilot) that runs `zookeepr agent report-session` from the terminal's own
//! `ZOOKEEPR_BIN_DIR`, so a hand-typed agent's session reaches the daemon of the terminal it runs in. Installed idempotently: our entry is recognised by its command and replaced only
//! when it differs; everything else in the file stays as it was. `[resume] harness_hooks = false` removes only our
//! entries and lets none in. Pure: [`sys`] reads and writes the files.

pub mod codex;
pub mod ext;
pub mod jsonc;
pub mod owners;
pub mod plugin;
pub mod sys;

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::harness::{Hook, Mark};
use crate::term::spawn::Os;
use jsonc::{Malformed, Node};

/// The `SessionStart` sources a hook runs for: every way a session begins, so `/clear`, compaction and forks move
/// the record to the new session (Claude Code and Codex name them alike).
pub const MATCHER: &str = "^(startup|resume|clear|compact|fork)$";
/// The hook's timeout, s: the command bounds itself to about one second.
pub const TIMEOUT_S: u64 = 10;
/// What our hook commands contain, and no one else's.
const MARK: &str = "agent report-session";

/// The harness variables [`roots`] reads; the daemon takes them from the user's login environment.
pub const CONFIG_VARS: [&str; 7] = [
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "PI_CODING_AGENT_DIR",
    "PI_CONFIG_DIR",
    "OPENCODE_CONFIG_DIR",
    "COPILOT_HOME",
    "XDG_CONFIG_HOME",
];

/// The config dirs the hooks go to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots {
    pub claude: PathBuf,
    pub codex: PathBuf,
    /// Whether Codex names its home by the canonical path (it canonicalizes `CODEX_HOME`, never `~/.codex`), which
    /// its hooks' trust keys carry.
    pub codex_canonical: bool,
    /// omp's and Pi's extension dirs; `None` for omp when it shares Pi's (`PI_CODING_AGENT_DIR`): one dir cannot
    /// tell the two apart.
    pub omp: Option<PathBuf>,
    pub pi: PathBuf,
    pub opencode: PathBuf,
    pub copilot: PathBuf,
}

/// The config dirs that a harness finds by `var`: `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `PI_CODING_AGENT_DIR`
/// (omp and Pi), `PI_CONFIG_DIR` (omp's dir name), `OPENCODE_CONFIG_DIR` and `COPILOT_HOME`, else their defaults under `home`
/// (OpenCode's under `XDG_CONFIG_HOME`, on Windows too), or in an isolated instance (`ZOOKEEPR_HOME` without
/// `ZOOKEEPR_ALLOW_REAL_HOME=1`, D52) under its own `<h>/providers/<harness>`. The hooks go where the user's login environment
/// says ([`sys::login_roots`]), an isolated instance's only into its own; the agent of a terminal has those of
/// [`sys::terminal_roots`].
pub fn roots(isolated: Option<&Path>, home: &Path, var: &dyn Fn(&str) -> Option<String>) -> Roots {
    let default = |harness: &str, real: &dyn Fn() -> PathBuf| {
        isolated.map_or_else(real, |instance| instance.join("providers").join(harness))
    };
    let dir = |name: &str| {
        var(name)
            .filter(|v| !v.is_empty())
            .map(|v| match v.strip_prefix("~/").or(v.strip_prefix(r"~\")) {
                Some(rest) => home.join(rest),
                None if v == "~" => home.to_path_buf(),
                None => PathBuf::from(v),
            })
    };
    let codex_home = dir("CODEX_HOME");
    let agent = dir("PI_CODING_AGENT_DIR");
    let pi = agent
        .clone()
        .unwrap_or_else(|| default("pi", &|| home.join(".pi")).join("agent"))
        .join("extensions");
    let omp_name = var("PI_CONFIG_DIR").filter(|v| !v.is_empty());
    let omp_home = omp_name.map_or_else(|| default("omp", &|| home.join(".omp")), |name| home.join(name));
    let omp = agent.unwrap_or_else(|| omp_home.join("agent")).join("extensions");
    Roots {
        claude: dir("CLAUDE_CONFIG_DIR").unwrap_or_else(|| default("claude", &|| home.join(".claude"))),
        codex_canonical: codex_home.is_some() || isolated.is_some(),
        codex: codex_home.unwrap_or_else(|| default("codex", &|| home.join(".codex"))),
        omp: (omp != pi).then_some(omp),
        pi,
        opencode: dir("OPENCODE_CONFIG_DIR")
            .or_else(|| Some(dir("XDG_CONFIG_HOME")?.join("opencode")))
            .unwrap_or_else(|| default("opencode", &|| home.join(".config").join("opencode"))),
        copilot: dir("COPILOT_HOME").unwrap_or_else(|| default("copilot", &|| home.join(".copilot"))),
    }
}

/// Where the hooks of an instance go: by the user's login environment (`var`), an isolated one's only into its own folders.
pub fn login(isolated: Option<&Path>, home: &Path, var: &dyn Fn(&str) -> Option<String>) -> Roots {
    roots(isolated, home, &|name| var(name).filter(|_| isolated.is_none()))
}

/// The hook command of `harness` on `os`: the terminal's own `zookeepr` (`ZOOKEEPR_BIN_DIR`), so the hook stays
/// the same across upgrades and always reaches the daemon of the terminal it runs in; outside a zookeepr terminal
/// it does nothing and exits 0. Unix: POSIX sh. Windows: PowerShell (Claude Code runs it with `"shell":
/// "powershell"`; Codex through an encoded `powershell` call any shell runs; Copilot from the `powershell` entry of its file); `zookeepr.exe` inherits the hook's
/// stdin as it is, since piping `$input` re-encodes it (a BOM, `?` for non-ASCII under Windows PowerShell).
pub fn command(harness: &Mark, os: Os) -> String {
    let key = harness.key;
    match os {
        Os::Unix => format!("[ -z \"$ZOOKEEPR_BIN_DIR\" ] || \"$ZOOKEEPR_BIN_DIR/zookeepr\" {MARK} {key} || true"),
        Os::Windows => {
            let script = format!(
                "if ($env:ZOOKEEPR_BIN_DIR) {{ & (Join-Path $env:ZOOKEEPR_BIN_DIR 'zookeepr.exe') {MARK} {key} }}"
            );
            match harness.hook {
                Some((Hook::TrustedHooksJson, _)) => {
                    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
                    format!(
                        "powershell -NoProfile -NonInteractive -EncodedCommand {}",
                        crate::usage::b64::encode(&utf16)
                    )
                }
                _ => script,
            }
        }
    }
}

/// Whether hook `command` is one of ours (also an encoded Windows one, and one of an earlier version).
pub fn is_ours(command: &str) -> bool {
    if command.contains(MARK) && command.contains("zookeepr") {
        return true;
    }
    let Some(encoded) = command.split_once("-EncodedCommand ").map(|(_, e)| e.trim()) else {
        return false;
    };
    let Some(bytes) = crate::usage::b64::decode(encoded) else {
        return false;
    };
    let utf16: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let script = String::from_utf16_lossy(&utf16);
    script.contains(MARK) && script.contains("zookeepr")
}

/// The `SessionStart` matcher group of `harness` on `os`.
pub fn group(harness: &Mark, os: Os) -> Value {
    let mut handler = json!({"type": "command", "command": command(harness, os), "timeout": TIMEOUT_S});
    if matches!(harness.hook, Some((Hook::SettingsJson, _))) && os == Os::Windows {
        handler["shell"] = json!("powershell");
    }
    json!({"matcher": MATCHER, "hooks": [handler]})
}

/// Every handler in a hook file's `hooks.SessionStart`: its (group, handler) indices and whether it is ours.
fn handlers(root: &Node) -> Vec<((usize, usize), bool)> {
    let Some(groups) = root.get("hooks").and_then(|h| h.value.get("SessionStart")) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (g, group) in groups.value.items().iter().enumerate() {
        let handlers = group.get("hooks").map(|h| h.value.items()).unwrap_or_default();
        for (h, handler) in handlers.iter().enumerate() {
            let mine = handler
                .get("command")
                .and_then(|c| c.value.as_str())
                .is_some_and(is_ours);
            found.push(((g, h), mine));
        }
    }
    found
}

/// Where our handlers are in a hook file's `hooks.SessionStart`: (group, handler) indices.
pub fn ours(root: &Node) -> Vec<(usize, usize)> {
    handlers(root)
        .into_iter()
        .filter_map(|(at, mine)| mine.then_some(at))
        .collect()
}

/// Where everyone else's handlers are in the `hooks.SessionStart` of hook file `text`, in order; none when it does
/// not parse. Our edits keep their order, so the n-th one before an edit is the n-th one after it.
pub fn others(text: &str) -> Vec<(usize, usize)> {
    jsonc::parse(text)
        .map(|root| {
            handlers(&root)
                .into_iter()
                .filter_map(|(at, mine)| (!mine).then_some(at))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `text` is empty but for whitespace and comments.
fn blank(text: &str) -> bool {
    jsonc::parse(&format!("{text}null")).is_ok_and(|node| matches!(node, Node::Other { .. }))
}

/// `text` without its first handler of ours, and without the group, `SessionStart` and `hooks` it leaves empty (a
/// container with a comment of the user's stays).
fn remove_one(text: &str, root: &Node) -> Option<String> {
    let (g, h) = *ours(root).first()?;
    let Node::Object { members, .. } = root else {
        return None;
    };
    let hooks = &root.get("hooks")?.value;
    let Node::Object { members: events, .. } = hooks else {
        return None;
    };
    let session_start = &hooks.get("SessionStart")?.value;
    let group = &session_start.items()[g];
    let handlers = &group.get("hooks")?.value;
    let event = events.iter().position(|m| m.key == "SessionStart")?;
    Some(if !jsonc::holds_only(text, handlers, h) {
        jsonc::remove(text, handlers, h)
    } else if !jsonc::holds_only(text, session_start, g) {
        jsonc::remove(text, session_start, g)
    } else if !jsonc::holds_only(text, hooks, event) {
        jsonc::remove(text, hooks, event)
    } else {
        let at = members.iter().position(|m| m.key == "hooks")?;
        jsonc::remove(text, root, at)
    })
}

/// `text` without any handler of ours.
fn strip(text: &str) -> Result<String, Malformed> {
    let mut text = text.to_owned();
    loop {
        let root = jsonc::parse(&text)?;
        match remove_one(&text, &root) {
            Some(next) => text = next,
            None => return Ok(text),
        }
    }
}

/// A hook file (`settings.json`, `hooks.json`; `None` when there is none) with our `group` in
/// `hooks.SessionStart`: `Ok(None)` when it holds exactly that already, else the new text, where a group of ours
/// alone is replaced in place and anything else of ours gives way to one group at the end. A file that is not an
/// object (or not JSON with comments) is refused and left alone.
pub fn install(text: Option<&str>, group: &Value) -> Result<Option<String>, Malformed> {
    let Some(text) = text.filter(|text| !blank(text)) else {
        let fresh = json!({"hooks": {"SessionStart": [group]}});
        return Ok(Some(format!(
            "{}\n",
            serde_json::to_string_pretty(&fresh).unwrap_or_default()
        )));
    };
    let root = jsonc::parse(text)?;
    if !matches!(root, Node::Object { .. }) {
        return Err(Malformed);
    }
    let found = ours(&root);
    let session_start = root.get("hooks").and_then(|h| h.value.get("SessionStart"));
    // Our one group is updated where it is: Codex keys its hooks' trust by position.
    if let ([(g, 0)], Some(session_start)) = (found.as_slice(), session_start)
        && let current = &session_start.value.items()[*g]
        && current.get("hooks").is_some_and(|h| h.value.items().len() == 1)
    {
        let span = current.span();
        if serde_json::from_str::<Value>(&text[span.clone()]).is_ok_and(|current| current == *group) {
            return Ok(None);
        }
        let indent = jsonc::indent_at(text, span.start);
        return Ok(Some(jsonc::replace(text, span, &jsonc::indented(group, indent))));
    }
    let text = strip(text)?;
    let root = jsonc::parse(&text)?;
    let out = match root.get("hooks").map(|h| &h.value) {
        Some(hooks @ Node::Object { .. }) => match hooks.get("SessionStart").map(|s| &s.value) {
            Some(list @ Node::Array { .. }) => jsonc::append(&text, list, None, group),
            Some(_) => return Err(Malformed),
            None => jsonc::append(&text, hooks, Some("SessionStart"), &json!([group])),
        },
        Some(_) => return Err(Malformed),
        None => jsonc::append(&text, &root, Some("hooks"), &json!({"SessionStart": [group]})),
    };
    Ok(Some(out))
}

/// A hook file without our handlers: `Ok(None)` when it has none.
pub fn uninstall(text: &str) -> Result<Option<String>, Malformed> {
    if blank(text) {
        return Ok(None);
    }
    let stripped = strip(text)?;
    Ok((stripped != text).then_some(stripped))
}

/// `zookeepr agent hooks remove`: what the installers' uninstall runs in each environment (D55, User decisions
/// 2026-12-20 and 2026-12-22) to take the agents' whole setup out ([`super::setup`]). Hidden, like `report-session`.
pub const REMOVE_ARGV: [&str; 3] = ["agent", "hooks", "remove"];

/// What `zookeepr agent hooks remove` prints for `done` (of [`sys::remove_hooks`]) and `skills` (each skill file and
/// what became of it; [`sys::Done::Kept`]: the user edited it): each config dir and file it changed, could not change,
/// or left. Exit code 1 when one could not be changed, else 0.
pub fn removal_report(done: &[sys::Synced], skills: &[(PathBuf, sys::Done)]) -> (String, i32) {
    let mut out = String::new();
    let mut code = 0;
    for (harness, dir, done) in done {
        let (name, dir) = (harness.name, dir.display());
        match done {
            sys::Done::Removed => out.push_str(&format!("removed the {name} session hook from {dir}\n")),
            sys::Done::Failed(_) => {
                code = 1;
                out.push_str(&format!(
                    "could not change the {name} config in {dir}; zookeepr's session hook may still be there\n"
                ));
            }
            sys::Done::Shared => out.push_str(&format!(
                "left the {name} session hook in {dir}: another zookeepr instance still keeps it\n"
            )),
            sys::Done::Installed | sys::Done::Kept | sys::Done::Absent => {}
        }
    }
    for (path, done) in skills {
        let path = path.display();
        match done {
            sys::Done::Removed => out.push_str(&format!("removed the zookeepr skill {path}\n")),
            sys::Done::Kept => out.push_str(&format!("left the zookeepr skill {path}: you edited it\n")),
            sys::Done::Failed(why) => {
                code = 1;
                out.push_str(&format!("could not remove the zookeepr skill {path}: {why}\n"));
            }
            sys::Done::Installed | sys::Done::Shared | sys::Done::Absent => {}
        }
    }
    if out.is_empty() {
        out.push_str("no session hooks to remove\n");
    }
    (out, code)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
