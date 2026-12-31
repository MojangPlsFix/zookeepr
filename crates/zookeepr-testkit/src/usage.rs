//! Usage fixtures (`acceptance/usage-build.md` §Conventions, testing/E2E.md §2.10): the script of the daemon's
//! fixture transport (`<h>/test/http.json`) and its request log, the provider credential fixtures under
//! `<h>/providers/` that carry the sentinel token, and a fake `gh` (Unix) for Copilot.
//!
//! A daemon reads the script's presence once, at start: write it before the first CLI call or app launch.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Must;
use crate::instance::TestHome;

/// The token every credential fixture carries; it may appear only in `http-requests.jsonl` (AC-USE-22).
pub const SENTINEL: &str = "zk-sentinel-7f3a9c0d";
/// The usage endpoints, as the request log names them.
pub const CLAUDE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
pub const CODEX_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
/// Far in the future of every clock a test runs on (2100-01-01).
const FAR_S: i64 = 4_102_444_800;

/// Writes the fixture transport's script.
pub fn http_script(home: &TestHome, script: &Value) {
    fs::write(home.path("test/http.json"), script.to_string()).must("write test/http.json");
}

/// The requests the fixture transport received: `{url, headers}` per line, in order. A last line still being
/// written (a fetch logging while the test reads) is not a line yet.
pub fn http_requests(home: &TestHome) -> Vec<Value> {
    fs::read_to_string(home.path("test/http-requests.jsonl"))
        .unwrap_or_default()
        .split_inclusive('\n')
        .filter_map(|line| line.strip_suffix('\n'))
        .map(|line| {
            let line = line.trim_end_matches('\r');
            serde_json::from_str(line).must(format!("http-requests.jsonl line {line:?}"))
        })
        .collect()
}

/// How many requests went to `url`.
pub fn http_calls(home: &TestHome, url: &str) -> usize {
    http_requests(home).iter().filter(|r| r["url"] == url).count()
}

/// A Claude usage answer: `five_hour` and `seven_day` at these percentages.
pub fn claude_200(five_hour: f64, weekly: f64) -> Value {
    json!({"status": 200, "body": {
        "five_hour": {"utilization": five_hour, "resets_at": FAR_S},
        "seven_day": {"utilization": weekly, "resets_at": FAR_S}
    }})
}

/// A Codex usage answer: the 5 h and weekly windows at these percentages.
pub fn codex_200(five_hour: f64, weekly: f64) -> Value {
    json!({"status": 200, "body": {"rate_limit": {
        "primary_window": {"used_percent": five_hour, "limit_window_seconds": 18_000, "reset_at": FAR_S},
        "secondary_window": {"used_percent": weekly, "limit_window_seconds": 604_800, "reset_at": FAR_S}
    }}})
}

fn provider_dir(home: &TestHome, name: &str) -> PathBuf {
    let dir = home.path(&format!("providers/{name}"));
    fs::create_dir_all(&dir).must(format!("create <h>/providers/{name}"));
    dir
}

/// Writes a credential file in one step: a sibling written whole, then renamed over it. The daemon stats the
/// credential files whenever its scheduler wakes, which any client leaving does at any moment; a plain write lets
/// it see the truncated file first and the full one next, two credential changes and two fetches for one.
fn write_credential(file: &Path, text: &str) {
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".tmp");
    fs::write(&tmp, text).must(format!("write {}.tmp", file.display()));
    fs::rename(&tmp, file).must(format!("rename onto {}", file.display()));
}

/// Claude's OAuth credentials (the sentinel as the access token) and account file under `<h>/providers/claude`;
/// returns the credentials file.
pub fn claude_credentials(home: &TestHome) -> PathBuf {
    let dir = provider_dir(home, "claude");
    let oauth = json!({"claudeAiOauth": {
        "accessToken": SENTINEL, "refreshToken": SENTINEL, "expiresAt": FAR_S * 1000,
        "subscriptionType": "max", "rateLimitTier": "default_claude_max_5x"
    }});
    let file = dir.join(".credentials.json");
    write_credential(&file, &oauth.to_string());
    let account = json!({"oauthAccount": {"accountUuid": "acc-zk", "emailAddress": "claude@example.com"}});
    write_credential(&dir.join(".claude.json"), &account.to_string());
    file
}

/// base64url without padding.
fn b64url(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0_u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            out.push(char::from(T[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

/// A JWT with `claims` whose signature segment is the base64url sentinel.
fn jwt(claims: &Value) -> String {
    format!(
        "{}.{}.{}",
        b64url(br#"{"alg":"none"}"#),
        b64url(claims.to_string().as_bytes()),
        b64url(SENTINEL.as_bytes())
    )
}

/// Codex's ChatGPT login (`<h>/providers/codex/auth.json`) for `account`; returns the file. Writing it again with
/// another account is a credential change.
pub fn codex_credentials(home: &TestHome, account: &str) -> PathBuf {
    let dir = provider_dir(home, "codex");
    let auth = json!({
        "auth_mode": "chatgpt", "OPENAI_API_KEY": null, "last_refresh": "2025-12-01T00:00:00Z",
        "tokens": {"access_token": jwt(&json!({"exp": FAR_S})), "refresh_token": SENTINEL,
                   "id_token": jwt(&json!({"email": "codex@example.com"})), "account_id": account}
    });
    let file = dir.join("auth.json");
    write_credential(&file, &auth.to_string());
    file
}

/// The Copilot CLI logged in as `login` (`<h>/providers/copilot/config.json`) and a fake `gh` first on the daemon's
/// `PATH` that answers `gh api … /copilot_internal/user` for that login (premium requests `used` % of 300) and
/// appends its arguments to `<h>/fake/gh.log`.
#[cfg(unix)]
pub fn copilot_with_fake_gh(home: &TestHome, login: &str, used: f64) {
    use std::os::unix::fs::PermissionsExt;
    let dir = provider_dir(home, "copilot");
    let config = json!({"lastLoggedInUser": {"host": "https://github.com", "login": login}});
    write_credential(&dir.join("config.json"), &config.to_string());
    let answer = home.path("fake/gh-user.json");
    let user = json!({"login": login, "copilot_plan": "individual", "quota_reset_date_utc": "2100-01-01T00:00:00.000Z",
        "quota_snapshots": {"premium_interactions": {"entitlement": 300, "remaining": 300.0 * (100.0 - used) / 100.0,
            "percent_remaining": 100.0 - used, "unlimited": false}}});
    fs::write(&answer, user.to_string()).must("write the gh answer");
    let log = home.path("fake/gh.log");
    let gh = home.path("fakebin/gh");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\ncat {}\n",
        crate::sh_quote(log.to_str().must("UTF-8")),
        crate::sh_quote(answer.to_str().must("UTF-8"))
    );
    fs::write(&gh, script).must("write fakebin/gh");
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).must("chmod fakebin/gh");
}

/// A Copilot CLI of `version` on the daemon's `PATH` that answers its server mode, one request after another until its input
/// ends, with the JSON-RPC result `result` for the account in use and an error else, behind a line of its own. It appends its
/// arguments, its folder and `COPILOT_HOME` to `<h>/fake/copilot.log`.
#[cfg(unix)]
pub fn fake_copilot(home: &TestHome, version: &str, result: &Value) {
    let answer = home.path("fake/copilot-answer.txt");
    fs::write(&answer, result.to_string()).must("write the copilot answer");
    program(
        home,
        &format!(
            r#"case "$*" in *--version) echo 'GitHub Copilot CLI {version}.'; exit;; esac
printf '%s\n' "$*" "$PWD" "$COPILOT_HOME" >> {log}
echo 'Welcome back!'
while read -r _ length; do
    read -r _
    asked=$(dd bs=1 count="$(printf %s "$length" | tr -d '\r')" 2>/dev/null)
    id=${{asked#*\"id\":}}
    id=${{id%%[!0-9]*}}
    case "$asked" in
        *account.getCurrentAuth*) said="\"result\":$(cat {answer})" ;;
        *) said='"error":{{"code":-32603}}' ;;
    esac
    body="{{\"jsonrpc\":\"2.0\",\"id\":$id,$said}}"
    printf 'Content-Length: %s\r\n\r\n%s' "${{#body}}" "$body"
done
"#,
            log = crate::sh_quote(home.path("fake/copilot.log").to_str().must("UTF-8")),
            answer = crate::sh_quote(answer.to_str().must("UTF-8"))
        ),
    );
}

/// Another program named `copilot` on the daemon's `PATH`: AWS's, as 1.34.1 answers.
#[cfg(unix)]
pub fn another_copilot(home: &TestHome) {
    program(
        home,
        r#"[ "$*" = --version ] && echo 'copilot version: v1.34.1' && exit
echo "Error: unknown command" >&2
exit 1
"#,
    );
}

/// The shell script `lines` as `fakebin/copilot`.
#[cfg(unix)]
fn program(home: &TestHome, lines: &str) {
    use std::os::unix::fs::PermissionsExt;
    let program = home.path("fakebin/copilot");
    // It may be a link to the fake harness.
    let _ = fs::remove_file(&program);
    fs::write(&program, format!("#!/bin/sh\n{lines}")).must("write fakebin/copilot");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).must("chmod fakebin/copilot");
}

/// The fake `gh` calls so far (one line of arguments each).
pub fn gh_calls(home: &TestHome) -> Vec<String> {
    fs::read_to_string(home.path("fake/gh.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64url_matches_the_rfc_vectors() {
        assert_eq!(b64url(b""), "");
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64url(b"foo"), "Zm9v");
        assert_eq!(b64url(b"foob"), "Zm9vYg");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }
}
