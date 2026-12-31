//! The fake harness's `session hook` (testing/E2E.md §2.4, AC-RESUME-27): runs the session hook zookeepr installed
//! for the harness the way the real one does. Claude Code: every `hooks.SessionStart` command handler of
//! `settings.json` whose matcher takes `source`, through `sh -c` (Windows: PowerShell for `"shell": "powershell"`),
//! with the `SessionStart` JSON on stdin. Codex: the same from `hooks.json`, only for a handler `config.toml`
//! trusts (`hooks.state."<hooks.json>:session_start:<g>:<h>".trusted_hash`, Codex's hash). Copilot: the
//! handlers of its folder of hooks, by their `bash` or `powershell`, with a source of its own. omp, Pi and OpenCode: what the
//! installed extension or plugin runs, when it is installed. Config dirs: the harness's own variable, else the isolated
//! instance's `<h>/providers/<harness>`. Each run is logged to `<h>/fake/hooks.jsonl`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The harness's config dir: `var`, else `<h>/providers/<harness>`.
pub fn config_dir(home: &Path, harness: &str, var: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join("providers").join(harness), PathBuf::from)
}

/// Whether a `SessionStart` matcher takes `source`: empty, `*`, or an alternation like `^(startup|clear)$`.
pub fn matches(matcher: Option<&str>, source: &str) -> bool {
    let Some(matcher) = matcher.filter(|m| !m.is_empty() && *m != "*") else {
        return true;
    };
    let inner = matcher.trim_start_matches('^').trim_end_matches('$');
    let inner = inner
        .strip_prefix('(')
        .and_then(|i| i.strip_suffix(')'))
        .unwrap_or(inner);
    inner.split('|').any(|alt| alt == source)
}

/// Codex's trust hash of a `SessionStart` command handler.
pub fn codex_hash(command: &str, matcher: &Value, timeout: u64) -> String {
    let mut hook = serde_json::Map::new();
    hook.insert("event_name".into(), json!("session_start"));
    hook.insert(
        "hooks".into(),
        json!([{"async": false, "command": command, "timeout": timeout, "type": "command"}]),
    );
    if !matcher.is_null() {
        hook.insert("matcher".into(), matcher.clone());
    }
    let mut keys: Vec<_> = hook.into_iter().collect();
    keys.sort_by(|a, b| a.0.cmp(&b.0));
    let text = Value::Object(keys.into_iter().collect()).to_string();
    let digest = Sha256::digest(text.as_bytes());
    format!(
        "sha256:{}",
        digest.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}

/// Runs `command` as a hook or statusline (`shell` from its handler) with `input` on stdin, until it ends.
pub fn run_command(command: &str, shell: Option<&str>, input: &str) -> Result<(), String> {
    let mut cmd = if cfg!(windows) {
        let mut cmd = if shell == Some("powershell") {
            let mut cmd = Command::new("powershell");
            cmd.args(["-NoProfile", "-NonInteractive", "-Command", command]);
            cmd
        } else {
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", command]);
            cmd
        };
        cmd.stderr(Stdio::inherit());
        cmd
    } else {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", command]);
        cmd
    };
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::null()).spawn().map_err(err)?;
    if let Some(mut stdin) = child.stdin.take() {
        // A hook that leaves before reading its input is fine.
        let _ = stdin.write_all(input.as_bytes());
    }
    child.wait().map_err(err)?;
    Ok(())
}

/// The command handlers of `hooks.SessionStart` in `file` whose matcher takes `source`: (group, handler, value).
fn handlers(file: &Path, source: &str) -> Vec<(usize, usize, Value, Value)> {
    let Ok(text) = fs::read_to_string(file) else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (g, group) in root["hooks"]["SessionStart"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if !matches(group["matcher"].as_str(), source) {
            continue;
        }
        for (h, handler) in group["hooks"].as_array().into_iter().flatten().enumerate() {
            if handler["type"] == "command" {
                out.push((g, h, handler.clone(), group["matcher"].clone()));
            }
        }
    }
    out
}

/// Whether Codex home `dir`'s `config.toml` trusts the handler at (`g`, `h`) as it is.
fn codex_trusts(dir: &Path, (g, h): (usize, usize), handler: &Value, matcher: &Value) -> bool {
    let Ok(text) = fs::read_to_string(dir.join("config.toml")) else {
        return false;
    };
    let Ok(config) = text.parse::<toml::Table>() else {
        return false;
    };
    let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let canonical = canonical.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
    let key = format!(
        "{}:session_start:{g}:{h}",
        Path::new(&canonical).join("hooks.json").display()
    );
    let trusted = config
        .get("hooks")
        .and_then(|hooks| hooks.get("state"))
        .and_then(|state| state.get(&key))
        .and_then(|entry| entry.get("trusted_hash"))
        .and_then(toml::Value::as_str);
    let command = handler["command"].as_str().unwrap_or_default();
    trusted == Some(codex_hash(command, matcher, handler["timeout"].as_u64().unwrap_or(600)).as_str())
}

/// `session hook`: harness `harness`'s installed session hook for session `id` started as `source`.
pub fn run(home: &Path, harness: &str, id: &str, source: &str) -> Result<(), String> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let transcript = if harness == "claude" {
        crate::fake_harness::claude_transcript(&config_dir(home, "claude", "CLAUDE_CONFIG_DIR"), &cwd, id)
    } else {
        home.join("fake").join("sessions").join(id)
    };
    let input = json!({
        "session_id": id, "transcript_path": transcript, "cwd": cwd,
        "hook_event_name": "SessionStart", "source": source,
    })
    .to_string();
    let mut ran = 0;
    match harness {
        "claude" | "codex" => {
            let (dir, file) = match harness {
                "claude" => {
                    let dir = config_dir(home, "claude", "CLAUDE_CONFIG_DIR");
                    (dir.clone(), dir.join("settings.json"))
                }
                _ => {
                    let dir = config_dir(home, "codex", "CODEX_HOME");
                    (dir.clone(), dir.join("hooks.json"))
                }
            };
            for (g, h, handler, matcher) in handlers(&file, source) {
                if harness == "codex" && !codex_trusts(&dir, (g, h), &handler, &matcher) {
                    continue;
                }
                let command = handler["command"].as_str().unwrap_or_default();
                run_command(command, handler["shell"].as_str(), &input)?;
                ran += 1;
            }
        }
        "copilot" => {
            // It names no transcript, and calls the start of a new session `new`.
            let source = if source == "startup" { "new" } else { source };
            let input = json!({
                "hook_event_name": "SessionStart", "session_id": id, "cwd": cwd, "source": source,
            })
            .to_string();
            let file = config_dir(home, "copilot", "COPILOT_HOME").join("hooks/zookeepr-session.json");
            let root = fs::read_to_string(file).ok();
            let root: Value = root
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default();
            let (entry, shell) = if cfg!(windows) {
                ("powershell", Some("powershell"))
            } else {
                ("bash", None)
            };
            for handler in root["hooks"]["SessionStart"].as_array().into_iter().flatten() {
                run_command(handler[entry].as_str().unwrap_or_default(), shell, &input)?;
                ran += 1;
            }
        }
        "omp" | "pi" => {
            let agent = std::env::var_os("PI_CODING_AGENT_DIR")
                .filter(|v| !v.is_empty())
                .map_or_else(|| home.join("providers").join(harness).join("agent"), PathBuf::from);
            let extension =
                fs::read_to_string(agent.join("extensions").join("zookeepr-session.ts")).unwrap_or_default();
            let bin = std::env::var_os("ZOOKEEPR_BIN_DIR").filter(|v| !v.is_empty());
            let ours = extension.contains(&format!("ZOOKEEPR_INTEGRATION={harness}\n"));
            if let Some(bin) = bin.filter(|_| ours && std::env::var_os("ZOOKEEPR_TERMINAL_ID").is_some()) {
                let exe = Path::new(&bin).join(if cfg!(windows) { "zookeepr.exe" } else { "zookeepr" });
                let path = transcript.to_string_lossy().into_owned();
                Command::new(exe)
                    .args([
                        "agent",
                        "report-session",
                        harness,
                        "--path",
                        &path,
                        "--id",
                        id,
                        "--source",
                        source,
                    ])
                    .stdin(Stdio::null())
                    .status()
                    .map_err(err)?;
                ran += 1;
            }
        }
        "opencode" => {
            let dir = config_dir(home, "opencode", "OPENCODE_CONFIG_DIR");
            let plugin = fs::read_to_string(dir.join("plugins/zookeepr-session/tui.js")).unwrap_or_default();
            let settings = fs::read_to_string(dir.join("tui.jsonc")).unwrap_or_default();
            let listed = settings.contains("\"./plugins/zookeepr-session/tui.js\"");
            let bin = std::env::var_os("ZOOKEEPR_BIN_DIR").filter(|v| !v.is_empty());
            if let Some(bin) = bin.filter(|_| listed && plugin.contains("ZOOKEEPR_INTEGRATION=opencode\n")) {
                let exe = Path::new(&bin).join(if cfg!(windows) { "zookeepr.exe" } else { "zookeepr" });
                Command::new(exe)
                    .args(["agent", "report-session", "opencode", "--id", id])
                    .stdin(Stdio::null())
                    .status()
                    .map_err(err)?;
                ran += 1;
            }
        }
        other => return Err(format!("no session hook for {other}")),
    }
    let log = json!({"harness": harness, "session": id, "source": source, "ran": ran});
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(home.join("fake").join("hooks.jsonl"))
        .map_err(err)?;
    writeln!(file, "{log}").map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matchers_take_their_sources() {
        assert!(matches(None, "clear"));
        assert!(matches(Some(""), "clear"));
        assert!(matches(Some("*"), "clear"));
        assert!(matches(Some("^(startup|resume|clear|compact|fork)$"), "fork"));
        assert!(!matches(Some("^(startup|resume)$"), "clear"));
        assert!(matches(Some("startup"), "startup"));
    }

    #[test]
    fn the_codex_hash_is_codexs() {
        let matcher = json!("^(startup|resume|clear|compact|fork)$");
        assert_eq!(
            codex_hash("/opt/zk/zookeepr agent report-session codex", &matcher, 10),
            "sha256:d8b0345bd94336e89d180d7c80e64f242bc6e3568b6654cd1fd9aa93e8ecf795"
        );
    }
}
