> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Usage / quota display (Claude, OpenAI Codex, GitHub Copilot)

> **Research input, not authoritative.** This was written during planning on 2026-12-13. Where it disagrees with [`../DECISIONS.md`](../DECISIONS.md), the decision record wins. Superseded topics include: PTYs in the GUI process, the `zk`/`ZK_*` names, the `zk guest`/`zk-host` relay, passive-only usage, the right agent panel and `~/.cache` deploy paths. See [`../PLAN.md`](../PLAN.md) for the current design.

Scope: a small read-only indicator of subscription quota (Claude Pro/Max 5-hour and weekly windows, ChatGPT/Codex 5-hour and weekly windows, Copilot monthly premium requests) for the accounts that the agents in zookeepr use. Windows + WSL + Linux. Not in scope: billing, cost estimates, switching accounts, redeeming resets, or any action that changes state at a provider.

References checked: Orca `a6551ed1` (2026-12-13, MIT, TypeScript/Electron; its usage code is all TS, none of it is in the Rust `native/*` helpers), Herdr app `3b155aa` (Apache-2.0), omp `@oh-my-pi/pi-ai` as installed locally, plus the local credential files on this machine (only key names were inspected, never values).

---

## TL;DR recommendation

1. **Use passive local sources first, network second.** Every provider has a source that needs no network and no token:
   - **Claude:** the `rate_limits` object that Claude Code sends to its **statusline** command (documented, Claude Code ≥ 2.1.80).
   - **Codex:** the `token_count.rate_limits` events in the **rollout JSONL** under `~/.codex/sessions/YYYY/MM/DD/`.
   - **Copilot:** Copilot CLI's own cache file, **`copilot-user-cache.json`**.

   These sources are on by default and push data or react to events. They don't poll.
2. **Network polling is opt-in per provider and off by default.** The undocumented endpoints are Claude `GET https://api.anthropic.com/api/oauth/usage`, Codex `GET https://chatgpt.com/backend-api/wham/usage`, and Copilot `gh api /copilot_internal/user`. Default interval is 15 min (30 min for Copilot), and only:
   - while the window is visible,
   - when the passive data is older than the interval,
   - when the token hasn't expired according to its own `expiresAt`/JWT `exp`.
3. **Never refresh, write, or cache OAuth tokens.** Claude and Codex refresh tokens rotate and are single-use. If zookeepr refreshed one, the user's CLI would be logged out. Orca made the same choice: *"Usage observes the account; only a user-started Claude process may refresh its login"* (`orca/src/main/rate-limits/providers/claude/claude-active-usage-fetch.ts:28`). An expired token shows "updates when Claude/Codex next runs".
4. **Credentials only go to their own provider's hard-coded host.** URLs are `const`. There is no base-URL override, redirects are disabled, and tokens never go in argv, logs, or persisted state. Copilot is handled by `gh`, so zookeepr never sees that token.
5. **Degrade by hiding.** Any parse error, 4xx/5xx, or missing file hides that provider's value. Details go only in the hover tooltip and the log. Data older than 30 min is dimmed. A window whose `resets_at` has passed is dropped.
6. **Handle WSL with plain file reads over UNC** (`\\wsl.localhost\<distro>\home\<user>\...`), only for distros that are **already running**: touching the UNC path boots a stopped distro. Accounts are deduped by a stable ID:
   - Claude: `accountUuid`
   - Codex: `account_id`
   - Copilot: `host:login`

   The same account in Windows and WSL shows as one row.
7. **Don't count tokens from logs** (the ccusage style of scanning `~/.claude/projects/**/*.jsonl`) for M4. It's expensive on a potato and over 9P, and it can't answer "how close am I to the limit". Orca spends about 6.7 kLOC on it; we spend 0.
8. **Rust:** one `usage` std thread with an `mpsc` loop (no async runtime):
   - HTTP: `ureq 3` (`default-features = false`, `features = ["rustls", "platform-verifier"]`).
   - JSON: `serde_json` with minimal structs.
   - Dates: a hand-rolled RFC 3339 → unix parser.

   Target is about 900–1200 LOC in total, against Orca's ~26 kLOC in `src/main/rate-limits/`.
9. **UI:** one line per account in the sidebar footer, e.g. `CC 5h 42% 2h13m · wk 18%`, `CX 5h 12% · wk 48%`, `GH 31% 18d`. Text only, gray on true black, amber at ≥ 80% and red at ≥ 95%. Countdowns repaint once a minute.

---

## How Herdr does it

**It doesn't.** Herdr has no usage or quota feature. The only "rate limit" code is herdr-core's own network client handling 429s from its own backend (`herdr-core/crates/herdr-core/src/network/client.rs:38`, `supervisor.rs:22-34`). There is nothing to borrow for this chunk.

Two Herdr patterns are relevant anyway:
- **Background work** runs on plain `std::thread`s that push to the UI over channels, e.g. `herdr-app/src/control.rs:46` (`herdr-app-control` thread) and `src/hc.rs:393` (`hc-wsl-hello`). zookeepr's usage thread follows the same shape.
- **HTTP goes through the system `curl`**, not a Rust HTTP crate: `herdr-app/src/update.rs:577` `curl_text()` and `src/telemetry.rs:676`. On Windows that is `System32\curl.exe`. Herdr carries no TLS stack in-process. This is evaluated as option H2 under "Options & tradeoffs".

---

## How Orca does it

Orca puts a lot into this area. `src/main/rate-limits/` is ~25,950 LOC of TS (not counting tests) across 13 providers, plus `src/main/claude-usage` and `src/main/codex-usage` (~6,700 LOC of transcript token accounting). Only the parts relevant to our three providers are summarized here.

### Claude

| What | Where |
|---|---|
| Endpoint | `GET https://api.anthropic.com/api/oauth/usage`. Headers: `Authorization: Bearer <accessToken>`, `anthropic-beta: oauth-2025-04-20`, `User-Agent: claude-code/2.1.0` (it impersonates the Claude Code UA). Timeout 10 s. (`providers/claude/claude-oauth-usage-request.ts:24-25, 82-99`) |
| Response fields | `five_hour{utilization \| used_percentage, resets_at}`, `seven_day{…}`, model-scoped weekly via `limits[]` (`kind: "weekly_scoped"`, `percent`, `resets_at`, `scope.model.display_name`) and legacy `fable_weekly`/`seven_day_fable`, plus `spend`, `extra_usage`. `resets_at` arrives as ISO string or epoch s/ms; Orca normalizes with a `> 1e10` heuristic (`claude-usage-window.ts:10-30`). |
| Credential | `~/.claude/.credentials.json` → `claudeAiOauth.{accessToken, refreshToken, expiresAt(ms), refreshTokenExpiresAt, subscriptionType, rateLimitTier}`. `CLAUDE_CONFIG_DIR` replaces `~/.claude`. macOS uses the Keychain first (`claude-oauth-credentials.ts:157-217`). |
| Token refresh | **Never.** Orca reads the token read-only. A 401/403 gives "Claude usage updates the next time Claude runs", and the rejected token's SHA-256 is held for 1 h so it isn't re-sent (`claude-active-usage-fetch.ts:126-145, 195-232`, `REJECTED_TOKEN_RETRY_MS = 60 min`). The reason given: Claude's refresh token is **single-use and rotating**: *"Claude may exit before saving the rotated single-use refresh token. Only a user-started Claude run should renew it."* (`claude-accounts/runtime-auth/claude-login-renewal-due.ts:47-48`). |
| Error mapping | 429 → terminal + `Retry-After`; 401 → stale token; 403 → missing scope (when the message mentions `user:profile`) or stale token; 5xx → retry (`claude-usage-error-classification.ts`, `claude-oauth-usage-error.ts`). |
| **Passive live feed** | Orca installs a managed `statusLine` script into Claude settings. It forwards Claude's statusline JSON to Orca's local hook server. The stated reason: *"Claude >=2.1.80 supplies rate_limits via statusLine from API responses, avoiding usage-endpoint polling that 429s under Orca"* (`src/shared/agent-usage/rate-limits/claude-statusline-rate-limits.ts:1`). The script throttles to 1 post per 15 s per pane, skips payloads without `"rate_limits"`, and prints nothing so it doesn't disturb Claude's UI (`src/main/claude/hooks/statusline-script.ts`). It is only installed if the user has **no** statusline of their own (`statusline-install.ts:22-25`). |
| Stale-report merge | Usage only grows within a window. A lower `used%` with the same `resets_at` (±60 s) is an idle session's stale snapshot and is ignored; an older `resets_at` is ignored (`claude-usage-window.ts:72-103`). |
| WSL | Credentials are read through the UNC form of the guest path (`claude-profile-wsl-router.ts:211-226`: `configDir: toWindowsWslPath(configHome, distro)`). Reset-grant calls and settings proxies are skipped for WSL. |

### Codex

| What | Where |
|---|---|
| Primary path | Spawn `codex app-server` and call JSON-RPC `account/rateLimits/read` (`providers/codex/codex-rpc-rate-limit-probe.ts:265`, `codex-fetcher.ts`). This is the documented API (see web sources). Orca only spawns it when the token is fresh, *"so an unselected home's app-server probe never rotates its token"* (`codex-backend-auth.ts:13-17, 143-171`). |
| Direct path | `GET https://chatgpt.com/backend-api/wham/usage`. Headers: `Authorization: Bearer <tokens.access_token>`, `ChatGPT-Account-Id: <tokens.account_id>`, `OpenAI-Beta: codex-1`, `originator: orca` (`codex-backend-usage-client.ts:24`, `codex-backend-auth.ts:109-121`). Response: `plan_type`, `rate_limit.{primary_window,secondary_window}.{used_percent, limit_window_seconds, reset_at}`, `credits`, `spend_control.individual_limit`, `rate_limit_reset_credits`. Mapping is by window **duration** (300 min = session, 10080 min = weekly), not by position (`codex-rate-limit-window-classification.ts`). |
| Credential | `$CODEX_HOME/auth.json` (default `~/.codex/auth.json`) → `tokens.{access_token, refresh_token, account_id, id_token}`, `last_refresh`, `OPENAI_API_KEY`. An API-key login means "no subscription usage" (`codex-backend-only-usage.ts`). |
| Token refresh | Never directly. On 401 it reports "usage updates the next time Codex runs" (`codex-backend-only-usage.ts:14-25`). |
| Config gates | If `config.toml` sets `chatgpt_base_url` to something non-default or uses a `profile`, Orca doesn't hit chatgpt.com directly (`codex-usage-routing.ts:20-47`). |
| WSL | Never boots a stopped distro: *"A background quota poll never starts a stopped distro"* (`codex-rate-limit-wsl-home-gate.ts:29-53`). |
| Passive | Orca parses `event_msg` / `payload.type == "token_count"` / `payload.rate_limits` (filtered to `limit_id == "codex"`) from rollouts, but only to explain usage-limit rejections (`src/shared/agent-hook-listener/providers/codex/codex-turn-transcript.ts:68-100`). It does not drive the meter from them. |

### Copilot

| What | Where |
|---|---|
| Network | Runs `gh api /copilot_internal/user`, pinned to the host (`providers/copilot/copilot-fetcher.ts:56-79`). **Orca never touches the GitHub token**; `gh` owns it, whether it lives in the keyring or `hosts.yml`. |
| Identity | `~/.copilot/config.json` (JSONC) → `lastLoggedInUser{login,host}` / `loggedInUsers[]`, `COPILOT_HOME` override (`copilot-cli-config.ts:61-150`). If `gh` is logged in as a different user, Orca shows nothing rather than the wrong account (`copilot-fetcher.ts:183-232`). |
| Passive | Copilot CLI cache: Linux `${XDG_CACHE_HOME:-~/.cache}/copilot/copilot-user-cache.json`, Windows `%LOCALAPPDATA%\copilot\copilot-user-cache.json`, macOS `~/Library/Caches/copilot/…`. Entries older than 7 days or past their reset are discarded (`copilot-cli-config.ts:12, 84-102, 173-222`). |
| Fields | `quota_snapshots.{premium_interactions,chat,completions}.{entitlement, remaining, percent_remaining, unlimited}`, `quota_reset_date(_utc)`, `copilot_plan`, `access_type_sku` (`free_limited_copilot` = Free). Special case: `entitlement == 0` means "no allowance", not "100% used" (`copilot-usage-mapping.ts:97-125`). |
| WSL | One `wsl.exe` script returns the login fields and the base64 of the cache (`copilot-wsl-usage.ts:21-40`). |

### Scheduling (shared)

- `DEFAULT_POLL_MS = 15 min`, with the comment *"Informational Claude quota has a tight endpoint budget; prefer recent snapshots to 429s"*. Other constants: `MIN_REFETCH_MS = 5 min`, failure backoff from 30 s up to 15 min, `STALE_THRESHOLD_MS = 30 min`, `LONG_STALE_THRESHOLD_MS = 24 h` (`service/service-types.ts:122-147`).
- Polling only runs while the window is visible, not minimized, and focused, or while a usage view is open (`service/service-window-lifecycle.ts:34-47`).

### What zookeepr cuts from Orca

- 10 of 13 providers.
- Account switching and managed profiles (`claude-accounts/`, `codex-accounts/`).
- Reset-credit redemption, extra-usage and spend meters.
- Keychain reads, per-account `settings.json` proxy routing, copied-login detection, inactive-account probing.
- The `codex app-server` spawn.
- Transcript token/cost accounting with SQLite and pricing tables.
- Separate `.cmd`/`.sh`/PowerShell statusline scripts. Our reporter is the `zk` binary itself.

The parts worth porting, with MIT attribution:
- the window-classification-by-duration rule,
- the stale-report merge rule,
- the `entitlement == 0` Copilot rule,
- the "never boot a stopped distro" gate,
- the "don't re-send a rejected token" hold.

### omp (pi-ai) for comparison

`@oh-my-pi/pi-ai/src/usage/` handles the same three providers with the same endpoints:
- **Claude** (`claude.ts`, `claude-api.ts`): `/api/oauth/usage`, `anthropic-beta: oauth-2025-04-20`, a 60 s failure backoff *"`/usage` stays rate-limited for minutes after a 429"*. It also parses the `anthropic-ratelimit-unified-{5h,7d}-{utilization,reset}` **response headers** from its own inference calls (`claude.ts:209-221, 732-748`).
- **Codex** (`openai-codex.ts:30, 556-580, 635-641`): `wham/usage` and the `x-codex-{primary,secondary}-{used-percent,window-minutes,reset-at}` headers.
- **Copilot** (`github-copilot.ts:181-192`): `copilot_internal/user`.

`omp usage --json` prints all of it. That makes it an optional delegate source for omp users, discussed under Options.

---

## Options & tradeoffs

### Per-provider source table

| Provider | Source | Endpoint / file | Auth | Fields used | Refresh | Risk |
|---|---|---|---|---|---|---|
| **Claude** | **A. Statusline push** (default) | Claude Code runs the `statusLine.command` with JSON on stdin; our command is `zk usage-report claude` | none (zookeepr sees no token) | `rate_limits.five_hour.{used_percentage, resets_at(unix s)}`, `rate_limits.seven_day.{…}`, `session_id`. `spend_limit` is ignored. | Event-driven: session start, each assistant message, `resets_at` passing; 300 ms debounce in Claude; our reporter throttles to 1 per 10 s | **Low.** Documented field. Only present for Pro/Max/Ultra and only after the session's first API response. Needs Claude ≥ 2.1.80 (local: 2.1.346). Needs zookeepr to inject the statusline (see Interfaces). |
| | B. OAuth poll (opt-in) | `GET https://api.anthropic.com/api/oauth/usage` | `Bearer` from `<home>/.claude/.credentials.json` `claudeAiOauth.accessToken`; header `anthropic-beta: oauth-2025-04-20` | `five_hour.{utilization, resets_at(ISO)}`, `seven_day.{…}`, optional `limits[]` with `kind=weekly_scoped` | ≥ 15 min, visible only, skipped if A is fresh; 429 → `Retry-After` (min 15 min, doubling to 6 h) | **High.** Undocumented. Persistent 429s reported since Mar 2026 (anthropics/claude-code #31021, #31637, #30930). ToS grey zone (see Risks). |
| | C. Identity / plan (always, local) | `<home>/.claude/.credentials.json` → `accountUuid`, `organizationUuid`, `subscriptionType`, `rateLimitTier`, `expiresAt`; `<home>/.claude.json` (or `$CLAUDE_CONFIG_DIR/.claude.json`) → `oauthAccount.emailAddress`, `organizationName` | local file read | dedupe key, label, plan | on startup, then on file mtime change | Low. `.claude.json` is ~185 KB on this machine, so read it once per mtime change, not per poll. |
| **Codex** | **A. Rollout tail** (default) | `<CODEX_HOME>/sessions/YYYY/MM/DD/rollout-*.jsonl`, last `{"type":"event_msg","payload":{"type":"token_count","rate_limits":{…}}}` | none | `rate_limits.limit_id == "codex"`, `primary` / `secondary` `{used_percent, window_minutes, resets_at(unix s)}`, `plan_type`, `rate_limit_reached_type` | On agent turn end (hook) or every 60 s while a Codex agent is *working*; read only the tail (128 KiB, growing to 1 MiB) and only if the file size changed | **Low.** Undocumented file format but stable and used by Codex itself, ccusage, and Orca. Verified locally: all 607 `token_count` lines in a 7.8 MB rollout had a `rate_limits` object; the last 64 KiB held 3; the longest line was 86 KB. |
| | B. Backend poll (opt-in) | `GET https://chatgpt.com/backend-api/wham/usage` | `Bearer tokens.access_token` + `ChatGPT-Account-Id: tokens.account_id` from `<CODEX_HOME>/auth.json` (only when `auth_mode == "chatgpt"`) | `plan_type`, `rate_limit.primary_window/secondary_window.{used_percent, limit_window_seconds, reset_at}` | ≥ 15 min, visible, A stale, JWT `exp` > now + 60 s | **Medium.** Undocumented, but it's the endpoint Codex itself uses. Skipped if `config.toml` sets `chatgpt_base_url`/`profile`, or if `cli_auth_credentials_store = "keyring"` (no `auth.json`). |
| | B′. `codex app-server` `account/rateLimits/read` | JSON-RPC over stdio | Codex's own | `rateLimits.primary.{usedPercent, windowDurationMins, resetsAt}` | spawn per read | **Low ToS risk** (documented), but a process spawn (and possibly a token refresh by Codex itself) each time. Keep as a fallback only if `wham/usage` breaks. |
| | C. Identity (local) | `auth.json` → `tokens.account_id`; `tokens.id_token` JWT claims `email`, `https://api.openai.com/auth.chatgpt_plan_type` (decoded, not verified) | local | dedupe key, label, plan | on mtime change | Low |
| **Copilot** | **A. Copilot CLI cache** (default) | Linux `${XDG_CACHE_HOME:-~/.cache}/copilot/copilot-user-cache.json`; Windows `%LOCALAPPDATA%\copilot\copilot-user-cache.json`; `COPILOT_HOME` override. JSONC with leading `//` comment lines (verified). Record key `copilotUserCache.v1:<hash>` | none | `retrievedAt`, `response.login`, `copilot_plan`, `access_type_sku`, `quota_reset_date_utc`, `quota_snapshots.premium_interactions.{entitlement, remaining, percent_remaining, unlimited}` | stat on focus and every 5 min while visible; re-parse when mtime changes | **Low.** Only exists if the user runs Copilot CLI. Discard if older than 7 d or past reset. |
| | B. `gh` poll (opt-in) | `gh api --hostname <host> /copilot_internal/user` | `gh`'s token; zookeepr never sees it | same as A | ≥ 30 min (monthly quota), visible | **Medium.** "Internal" endpoint, used by VS Code Copilot (`chatQuotaService.ts`), Orca, and omp. Needs `gh` installed and logged in as the same login as `~/.copilot/config.json` `lastLoggedInUser.login`. |
| | C. Identity | `~/.copilot/config.json` → `lastLoggedInUser.{login,host}` (verified: no token in that file on this machine; `gh`'s `hosts.yml` has no `oauth_token`, so it's in the OS keyring) | local | dedupe key | on mtime change | Low |

### Feasibility verdict

| Provider | Verdict |
|---|---|
| **Claude** | **Feasible and robust via statusline (A)** for any Claude session zookeepr launches. OAuth poll (B) works when it's not 429-throttled, but it's fragile and ToS-grey, so it's opt-in, off by default, and labelled "unofficial". Without A or B there's no Claude data, and the widget hides. |
| **Codex** | **Feasible and robust via rollout tail (A)**: no network and no token. `wham/usage` (B) is a reliable opt-in for "before any session ran today". |
| **Copilot** | **Feasible.** Passive (A) needs Copilot CLI usage. Otherwise opt-in `gh` (B). Copilot isn't one of zookeepr's harnesses, but omp/pi can use Copilot as a provider, so the value is moderate. This is the lowest-priority provider. |

### HTTP transport

| Option | + | − | Verdict |
|---|---|---|---|
| **H1. `ureq 3.6` + rustls + platform-verifier** | Blocking, no runtime; small dep tree; tokens stay in-process; easy timeouts; `max_redirects(0)`; reads `Retry-After` easily; OS trust store (corporate MITM CAs work) | Adds rustls + aws-lc-rs (C build via `cc`; roughly +2–3 MB binary [INFERENCE]); the `ring` provider needs the unstable `rustls-no-provider` feature | **Recommended** |
| H2. System `curl` subprocess (Herdr's pattern) | Zero TLS code in the binary; Schannel on Windows; system proxy | Token must go via `-K -` on stdin (never argv); parse status/headers from `-D -`; depends on curl on minimal Linux; ~10–30 ms spawn per request (irrelevant at 15 min intervals) | Acceptable alternative if the architecture chunk already uses curl for updates. Then reuse it. |
| H3. `reqwest` (blocking) | Feature-rich | Pulls tokio + hyper; heavier than needed | Rejected |
| H4. `gh` for Copilot | Token never in zookeepr | spawn | **Used for Copilot regardless** |

### Local log token counting (the ccusage approach)

| | |
|---|---|
| What it gives | Tokens in/out/cache per session or day; an *estimated* cost via pricing tables. |
| What it doesn't | **The quota percentage.** Subscription limits are opaque and change, so tokens can't be turned into "% of your 5 h window". |
| Cost | Full scan of `~/.claude/projects/**/*.jsonl` + `~/.codex/sessions/**`. Sizes here: 0.9 MB and 31 MB; heavy users have GBs. Parsing every line: ~50–100 MB/s on weak CPUs [INFERENCE], 5–10× slower over WSL 9P, which also loads `vmmem`. Incremental offset caching makes steady state cheap, but the first scan and the code (Orca: ~6.7 kLOC, SQLite store, pricing, worktree attribution) don't shrink. |
| Verdict | **Don't build it.** One cheap freebie: the Codex rollout tail we already read contains `payload.info.total_token_usage`, so the agents sidebar *may* show per-pane tokens at zero extra cost (M5, optional). If users want history, point them at `ccusage` / `omp stats`. |

### Delegating to a harness CLI (optional)

`omp usage --json [-p anthropic]` exists and covers Claude, Codex, and Copilot with omp's own credentials and refresh logic. It's a clean "someone else's problem" source for omp users. But it's a Bun process (~1 s, ~100 MB transient [INFERENCE]) and its JSON is someone else's unversioned schema. **Not in M4**; at most an opt-in in M5. Pi has no equivalent known to us. Its credentials (`~/.pi/agent/auth.json`) and omp's (`~/.omp/agent/agent.db`) are **not** read by zookeepr.

---

## Recommended design for zookeepr

### 1. Data model (`usage/model.rs`)

```rust
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider { Claude, Codex, Copilot }

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source { ClaudeStatusline, ClaudeOAuth, CodexRollout, CodexBackend, CopilotCache, CopilotGh }

/// Stable across environments, so Windows and WSL logins of the same account merge.
/// Claude: "<accountUuid>" (+ ":<organizationUuid>" if present); Codex: tokens.account_id;
/// Copilot: "<host>:<login lowercased>". Fallback when no ID is readable: "<env_id>:<config_dir>".
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct AccountKey { pub provider: Provider, pub id: Box<str> }

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowKind { FiveHour, Weekly, Monthly, Other }

#[derive(Clone)]
pub struct UsageWindow {
    pub kind: WindowKind,
    pub label: Box<str>,          // "5h", "wk", "mo", or e.g. "wk opus"
    pub used_pct: f32,            // clamped 0..=100
    pub resets_at: Option<i64>,   // unix seconds UTC
}

#[derive(Clone)]
pub struct UsageSnapshot {
    pub account: AccountKey,
    pub display: Box<str>,        // email / login, for tooltip; never a token
    pub plan: Option<Box<str>>,   // "pro", "max_20x", "plus", "Free"...
    pub windows: Vec<UsageWindow>,// ≤ 3 entries in practice
    pub source: Source,
    pub observed_at: i64,         // unix s when the *data* was produced/received
}

/// What the UI gets: already merged, sorted, and filtered.
pub struct UsageRow { pub snapshot: UsageSnapshot, pub stale: bool, pub note: Option<Box<str>> }
```

A `UsageSnapshot` never contains secrets. The only persisted state is `<state_dir>/usage.json`: `Vec<UsageSnapshot>` plus the backoff map keyed by `AccountKey`. After a restart the last values show dimmed until fresh data arrives.

### 2. Thread and message loop (`usage/mod.rs`)

```rust
pub enum UsageMsg {
    ClaudeStatusline { env: EnvId, config_dir: Option<String>, session_id: Option<String>, json: Vec<u8> },
    AgentTurnEnded { env: EnvId, provider: Provider, transcript: Option<PathBuf> }, // from agents chunk
    EnvsChanged(Vec<EnvHome>),       // env id, kind, host-accessible home path, running?
    Visibility { visible: bool },
    Focus,                           // user focused window → opportunistic cheap checks
    SettingsChanged(UsageSettings),
    RefreshNow,                      // CLI `zk usage refresh` / click on widget
    Shutdown,
}

pub fn spawn(settings: UsageSettings, ui: impl Fn(Vec<UsageRow>) + Send + 'static) -> Sender<UsageMsg>
```

- One thread named `zk-usage` runs `rx.recv_timeout(next_deadline - now)`. The timer is the minimum over the scheduled tasks, so there's no separate timer thread and no busy loop. When the window is hidden, the only deadline is "none", which means `recv()` blocks forever and costs zero CPU.
- Network calls block this thread, with a 10 s timeout each and at most 3 accounts × 3 providers. Statusline messages queue up meanwhile. That's fine.
- After any state change: merge, then `ui(rows)` only if the rows actually changed (compare `used_pct` rounded to 1 %, `resets_at`, and `stale`). The UI repaints the countdown text itself once a minute while visible.

### 3. Merge rule (port of Orca `claude-usage-window.ts:72-103`, applied to all providers)

For each `(AccountKey, WindowKind+label)`, take an incoming window `w` against the current window `c`:
- No `c`, or `c.resets_at` is in the past → take `w`.
- `w.resets_at` < `c.resets_at − 60 s` → **ignore** (older window from an idle session).
- `|w.resets_at − c.resets_at| ≤ 60 s` (same window) → `used_pct = max(c, w)`. Usage is monotonic within a window, so a lower value is a stale report from another session.
- `w.resets_at` > `c.resets_at + 60 s` → take `w` (new window).
- When rendering, drop any window with `resets_at <= now`; Claude itself does this in the statusline. Mark `stale` when `now − observed_at > 30 min`. Hide the row when it's older than 24 h.

Accounts from Windows and every running WSL distro merge on `AccountKey`. Each env just becomes another reporter.

### 4. Claude

**Passive (A): statusline reporter.** Ships inside the same `zk` CLI binary that agents already use to drive the app:

```
zk usage-report claude [--chain <original statusline command>]
```

1. Read stdin into a buffer (cap 1 MiB).
2. If it doesn't contain `"rate_limits"`, skip to step 5. This is a fast byte search, with no JSON parse for API-key users.
3. Throttle: per-`session_id` stamp file `$TMP/zk-sl-<session_id>`. If the last send was under 10 s ago, skip to step 5.
4. Send `{"cmd":"usage.report","provider":"claude","env":$ZK_ENV,"config_dir":$CLAUDE_CONFIG_DIR,"session_id":…,"rate_limits":{…}}` over the control socket. Connect timeout 200 ms; fire-and-forget; errors are ignored. On WSL the reporter is the Linux `zk` and uses the same Windows-host route the agents chunk builds.
5. With `--chain`: spawn the original command with the same stdin and pass its stdout through. Without it: print nothing, so Claude shows no statusline, same as before.

The app parses only the slice it needs:

```rust
#[derive(Deserialize)] struct SlPayload { session_id: Option<String>, rate_limits: Option<SlLimits> }
#[derive(Deserialize)] struct SlLimits { five_hour: Option<SlWin>, seven_day: Option<SlWin> }
#[derive(Deserialize)] struct SlWin { used_percentage: Option<f32>, utilization: Option<f32>, resets_at: Option<NumOrStr> }
```

`utilization` is accepted as a schema-drift fallback, as Orca does in `claude-statusline-rate-limits.ts:8-15`. `resets_at` is unix seconds; strings are tolerated.

The account for a report is resolved from `(env, config_dir or default <home>/.claude)`, using the identity read in step C below.

**Identity (C):** read `<config_dir>/.credentials.json` into

```rust
#[derive(Deserialize)] struct CredFile { #[serde(rename="claudeAiOauth")] o: Option<Cred> }
#[derive(Deserialize)] #[serde(rename_all="camelCase")]
struct Cred { access_token: Option<Zeroizing<String>>, expires_at: Option<i64>, subscription_type: Option<String>,
              rate_limit_tier: Option<String>, account_uuid: Option<String>, organization_uuid: Option<String> }
```

`access_token` is deserialized **only** when OAuth polling is enabled for Claude. Otherwise it uses a separate struct without that field, so the token is never materialised. Re-read only when mtime/size changes. The display email comes from `oauthAccount.emailAddress` in `.claude.json`. That file is `~/.claude.json` by default, or `$CLAUDE_CONFIG_DIR/.claude.json` when the variable is set. It's read once per mtime change.

**Network (B), opt-in. Run only if all of these hold:**
- the setting `usage.claude.poll = true`,
- the window is visible,
- the last snapshot for this account is older than `poll_minutes`,
- `expires_at > now + 60 s`,
- the account isn't in backoff.

The request:
- `GET https://api.anthropic.com/api/oauth/usage`
- Headers: `Authorization: Bearer …`, `anthropic-beta: oauth-2025-04-20`, `Accept: application/json`, `User-Agent: zookeepr/<ver>`. Using an honest UA is an open question.
- Responses:
  - 200 → map `five_hour`/`seven_day` (`utilization` 0–100; `resets_at` as ISO, epoch s, or epoch ms using the `> 1e10` rule). Also map `limits[] kind=weekly_scoped` → `Other` with label `wk <model>`.
  - 429 → backoff `max(Retry-After, 15 min)`, doubling up to 6 h.
  - 401/403 → **hold until `.credentials.json` mtime changes**, which means Claude rotated the token. Tooltip: "updates when Claude next runs".
  - 5xx/network → backoff 1, 2, 4… min up to `poll_minutes`.
- After 3 consecutive failures the value hides and the tooltip says why.

**Never:** call `/v1/oauth/token`, write the credentials file, or read the macOS Keychain. On macOS only the statusline path is available.

### 5. Codex

**Passive (A): rollout tail.**
- **Which file:** preferably the `transcript_path` the agents chunk gets from Codex's hook payload, carried in `AgentTurnEnded`. If there's none, use the newest `rollout-*.jsonl` by mtime in `<CODEX_HOME>/sessions/<today>/` and `<yesterday>/` (local date). That's two `read_dir`s, cheap even over UNC.
- **When:** on `AgentTurnEnded{provider: Codex}`, on `Focus` (if more than 5 min since the last read), and on a 60 s timer while some Codex pane is *working* and the window is visible.
- **How:**
  1. `stat`. If size and mtime are unchanged, stop.
  2. Read the last 128 KiB. Scan lines from the end; the first line containing both `"token_count"` and `"rate_limits"` gets `serde_json::from_slice` into a minimal struct. If none is found, double the window up to 1 MiB, then give up.
  3. Map by `window_minutes`, tolerance ±1 min: 300 → `FiveHour`, 10080 → `Weekly`, otherwise `Other`. Not by primary/secondary position: the real file here has the weekly window in `primary` and `secondary: null`. Skip `limit_id` values other than `"codex"`. `resets_at` is unix seconds. `observed_at` = the line's `timestamp`, or file mtime.
- **Account:** the `AccountKey` comes from that env's `auth.json` `tokens.account_id`. Display and plan come from `id_token` claims (base64url-decode the middle segment; no verification).

**Network (B), opt-in.**
- Preconditions: the same gates as Claude, plus `auth_mode == "chatgpt"`, plus JWT `exp > now + 60 s`, plus `config.toml` has no `chatgpt_base_url` or `profile` override.
- Request: `GET https://chatgpt.com/backend-api/wham/usage` with `Authorization: Bearer <access_token>`, `ChatGPT-Account-Id: <account_id>`, `User-Agent: zookeepr/<ver>`.
- Mapping: `rate_limit.{primary_window,secondary_window}` by `limit_window_seconds/60`, using the same duration rule.
- Errors: 401 → hold until `auth.json` mtime changes; 429 → `Retry-After` backoff.

### 6. Copilot

**Passive (A).** Paths per env:
- Windows host: `%LOCALAPPDATA%\copilot\copilot-user-cache.json`, then `%USERPROFILE%\.copilot\config.json`.
- Linux / WSL guest: `$XDG_CACHE_HOME`, else `~/.cache/copilot/copilot-user-cache.json`, then `~/.copilot/config.json`.

Parsing:
- Strip leading lines whose first non-space chars are `//`; the files are JSONC, and that's all the JSONC we've seen.
- Pick the entry whose `response.login` equals `lastLoggedInUser.login` (case-insensitive).
- Discard entries with `retrievedAt` older than 7 days or with `quota_reset_date_utc` in the past.
- Window: `Monthly`, label `mo`, from `premium_interactions`:
  - `unlimited` → hide;
  - `entitlement == 0` → hide (no allowance; not 100 %);
  - else `100 − percent_remaining`, or `(entitlement − remaining)/entitlement`.

`observed_at = retrievedAt`.

**Network (B), opt-in, Windows host / Linux host only (not inside WSL).** Run `gh api --hostname <host> /copilot_internal/user` with a 8 s timeout. Show it only if `response.login` matches the Copilot CLI login, or if there's no Copilot CLI login and the user enabled `copilot.poll` explicitly. In that case the `gh` login *is* the account. Errors: exit code or stderr containing 401 → "run `gh auth login`"; 403/404 → no Copilot subscription, so hide.

**What the program really does (measured 2026-12-30, `@github/copilot` 1.0.129; the above is what Orca's code expects).**

- **The cache is one level deeper**: `{"copilotUserCache": {"v1:<hash>": {"response": {…}, "retrievedAt": …}}}`. A reader of the top-level values finds no entry. One account can have several, for the hash covers more than the login: the newest counts.
- **`config.json` is rewritten, unchanged, whenever it asks GitHub**, so its time says nothing about the sign-in. `loggedInUsers[]` has every account, `lastLoggedInUser` the one in use.
- **`copilot --headless --stdio`** is the server its own SDK talks to (https://github.com/github/copilot-sdk): JSON-RPC 2.0 with `Content-Length` frames, over when its input ends; up to 1.0.117 without answering what it has not finished, so the input has to stay open. `account.getCurrentAuth` gives the account and GitHub's whole answer, from its own cache for 60 minutes, else by its own sign-in, which can be the
  desktop's keyring, a variable or `gh`. `account.getQuota {"accountId": "https://<host>:<login>"}` asks for another account, answers with less, and leaves the whole in the cache; without an account it is the one in use. It asks GitHub again when the cache is older than about 5 minutes (1.0.129; 1.0.82 each time; 1.0.107 not at 20 minutes). After that 1.0.129 still says the old numbers to `getCurrentAuth`; the new ones are in the cache. 0.2 to 1 s; the first run after an update unpacks itself and takes up to 10 s.
- **Which version runs**: Copilot downloads newer versions beside the installed one and starts those. With `--no-auto-update` alone the installed one runs, which can be older than what is needed; `--prefer-version <version>` (in 1.0.82 too) names the other. `copilot --version` says which one the user gets.
- **`has_quota: false`** without an unlimited plan: "further requests are blocked until the quota resets" (its own schema), unless `overage_permitted`.
- **AWS has a `copilot` too** (https://github.com/aws/copilot-cli): `copilot --version` prints `copilot version: v1.34.1`.
- **Tokens**: `account.getAllUsers` answers with them, and up to 1.0.80 `account.getCurrentAuth` did too. From 1.0.82 it does not.
- **Its log folder keeps the newest 50 files**, so zookeepr gives it one of its own (`--log-dir`).
- **A business plan has `premium_interactions` with a limit and the other two `unlimited`**; the free plan has limits for `chat` and `completions` and entitlement 0 for `premium_interactions`.

### 7. Environments and WSL

Input from the environment chunk is a list of `EnvHome { id, kind: Windows|Wsl{distro}|Linux, home: PathBuf /* host-accessible */, running: bool }`.

- A WSL home is the UNC form, e.g. `\\wsl.localhost\Ubuntu\home\mojangplsfix`. Resolve it once per distro (`wsl.exe -d <d> -e sh -c 'printf %s "$HOME"'`) while the distro is already running, and cache it.
- **Rule: no file access for `running == false`.** A UNC access boots the distro, and `vmmem` takes RAM; Orca enforces the same rule in `codex-rate-limit-wsl-home-gate.ts:29`.
- All reads are a handful of < 200 KB files, so plain `std::fs` over 9P is fine. Re-read only on mtime change, which is one `metadata()` call over UNC (~1–5 ms [INFERENCE]).
- Precedence when one account appears in several envs: identical `AccountKey`, one row, merged by §3. The tooltip lists the envs it was seen in ("Windows, WSL:Ubuntu").
- Network polls run once per **account**, not once per env. Use the credential file with the latest `expiresAt` / JWT `exp`, since that token is the freshest one the CLIs wrote.
- On a Linux host only the single `Linux` env exists.
- macOS isn't a target, but nothing here excludes it. Claude's token lives in the Keychain there, so only the statusline path works. Copilot's cache path differs (`~/Library/Caches/copilot/`).

### 8. Settings (in the app's config file)

```toml
[usage]
enabled = true              # master switch; false = no thread, no widget
poll_minutes = 15           # network fallback interval; min 5; Copilot uses max(30, this)

[usage.claude]
passive = true              # statusline feed (requires zookeepr-launched Claude)
poll = false                # opt-in: api.anthropic.com/api/oauth/usage (unofficial)

[usage.codex]
passive = true              # rollout tail
poll = false                # opt-in: chatgpt.com/backend-api/wham/usage (unofficial)

[usage.copilot]
passive = true              # Copilot CLI cache file
poll = false                # opt-in: `gh api /copilot_internal/user`
```

The first time the user enables any `poll`, a dialog states exactly which file is read, which host gets the token, and that the endpoint is unofficial and may break.

### 9. UI contract

- **Where:** the agents sidebar footer, one line per account (UI chunk may move it to a status bar). Font: JetBrains Mono NF (monospace keeps numbers from jittering).
- **Format:**
  - one line per account: `<tag> <win> <pct>% [<countdown>] · <win> <pct>%`
  - tags: `CC` (Claude), `CX` (Codex), `GH` (Copilot)
  - if a provider has more than one account: `CC·work`, using the email local-part or org name.
  - countdown appears only on the first window: `42m`, `3h12m`, `2d4h`. Never seconds.
- **Colour:** `#8a8a8a` text on `#000`. A value turns amber at ≥ 80 % and red at ≥ 95 % (just the number). A stale row is dimmed to `#555` with no icon.
- **Hover:** plan, email/login, per-window reset as local time, source ("statusline", "rollout", "cache", "oauth poll"), age ("3 min ago"), envs, and the last error if any.
- **Click** → `RefreshNow`, which is still subject to backoff.
- **Hidden** when there are no rows; no empty placeholder.
- **Repaint** the countdown once a minute while the window is visible. Otherwise repaint only on `ui(rows)` callbacks.

### 10. Module layout and size

```
src/usage/
  mod.rs      ~250  thread, msg loop, scheduler (deadlines/backoff), merge, persistence, UI emit
  model.rs     ~80  types above
  claude.rs   ~200  statusline parse, identity read, oauth fetch
  codex.rs    ~200  rollout discovery + tail scan, identity (JWT claims), wham fetch
  copilot.rs  ~150  JSONC-lite strip, cache/config parse, gh spawn
  http.rs      ~60  ureq Agent: timeout_global 10s, max_redirects 0, UA, get_json -> (status, retry_after, body)
  time.rs      ~80  rfc3339 → unix (days_from_civil), fmt_countdown, now()
src/cli/usage_report.rs ~100  `zk usage-report claude [--chain]` (stdin, throttle, socket send, chain)
```

Crates:
- `ureq = { version = "3.6", default-features = false, features = ["rustls", "platform-verifier"] }`
- `serde` + `serde_json` (already needed for the control protocol)
- `zeroize = { version = "1", features = ["serde"] }` (tiny; drops tokens after use)
- No `chrono`/`time` unless the app already has one. If it does, use it instead of `time.rs`.
- `base64` (already a transitive dependency via ureq) for JWT payload decode.

Memory: a few KB of state. The thread's stack is idle when the window is hidden. The rollout tail buffer is ≤ 1 MiB and freed right after.

---

## Interfaces to other chunks

| Chunk | Needs from it | Provides to it |
|---|---|---|
| **Architecture** | Control-socket message `usage.report` routed to `UsageService` sender; app `state_dir`; config load + change notifications; the decision on an HTTP client (ureq vs system curl) so the codebase has only one. | `usage::spawn(settings, ui_cb) -> Sender<UsageMsg>`; `Shutdown` handling; no async runtime requirement. |
| **Agents (hooks / CLI / skill)** | (1) Claude launch integration that adds `statusLine: {type:"command", command:"<zk> usage-report claude [--chain <user's effective command>]"}`, preferably via `claude --settings '<json>'` at launch so user files are never edited (CLI settings precedence beats project and user: settings docs "Settings precedence"). (2) Per-pane env vars `ZK_ENV`, `ZK_PANE` and a working `zk` binary inside each WSL distro (same need as agent control). (3) `AgentTurnEnded{env, provider, transcript_path}` events for Codex, and later Claude. (4) Which Codex panes are currently *working*. | `zk usage refresh` and `zk usage --json` CLI commands for agents/skill (read-only; prints the merged rows). A note for AGENTS/SKILL docs: "usage data is read-only; never ask zookeepr to log in". |
| **Projects / environments (WSL)** | `Vec<EnvHome>` with host-accessible home path and `running` flag; updates when a distro starts or stops. Reuse the env chunk's `wsl.exe --list --running --quiet` (UTF-16LE output). | — |
| **UI** | Sidebar footer slot; visibility/focus events → `UsageMsg::Visibility/Focus`; a 60 s repaint tick while visible. | `Vec<UsageRow>` already merged, sorted (provider, then account) and filtered; formatting helpers `fmt_pct`, `fmt_countdown`. |
| **Terminal core** | Nothing. The statusline payload never touches the PTY, and the reporter prints nothing unless chaining. | — |
| **Packaging (M5)** | `NOTICE` entry: "Portions of usage parsing logic adapted from Orca (MIT, © 2026 Lovecast Inc.)". The ureq/rustls licenses (MIT/Apache/ISC) go in the third-party list. | — |

---

## Risks & unknowns

1. **Claude endpoint throttling and ToS.**
   - `/api/oauth/usage` is undocumented and has returned persistent 429s since ~Mar 2026 (anthropics/claude-code #31021, #31637, #30930; reported budget roughly a few requests per access token). Orca moved to the statusline feed for exactly this reason.
   - Anthropic's Claude Code legal page says *"developers may not collect, store, or intermediate Claude.ai credentials or session tokens"* (code.claude.com/docs/en/legal-and-compliance, "Authentication and credential use"). Reading the user's own token locally and sending it only to Anthropic is arguably not "collecting", but it's grey.
   - **Mitigation:** statusline by default; polling opt-in with explicit wording. Never store the token. Never impersonate the Claude Code UA by default.
2. **Statusline slot conflict.**
   - Claude has one `statusLine`. Users with their own (this machine's Windows Claude uses `pwsh … statusline-command.ps1`) need `--chain`.
   - On Windows it's unknown which shell Claude uses for statusline commands [INFERENCE: Git Bash when present]. So re-running the original command via `cmd /d /s /c` may differ subtly from what Claude does.
   - **Mitigation:** chain only when the original command is a single executable invocation; otherwise skip the injection and fall back to the poll or no data. Orca avoids this by never replacing a user statusline.
3. **Passive data needs activity.** Claude statusline data only exists after a session's first API response. Codex rollouts only exist after a turn. On a fresh boot with no agent run yet, values are missing (or the last persisted values show dimmed) until the user runs an agent or enables polling.
4. **Undocumented file formats.** The Codex rollout `token_count.rate_limits` and Copilot's `copilot-user-cache.json` (`copilotUserCache.v1:*`) can change without notice. **Mitigation:** tolerant serde (all fields `Option`), hide on mismatch, one-line log.
5. **`wham/usage` may change or require new headers** (Orca sends `OpenAI-Beta: codex-1` and `originator`; omp doesn't). The fallback is `codex app-server` `account/rateLimits/read` (documented), at the cost of a spawn.
6. **Token expiry and idle logins.** With polling enabled but the CLI idle for days, the token is expired and we stay silent. That's intended: never refresh. Claude refresh tokens are single-use and rotate (Orca `claude-login-renewal-due.ts:47-48`; pi issue earendil-works/pi#4621 shows the damage from contested refreshes).
7. **WSL costs.** UNC reads are cheap, but booting a distro isn't. The `running` gate is essential. The `$HOME` lookup needs one `wsl.exe` spawn per distro per app run.
8. **Copilot account mismatch.** The `gh` user may differ from the Copilot CLI user. Show nothing rather than the wrong account (Orca `copilot-fetcher.ts:183`).
9. **TLS build.** `ureq`'s `rustls` feature uses aws-lc-rs (C compiler at build time). If the CI or cross-builds dislike it, switch to the `ring` provider via `rustls-no-provider` (unstable ureq feature) or to system curl (H2).

---

## Open questions for the user

1. **Should zookeepr inject a Claude statusline (with chaining of your existing one) into sessions it launches?** Without it there's no passive Claude data. *Recommended default: yes, via `--settings` at launch only; never edit your `settings.json`.*
2. **Enable network polling (unofficial endpoints) by default?** *Recommended default: no for all three. One click in settings per provider, with a disclosure dialog.*
3. **Send an honest `User-Agent: zookeepr/<ver>` to Anthropic, or mimic `claude-code/<ver>` like Orca and omp?** Mimicking may avoid rejection but is impersonation. *Recommended default: honest UA. If Anthropic rejects it, the poll simply stays off.*
4. **Is Copilot quota worth shipping in M4,** given Copilot isn't one of the four harnesses? *Recommended default: ship passive cache reading (small); the `gh` poll is opt-in.*
5. **Placement:** sidebar footer vs a bottom status bar. *Recommended default: sidebar footer, since it's already visible and needs no extra chrome.*

---

## Work items

- [ ] Define `usage::model` types (`Provider`, `AccountKey`, `UsageWindow`, `UsageSnapshot`, `UsageRow`) (M4, S)
- [ ] `time.rs`: RFC 3339/ISO → unix seconds (offsets, fractional secs), epoch s/ms heuristic, `fmt_countdown`, with unit tests for edge cases (M4, S)
- [ ] `UsageService` thread: `mpsc` loop with `recv_timeout` scheduler, visibility gating, per-account backoff table, change-only UI emit (M4, M)
- [ ] Window merge rule (same-window max, older-ignore, expiry drop, stale/24 h hide), with tests (M4, S)
- [ ] Persist/restore `usage.json` (snapshots + backoff, no secrets) in `state_dir` (M4, S)
- [ ] `zk usage-report claude [--chain]` CLI subcommand: stdin cap, `"rate_limits"` prefilter, per-session 10 s throttle, socket send with 200 ms timeout, chained command passthrough (M3, M)
- [ ] Control protocol: `usage.report` message → `UsageMsg::ClaudeStatusline` (M3, S)
- [ ] With the agents chunk: inject `statusLine` via `claude --settings` at launch; resolve the user's effective statusline for `--chain`; skip if not chainable (M3, M)
- [ ] Claude identity reader (`.credentials.json` without token, `.claude.json` `oauthAccount`), mtime-cached, per env and config dir (M4, S)
- [ ] Codex rollout locator (hook `transcript_path`, else newest in today/yesterday dirs) and tail scanner (128 KiB→1 MiB, reverse line scan, minimal serde), duration-based window mapping (M4, M)
- [ ] Codex identity reader (`auth.json` `auth_mode`, `account_id`, `id_token` claims via base64url) (M4, S)
- [ ] Copilot cache + config reader (JSONC `//` strip, login match, 7-day/reset discard, `entitlement==0` rule) for Windows, Linux, and WSL paths (M4, S)
- [ ] WSL integration: consume `EnvHome` list, enforce the `running` gate, dedupe by `AccountKey`, tooltip env list (M4, S)
- [ ] `http.rs` with ureq (rustls + platform-verifier, 10 s timeout, no redirects, proxy from env, `Retry-After` parse) (M4, S)
- [ ] Opt-in Claude OAuth poll (expiry gate, 429/401/403/5xx policy, hold-until-mtime-change) (M4, M)
- [ ] Opt-in Codex `wham/usage` poll (JWT `exp` gate, `config.toml` override check, error policy) (M4, S)
- [ ] Opt-in Copilot `gh api /copilot_internal/user` (host pin, 8 s timeout, login match, exit-code/stderr classification) (M4, S)
- [ ] Settings section `[usage]` and the first-enable disclosure dialog for `poll` (M4, S)
- [ ] Sidebar footer widget: one line per account, threshold colours, dim-when-stale, hover tooltip, click-to-refresh, minute repaint tick (M4, M)
- [ ] `zk usage --json` / `zk usage refresh` read-only CLI plus a line in the agents SKILL/AGENTS doc (M4, S)
- [ ] Optional: show per-pane Codex `total_token_usage` from the already-read rollout tail in the agents sidebar (M5, S)
- [ ] Optional: `codex app-server` `account/rateLimits/read` fallback if `wham/usage` breaks (M5, M)
- [ ] NOTICE / third-party licence entries (Orca MIT attribution for ported rules; ureq/rustls) (M5, S)

---

### Sources

- Claude Code statusline docs, `rate_limits.five_hour/seven_day.{used_percentage,resets_at}`, update triggers, 300 ms debounce: https://code.claude.com/docs/en/statusline
- Claude Code `--settings` flag: https://code.claude.com/docs/en/cli-reference; settings precedence: https://code.claude.com/docs/en/settings#settings-precedence
- Claude Code credential-use policy: https://code.claude.com/docs/en/legal-and-compliance
- `/api/oauth/usage` 429 issues: https://github.com/anthropics/claude-code/issues/31021, https://github.com/anthropics/claude-code/issues/31637, https://github.com/anthropics/claude-code/issues/30930
- Refresh contention example: https://github.com/earendil-works/pi/issues/4621
- Codex app-server `account/rateLimits/read` / `account/rateLimits/updated`: https://learn.chatgpt.com/docs/app-server (section "Rate limits (ChatGPT)")
- VS Code Copilot quota from `copilot_internal/user`: https://github.com/microsoft/vscode/blob/main/extensions/copilot/src/platform/chat/common/chatQuotaService.ts
- ureq 3.6 features: https://github.com/algesten/ureq/blob/main/Cargo.toml
