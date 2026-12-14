> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Usage display: Orca parity + manual reload

> **Research input, not authoritative.** This was written during planning on 2026-12-13. Where it disagrees with [`../DECISIONS.md`](../DECISIONS.md), the decision record wins. Superseded topics include: PTYs in the GUI process, the `zk`/`ZK_*` names, the `zk guest`/`zk-host` relay, passive-only usage, the right agent panel and `~/.cache` deploy paths. See [`../PLAN.md`](../PLAN.md) for the current design.

Scope: replace the "passive-only, network opt-in" plan in `docs/research/usage.md` with the user's decision: **usage "like Orca" plus a manual reload**, adapted to zookeepr's persistent per-environment core daemons. Providers: Claude (subscription OAuth), OpenAI Codex (ChatGPT login), GitHub Copilot.

Reference: Orca `a6551ed1` (2026-12-13, MIT). All `orca/…` paths below are under `/home/mojangplsfix/projects/_refs/orca/`. Orca also covers ten other providers, account switching, reset-credit redemption and spend charts; this document ignores those except where they change the three providers' behaviour.

---

## TL;DR

- **Orca polls the network by default.** The Claude OAuth usage endpoint is on (`claudeOAuthUsageEnabled: true`, `orca/src/shared/settings/default-global-settings.ts:256`). Codex and Copilot have no off switch other than disabling the agent or hiding its status-bar item (`orca/src/main/providers/accounts/provider-usage-policy.ts:40-68`).
- **Polling only runs while Orca is "watched".** That means the main window is visible, not minimized and **focused**, or a paired viewer is connected (`orca/src/main/rate-limits/service/service-window-lifecycle.ts:35-46`).
  - Timing: every **15 min** (`DEFAULT_POLL_MS`), plus on focus or restore when the last check is at least **5 min** old (`MIN_REFETCH_MS`).
  - Failure backoff: 30 s doubling up to 15 min. `Retry-After` is honoured, capped at 24 h (`orca/src/main/rate-limits/service/service-types.ts:122-147`).
- **Manual reload already exists in Orca.** There is a ↻ button next to the status-bar usage (`orca/src/renderer/src/components/status-bar/StatusBarUsageArea.tsx:270-290`) and a per-provider ↻ in the usage panel (`orca/src/renderer/src/components/status-bar/usage/UsageRefreshButton.tsx:111-161`). Both force a fetch that skips the 5-min gate **and Retry-After** (`orca/src/main/rate-limits/service/service-fetch-queue.ts:38`).
- **Sources by provider:**

| Provider | Sources |
|---|---|
| Claude | Live `rate_limits` from a managed **statusline**, plus `GET api.anthropic.com/api/oauth/usage` |
| Codex | **`codex app-server` `account/rateLimits/read`** first, then `GET chatgpt.com/backend-api/wham/usage`. WSL homes try HTTP first. Codex rollout `rate_limits` are **not** used for the meters. |
| Copilot | `gh api /copilot_internal/user` when the `gh` login matches the Copilot CLI login, otherwise Copilot CLI's `copilot-user-cache.json` |

- **Orca never refreshes a Claude token.** It sends the stored access token as-is. The token rule for Codex depends on the reader:
  - Codex app-server is Codex's own code, so it may refresh tokens.
  - Orca spawns it for an unselected home only when the token is fresh.
  - Copilot tokens are never touched; `gh` does the authentication.
- **zookeepr parity design:**
  - Each environment's **core daemon** (native and every WSL distro) owns usage for the credentials **inside that environment**. Files are read locally, with no UNC and no `wsl.exe`, and HTTP goes out from that environment.
  - Daemons send only token-free readings to the app.
  - The app shows the **selected environment's** accounts, matching Orca's "focused workspace's account owner" model (`orca/src/renderer/src/components/status-bar/usage/use-owner-usage-rate-limits.ts:121-122`).
  - Only the watched daemon polls.
  - Network polling is **ON by default** to match Orca, with an explicit off switch. The ToS and 429 risk is stated below.
  - `Reload usage` is available as a UI ↻, a palette action, and `zookeepr usage refresh`.
    - It has a 30 s minimum interval per provider and joins any fetch already in flight.
    - Unlike Orca, it honours `Retry-After`.

---

## Orca behaviour (as implemented)

### Per-provider sources and priority

| | Claude | Codex | Copilot |
|---|---|---|---|
| **Primary source** | Statusline feed. Orca installs a managed `statusLine` into the user's default `~/.claude/settings.json`, but only if the slot is empty or already Orca's (`orca/src/main/claude/hooks/statusline-install.ts:15-39`, `orca/src/main/claude/hook-service.ts:230-233`). The script posts `rate_limits.{five_hour,seven_day}` to Orca's local hook server, throttled client-side to one post per 15 s per pane. Payloads without `rate_limits` are skipped (`orca/src/shared/agent-usage/rate-limits/claude-statusline-rate-limits.ts:1-6`, `orca/src/main/claude/hooks/statusline-script.ts:29-80`). The server ignores identical posts within 30 s (`service-types.ts:143`) and receipts from a different `CLAUDE_CONFIG_DIR` (`orca/src/main/rate-limits/service/service-live-usage.ts:49-55`). | `codex app-server` over JSON-RPC: `initialize` → `initialized` → `account/rateLimits/read` (`orca/src/main/rate-limits/providers/codex/codex-rpc-rate-limit-probe.ts:214,265`). It is spawned as `codex -c approval_policy=never … app-server` with a 10 s RPC timeout and 30 s init timeout (`codex-fetcher.ts:45,206`; `codex-app-server-spawn.ts:117-168`). | `gh api /copilot_internal/user`, pinned to the Copilot CLI login's host, with an 8 s timeout (`orca/src/main/rate-limits/providers/copilot/copilot-fetcher.ts:56-78`). The result is used only if `gh`'s login equals the Copilot CLI login (`:158-182`). |
| **Network source** | `GET https://api.anthropic.com/api/oauth/usage` with `Authorization: Bearer <accessToken>`, `anthropic-beta: oauth-2025-04-20`, `User-Agent: claude-code/2.1.0` and a 10 s timeout (`orca/src/main/rate-limits/providers/claude/claude-oauth-usage-request.ts:24-25,81-97`). On non-WSL hosts a second request reads reset grants (`claude-active-usage-fetch.ts:157-160`). | `GET https://chatgpt.com/backend-api/wham/usage` with `Authorization`, `ChatGPT-Account-Id`, `User-Agent: Orca`, `OpenAI-Beta: codex-1` and `originator: orca` (`codex-backend-usage-client.ts:24`; `codex-backend-auth.ts:98-109`). It is also called after a successful RPC result that has no 5h window, to fill in the 5h and monthly windows and reset credits (`codex-app-server-spawn.ts:55-62`). | Same as the primary source. No direct HTTP; `gh` holds the token. |
| **Fallback** | When OAuth is turned off, the display comes from the statusline only (`orca/src/main/rate-limits/service/service-fetch-policy.ts:131-134`). A failed OAuth read keeps a statusline reading younger than 5 min, while still recording the 429 `retryAt` (`:175-190`). A PTY `/usage` fallback option exists in the types, but no provider reads it (`claude-usage-fetch-options.ts:10-11`; there are no consumers under `providers/`). | **Host home:** RPC first, then `wham/usage` (`codex-fetcher.ts:204-249`).<br>**WSL home:** `wham/usage` first, then RPC through `wsl.exe` (`:174-184`).<br>**Unselected System-default home:** HTTP first. RPC goes first only when `config.toml` sets `profile` or a non-default `chatgpt_base_url` (`codex-usage-routing.ts:271-338`). | Copilot CLI's own cached snapshot (`copilot-cli-config.ts:163-222`). Entries are filtered by login and host, and dropped when older than 7 days or past `quota_reset_date` (`:13-14,194-208`). With no Copilot CLI login there is no `gh` call: the provider is "not set up" (`copilot-fetcher.ts:135-153`). |
| **Not used** | Log or token counting (that feeds a separate stats page, not the meters). | Rollout `token_count.rate_limits`. Orca parses it only for usage-limit reset times in transcripts (`orca/src/shared/agent-hook-listener/providers/codex/codex-turn-transcript.ts:84-100`), not for the meters. Upstream still writes `rate_limits: null` ([openai/codex#14880](https://github.com/openai/codex/issues/14880), open). | — |
| **Windows shown** | 5h `five_hour`; weekly `seven_day`; **model-specific weekly** (`limits[]` with `kind=weekly_scoped` whose model is "Fable", plus legacy `fable_*` keys); monthly spend cap only when there are no plan windows; extra-usage balance (`claude-oauth-usage-request.ts:52-70,219-232`). Plan comes from the credentials' `subscriptionType`/`rateLimitTier` (`claude-oauth-credentials.ts:321-330`). | 5h and weekly, classified **by duration** (300 and 10080 min, ±1 min) rather than by the primary/secondary slot (`codex-rate-limit-window-classification.ts:41-89`); monthly per-seat `individual_limit`; credits; plan. | Monthly buckets `AIC` (premium_interactions), `Chat` and `Completions`. Unlimited means 0 %; an entitlement of 0 is hidden rather than shown as 100 % (`copilot-usage-mapping.ts:96-188`; `copilot-usage-buckets.ts:1-4`). |
| **Token handling** | Reads the macOS Keychain only on darwin. Otherwise it reads `<configDir>/.credentials.json` `claudeAiOauth.accessToken` (`claude-oauth-credentials.ts:145-166`).<br>*"Usage observes the account; only a user-started Claude process may refresh its login"* (`claude-active-usage-fetch.ts:28`). It never refreshes.<br>A 401 on a token past its stored `expiresAt` is held for 1 h by fingerprint, so the same token isn't re-sent (`:125-142,175-185,235`).<br>Message: *"Claude usage updates the next time Claude runs."* | **RPC:** Codex may refresh for the selected home. For an unselected default home it spawns only if the JWT `exp` is more than 6 min away and `last_refresh` is under 8 days old (`codex-backend-auth.ts:14-18,122-152`; `codex-app-server-spawn.ts:210-258`).<br>**HTTP:** reads `auth.json` `tokens.access_token` and `account_id` (`codex-backend-auth.ts:85-96`).<br>Automatic sends stop after **3 failures per token fingerprint**. A user Refresh may send one more (`codex-usage-retry-guard.ts:12,47-58`; `codex-usage-refresh-retry.ts:9-33`). | No token is read or stored (`copilot-fetcher.ts:115`). |
| **Errors** | 429 → `rate-limited`, carries `retryAt`; the provider's own message is kept unless generic.<br>401 → `stale-token`.<br>403 mentioning `user:profile` → `missing-scope`, otherwise `stale-token`.<br>5xx → `server`.<br>(`claude-oauth-usage-error.ts:25-64`; `claude-usage-error-classification.ts:10-33`.) | 429 → `rate-limited` with `retryAt`; 401 → `stale-token`; any other non-OK response → no reading, which leads to the fallback (`codex-backend-usage-client.ts:89-121`). | Classified from `gh` stderr: ENOENT → `cli-unavailable`; 401 → `missing-credentials`; 403/404 → `no-subscription`; 429 → `rate-limited` (`copilot-fetcher.ts:35-54`). A `gh`/CLI login mismatch shows "unavailable" with both logins named (`:183-227`). |
| **On by default?** | Yes. Statusline is installed when the slot is empty, and OAuth is on (`default-global-settings.ts:256`). The setting copy reads *"Uses your Claude Code sign-in to check usage… Turn off to use live terminal readings only."* (`orca/src/renderer/src/components/settings/accounts/claude/claude-oauth-usage-setting.tsx:22-26`). | Yes, whenever the Codex agent is enabled (`provider-usage-policy.ts:46-50`). | Yes, if the agent is enabled or the status-bar item is shown, which it is by default (`provider-usage-policy.ts:67-68`; `orca/src/shared/status-bar/status-bar-defaults.ts:4-22`). |

### Scheduling and triggers (shared service, `orca/src/main/rate-limits/service/`)

| Trigger | Behaviour | Ref |
|---|---|---|
| App start | `start({fetchImmediately:false})`. One second after the window attaches, a "bootstrap" read runs if the window is visible and no provider has a reading yet. | `orca/src/main/providers/accounts/provider-account-services.ts:295`; `rate-limit-service.ts:193-219,259-275`; `service-polling.ts:66-79` |
| Focus / show / restore | `refreshIfWatched`: first, providers whose credential files changed get a forced fetch. Then the plan fetches any provider whose last check is ≥ 5 min old or whose failure retry is due. | `rate-limit-service.ts:196-203`; `service-polling.ts:272-310`; `service-poll-scheduler.ts:44-95` |
| Blur / hide / minimize | The timer is disarmed completely. | `service-window-lifecycle.ts:88-117`; `service-poll-scheduler.ts:193-284` |
| Regular poll | One `setTimeout` at last poll + 15 min, while watched. `setPollingInterval` exists but nothing calls it, so the interval is effectively fixed. | `service-types.ts:123`; `service-polling.ts:26-60` |
| Failure retry | Claude, Codex, Kimi, Grok and Antigravity retry alone at 30 s × 2^(streak−1), up to 15 min. Other providers (Copilot) retry on the 5-min full cycle. No retry for `missing-scope`, `no-subscription` or `usage-unavailable`. An active `retryAt` blocks automatic retries. | `service-poll-scheduler.ts:97-124`; `service-types.ts:127-138` |
| Live Claude post | Ingested any time Claude renders its statusline. No network involved. | `provider-account-services.ts:204`; `service-live-usage.ts:33-80` |
| Owner return / WSL owner | Switching the focused workspace back to local refreshes, throttled to 5 min. A WSL owner re-reads on focus, with a 90 s TTL, piggybacking on the desktop poll's pushes. | `rate-limit-service.ts:48-57`; `orca/src/renderer/src/components/status-bar/usage/use-wsl-owner-usage.ts:157-180`; `orca/src/renderer/src/runtime/provider-accounts/observations/wsl-owner-usage-store.ts:27-34` |
| **Manual ↻ (all)** | `refresh()` → `fetchAll({force:true})`. Bypasses the 5-min gate and Retry-After. If a cycle is running, it queues one forced cycle and waits for it. The button is disabled while in flight. Also re-detects agents. | `service-account-refresh.ts:30-44`; `service-fetch-queue.ts:10-41`; `use-status-bar-controller.ts:216-235`; `StatusBarUsageArea.tsx:270-290` |
| **Manual ↻ (one provider)** | Per-row button: `refreshClaudeForTarget`, `refreshCodexForTarget` (one held-token retry allowed) or `refreshCopilot`. | `UsageRefreshButton.tsx:63-109`; `orca/src/renderer/src/store/slices/usage/rate-limits.ts:50-215` |
| Agent turn end | **No network trigger.** Claude's statusline covers live updates; Codex has none in terminal mode. Codex `account/rateLimits/updated` notifications are used only by Orca's structured chat sessions. | `orca/src/main/codex/structured/catalog/codex-usage-limits.ts:18` |

### Display (renderer)

- **Placement:** the bottom status bar, one chip per enabled provider. The ↻ sits next to the chips. Clicking a chip opens a usage panel with per-provider rows and per-row ↻ (`StatusBarUsageArea.tsx`, `UsageRosterPanel.tsx`).
- **Modes:**
  - `compact` (default, `orca/src/shared/status-bar/status-bar-usage-mode.ts:3`): provider icon plus the **headline** percentage only.
    - The headline is the tightest window.
    - Claude's tightest window is chosen from its primary windows only.
    - Copilot shows `AIC`.
    - Countdowns appear only in the tooltip (`status-bar-usage-sections.ts:28-48`; `usage-headline-sections.ts:175-203`).
  - `verbose`: a 48×6 px mini bar of the tightest window, then `42% 2h 13m · 18% 3d 4h`. Each window is labelled with its reset countdown when `resetsAt` is known, otherwise `5h`/`wk`/`mo`. A window made moot by a spent longer window is hidden (`status-bar-usage-sections.ts:52-56,182-236`; `orca/src/shared/agent-usage/rate-limits/rate-limit-window-label.ts:3-40`).
- **Percent:** `used` (default) or `remaining` (`orca/src/shared/agent-usage/display/usage-percentage-display.ts:1-30`).
- **Colour:**
  - *"usage is colored only inside a provider's details card, never in the status bar"* (`StatusBarProviderSegment.tsx:63`).
  - Inside the details card: yellow at ≥ 80 % used, red at ≥ 90 % (`usage-health-tone.ts:3-24`).
- **States** (`StatusBarProviderSegment.tsx:286-388`):

| Condition | Shown |
|---|---|
| No reading, or fetching with no data | `···` (static, no pulse) |
| `unavailable`, or a "notice" such as not set up | `--` |
| Error with no data | Alert icon and tooltip |
| Error with kept data | Values plus an alert, unless it's a calm "waiting for CLI" state younger than 30 min |

- **Countdown repaint:** the timer fires just past the next minute boundary, or the next hour boundary when ≥ 1 day remains, and only for chips on screen (`orca/src/shared/agent-usage/rate-limits/rate-limit-reset-format.ts:43-62`; `StatusBarProviderSegment.tsx:231-238`).

### Stale handling

Applied to every write, in `service-result-policy.ts:198-262`:

- `ok` replaces the previous reading.
- `unavailable`, signed-out, API-key Claude, or a Codex login that needs sign-in **clears** the windows.
- Any other error **keeps** the previous windows, dropping those whose `resetsAt` has passed, and marks the reading `error`. This lasts for 30 min, or **24 h** when the error is `rate-limited` or "waiting for the CLI to run" (`service-types.ts:139-141`).
- A previous reading from a different account (a provenance change) is never kept.

### WSL in Orca

Everything runs on the Windows host.

- **Claude:** reads `.credentials.json` over UNC; the WSL config dir becomes `\\wsl.localhost\<distro>\…` (`orca/src/main/claude-accounts/profiles/wsl/claude-profile-wsl-router.ts:213-229`). The HTTP request skips the account's proxy, *"A WSL guest's proxy address may not resolve from the Windows host"* (`claude-active-usage-fetch.ts:145-152`), and skips reset grants.
- **Codex:**
  - Reads `auth.json` over UNC and tries HTTP first.
  - Otherwise it runs `wsl.exe -d <distro> sh -c '… exec codex app-server'`, with timeouts of 25 s for RPC and 40 s for init (`codex-app-server-spawn.ts:82-119`).
  - A stopped distro is never booted (`codex-rate-limit-wsl-home-gate.ts:28-54`).
- **Copilot:** one `wsl.exe` script returns the login fields and a base64 copy of the cache (`copilot-wsl-usage.ts:22-39`), and only if the distro is running (`:114`). The quota itself is fetched with **Windows** `gh`, and only when that `gh` is logged in to the same account (`:103-108`).

### Multiple accounts in Orca

- Orca has managed Claude and Codex accounts with switching. The status bar shows the **selected** account.
- Inactive accounts are read when the account switcher opens:
  - at most once per 60 s (`INACTIVE_FETCH_DEBOUNCE_MS`);
  - Codex probes are staggered 2 s apart (`service-types.ts:144-146`).
- Readings carry a `readingAccount` provenance, so a reading from one account is never shown under another (`service-result-policy.ts:223-225`).

---

## zookeepr parity design

### Where it runs: per-environment core daemon

The decision that terminals must survive the app means each environment has a persistent core daemon (`zookeepr` in daemon mode, as in the core-daemon doc):
- `native`: Windows host or Linux.
- `wsl:<distro>`: inside the distro.

**Recommendation:** the `usage` module lives in **every core daemon** and handles only **that environment's** credentials.

| Concern | Why the daemon, not the app |
|---|---|
| WSL credentials | The WSL daemon reads `~/.claude/.credentials.json`, `$CODEX_HOME/auth.json` and the Copilot files with plain `std::fs` inside Linux. There's no 9P/UNC, no `wsl.exe` spawn, and no `$HOME` lookup. Tokens never cross the environment boundary. Orca's "never boot a stopped distro" rule is satisfied for free: no running daemon means no reads. |
| Proxies and network | HTTP leaves from the environment that owns the login, with that environment's `HTTPS_PROXY`. This avoids the Windows-host proxy mismatch Orca works around (`claude-active-usage-fetch.ts:145-152`; `codex-app-server-spawn.ts:149`). |
| Claude statusline | Agents keep running while the app is closed, so their statusline posts must reach something that is always up. The daemon's local socket is that thing. |
| CLI | `zookeepr usage` works with the app closed. |
| Cost | Network code only runs while that daemon is **watched**. An unwatched daemon has no usage timers. |

Cost of this choice: the WSL (Linux) daemon binary links the TLS stack (rustls + ring + platform verifier). [INFERENCE] That adds about 1–2 MB to the static guest binary.

**The app's role:**
- Render the strip.
- Tell daemons whether they are watched.
- Route Reload.
- Do an optional cross-environment display fallback (below).

The app never sees a token.

**Watched gate** (Orca's `isWatchedRateLimitWindow`, narrowed to the selected environment):
- A daemon is watched only when all of these hold:
  - an app client is attached;
  - the window is focused, visible and not minimized;
  - that daemon's environment is selected in the sidebar.
- The app sends `usage.watch {watched}` to the selected environment's daemon on every change, and `watched:false` to the environment it left.
- One poller at a time also avoids two daemons polling the same account, which matters because Anthropic's usage throttle looks per-IP: omp saw `Retry-After` of 257 s and 2202 s ([can1357/oh-my-pi#16950](https://github.com/can1357/oh-my-pi/issues/16950)).

**Display scope:**
- The status area shows the selected environment's readings, like Orca's "focused workspace's account owner".
- Cross-environment fallback: if the selected environment's reading for an account is not `ok` but another environment has a newer `ok` reading for the same `AccountKey`, show that one, tagged "via <env>". This keeps Orca's "WSL Copilot quota via Windows `gh`" without any token crossing.

### Defaults (Orca parity)

- **Network polling is ON by default** for all three providers whenever the provider is set up in the environment. There's one master switch and a per-provider switch.
- What "set up" means:

| Provider | Set up when |
|---|---|
| Claude | A credentials file exists, or a statusline post has arrived |
| Codex | `auth.json` exists or `codex` is on PATH |
| Copilot | A Copilot CLI login is present |

- Providers that are not set up are **hidden**. Orca shows `--`; hiding saves width.
- **Disclosure:** the first time a daemon is about to make its first usage request, the app shows a one-line non-blocking notice: *"Usage: zookeepr reads your local Claude/Codex/GitHub sign-ins and asks those services for your quota (unofficial endpoints). Turn off in Settings → usage.network."* This is a deliberate addition to Orca, given the ToS risk below.

**ToS and 429 risk, stated plainly:**
- Claude: `/api/oauth/usage` is undocumented and rate-limited. Persistent 429s have been reported since March 2026 ([anthropics/claude-code#30930](https://github.com/anthropics/claude-code/issues/30930), [#31637](https://github.com/anthropics/claude-code/issues/31637)), and omp users saw hundreds of 429s a day and `Retry-After: 2202` (omp #16950).
- Anthropic: *"developers may not collect, store, or intermediate Claude.ai credentials or session tokens"* ([legal-and-compliance, "Authentication and credential use"](https://code.claude.com/docs/en/legal-and-compliance)). zookeepr reads the user's own token locally, sends it only to `api.anthropic.com`, never stores, refreshes or forwards it, and never offers sign-in. That's arguably not "intermediating", but it is grey.
- `wham/usage` and `copilot_internal/user` are also unofficial.
- Mitigations:
  - The statusline (documented) is the primary Claude source.
  - The automatic Claude poll is skipped while a statusline reading is under 5 min old.
  - 15-min cadence, polling only while watched, and Retry-After honoured even by manual reload.
  - One request per provider per cycle; reset-grant and credit side calls are dropped.
  - An honest User-Agent.

### Per-provider source priority

**Claude** (per daemon, default config dir = `$CLAUDE_CONFIG_DIR` or `~/.claude`):

1. **Statusline (passive, always on).**
   - At launch, zookeepr's harness launcher adds `--settings '{"statusLine":{"type":"command","command":"<abs zookeepr> usage report-claude"}}'`, but **only if** no statusLine is defined in the effective settings (user, project or local). This matches Orca's rule of never replacing a user statusline (`statusline-install.ts:23`). It is applied on every launch, including auto-resume after a reboot, and never edits files.
   - The reporter reads stdin (cap 1 MiB). If there is no `"rate_limits"`, it exits 0 and prints nothing.
   - Throttle: a stamp file under `$TMPDIR/zookeepr/sl-<terminal_id>`, 15 s (Orca's constant).
   - It sends `usage.claude_statusline` to `$ZOOKEEPR_SOCKET` with a 200 ms connect timeout, ignoring errors.
   - The daemon drops identical reports within 30 s, reports from another `CLAUDE_CONFIG_DIR`, and stale windows (an older reset, or a lower % in the same window ±60 s; `claude-usage-window.ts:69-102`).
2. **OAuth poll (network, default ON).**
   - Request: `GET https://api.anthropic.com/api/oauth/usage` with `Authorization: Bearer`, `anthropic-beta: oauth-2025-04-20` and a 10 s timeout.
   - Skip conditions (both are zookeepr deviations that save requests):
     - The automatic poll is skipped when a statusline reading is under 5 min old. Manual reload still sends.
     - No request is sent when the stored `expiresAt` is in the past. The reading becomes `stale-token`, "updates the next time Claude runs", kept for 24 h. Orca sends and then holds the token for 1 h.
   - Map `five_hour`, `seven_day`, and every `limits[]` entry with `kind=="weekly_scoped"` and a finite `percent` → `ModelWeekly(display_name)`. Orca maps only "Fable"; generalising costs nothing.
   - Drop spend, extra usage and reset grants.
3. **No other fallback.** There's no PTY `/usage` scraping; Orca disables it as well.

**Codex** (default home = `$CODEX_HOME` or `~/.codex`):

1. **`wham/usage` HTTP**, used when:
   - `auth.json` has `tokens.access_token` with JWT `exp > now+60s`;
   - `auth_mode` is ChatGPT (not an API key);
   - `config.toml` and the system config files set no `profile` and no non-default `chatgpt_base_url` (Orca's rule, `codex-usage-routing.ts:271-317`).

   Headers: `Authorization`, `ChatGPT-Account-Id`, `OpenAI-Beta: codex-1`, `originator: zookeepr`, `User-Agent: zookeepr/<ver>`. Map the windows by duration.
2. **`codex app-server` `account/rateLimits/read`** (documented: [app-server rate limits](https://developers.openai.com/codex/app-server)), used when:
   - HTTP is not applicable (an override config, or a keyring-stored login with no `auth.json` token);
   - or HTTP returned no usable reading other than 429/401.

   Spawn `codex -c approval_policy=never app-server` with null stdin and stderr, a 30 s init timeout and a 10 s RPC timeout, then kill it. Spawn **only** when Orca's freshness rule holds (`exp > now + 6 min` and `last_refresh` under 8 days old) or the token can't be inspected (keyring). That way the probe never races a running Codex TUI's refresh.
3. Never read rollout `rate_limits` (#14880).

Why HTTP first, not Orca's host default of RPC first:
- No process spawn and no state-DB contention (Orca's #15741 note, `codex-app-server-spawn.ts:189-208`).
- One request instead of RPC plus HTTP supplement.
- No token rotation.
- Orca already uses HTTP-first for WSL and unselected homes.

**Copilot** (env-local paths, same as `copilot-cli-config.ts:67-105`; JSONC with full comment and trailing-comma tolerance):

1. Read the Copilot CLI login and host from `$COPILOT_HOME/config.json`, `~/.copilot/config.json` or `$XDG_CONFIG_HOME/copilot/config.json`. **No login → `unavailable`, no spawn.**
2. If `gh` is on PATH **in this environment**: `gh api --hostname <host> /copilot_internal/user` with an 8 s timeout and `GH_HOST` unset. Accept the result only if `.login` matches, case-insensitive.
3. Otherwise read the cache: `$COPILOT_HOME/copilot-user-cache.json`, `%LOCALAPPDATA%\copilot\…` or `${XDG_CACHE_HOME:-~/.cache}/copilot/…`. Accept only an entry for the same login and host, with `retrievedAt` under 7 days old and a reset still in the future.
4. Otherwise `unavailable`, with Orca's hint text. A WSL distro without `gh` falls back to the cross-environment display fallback.

Buckets: `AIC` (headline), `Chat`, `Completions`, all monthly. Unlimited → 0 %; an entitlement of 0 is hidden.

### Poll interval and triggers

| Trigger | zookeepr behaviour | Orca parity |
|---|---|---|
| Daemon start (boot or crash recovery) | Load `state/usage.json`, the last readings with no secrets. **No network** until watched. | = (Orca does nothing until the window is attached) |
| Becomes watched (app opened or focused, env selected) | After 1 s: fetch providers that have no reading. Then the plan: fetch where `now − last_check ≥ 5 min` or a failure retry is due. | = (bootstrap plus `refreshIfWatched`) |
| Credential file changed (mtime or size of `.credentials.json`, `auth.json`, Copilot `config.json`) | Checked when the daemon becomes watched and on each tick. The changed provider gets a forced fetch, with backoff and auth hold reset. | = (`credentialChangeWatcher`) |
| Regular | Every **15 min** while watched. One deadline in the usage thread's `recv_timeout`; none when unwatched. Fixed, no setting. | = |
| Failure retry | Per provider: 30 s × 2^(streak−1) up to 15 min. None for `missing-scope`, `no-subscription` or `unavailable`. Never before `retry_at`. | = (Copilot gets the same per-provider retry instead of the 5-min full cycle: simpler) |
| Claude statusline post | Ingested any time, watched or not. Cheap and local. | = |
| Agent turn end | No trigger. | = |
| **Manual reload** | See next section. | ≈ (honours Retry-After) |

### Manual `Reload usage`

Three entry points, all ending in the same daemon call `usage.refresh {provider?: "claude"|"codex"|"copilot"}`:
- **UI:** a ↻ glyph at the right end of the usage strip, which spins while in flight and is disabled meanwhile; a per-provider ↻ in the details popover; the command palette action `Reload usage`. The app sends the request to the **selected** environment's daemon.
- **CLI:** `zookeepr usage refresh [--provider claude|codex|copilot] [--json]` talks to the daemon at `$ZOOKEEPR_SOCKET`, which is the environment the terminal is in. It works with the app closed; an explicit request bypasses the watched gate. Output: the readings plus any throttles.

`zookeepr usage [--json]` returns cached readings and makes **no** network call.

**Rate-limit protection** (per provider in a daemon):
1. **Coalesce:** a fetch already in flight is joined, not duplicated (Orca's `waitForFetchIdle`).
2. **Minimum interval of 30 s** between manual network sends. Inside the window, the local sources are re-read (credentials, Copilot cache, statusline state), the current reading is returned, and the response includes `throttled_until`. Orca has only the in-flight disable; 30 s is Orca's `MIN_POLL_MS` floor reused.
3. **`Retry-After` is binding** for manual reloads too (capped at 24 h, as in Orca's `usage-retry-after.ts`). The UI shows `rate-limited · retry 4m`. This is a deliberate deviation: Orca lets a forced refresh bypass it, which on Anthropic's per-IP throttle only extends the block (omp #16950).
4. **Auth hold:**
   - After a 401, or 3 automatic failures for the same token fingerprint (HMAC with a per-process random key, never persisted), automatic sends stop until the credential file's mtime changes.
   - A manual reload may send **once** per held token (Orca's one-retry rule).
5. **No inner retries:** one request per provider per reload, never on 429.

### Status area display spec

Placement is owned by the UI layout doc. This spec covers only the usage strip (one line, right-aligned in the status area) and its popover.

- **Font:** Geist with tabular numerals (`tnum`). Provider marks are three 12 px monochrome SVG glyphs, because Symbols Nerd Font has no Anthropic or OpenAI marks [INFERENCE]. The text fallback is `CC`, `CX` or `GH`.
- **Colours on OLED black:**
  - Text `#8a8a8a` on `#000`; Orca does not colour the strip.
  - Warning and urgent colour appears only in popover bars: ≥ 80 % amber, ≥ 90 % red.
  - The alert glyph is amber.
- **Compact strip** (default): `<mark> 42%`, using Orca's headline window. Chips are separated by two spaces and followed by `↻`.
- **Detailed strip** (setting): `<mark> ▮▮▮▯ 42% 2h13m · 18% 3d4h`. The mini bar is 40×4 px, then one window label each:
  - the countdown to reset when it is known, otherwise `5h`/`wk`/`mo`;
  - countdown format `47m`, `3h54m`, `6d7h`, never seconds;
  - windows made moot by a spent longer window are hidden (Orca's `dropBlockedWindows`).
- **Percent mode:** `used` (default) or `remaining`. Colour always follows the used amount.
- **States** (Orca's mapping):

| Condition | Strip |
|---|---|
| Never read, or fetching with no data | `<mark> ···` |
| `unavailable` | Hidden in the strip; the popover row says why |
| Error with no data | `<mark> ⚠` |
| Error with kept data | Values plus `⚠`, unless it's a calm "waiting for CLI" state under 30 min old |
| Kept data | Kept until the stale limits: 30 min, or 24 h for `rate-limited`/`stale-token`. Windows past their reset are dropped. |

- **Popover** (click the strip, keyboard `Enter`). One block per provider:
  - name, plan, account (email or login);
  - one row per window: `5h  42%  ███▍▁▁  resets in 2h13m (14:30)`;
  - source and age (`statusline · 2 min ago`, `oauth · 9 min ago`, `via WSL:Ubuntu`);
  - last error or hint;
  - a per-provider ↻.

  Footer: `Reload all`, plus toggles for "Detailed" and "Show remaining".
- **Repaint:** recompute countdowns just past the next minute boundary, or hour boundary when ≥ 1 day remains, only while the window is visible. Otherwise repaint only on `usage.changed`.

### Data structs (`zookeepr-core::usage`, shared with the app over the protocol)

```rust
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Provider { Claude, Codex, Copilot }

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source { ClaudeStatusline, ClaudeOAuth, CodexHttp, CodexAppServer, CopilotGh, CopilotCache }

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status { Fetching, Ok, Error, Unavailable }

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure { MissingCredentials, StaleToken, MissingScope, NoSubscription, RateLimited,
                   Network, Server, Parse, CliUnavailable, Unavailable }

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum WinKind { FiveHour, Weekly, Monthly, ModelWeekly(Box<str>), Bucket(Box<str>) }

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Window { pub kind: WinKind, pub used_pct: f32 /*0..=100*/, pub window_min: u32,
                    pub resets_at_ms: Option<i64> }

/// Stable across envs: Claude `oauthAccount.accountUuid` (~/.claude.json), Codex `tokens.account_id`,
/// Copilot `host:login` (lowercase). Fallback "<env>:<config dir>".
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AccountKey(pub Box<str>);

#[derive(Clone, Serialize, Deserialize)]
pub struct Reading {
    pub provider: Provider,
    pub env: EnvId,
    pub account: Option<AccountKey>,
    pub account_label: Option<Box<str>>,   // email/login; never a token
    pub plan: Option<Box<str>>,
    pub windows: Vec<Window>,              // ≤ 4 in practice
    pub status: Status,
    pub failure: Option<Failure>,
    pub message: Option<Box<str>>,         // user-facing hint/error
    pub source: Source,
    pub observed_at_ms: i64,               // when the numbers were produced (kept data keeps the old value)
    pub checked_at_ms: i64,                // last completed check (drives the 5-min gate)
    pub retry_at_ms: Option<i64>,
}
```

Daemon-private state, never serialized to clients:

```rust
struct ProviderSlot { reading: Option<Reading>, in_flight: bool, fail_streak: u8, last_fail_retry_ms: i64,
                      last_manual_send_ms: i64, cred_sig: Option<(u64 /*len*/, i64 /*mtime*/)>,
                      hold: Option<AuthHold> }
struct AuthHold { token_fp: [u8; 32], strikes: u8, manual_retry_used: bool }
```

**Protocol** (same versioned JSON-lines envelope as every other command):

| Message | Direction | Payload |
|---|---|---|
| `usage.get` | client → daemon | → `{readings: [Reading]}` |
| `usage.refresh` | client → daemon | `{provider?}` → `{readings, throttled: [{provider, until_ms, reason: "min_interval"\|"retry_after"\|"auth_hold"}]}` |
| `usage.watch` | app → daemon | `{watched: bool}` |
| `usage.claude_statusline` | reporter → daemon | `{terminal_id, config_dir?, session_id?, five_hour?, seven_day?}` |
| `usage.changed` | daemon → app (event) | `{env, readings}`. Full snapshot, sent only on change. Equality compares `used_pct` rounded to 1 %, `resets_at`, `status` and `failure`. |

**Persistence:** `state/usage.json` per daemon holds the last `Reading` per provider. It contains no secrets and no hold fingerprints. Writes are debounced 5 min and flushed on shutdown, using temp file + replace.

**Threading:**
- One `usage` thread per daemon runs `recv_timeout(next_deadline)`. When unwatched with nothing pending it blocks in `recv()`, so there are zero wakeups.
- Each network fetch runs on a short-lived `std::thread` (at most 3 at once), which reports back over the channel. A 30 s Codex init can't stall statusline ingest or manual reload.

### HTTP client

- `ureq = { version = "3.6", default-features = false, features = ["rustls-no-provider", "platform-verifier"] }`
- `rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12"] }`
- The provider is installed via ureq's `TlsConfig` crypto-provider hook, which ureq marks *unstable*, so pin the minor version. This uses the **ring** provider, which avoids aws-lc-rs (the default under `rustls`, per [ureq 3.6 features](https://docs.rs/crate/ureq/latest/features)) and its C toolchain needs on MSVC. It matches architecture C26: one TLS provider.
- One lazily built `Agent` per daemon. TLS init happens on the first request, never when `network=false`.
- Settings: `timeout_global` 10 s, `max_redirects(0)`, `http_status_as_error(false)`, body cap 256 KiB, `User-Agent: zookeepr/<version>`. Proxy from the environment's `HTTPS_PROXY`/`NO_PROXY` [INFERENCE: verify ureq 3 reads env proxies by default; otherwise call `Proxy::try_from_env()`].
- Destinations are `const` strings (`api.anthropic.com`, `chatgpt.com`). Copilot never uses this client.
- `Retry-After`: accept delta-seconds or an HTTP-date, capped at 24 h.
- Tokens are held in `Zeroizing<String>` for the duration of one request and are never logged or persisted.

### Settings (`config.toml`)

```toml
[usage]
enabled = true          # false: no usage thread, no strip
network = true          # Orca parity; false = Claude statusline + Copilot cache only
detailed = false        # Orca "compact" default
show_remaining = false  # Orca "used" default

[usage.claude]
enabled = true
poll = true             # Orca claudeOAuthUsageEnabled
statusline = true       # launch-time --settings injection when no user statusLine

[usage.codex]
enabled = true

[usage.copilot]
enabled = true
```

---

## Deltas vs docs/research/usage.md

- **Network polling is ON by default** for Claude OAuth, Codex `wham/usage` and Copilot `gh`. It was opt-in and off, with a per-provider disclosure dialog. The dialog is replaced by a one-time non-blocking notice plus `usage.network` and per-provider switches.
- **Codex rollout tail removed.**
  - Orca doesn't use it for meters, and upstream still writes `rate_limits: null` ([#14880](https://github.com/openai/codex/issues/14880), open).
  - Codex is now HTTP `wham/usage` first, with `codex app-server account/rateLimits/read` as a fallback. It is no longer a deferred M5 item.
  - The `AgentTurnEnded` and `transcript_path` dependency on the agents chunk, the 60 s "working" timer and the newest-rollout guess are all gone.
- **Copilot order flipped:** `gh` first (matching login only), cache second. The `gh` poll is no longer opt-in.
- **Claude statusline kept, `--chain` dropped.** zookeepr injects only when no statusLine is configured, as Orca does; otherwise it relies on the OAuth poll. The throttle is 15 s (was 10 s), with a 30 s server dedupe. The OAuth poll is skipped while statusline data is under 5 min old.
- **Runs in per-environment core daemons, not an app thread.**
  - WSL credentials are read **locally by the WSL daemon**.
  - The UNC reads, the `wsl.exe` `$HOME` lookup and the racy "running" gate are removed.
  - HTTP uses each environment's own proxy settings.
- **Display scope:** the selected environment only (Orca's owner model), with cross-environment fallback by `AccountKey`. Previously all accounts from all environments were merged into rows, and polling ran once per account.
- **Polling gate:** watched means app focused, visible and not minimized, **and** the environment is selected. The old gate was "window visible".
- **Constants:** 15 min regular; ≥ 5 min on focus; failure backoff 30 s → 15 min; 3-strike token hold. The old 30-min Copilot interval and `poll_minutes` setting are gone: the interval is fixed.
- **Display follows Orca:**
  - compact headline % by default, detailed mode with countdown labels, and a used/remaining toggle;
  - **no colour in the strip**, with colour thresholds at 80/90 inside the popover (was amber at 80 and red at 95 in the strip);
  - `···`, `--` and ⚠ states.
- **Stale policy follows Orca:** keep data through errors for 30 min, or 24 h for 429 and stale-token. `unavailable` and signed-out clear the data. Windows past their reset are dropped. This replaces the old "dim > 30 min, hide > 24 h".
- **Windows added:** Claude model-specific weekly (`weekly_scoped`), the Codex monthly `individual_limit`, and Copilot `Chat`/`Completions` buckets alongside `AIC`.
- **Manual reload specified:** ↻ in the strip and popover, palette `Reload usage`, and `zookeepr usage refresh`. Coalesced, 30 s minimum, Retry-After binding, one held-token retry. Previously it was a "click → RefreshNow subject to backoff".
- **Names:** `zookeepr` instead of `zk`; the reporter is `zookeepr usage report-claude` (was `zk usage-report claude`); environment variables use the `ZOOKEEPR_` prefix.
- **TLS:** ring via `rustls-no-provider` (was the ureq `rustls` default, aws-lc-rs), resolving conflict C26.
- **Persistence:** `state/usage.json` per daemon (was one app-level file).
- **Model:** `Source` gains `CodexAppServer` and `CopilotGh` and loses `CodexRollout`. `Reading` gains `status`, `failure`, `checked_at_ms` and `retry_at_ms`, replacing the old `UsageRow { stale, note }`.

---

## Risks

1. **Anthropic 429s and ToS (high).**
   - Network-on by default means every zookeepr user hits an undocumented, per-IP-throttled endpoint.
   - The legal page forbids third parties from "collecting, storing, or intermediating" Claude.ai tokens. Local read-only use is grey, not clearly allowed.
   - Mitigations: statusline first, the skip-poll-when-fresh rule, Retry-After binding, single poller, the notice, and an off switch.
   - *Open question:* should `usage.claude.poll` default to `false` despite parity?
2. **User-Agent.** Orca sends `claude-code/2.1.0` to Anthropic. zookeepr plans an honest `zookeepr/<ver>`, which is untested against the endpoint [INFERENCE: may be rejected]. If it is rejected, decide between impersonation (Orca parity, ToS-worse) and statusline-only.
3. **Unofficial endpoint drift.** `wham/usage` shape and headers, and `copilot_internal/user` fields, can change. Mitigations: all-`Option` serde, duration-based window classification, hide on mismatch, and Codex's documented app-server fallback.
4. **Codex app-server side effects.**
   - It can refresh and rotate tokens while a Codex TUI in the same home is mid-refresh. That's why the spawn is gated on token freshness [INFERENCE: Codex's own cross-process locking is unverified].
   - It can also start a state-DB backfill. Orca's #15741 workaround is HTTP-first, which we adopt.
5. **Keyring-stored Codex logins** (`cli_auth_credentials_store=keyring`) have no `auth.json` token, so we can't check freshness and must spawn app-server. That accepts risk 4 for those users.
6. **Statusline slot.** Users who have their own statusLine get no live Claude feed, only the poll. Claude versions before 2.1.80 send no `rate_limits`. On Windows, Claude spawns the reporter `.exe` per statusline tick, costing [INFERENCE] about 10–20 ms each, throttled to one send per 15 s.
7. **Copilot cache is not a contract** (fact-check). The `gh` path also needs the user to be logged in to the same account in `gh`.
8. **WSL daemon size.** The TLS stack grows the static Linux daemon [INFERENCE] by about 1–2 MB. Each running WSL daemon carries an idle usage thread with near-zero RSS.
9. **Display scope surprise.** Users who expect to see every environment's quota at once only see the selected one. The cross-environment fallback hides most of this when accounts are shared.
10. **Clock skew** between environments affects countdowns. Use each reading's own `resets_at` with the app's clock, as Orca does, and accept the skew.

---

## Work items

- [ ] `usage` types (`Provider`, `Source`, `Status`, `Failure`, `WinKind`, `Window`, `AccountKey`, `Reading`) and serde on the protocol (M4, S)
- [ ] Protocol: `usage.get`, `usage.refresh`, `usage.watch`, `usage.claude_statusline` request handlers and the `usage.changed` event in the core daemon (M4, S)
- [ ] Usage thread in the daemon: `recv_timeout` scheduler (15-min regular, 5-min focus gate, 30 s → 15 min failure backoff, `retry_at`), watched gate, per-fetch worker threads, coalescing, change-only emit (M4, M)
- [ ] Merge and stale policy: statusline stale-window rule, the keep-through-error rule with 30 min / 24 h limits, reset-passed drop, clear on unavailable/signed-out; unit tests (M4, S)
- [ ] Credential-change detection (len + mtime signature) → forced fetch, with backoff and hold reset (M4, S)
- [ ] Auth hold (HMAC token fingerprint, 3 strikes, one manual retry) and Claude expired-token skip (M4, S)
- [ ] `http.rs`: ureq + rustls/ring via `rustls-no-provider`, platform verifier, 10 s timeout, no redirects, 256 KiB cap, env proxy, `Retry-After` parse (delta and HTTP-date, 24 h cap); Windows MSVC + Linux CI build check (M4, S)
- [ ] Claude: credentials reader (`claudeAiOauth` fields, plan from `subscriptionType`/`rateLimitTier`), `.claude.json` account id/email, OAuth fetch and mapping (5h, weekly, `weekly_scoped` models), error classification (M4, M)
- [ ] `zookeepr usage report-claude` reporter: stdin cap, `"rate_limits"` prefilter, 15 s stamp throttle, socket send with 200 ms timeout, silent (M4, S)
- [ ] Launcher integration: effective-statusLine detection across user, project and local settings; `--settings` injection on launch and auto-resume (M4, S)
- [ ] Codex: `auth.json` reader (JWT `exp`, `last_refresh`, `account_id`, auth mode), config override check, `wham/usage` fetch and duration mapping (5h, weekly, monthly `individual_limit`) (M4, M)
- [ ] Codex `app-server` fallback: spawn, JSON-RPC `initialize` → `account/rateLimits/read`, timeouts, kill, freshness gate (M4, M)
- [ ] Copilot: JSONC config and cache readers (env-local paths), `gh api --hostname` spawn with login match, stderr classification, bucket mapping (AIC, Chat, Completions; entitlement-0 rule) (M4, S)
- [ ] `state/usage.json` persistence per daemon (debounced, atomic replace, no secrets) (M4, S)
- [ ] App: watched computation (focus, visibility, selected env) → `usage.watch`; cross-env display fallback by `AccountKey` (M4, S)
- [ ] App UI: usage strip (compact and detailed, states, ↻ with spinner), popover with per-provider rows and ↻, minute/hour-boundary countdown repaint, palette `Reload usage`, three provider SVG marks (M4, M)
- [ ] CLI: `zookeepr usage [--json]` and `zookeepr usage refresh [--provider] [--json]` including the throttled output; a line in the agents SKILL doc (M4, S)
- [ ] Settings `[usage]` keys and the one-time network notice (M4, S)
- [ ] NOTICE entry for Orca (MIT) ported rules; licences for ureq, rustls and ring (M4, S)
