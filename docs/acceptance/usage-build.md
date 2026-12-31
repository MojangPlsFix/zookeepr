# Acceptance criteria — usage, build, packaging, licensing, security, budgets

Status: planning, 2026-12-14. Areas: **USE** (usage readings), **BUILD** (toolchain and CI), **PKG** (release artifacts, installers, autostart, icons), **LIC** (licensing and notices), **SEC** (trust boundary and credential handling), **BUD** (system performance budgets, measured outside the UI).
Scope: D3, D12 (packaging and autostart only), D16–D19 (including D18a, mutation testing), D25 (the gate), D28/D28a (assets and licensing only), D45 (security only), D48–D51, D55. `docs/DECISIONS.md` wins over this file. Deferred items (for example cross-environment usage substitution) get no criteria.
UI rendering of usage, tray, notifications and the working indicator is covered by the reserved UI areas in `docs/ui/`. This file covers the data, process, artifact and measurement side.

## Conventions and test seams

- **Test rule (ROADMAP).** Every automated test runs under a temp `ZOOKEEPR_HOME`, never touches a real socket, a real harness home or real credentials, and never sleeps more than 100 ms for test synchronization. Time-dependent logic takes an injected `Clock`. A limit such as "within 1 s" is a deadline on a blocking wait, never a sleep. Child workloads that must stay alive use the blocking helper `zk-test-block` (a testkit bin, `crates/zookeepr-testkit/src/bin/zk-test-block.rs`, released by a pipe or signal), not `sleep N`.
- **Status class.** Each criterion's result is `pass`, `fail`, `human-pending` (manual or WSL-manual: it needs recorded human evidence before its release gate) or `advisory` (a golden image not yet approved). Criteria themselves stay binary. Rows verified `manual` stay `human-pending` until `docs/checklists/release-evidence.md` records the evidence.
- **Test bootstrap.** Release launchers keep the strict env allowlist. Test builds (`test-hooks` feature) accept an explicit bootstrap file `<h>/test/bootstrap.toml`, which the launcher passes through to the daemon. e2e tests may also start `zookeepr core serve` directly under a test harness. A separate test (AC-BUILD-19) proves the production allowlist ignores the bootstrap file.
- **Isolated root versus platform defaults.** Real binds, ACL checks and file writes run under the isolated root `<h>/run`. The platform-default resolution (`$XDG_RUNTIME_DIR`, `$XDG_STATE_HOME`, `%LOCALAPPDATA%`) is tested only as pure layout resolution with injected facts (env values, stat results, SIDs), never against the real home or real profile.
- **CLI availability by milestone.** Before M3 the only CLI verbs are `core status`, `project list` and wire methods; `zookeepr status`, `terminal …` and `agent wait` land in M3 (the hidden `usage report-claude` lands in M4; there are no public `usage` verbs). M1 criteria use the early verbs; the `status` forms are separate M3 criteria.
- **Seams the implementation must provide** (they are part of meeting these criteria):
  - `Clock`: injected into the usage scheduler, merge/stale policy, backoff, reporter throttle and `usage.json` debounce.
  - `HttpTransport`: the trait behind `usage/http.rs`. Unit tests use `FakeTransport`, which records every request (method, URL, headers) and returns scripted responses, optionally blocking until released.
  - `Runner`: the daemon-internal subprocess runner (M1.D10). Unit tests use `FakeRunner`, which records argv, env and timeout and returns scripted `{code, stdout, stderr}` or `ENOENT`.
  - Cargo feature **`test-hooks`** (never in release builds, see AC-BUILD-19). It swaps in a fixture transport that serves the responses in `<h>/test/http.json` and appends each request to `<h>/test/http-requests.jsonl` (the provider's view, a fixture-owned file excluded from leak greps and from write audits). It also provides the named hooks `ZOOKEEPR_TEST_HTTP_TIMEOUT_MS` (the shortened HTTP timeout), the virtual clock (`ZOOKEEPR_TEST_CLOCK` + wire `test.clock`, which covers CLI deadlines and idle exit), accepts `<h>/test/bootstrap.toml`, and the HOLD point `usage.after_provider` (`ZOOKEEPR_TEST_HOLD=usage.after_provider` + wire `test.release`) holds a fetch after provider completion until the test releases it.
- **Fixtures.** Provider credential fixtures live under `<h>/providers/` (D52). Each carries the sentinel token `zk-sentinel-7f3a9c0d`. The Codex fixture is a JWT whose signature segment is the base64url sentinel.
- **Perf criteria** (`perf` method) run with `just perf` on release builds in an isolated `ZOOKEEPR_HOME`, are `#[ignore]` in `cargo test`, and use measurement windows, not sleeps. Pass/fail is judged on profile P1 unless the row names P2. Results go into `docs/perf.md`.
- **Windows CI** runs elevated on `windows-2025`, so every Windows test except AC-SEC-09 sets `ZOOKEEPR_ALLOW_ELEVATED=1`.
- **Integration and E2E tiers (D18b).** Their harness is the test-only crate `zookeepr-testkit` (`docs/testing/E2E.md` §2), a dev-dependency only (AC-BUILD-02). Helpers named in *Test* fields (`TestHome`, `TestApp`, `Mirror`, the bins `zk-test-block`, `zk-probe`, `git-shim` (written `git_shim` in older text) and `zk-fake-harness`) live there as `crates/zookeepr-testkit/src/...`; the integration test files themselves stay in each crate's `tests/`. Every hook name is listed once in `ci/test-hook-names.txt` (created by M1.X7, read by `just no-test-hooks`). Every hook below, and the D18b ones (`ZOOKEEPR_TEST_CLOCK` + wire `test.clock`, `ZOOKEEPR_TEST_BOOT_ID_FILE`, `ZOOKEEPR_TEST_BUILD`, `ZOOKEEPR_TEST_HOLD` + wire `test.release`, `ZOOKEEPR_TEST_CONPTY`, `ZOOKEEPR_TEST_JOB`, `ZOOKEEPR_TEST_ENVS`, app `--e2e-control stdio`, M2), exists only behind `test-hooks` (AC-BUILD-19). The UI harness's `ui-test` feature, `--fixture` and the `ZOOKEEPR_TEST_UI_BACKEND` and `ZOOKEEPR_TEST_UI_REPORT` variables exist only with `ui-test` and are covered by the same check. The WSL journeys count as `human-pending` until the self-hosted Windows + WSL2 runner (a user action) exists.
- **Mutation testing (D18a).** Logic criteria (USE, PROTO, CORE, GIT, AGENT and the like) are protected only by tests that `cargo-mutants` runs: unit tests in `src/` and integration targets named `fast_*` (AC-BUILD-26). A criterion whose only test is an e2e, real-PTY, perf or UI test passes its criterion but does not stop a mutant, so its logic also needs a unit test. Each task ends with `just mutants-diff` showing zero missed mutants in its changed code (ACCEPTANCE.md, Definition of done). M0.B10 ships only `.cargo/mutants.toml`, `.config/nextest.toml`, `just mutants-diff` and the `mutants-pr` PR gate; the nightly run, the 90 % report and gate, the canary and the scope/filter checks (AC-BUILD-21 scope check, 22, 23, 24, 25, 26) are M2.X2.
- **Exact strings proposed here, because DECISIONS and PLAN fix only the behaviour:**
  - the background launch flag `--background`;
  - the AUMID constant `zookeepr.app`;
  - the autostart marker key `X-Zookeepr-Managed=true`;
  - the isolated autostart root `<h>/autostart/`.
  Any other value is fine if the app, the installer and the tests share one constant.

---

## USE — usage readings (D48–D51)

### Claude statusline injection and reporter

#### AC-USE-01 — Statusline injected when none is configured
- **Statement:** With `usage.claude.enabled` and `usage.claude.statusline` both true (the defaults), and no `statusLine` key in the **user-scoped** settings (`$CLAUDE_CONFIG_DIR/settings.json`, default `~/.claude/settings.json`), nor in the project (`<cwd>/.claude/settings.json`) or local (`<cwd>/.claude/settings.local.json`) settings, `agent spawn claude` launches argv containing `--settings` followed by exactly `{"statusLine":{"type":"command","command":"<state>/terminal-bin/zookeepr usage report-claude"}}`. The argv contains no `--chain`. (A project or local `statusLine` suppresses the injection altogether: AC-USE-46.)
- **Verify:** unit; integration (a fake `claude` script on PATH records its argv)
- **Test:** `crates/zookeepr/src/agent/harness/claude.rs::tests::the_statusline_is_injected_when_unset`; `crates/zookeepr/tests/usage_reporter.rs::spawn_passes_settings_argv`
- **Source:** D48; PLAN §Usage › Sources and priority; M4.Q11
- **Milestone:** M4

#### AC-USE-02 — An existing statusLine is chained
- **Statement:** When the **user-scoped** settings (`$CLAUDE_CONFIG_DIR/settings.json`) define `statusLine.command = "X"` and no project or local settings define a `statusLine`, the injected command is `<abs zookeepr> usage report-claude --chain <base64(X)>`. Decoding the argument yields `X` byte for byte. This includes commands containing quotes, `$`, newlines and non-ASCII text (`echo "ü $HOME"`). Only user-scoped commands are ever chained; a project or local command is never decoded into `--chain` (AC-USE-46).
- **Verify:** unit
- **Test:** `crates/zookeepr/src/agent/harness/claude.rs::tests::the_statusline_chains_a_user_scoped_setting`
- **Source:** D48; PLAN §Usage › Sources and priority
- **Milestone:** M4

#### AC-USE-03 — Injection is applied on auto-resume too
- **Statement:** With statusline injection enabled (the default), a resumed Claude terminal (`claude --resume <uuid>`, from the D41 resume path) carries the same `--settings` argument that AC-USE-01 and AC-USE-02 would produce at resume time. The core resume criteria (AC-RESUME-01, -05, -23) disable injection in their fixtures and assert the exact `claude --resume U` argv; this criterion owns the enabled case.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/agent/harness/claude.rs::tests::its_arguments`
- **Source:** D48; PLAN §Usage › Sources and priority; M4.Q11
- **Milestone:** M4

#### AC-USE-04 — User settings files are never edited
- **Statement:** After any number of spawns and resumes, the SHA-256 and mtime of the user, project and local settings files are unchanged, and no file is created or removed under the Claude config fixture root or the project's `.claude/` directory.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/usage_reporter.rs::injection_never_touches_user_settings`
- **Source:** D48; M4.Q11
- **Milestone:** M4

#### AC-USE-05 — Switches disable the injection
- **Statement:** With either `usage.claude.enabled` or `usage.claude.statusline` set to false, the Claude argv contains no `--settings` argument added by zookeepr.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/agent/harness/claude.rs::tests::the_statusline_is_injected_when_unset`
- **Source:** D50; PLAN §config.toml `[usage.claude]`
- **Milestone:** M4

#### AC-USE-06 — Reporter forwards `rate_limits`
- **Statement:** The test pipes a Claude statusline JSON with `rate_limits.five_hour` and `rate_limits.seven_day` into `zookeepr usage report-claude`, with `ZOOKEEPR_SOCKET` and `ZOOKEEPR_TERMINAL_ID=t_…` set and the daemon running. The expected results are:
  - the daemon receives exactly one `usage.claude_statusline {terminal, config_dir?, five_hour, seven_day}` on a connection whose `hello.client` is `"reporter"`;
  - the reporter exits 0;
  - a subscribed client receives `usage.changed` with a Claude reading with `source` = `ClaudeStatusline` within 1 s of the post;
  - this also happens with no app attached.
- **Verify:** e2e
- **Test:** `crates/zookeepr/tests/usage_reporter.rs::reporter_posts_and_daemon_emits_changed`
- **Source:** D48, D44; PLAN §Scheduler and triggers ("statusline post"); ROADMAP M4 exit criteria; M4.Q10
- **Milestone:** M4

#### AC-USE-07 — Chained statusline output passes through unchanged
- **Statement:** With `--chain <base64 of a command printing "my-line\n" and echoing its stdin length>` (a command that came from the user-scoped settings), the reporter's stdout equals that command's stdout byte for byte, and the chained command receives the reporter's stdin unchanged. This holds when the daemon is up, when it is unreachable, and when the input has no `rate_limits`. The reporter writes nothing to stdout of its own.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/usage_reporter.rs::chain_output_byte_identical`
- **Source:** D48, D44; PLAN §Command table (hidden `usage report-claude`)
- **Milestone:** M4

#### AC-USE-08 — Reporter edge inputs send nothing
- **Statement:** Each of these inputs makes the reporter exit 0 with empty stderr, and the daemon accepts **no** connection:
  - stdin with no `"rate_limits"` substring;
  - stdin larger than 1 MiB;
  - stdin that is not JSON;
  - empty stdin.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/usage_reporter.rs::reporter_edge_inputs_send_nothing`
- **Source:** PLAN §Sources and priority (stdin ≤ 1 MiB, prefilter); M4.Q10
- **Milestone:** M4

#### AC-USE-09 — Reporter throttle: 15 s per terminal
- **Statement:**
  - Two valid posts for the same `ZOOKEEPR_TERMINAL_ID` result in one daemon request while the stamp `sl-<terminal>` in the resolved run directory (`<h>/run/` in isolated mode) is less than 15 s old. The test sets the stamp's mtime instead of sleeping.
  - A stamp aged ≥ 15 s allows the next send.
  - A different terminal id is not throttled.
  - No file is created under `$TMPDIR`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/usage_reporter.rs::reporter_throttle_stamp_in_instance_layout`
- **Source:** PLAN §Sources and priority, §Security and ToS risk handling (stamps never in `$TMPDIR`); D52; RS-F17
- **Milestone:** M4

#### AC-USE-10 — Reporter is silent and never autostarts a daemon
- **Statement:** With no daemon running, the reporter exits 0 with empty stderr, within 200 ms plus the chained command's runtime. Afterwards `core.lock`, `spawn.lock` and `core.sock` do not exist in `<h>`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/usage_reporter.rs::reporter_without_daemon_is_silent_and_never_spawns`
- **Source:** PLAN §Autostart (reporter never autostarts), §Sources and priority (200 ms, errors ignored)
- **Milestone:** M4

#### AC-USE-11 — Daemon-side statusline merge rules
- **Statement:** While Claude can be polled, the daemon emits no `usage.changed` and keeps its stored reading for each of these posts:
  - a post with only what its terminal posted before;
  - a post with an older `resets_at` than the stored window;
  - a post with a lower `used_pct` for the same window (reset within ±60 s); this one asks for a poll (AC-USE-48);
  - a post whose `config_dir` differs from the daemon's Claude credential root.
  
  A post with a higher `used_pct` or a newer reset replaces the stored window. With `usage.claude.poll = false`, or after a failed poll, a post's new values replace the stored ones, lower or not.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/merge.rs::tests::statusline_dedupe_and_stale_window`
- **Source:** PLAN §Scheduler and triggers; research/usage-orca-parity.md (stale-window rule); M4.Q5
- **Milestone:** M4

### Providers

#### AC-USE-47 — A poll's answer replaces what is held
- **Statement:** A newer poll (or cached answer) replaces the provider's windows, lower or not and whatever source the held ones came from; a window it does not name is removed. After a Claude limit reset (five hours 0 % with a new reset time, a model week lower with the same one) both the next poll and a manual reload show the new numbers.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/merge_tests.rs::a_poll_replaces_what_is_held_lower_or_not`; `crates/zookeepr/src/usage/timeline_tests.rs::a_limit_reset_shows_with_the_next_poll_and_at_once_with_a_reload`
- **Source:** DECISIONS "The provider's answer is the usage"
- **Milestone:** Alpha 7

#### AC-USE-48 — A status line never brings an old number back
- **Statement:** A statusline value lower than the held one asks for one Claude poll, no earlier than 30 s after the last request and inside the watch, switch, backoff and `Retry-After` rules. Posts that only repeat what their terminal posted before ask for nothing. After a poll has lowered a window, a statusline does not raise it to the old value until a poll shows as much.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/timeline_tests.rs::an_idle_session_does_not_bring_the_old_numbers_back`; `crates/zookeepr/src/usage/timeline_tests.rs::a_reset_while_claude_works_is_asked_about_within_the_minimum_gap`
- **Source:** DECISIONS "The provider's answer is the usage"
- **Milestone:** Alpha 7

#### AC-USE-12 — Claude OAuth request and mapping
- **Statement:**
  - **Request.** The Claude fetch sends exactly one `GET https://api.anthropic.com/api/oauth/usage` with these headers: `Authorization: Bearer <claudeAiOauth.accessToken>`, `anthropic-beta: oauth-2025-04-20`, `User-Agent: zookeepr/<CARGO_PKG_VERSION>`. The token is read from `<root>/.credentials.json`.
  - **Mapping.** Given the fixture response:
    - `five_hour` maps to a window of 300 min;
    - `seven_day` maps to a window of 10080 min;
    - every `limits[]` entry with `kind:"weekly_scoped"` and a finite percent maps to a `ModelWeekly(<name>)` window.
  - **Plan.** `plan` comes from `subscriptionType`/`rateLimitTier`.
  - **Account.** `account` comes from `.claude.json`.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/claude.rs::tests::oauth_request_and_mapping`
- **Source:** D48, D51; PLAN §Sources and priority; M4.Q8
- **Milestone:** M4

#### AC-USE-13 — Claude HTTP error classification
- **Statement:** These responses map to these `failure` values:
  - 429 → `rate_limited` with `retry_at_ms` set;
  - 401 → `stale_token`;
  - 403 whose body mentions `user:profile` → `missing_scope`;
  - any other 403 → `stale_token`;
  - 5xx → `server`;
  - a 200 response with an unparsable body → `parse`;
  - a connection or TLS failure → `network`.
  
  No inner retry happens: one transport call per fetch.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/claude.rs::tests::error_classification`
- **Source:** D48; research/usage-orca-parity.md §Errors; M4.Q8
- **Milestone:** M4

#### AC-USE-14 — Expired Claude token is never sent
- **Statement:** When `claudeAiOauth.expiresAt` is earlier than `Clock::now`:
  - both automatic and manual fetches make 0 transport calls;
  - the reading has `failure:"stale_token"` and a message containing "next time Claude runs";
  - the credential file is unchanged.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/claude.rs::tests::expired_token_not_sent`
- **Source:** D51; PLAN §Sources and priority; M4.Q6
- **Milestone:** M4

#### AC-USE-15 — OAuth poll skipped while the statusline is fresh
- **Statement:** With a Claude statusline reading less than 5 min old (injected clock), an automatic Claude fetch makes 0 OAuth calls. A manual refresh in the same state makes 1 call. At 5 min or older, the automatic fetch makes 1 call. A lower statusline value asks for one anyway (AC-USE-48).
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/scheduler.rs::tests::oauth_skipped_while_statusline_fresh`
- **Source:** PLAN §Sources and priority; M4.Q4
- **Milestone:** M4

#### AC-USE-16 — Codex request and window classification
- **Statement:**
  - **Request.** The Codex fetch sends exactly one `GET https://chatgpt.com/backend-api/wham/usage` with these headers: `Authorization: Bearer <tokens.access_token>`, `ChatGPT-Account-Id: <account_id>`, `OpenAI-Beta: codex-1`, `originator: zookeepr`, `User-Agent: zookeepr/<ver>`.
  - **Windows by duration.** Windows are classified by their duration, not by their primary/secondary slot: 300 ± 1 min → 5 h, 10080 ± 1 min → weekly. The test also checks the fixture with the slots swapped.
  - **Monthly.** `individual_limit` maps to a monthly window.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/codex.rs::tests::wham_request_and_duration_mapping`
- **Source:** D48; PLAN §Sources and priority; M4.Q9
- **Milestone:** M4

#### AC-USE-17 — Codex credentials that must not be used
- **Statement:** 0 transport calls are made, and the reading's `failure` and message are as follows:
  - JWT `exp` ≤ now + 60 s → `stale_token`, message contains "next time Codex runs";
  - `auth_mode` is an API key → `unavailable`;
  - no token in `auth.json` (keyring-only login) → `unavailable`;
  - a `profile` or non-default `chatgpt_base_url` in the Codex config → `unavailable`.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/codex.rs::tests::unusable_credentials_not_sent`
- **Source:** D48, D51; PLAN §Sources and priority; RA-F19
- **Milestone:** M4

#### AC-USE-18 — Codex usage never spawns `codex`
- **Statement:** Across every Codex scenario in AC-USE-16, AC-USE-17, AC-USE-29 and AC-USE-30 (including 401, 429, 5xx and parse failure), `FakeRunner` records no argv whose program is `codex` and no argv containing `app-server`.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/codex.rs::tests::never_spawns_codex_app_server`
- **Source:** D48, D51; RA-F19
- **Milestone:** M4

#### AC-USE-19 — Copilot through `gh`
- **Statement:** Where the installed Copilot CLI gives no answer (AC-USE-49) for another reason than that it is signed out, that GitHub no longer takes its sign-in, or that GitHub was not reached:
  - **Spawn.** The Copilot config fixture has login `Octo` on host `github.com`. The runner receives argv exactly `gh api --hostname github.com /copilot_internal/user`, with a timeout of 8 s and `GH_HOST` absent from the child's env. The program is looked for where the login shell looks.
  - **Login check.** A response whose `.login` is `octo` (case-insensitive match) yields these buckets: `AIC` (headline), `Chat` and `Completions`.
  - **Bucket rules.** A bucket without a limit, or with entitlement 0, is omitted: it has no share to show. One with `has_quota: false`, no limitless plan and `overage_permitted` not `true` is used up, whatever share it names: GitHub blocks further requests until the reset. An account with no other says so.
  - **No gh credentials.** zookeepr never opens `gh`'s `hosts.yml`.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/copilot_tests.rs::gh_api_path`, `crates/zookeepr/src/usage/copilot_files_tests.rs::bucket_math`
- **Source:** D48; user 2026-12-30; PLAN §Sources and priority; M4.Q12
- **Milestone:** M4

#### AC-USE-20 — Copilot cache fallback, and what is missing
- **Statement:**
  - **Cache fallback.** If Copilot gives no answer, does not reach GitHub or is just being updated, and `gh` returns `ENOENT`, a different `.login`, or 401 stderr, the reading comes from `copilot-user-cache.json` as Copilot 1.0.129 writes it, and its `source` is `CopilotCache`. Its newest entry of the login and host counts.
  - **Cache rejected.** The cache entry is rejected when it has another login or host, when `retrievedAt` is 7 days old or older, or when its reset is in the past.
  - **No login.** Without a login in the config and an answer of Copilot, neither `gh` nor the cache is asked: no account is guessed.
  - **It says why.** Where no way gives numbers the reading is an error with one sentence naming the step that failed. Only where Copilot is not there at all (no program, no account) it is `unavailable`, and nothing is shown. The log has the failed step without a name or a token.
  - **A rate limit is none of those.** GitHub refuses with 403 there too: a text that names it means `rate_limited`, from Copilot and from `gh`, and asking goes on. Where `gh` was stopped by it and the cache has nothing, that is the reason told.
  - **A sign-in that is gone is said.** Signed out, or refused by GitHub (401): neither `gh` nor older numbers stand in for it. It never holds the polling, so the numbers come back by themselves after the next sign-in, of the same account too.
  - **Parsing.** The JSONC config with comments and trailing commas parses.
  - **Not a new sign-in.** Copilot rewrites its config at each fetch; only another login or host counts as a credential change (AC-USE-31).
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/copilot_tests.rs::cache_fallback_rules`, `::what_is_missing_is_said`, `::a_sign_in_that_is_gone_is_said_and_not_hidden`, `::only_another_sign_in_is_a_credential_change`, `crates/zookeepr/src/usage/scheduler_tests.rs::a_sign_in_that_cannot_be_seen_to_return_is_asked_for_ever`, `crates/zookeepr/src/usage/copilot_files_tests.rs::what_the_real_program_writes_is_read`
- **Source:** D48; user 2026-12-30; PLAN §Sources and priority; M4.Q12
- **Milestone:** M4

#### AC-USE-49 — Copilot itself is asked first
- **Statement:**
  - **Spawn.** The installed `copilot`, found where the user's terminals find it, runs through the login shell as `copilot --headless --stdio --no-auto-update --prefer-version <version> --log-dir <own folder>`, 30 s at most, where the version is the one that `copilot --version` names there at that moment: the one the user gets. The folder is removed afterwards, and no agent session is started. An isolated instance runs only one inside its own home. Not while it is being updated, and no other program named `copilot` (AC-AGENT-58).
  - **Request.** `account.getQuota` for the account in use and for each other one of its `loggedInUsers`, then `account.getCurrentAuth`, each once the one before is answered. Its input stays open until the last answer: up to 1.0.117 it stops at the end of its input. Never `account.getAllUsers`, which answers with tokens, and no version before 1.0.82, whose answer has one: such a one is told to be too old.
  - **Reading.** The account and buckets of the answer, with `source` `CopilotCli`. Copilot may answer from a copy it keeps: the numbers and their time are those of its newest cache entry where that is the same or from now, and the popover shows that age. Where it is signed out or GitHub refused, no other way is tried under its name.
  - **Every account.** `others` has each other account of `loggedInUsers`, with its newest cache entry by the rules of AC-USE-20 and the time of that entry. One without such an entry is left out. An answer replaces them all, an error too, and a window past its reset goes. The user's account in Copilot is never switched.
- **Verify:** unit, int
- **Test:** `crates/zookeepr/src/usage/copilot_ask_tests.rs`, `crates/zookeepr/src/usage/copilot_tests.rs::copilot_itself_is_asked_first_and_needs_nothing_else`, `::every_account_copilot_is_signed_in_to_is_read`, `::numbers_have_the_age_they_really_have`, `crates/zookeepr/tests/fast_exec.rs::a_dialogue_goes_on_with_each_answer_and_ends_with_the_last`, `crates/zookeepr/src/usage/wire.rs::tests::a_copilot_that_is_being_updated_is_not_asked`, `crates/zookeepr/src/usage/merge_tests.rs::the_other_accounts_are_those_of_the_last_answer`, `crates/zookeepr/tests/usage_e2e.rs::copilot_is_asked_with_its_own_sign_in`, `::another_program_named_copilot_shows_nothing`
- **Source:** user 2026-12-30; D48, D51
- **Milestone:** M4

### Per-environment readings and token handling

#### AC-USE-21 — Readings are per environment and local
- **Statement:**
  - **Credential roots.** A daemon reads credentials only from the provider roots in its own instance layout:
    - native Windows → `%USERPROFILE%`-based;
    - WSL/Linux → the distro home;
    - isolated → `<h>/providers/`.
  - **No UNC paths.** No resolved credential path starts with `\\wsl`, `\\wsl.localhost`, `\\?\UNC` or `//wsl`.
  - **Environment tag.** Every `Reading.env` equals the daemon's own env id.
  - **No substitution.** Two daemons in separate isolated homes with different fixtures each return only their own readings in the `usage` part of the `events.subscribe` snapshot. Neither returns a reading tagged with the other env id.
- **Verify:** unit (layout); e2e
- **Test:** `crates/zookeepr/tests/usage_e2e.rs::two_envs_never_substitute`; `crates/zookeepr-proto/tests/fast_layout.rs::provider_roots_never_unc`; `crates/zookeepr-proto/tests/fast_layout.rs::isolated_layout_table`; `crates/zookeepr-proto/tests/fast_layout.rs::allow_flags_only_exact_1` (partly: see ci/test-pointer-allow.txt)
- **Source:** D49, D52; PLAN §Paths; M4 exit criteria
- **Milestone:** M4

#### AC-USE-22 — Readings that leave the daemon carry no token
- **Statement:** The test drives the fixture provider through these responses: 200, 401, 403, 429 and 500, plus a response body that echoes the request headers. It runs at `ZOOKEEPR_LOG=trace`. Afterwards a byte search for the sentinel token and for the substring `Bearer ` finds 0 matches in each of these:
  - `core.log` and its rotation;
  - `usage.json`;
  - every stream-0 frame captured from a subscribed client;
  - every response to the wire `usage.refresh` and to `events.subscribe`.
- **Verify:** e2e; security
- **Test:** `crates/zookeepr/tests/usage_e2e.rs::no_sentinel_reaches_a_file_or_a_reply`
- **Source:** D49, D51; PLAN §Security and ToS risk handling; ROADMAP M4 exit criteria
- **Milestone:** M4

#### AC-USE-23 — Tokens are never refreshed or stored
- **Statement:** After the scenarios in AC-USE-22 and AC-USE-35:
  - every credential fixture file is byte-identical and keeps its mtime;
  - the fixture transport's request log contains only the two usage URLs, so there are no OAuth or token endpoints;
  - `FakeRunner` and the e2e process audit show no `claude` or `codex` process started by usage code;
  - no file outside `<h>/state` and `<h>/run` was written, except the fixture transport's own request log `<h>/test/http-requests.jsonl`, which the filesystem assertion excludes. Every production file (`core.log`, `usage.json`, state and run files) stays in the token scan.
- **Verify:** e2e; security
- **Test:** `crates/zookeepr-testkit/tests/journeys/e2e_10.rs::e2e_10_watched_polling_to_auth_hold`; `crates/zookeepr/tests/usage_e2e.rs::no_sentinel_reaches_a_file_or_a_reply`
- **Source:** D51; PLAN §Security and ToS risk handling
- **Milestone:** M4

### Scheduler (D50)

#### AC-USE-24 — No automatic fetch before the disclosure
- **Statement:** Withdrawn (scope review): the usage disclosure notice and `usage.notice_shown` are cut; with defaults, the first automatic fetch follows the watch predicate (AC-USE-25, AC-USE-27).
- **Verify:** —
- **Test:** —
- **Source:** DECISIONS §Scope review
- **Milestone:** —

#### AC-USE-25 — Automatic polling only while watched
- **Statement:**
  - **Predicate.** Automatic fetches happen only while all of these hold: `visible && focused`, the env is selected, and the app connection is open.
  - **Unwatched.** With `focused:false`, `visible:false`, an app EOF, or another env selected, advancing the clock 30 min makes 0 calls.
  - **No timer.** While unwatched, the scheduler thread blocks in `recv()` with no deadline (the instrumented deadline count is 0) and no fetch thread is alive.
  - **Thread cap.** Never more than 3 fetch threads exist at once.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/scheduler.rs::tests::unwatched_has_no_timer_and_no_fetch`
- **Source:** D50, D15; PLAN §Threading model, §Scheduler and triggers; ROADMAP M4 exit criteria
- **Milestone:** M4

#### AC-USE-26 — Regular cadence is 15 min
- **Statement:** While the predicate holds continuously, each provider is fetched exactly at last check + 15 min. Over 60 min of injected time this gives exactly 4 automatic calls per provider after the initial one.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/scheduler.rs::tests::regular_cadence_15_min`
- **Source:** D50
- **Milestone:** M4

#### AC-USE-27 — Refetch on focus only when data is at least 5 min old
- **Statement:** When the predicate becomes true:
  - a provider with no reading is fetched at +1 s;
  - a provider whose last check is ≥ 5 min old is fetched once;
  - a provider checked 4 min 59 s ago is not fetched;
  - refocusing 10 times within 5 min adds no calls.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/scheduler.rs::tests::refocus_refetch_threshold`
- **Source:** D50; ROADMAP M4 exit criteria
- **Milestone:** M4

#### AC-USE-28 — A credential change never bypasses the predicate
- **Statement:**
  - **While unwatched.** Changing a credential file's (len, mtime) signature invalidates that provider's cached reading and resets its backoff and auth hold, but makes 0 transport calls.
  - **On the next watch.** When the predicate next holds, that provider is fetched at +1 s.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/scheduler.rs::tests::credential_change_while_unwatched_no_fetch`
- **Source:** D50; RS-F10; M4.Q6
- **Milestone:** M4

#### AC-USE-29 — Failure backoff runs from 30 s to 15 min
- **Statement:**
  - **Schedule.** After consecutive transient automatic failures n = 1…7 (`network`, `server`, `parse`, and `rate_limited` without `Retry-After`), the next automatic attempt comes 30, 60, 120, 240, 480, 900 and 900 s later. Transient failures never count as auth strikes (AC-USE-35) and never start an auth hold, however many occur in a row.
  - **Auth class.** 401 and 403 failures use the same delays between attempts until the hold of AC-USE-35 applies.
  - **Reset.** A success resets the streak.
  - **No retry.** `missing_scope`, `no_subscription` and `unavailable` get no automatic retry until the credential signature changes.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/scheduler.rs::tests::failure_backoff_sequence`
- **Source:** D50; PLAN §Scheduler and triggers
- **Milestone:** M4

#### AC-USE-30 — `Retry-After` is binding
- **Statement:**
  - **Delta form.** A 429 with `Retry-After: 120` at time t blocks automatic and manual sends for that provider until t + 120 s. A manual refresh inside that window returns `throttled:[{provider, until_ms:t+120000, reason:"retry_after"}]` with 0 calls.
  - **Date form.** An HTTP-date `Retry-After` is honoured the same way.
  - **Cap.** A value over 24 h is capped at 86 400 s.
  - **Precedence.** `Retry-After` wins over a shorter backoff.
- **Verify:** unit; e2e (the wire `usage.refresh` path, using the fixture transport)
- **Test:** `crates/zookeepr/src/usage/scheduler.rs::tests::retry_after_binding_and_capped`; `crates/zookeepr-testkit/tests/journeys/e2e_10.rs::e2e_10_watched_polling_to_auth_hold`; `crates/zookeepr/src/usage/scheduler_tests.rs::retry_after_binding_and_capped`; `crates/zookeepr/tests/fast_usage_http.rs::retry_after_http_date_formats`
- **Source:** D50; PLAN §Scheduler and triggers; ROADMAP M4 exit criteria
- **Milestone:** M4

#### AC-USE-31 — Manual refresh ignores the watch predicate
- **Statement:** With the app connected but `app.view {visible:false, focused:false}`, a wire `usage.refresh` (the ↻ button and palette action) makes one call per enabled provider and returns `{"readings":[…],"throttled":[]}`. Automatic fetching stays at 0 calls in the same state.
- **Verify:** e2e
- **Test:** `crates/zookeepr-testkit/tests/journeys/e2e_10.rs::e2e_10_switches_hidden_window_and_parallel_fetches`; `crates/zookeepr/src/usage/timeline_tests.rs::manual_refresh_ignores_the_watch_but_not_the_thirty_second_gap_or_a_switch`
- **Source:** D50 ("a manual refresh is always allowed"); ROADMAP M4 exit criteria
- **Milestone:** M4

#### AC-USE-32 — Manual refresh is limited to one per 30 s
- **Statement:**
  - **Inside 30 s.** A second manual refresh within 30 s of the previous manual send makes 0 transport calls. It re-reads the local sources and returns `throttled:[{provider, until_ms, reason:"min_interval"}]` with `until_ms` = previous send + 30 000.
  - **At 30 s or later.** The refresh sends.
  - **Result form.** An immediate second wire call returns the `min_interval` throttle as a normal result, not an error.
- **Verify:** unit; e2e
- **Test:** `crates/zookeepr/src/usage/scheduler.rs::tests::manual_min_interval_30s`; `crates/zookeepr/src/usage/shell_tests.rs::second_manual_refresh_inside_thirty_seconds_is_throttled_not_sent`; `crates/zookeepr-app/tests/ui/usage/real.rs::ac_usage_07_each_reload_sends_one_refresh_and_the_second_fetches_nothing` (partly: see ci/test-pointer-allow.txt)
- **Source:** D50; ROADMAP M4 exit criteria
- **Milestone:** M4

#### AC-USE-33 — Manual refresh joins a fetch in flight
- **Statement:** With `FakeTransport` holding the first request, these cases each result in exactly one transport call per provider:
  - two concurrent manual refreshes;
  - a manual refresh issued during an automatic fetch.
  
  Both callers receive identical `readings`.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/scheduler.rs::tests::manual_joins_in_flight`
- **Source:** D50
- **Milestone:** M4

#### AC-USE-34 — Provider switches stop all network use, manual included
- **Statement:**
  - **Disabled provider requested.** With `usage.codex.enabled = false`, a wire `usage.refresh {provider:"codex"}` returns the error `usage_disabled`, with 0 HTTP calls and 0 `gh` spawns, then or later.
  - **Disabled provider skipped.** A plain `usage.refresh` skips Codex silently.
  - **No master switch.** `core.settings` has no `usage.enabled` or `usage.network` key; pushing either is ignored and changes nothing.
  - **Claude poll off.** `usage.claude.poll = false` stops OAuth calls but still ingests statusline posts.
- **Verify:** e2e
- **Test:** `crates/zookeepr-testkit/tests/journeys/e2e_10.rs::e2e_10_switches_hidden_window_and_parallel_fetches`; `crates/zookeepr/src/usage/scheduler_tests.rs::claude_poll_off_stops_only_the_oauth_schedule`; `crates/zookeepr/src/usage/claude_tests.rs::polling_switch_off_makes_no_call` (partly: see ci/test-pointer-allow.txt)
- **Source:** D50 (per-provider switches only); PLAN §Scheduler and triggers; ROADMAP M4 exit criteria
- **Milestone:** M4

#### AC-USE-35 — Auth hold after 3 authentication strikes
- **Statement:**
  - **Strikes.** A strike is an authentication-class failure only: a 401, or a 403 classified `stale_token`. A transient failure (`network`, `server`, `parse`, 429) is never a strike and never reaches the hold (AC-USE-29).
  - **Hold.** After 3 consecutive automatic strikes with the same token fingerprint (a single 401 is one strike, not a hold), automatic sends stop for that fingerprint. A success or a credential change resets the strike count.
  - **Manual.** One manual refresh may send once. The next manual refresh returns `throttled:[{…, reason:"auth_hold"}]` with 0 calls.
  - **Release.** A credential file change clears the hold.
  - **No persistence.** The HMAC fingerprint never appears in `usage.json` or in any serialized frame.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/scheduler.rs::tests::auth_hold_strikes_and_manual_retry`; `crates/zookeepr/src/usage/scheduler.rs::tests::transient_failures_never_strike`
- **Source:** D51; PLAN §Data structs (`AuthHold`); M4.Q6
- **Milestone:** M4

#### AC-USE-36 — `usage show` never touches the network
- **Statement:** Withdrawn (scope review): the `usage show` CLI is cut (the cached readings reach the app through the `events.subscribe` snapshot, AC-USE-21 and AC-USE-44).
- **Verify:** —
- **Test:** —
- **Source:** DECISIONS §Scope review
- **Milestone:** —

#### AC-USE-37 — `usage.refresh` fetches in parallel with a bounded duration
- **Statement:**
  - **Op id.** The wire `usage.refresh` answers first with an `op` progress frame, then with the final result on the same request id.
  - **Parallel providers.** Providers are fetched in parallel. With every provider's fake call taking the full HTTP timeout (`ZOOKEEPR_TEST_HTTP_TIMEOUT_MS=50`), the total duration is less than 2 × that timeout.
  - **Hanging provider.** A provider that never responds ends with `failure:"network"` after the HTTP timeout, and the other providers' readings are still returned.
- **Verify:** e2e
- **Test:** `crates/zookeepr-testkit/tests/journeys/e2e_10.rs::e2e_10_switches_hidden_window_and_parallel_fetches`
- **Source:** D50; PLAN §Requests (long operations); RS-F7
- **Milestone:** M4

#### AC-USE-38 — `usage.changed` fires only on change
- **Statement:**
  - **No event.** A fetch whose result equals the stored reading, with `used_pct` compared after rounding to 1 % (42.2 vs 42.4), emits no event. The answer of `usage.refresh` has the reading all the same, and the app takes it from there: after a reload the age is that of the new answer.
  - **Event.** A change in rounded `used_pct`, `resets_at_ms`, `status` or `failure` emits exactly one `usage.changed {env, readings}`.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/merge.rs::tests::changed_only_on_rounded_difference`
- **Source:** PLAN §Events; M4.Q4
- **Milestone:** M4

#### AC-USE-39 — Keep-through-error and stale policy
- **Statement:**
  - **Kept windows.** After an `ok` reading, a `network` or `server` error keeps the windows with `status:"error"` for 30 min of injected time, then clears them. `rate_limited` and `stale_token` keep them for 24 h.
  - **Cleared at once.** `unavailable` or a signed-out state clears the windows immediately.
  - **Past resets.** A window whose `resets_at_ms` has passed is dropped.
  - **Account change.** A reading for a different `account` never inherits the previous windows.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/merge.rs::tests::keep_through_error_limits`
- **Source:** PLAN §Display spec; M4.Q5
- **Milestone:** M4

#### AC-USE-40 — Error readings never show a fake value
- **Statement:**
  - **No placeholder.** A reading with `status:"error"` or `"unavailable"` and no kept data has `windows: []` (never a 0 % placeholder), a non-null `failure`, and a `message`.
  - **Clean message.** The `message` is at most 200 characters, contains no sentinel token, no `Authorization`, and no raw response header.
  
  Rendering is specified in the UI areas.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/merge.rs::tests::error_reading_has_no_values_and_clean_message`
- **Source:** D51 ("errors hide the value; details go in the tooltip")
- **Milestone:** M4

#### AC-USE-41 — Warn and critical thresholds
- **Statement:**
  - **Tone.** The pure function `zookeepr_proto::usage::tone(used_pct)` returns:
    - `normal` for 79.99;
    - `warn` for 80.0 and 89.99;
    - `critical` for 90.0 and 100.0.
  - **Headline.** `headline(reading)` returns the window with the highest `used_pct`, and for Copilot the `AIC` bucket.
  - **Remaining mode.** With `usage.show_remaining = true`, the tone is still computed from the used percentage.
- **Verify:** unit
- **Test:** `crates/zookeepr-proto/src/usage.rs::tests::tone_thresholds_and_headline`
- **Source:** D51; PLAN §Display spec
- **Milestone:** M4

#### AC-USE-42 — HTTP client parameters
- **Statement:**
  - **User-Agent.** Every provider request carries `User-Agent: zookeepr/<CARGO_PKG_VERSION>` and never a `claude-code/…` or `Orca` value.
  - **Timeout.** The timeout is 10 s; exceeding it gives `failure:"network"`.
  - **Body cap.** A body over 256 KiB is cut off and gives `failure:"parse"` without buffering more than 256 KiB.
  - **`Retry-After` parsing.** Both delta-seconds and HTTP-date forms are parsed, and the value is capped at 24 h.
  - **Proxy.** `HTTPS_PROXY` from the environment is honoured.
- **Verify:** unit; integration (local TLS test server on 127.0.0.1 with a test CA, driving the `http::agent()` constructor directly)
- **Test:** `crates/zookeepr/tests/usage_http.rs::body_cap_and_timeout`; `crates/zookeepr/tests/fast_usage_http.rs::limits_and_hosts_are_the_decided_ones`; `crates/zookeepr/src/usage/codex_tests.rs::wham_request_and_duration_mapping`; `crates/zookeepr/tests/fast_usage_http.rs::retry_after_delta`; `crates/zookeepr/tests/fast_usage_http.rs::retry_after_http_date_formats`; `crates/zookeepr/tests/usage_http.rs::proxy_sees_only_connect` (partly: see ci/test-pointer-allow.txt)
- **Source:** D51; PLAN §Security and ToS risk handling; M4.Q7
- **Milestone:** M4

#### AC-USE-43 — Isolated mode makes no outbound calls
- **Statement:**
  - **Setup.** A daemon built **without** `test-hooks` runs with `ZOOKEEPR_HOME` set, `ZOOKEEPR_ALLOW_NETWORK` unset and a watched `app.view`. It also serves a manual wire `usage.refresh`.
  - **No network.** `strace -f -e trace=connect,execve` records no `AF_INET`/`AF_INET6` connect and no `gh` execve.
  - **Result.** The `usage.refresh` result is `ok:true`, and the Claude and Codex readings have `failure:"unavailable"`.
  - **Credential source.** Only files under `<h>/providers/` are opened as credentials.
- **Verify:** integration; security
- **Test:** `crates/zookeepr/tests/security_network.rs::isolated_mode_no_outbound`
- **Source:** D52; PLAN §Paths (isolated mode), §Security and ToS risk handling; RA-F18
- **Milestone:** M4

#### AC-USE-44 — `usage.json` persistence
- **Statement:**
  - **Contents.** `<state>/usage.json` holds the last reading per provider and the backoff state. It contains no token, no token fingerprint and no `Authorization` text.
  - **Writes.** Writes go through the D53 atomic store, debounced 5 min on the injected clock and flushed on clean exit.
  - **Start.** On daemon start the file is loaded, and readings appear in the `events.subscribe` snapshot, with 0 network calls until the predicate holds.
  - **Corruption.** A corrupt `usage.json` is quarantined, never overwritten in place.
- **Verify:** unit; integration
- **Test:** `crates/zookeepr/src/usage/store.rs::tests::usage_json_contents_and_debounce`; `crates/zookeepr/src/usage/store_tests.rs::usage_json_contents_and_debounce`; `crates/zookeepr/src/usage/shell_tests.rs::saves_five_minutes_after_the_first_change_and_arms_the_timer_once`; `crates/zookeepr/src/usage/shell_tests.rs::attach_loads_the_saved_state_without_publishing`; `crates/zookeepr/tests/usage_e2e.rs::a_reading_is_saved_at_the_clean_exit_and_shown_after_a_start_with_no_call`; `crates/zookeepr/tests/usage_e2e.rs::a_corrupt_usage_file_is_set_aside_with_its_bytes`
- **Source:** D49, D53; PLAN §Atomic writes; M4.Q13
- **Milestone:** M4

#### AC-USE-45 — Settings changes apply live
- **Statement:**
  - **Turning off.** A `core.settings` push that sets `usage.claude.enabled` to false while an automatic deadline for Claude is armed cancels that deadline: Claude's deadline count goes to 0 and 0 Claude calls follow. Other providers keep their deadlines.
  - **Turning on.** Turning it back on while watched schedules per AC-USE-27.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/usage/scheduler.rs::tests::settings_push_rearms_or_cancels`
- **Source:** D9, D50; PLAN §State shapes (`core.json`); M4.U5
- **Milestone:** M4

#### AC-USE-46 — Repository-defined statuslines are never executed
- **Statement:** zookeepr chains a statusline only from **user-scoped** Claude settings (D34).
  - **Repo-only statusline.** A project (`<cwd>/.claude/settings.json`) or local (`<cwd>/.claude/settings.local.json`) `statusLine.command` is a sentinel script that writes a marker file when run. With no user-scoped `statusLine`, a spawn and a resume carry no zookeepr `--settings` argument, so Claude keeps its own project statusline. Passive Claude usage for that project falls back to polling (AC-USE-15 then does not skip the OAuth poll).
  - **Both defined.** With a user-scoped `statusLine` "U" and a project or local one "P", nothing is injected, exactly as for the repo-only case (D48): the spawn and the resume carry no zookeepr `--settings` argument, and "P" appears in no argv, `--chain` argument or zookeepr log.
  - **Sentinel.** Driving the reporter (`usage report-claude`, with and without `--chain`) and the daemon through spawn, resume and statusline posts never executes the repo-defined command: the marker file is never created, and no process whose argv contains the sentinel path is started (process audit).
  - **Unchanged files.** The repo settings files are not modified.
- **Verify:** unit (argv and chain decoding); integration (sentinel marker plus process audit)
- **Test:** `crates/zookeepr/src/usage/inject.rs::tests::repo_statusline_suppresses_injection`; `crates/zookeepr/tests/usage_reporter.rs::repo_statusline_sentinel_never_executed`
- **Source:** D34, D48; PLAN §Usage › Sources and priority; audit finding 1
- **Milestone:** M4

---

## SEC — trust boundary and credential handling (D45 security part, D51, D44 OSC 52)

#### AC-SEC-01 — Unix socket directory is private
- **Statement:** The daemon starts under `umask 000` with an isolated `ZOOKEEPR_HOME`. The resolved socket directory (`<h>/run`) has mode `0700` and is owned by the daemon's uid. The daemon's `stat` of `core.sock` shows owner = our uid.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/serve_lock.rs::fresh_home_is_private_under_umask_000`
- **Source:** D45; PLAN §Security; M1.D6
- **Milestone:** M1

#### AC-SEC-02 — Untrusted socket directories are rejected
- **Statement:**
  - **Platform-default resolution (injected facts).** With no `ZOOKEEPR_HOME`, layout resolution is tested as a pure function over injected env and stat facts. `$XDG_RUNTIME_DIR/zookeepr` is not used, and the endpoint falls back to `$XDG_STATE_HOME/zookeepr/run/core.sock` (to be created `0700`), in each of these cases:
    - it has mode `0755`;
    - it is owned by another uid;
    - it lies under `/mnt/wslg`, even with mode `0700` and our ownership.
  - **Isolated precedence.** With `ZOOKEEPR_HOME=<h>`, `<h>/run` always wins over any XDG value; the real `$XDG_RUNTIME_DIR` and `$XDG_STATE_HOME` are never read, created or bound.
  - **Loud failure (real filesystem, isolated root).** If `<h>/run` exists with the wrong mode (`0755`) or another owner, `zookeepr core status` (the M1 client; the `status` verb form is AC-SEC-15) exits 3 with `{"ok":false,"error":{"code":"unavailable",…}}` naming the path, and nothing is bound.
- **Verify:** unit (layout resolution with injected env and stat facts); integration
- **Test:** `crates/zookeepr-proto/tests/fast_layout.rs::runtime_dir_checks`; `crates/zookeepr-proto/tests/fast_layout.rs::wslg_runtime_dir_rejected`; `crates/zookeepr-proto/tests/fast_layout.rs::isolated_layout_table`; `crates/zookeepr/tests/fast_layout_fs.rs::state_run_dir_owner_checked`; `crates/zookeepr-proto/tests/fast_layout.rs::state_run_dir_owner_checked`; `crates/zookeepr/tests/cli_contract.rs::status_verb_bad_run_dir_fails_loudly`
- **Source:** D45; PLAN §Paths
- **Milestone:** M1

#### AC-SEC-03 — `SO_PEERCRED` uid check
- **Statement:**
  - **Rejection.** A connection whose peer uid differs from the daemon's uid is closed before any frame is read. It gets no `welcome`, and `core.log` records `peer_uid_mismatch`.
  - **Same uid.** Same-uid peers receive `welcome`.
  
  The CI container test runs as root. It loosens the socket directory to `0711` and the socket to `0666` solely to reach the check, then connects from a child that has called `setuid(65534)`.
- **Verify:** unit (accept decision with an injected peer uid); security (Linux CI container)
- **Test:** `crates/zookeepr/src/ipc/server.rs::tests::peer_uid_mismatch_refused`; `crates/zookeepr/tests/security_socket.rs::other_uid_refused_by_peercred`
- **Source:** D45; PLAN §Security; M5.D2
- **Milestone:** M1

#### AC-SEC-04 — Windows socket ACL is user-only
- **Statement:**
  - **Directory DACL (isolated root).** With `ZOOKEEPR_HOME=<h>` under a temp directory, after daemon start `<h>\run` has a protected DACL (inheritance disabled) whose only allow ACEs are for the current user SID. There is no ACE for `Everyone`, `BUILTIN\Users`, `Authenticated Users` or `INTERACTIVE`. The real `%LOCALAPPDATA%\zookeepr\run` is never bound or inspected.
  - **Socket file.** `core.sock` passes the same check.
  - **Broader ACL.** A pre-created `<h>\run` with an extra `Users:(RX)` ACE makes the daemon refuse to serve: it logs the reason, and the M1 client (`zookeepr core status`) exits 3 `unavailable`.
  - **Platform default (injected facts).** A pure layout test with an injected `%LOCALAPPDATA%` and SID asserts that, without `ZOOKEEPR_HOME`, the run directory resolves to `%LOCALAPPDATA%\zookeepr\run` and receives the same ACL policy. No real profile path is touched.
- **Verify:** windows; unit (injected facts)
- **Test:** `crates/zookeepr/tests/core_windows.rs::core_serve_status_and_a_terminal_over_the_socket`; `crates/zookeepr/tests/core_windows.rs::a_run_dir_other_users_may_read_is_refused`; `crates/zookeepr-proto/tests/fast_layout.rs::windows_default_run_dir`
- **Source:** D45; PLAN §Security; M0.S6
- **Milestone:** M1

#### AC-SEC-05 — A second Windows user is denied
- **Statement:** On the `windows-2025` runner the test creates a local user with `net user zkother <random> /add` and starts a connect probe as that user (`CreateProcessWithLogonW`). The probe's connect to the first user's `core.sock` fails with an access error, and the daemon never processes a frame from it. Defender stays enabled.
- **Verify:** windows (automatable on the runner); manual (M0 S6 on a physical box: same steps with two interactive accounts)
- **Test:** `ci/second-user-socket.ps1`, run by `.github/workflows/e2e-nightly.yml::e2e-windows-full/second-user-socket` (partly: see ci/test-pointer-allow.txt)
- **Source:** D45; ROADMAP M0 S6 gate
- **Milestone:** M0 (spike), M1 (test)

#### AC-SEC-06 — Socket path length limit
- **Statement:** The resolved socket path may be at most 106 UTF-8 bytes, plus the NUL terminator.
  - **Boundary.** A path of exactly 106 bytes resolves and binds; a path of 107 bytes is rejected (unit, on the resolver).
  - **Too long.** A test `ZOOKEEPR_HOME` with a 120-byte path makes `zookeepr core status` (M1 client; the `status` verb form is AC-SEC-16) exit 3 with `code:"unavailable"` and a message naming the byte length. Nothing is bound.
  - **Non-ASCII.** On Windows, an injected profile path containing the non-ASCII username `Zoë-测试` resolves to a path whose byte length is measured, not its char length.
- **Verify:** unit; windows
- **Test:** `crates/zookeepr-proto/tests/fast_layout.rs::socket_len_lt_108_bytes_incl_nul`; `crates/zookeepr/tests/cli_contract.rs::status_verb_long_socket_path`; `crates/zookeepr-proto/tests/fast_layout.rs::socket_path_byte_limit` (partly: see ci/test-pointer-allow.txt)
- **Source:** D45; PLAN §Paths; RA-F22; M0.S6
- **Milestone:** M1

#### AC-SEC-07 — Managed callers get `sandbox_denied` and never autostart
- **Statement:** Inside a managed terminal (`ZOOKEEPR_SOCKET` set), the CLI never autostarts (D43). With the M1 client (`zookeepr core status`; the `status` verb form is AC-SEC-17), each of these makes it exit 3 with `{"ok":false,"error":{"code":"sandbox_denied","hint":…}}`, where the hint says to rerun with escalated permissions:
  - `connect()` fails with `EACCES` or `EPERM` (non-root user, socket file mode `000`);
  - `connect()` fails with `ENOENT` (`ZOOKEEPR_SOCKET` names a missing path);
  - `connect()` fails with `ECONNREFUSED` (a stale socket file with no listener).
  
  In every case `spawn.lock` is never taken and no process is spawned (process audit). Ordinary autostart applies only to unmanaged callers (`ZOOKEEPR_SOCKET` unset), which is tested in the CLI area.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/cli_contract.rs::managed_terminal_never_autostarts`; `crates/zookeepr-testkit/tests/journeys/e2e_11.rs::e2e_11_managed_cli_sandbox_denied`; `crates/zookeepr/src/ipc/launch/policy_tests.rs::managed_never_spawns_or_locks`
- **Source:** D43, D45; PLAN Risk 11; M1.C1
- **Milestone:** M1

#### AC-SEC-08 — Nothing listens on the network
- **Statement:**
  - **Scope.** The e2e session covers spawn, attach and wire or early-CLI calls (`core status`, `project list`). It checks the daemon, every `core connect` bridge and the keeper. The usage-refresh and reporter part is AC-SEC-14.
  - **Expected.** None of these processes owns a listening or bound TCP or UDP socket.
  - **How.** On Linux, the inodes in `/proc/<pid>/fd` are matched against `/proc/net/{tcp,tcp6,udp,udp6}`. On Windows, `Get-NetTCPConnection -State Listen` and `Get-NetUDPEndpoint` are checked by `-OwningProcess`.
- **Verify:** integration; windows
- **Test:** `crates/zookeepr/tests/security_network.rs::no_inet_listeners`
- **Source:** D45 ("never TCP"); PLAN §Security
- **Milestone:** M1 (daemon, bridge, keeper); the usage and reporter extension moves to M4 (AC-SEC-14)

#### AC-SEC-09 — Elevated daemon refused on Windows
- **Statement:**
  - **Refusal.** On the elevated `windows-2025` runner, `zookeepr core serve` without `ZOOKEEPR_ALLOW_ELEVATED` exits 1 and writes a `core.log` line containing "elevated".
  - **CLI.** In that state, a CLI autostart returns `{"ok":false,"error":{"code":"unavailable","hint":…}}` with a hint containing `ZOOKEEPR_ALLOW_ELEVATED` and exits 3.
  - **Override.** With `ZOOKEEPR_ALLOW_ELEVATED=1` in the launcher's allowlisted env, the daemon serves.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/windows_security.rs::elevated_daemon_refused_unless_allowed`
- **Source:** PLAN §Terminal environment (`ZOOKEEPR_ALLOW_ELEVATED`), Risk 15c; research/core-daemon.md §Open questions 8; M5.D2
- **Milestone:** M5

#### AC-SEC-10 — A program can write the clipboard with OSC 52, never read it
- **Statement:**
  - **Read.** The raw-mode probe program writes `ESC ] 52 ; c ; aGVsbG8= BEL`, then an OSC 52 query `ESC ] 52 ; c ; ? BEL`, then DA1. The only bytes it reads back are the DA1 reply `CSI ? 62 ; 22 c`. Using DA1 as a fence means the test needs no wait.
  - **Write.** The one stream-0 event is `clipboard` with the text, detached and with an app attached, and only the current app gets it.
  - **In the app** the text goes to the system's clipboard, from a background tab and a server too, with no notice; not with `[terminal] clipboard_write = false`, and never more than 1 MiB, whatever a server sends. An agent cannot change the setting.
- **Verify:** integration; UI
- **Test:** `crates/zookeepr-testkit/tests/int_pty_probe.rs::osc52_write_reaches_the_app_and_read_is_ignored`; `crates/zookeepr-testkit/src/probe.rs::writes_are_the_query_then_its_fence`; `crates/zookeepr-app/tests/ui/servers.rs::a_program_of_a_server_writes_the_clipboard_unless_switched_off`
- **Source:** D44 as amended (DECISIONS "Programs may write the clipboard"); M1.T1, M1.X1
- **Milestone:** M1

#### AC-SEC-11 — Credentials go only to the two provider hosts
- **Statement:** Every request made with a credential header (`Authorization`, `ChatGPT-Account-Id`) has scheme `https`, port 443 and host exactly `api.anthropic.com` or `chatgpt.com`. This holds:
  - for every value of the `config.toml` `[usage]` keys and every `ZOOKEEPR_*` env var;
  - when the Codex config carries a `chatgpt_base_url` (that case is AC-USE-17: no request at all).
  
  With `HTTPS_PROXY` pointing at a local recording proxy:
  - the proxy sees only `CONNECT api.anthropic.com:443` or `CONNECT chatgpt.com:443`;
  - the proxy never sees an `Authorization` header in cleartext.
- **Verify:** unit; integration (local recording proxy)
- **Test:** `crates/zookeepr/tests/usage_http.rs::proxy_sees_only_connect`; `crates/zookeepr/tests/fast_usage_http.rs::limits_and_hosts_are_the_decided_ones`; `crates/zookeepr/src/usage/codex_tests.rs::unusable_credentials_not_sent`; `crates/zookeepr/tests/release_build.rs::a_release_build_sends_credentials_only_to_the_two_provider_hosts`
- **Source:** D51; PLAN §Security and ToS risk handling
- **Milestone:** M4

#### AC-SEC-12 — Redirects are never followed
- **Statement:**
  - **Redirect codes.** A local test server answers with 301, 302, 303, 307 or 308 and `Location: https://127.0.0.2/steal`. The client built by `http::agent()` makes no second request: the `127.0.0.2` listener sees 0 connections. The fetch ends with `failure:"server"`.
  - **Production path.** For the provider fetches, `FakeTransport` records one request per fetch on a 302.
- **Verify:** integration; unit
- **Test:** `crates/zookeepr/tests/usage_http.rs::redirects_not_followed`
- **Source:** D51
- **Milestone:** M4

#### AC-SEC-13 — `docs/security.md` states the trust model
- **Statement:** The release review uses this checklist. `docs/security.md` must state each item:
  - socket access means full terminal control;
  - agents are not isolated from each other;
  - client roles are lifecycle accounting, not authentication;
  - the socket and state locations per OS;
  - what is persisted (argv, cwd, titles, status `msg`) and that screens and scrollback are never written to disk;
  - the elevated-daemon refusal and `ZOOKEEPR_ALLOW_ELEVATED`;
  - token handling (read per request, never refreshed, stored, logged or sent to the app; hard-coded hosts; no redirects);
  - a program can write the clipboard with OSC 52 and never read it, the risk of that and the setting that stops it.
  
  Each item is ticked against the file.
- **Verify:** manual (release checklist item "security.md"; status `human-pending` until recorded)
- **Test:** `docs/checklists/release-evidence.md::security-doc`
- **Source:** D45, D51, D23; PLAN §Security; RS-F18; M5.O3
- **Milestone:** M5

#### AC-SEC-14 — Nothing listens on the network after usage and reporter traffic
- **Statement:** Extends AC-SEC-08 with the M4 surface. After a session that adds a usage refresh through the fixture transport and `usage report-claude` posts, the daemon, every bridge, the keeper and the reporter process own no listening or bound TCP or UDP socket, using the same inode and `Get-Net*` methods as AC-SEC-08.
- **Verify:** integration; windows
- **Test:** `crates/zookeepr/tests/security_network.rs::no_inet_listeners_after_usage_traffic`
- **Source:** D45; PLAN §Security; audit milestone sanity
- **Milestone:** M4

#### AC-SEC-15 — `zookeepr status` reports an untrusted socket directory
- **Statement:** The CLI form of AC-SEC-02's loud failure: with `<h>/run` at mode `0755` or another owner, `zookeepr status` exits 3 with `{"ok":false,"error":{"code":"unavailable",…}}` naming the path, and nothing is bound.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/cli_contract.rs::status_verb_bad_run_dir_fails_loudly`
- **Source:** D45; PLAN §Paths; audit milestone sanity
- **Milestone:** M3

#### AC-SEC-16 — `zookeepr status` reports an over-long socket path
- **Statement:** The CLI form of AC-SEC-06: a `ZOOKEEPR_HOME` whose socket path exceeds 106 bytes makes `zookeepr status` exit 3 with `code:"unavailable"` and a message naming the byte length. Nothing is bound.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/cli_contract.rs::status_verb_long_socket_path`
- **Source:** D45; PLAN §Paths; audit milestone sanity
- **Milestone:** M3

#### AC-SEC-17 — `zookeepr status` in a managed terminal never autostarts
- **Statement:** The CLI form of AC-SEC-07: with `ZOOKEEPR_SOCKET` set, `zookeepr status` exits 3 with `sandbox_denied` and the escalation hint on `EACCES`, `EPERM`, `ENOENT` and `ECONNREFUSED`, takes no `spawn.lock` and spawns nothing. An unmanaged `zookeepr status` against a missing daemon may autostart (tested in the CLI area).
- **Verify:** integration
- **Test:** `crates/zookeepr-testkit/tests/journeys/e2e_11.rs::e2e_11_managed_cli_sandbox_denied`
- **Source:** D43; PLAN Risk 11; audit milestone sanity
- **Milestone:** M3

#### AC-SEC-18 — The agents' version check says nothing about the user

- **Statement:** The request for a harness's newest version goes to a fixed address of the harness table and carries no header of ours but `User-Agent: zookeepr/<version>`; the address depends on nothing but the kind of install and the release channel. With `[agents] check_updates = false`, and in an isolated instance without `ZOOKEEPR_ALLOW_NETWORK=1`, there is none.
- **Verify:** e2e
- **How:** `crates/zookeepr/tests/agent_update.rs::versions_compare_the_installed_with_the_published_and_ask_once_a_day`, `crates/zookeepr/tests/agent_update.rs::check_updates_off_asks_nothing`, `crates/zookeepr/tests/agent_update.rs::an_isolated_instance_asks_nothing`
- **Source:** D50, D51; User decisions 2026-12-22
- **Milestone:** M5

---

#### AC-SEC-19 — The state dir is the user's alone
- **Statement:** On Linux the core and the app make their state dir with mode `0700` whatever the umask is, with every folder above it that is missing, and give an existing one that mode. A folder that `ZOOKEEPR_STATE_DIR` names, a link, and the folders above it keep theirs. So another user of the computer or server reads neither `workspace.json` nor the logs.
- **Verify:** unit; integration
- **Test:** `crates/zookeepr/src/layout/sys.rs::tests::the_state_dir_is_made_the_users_alone_and_his_own_folders_stay`; `crates/zookeepr/tests/serve_lock.rs::fresh_home_is_private_under_umask_000`; `crates/zookeepr-app/src/ui/window/state_dir.rs::tests::the_app_closes_its_state_dir_to_others`
- **Source:** DECISIONS "Questions of a server's ssh" (security review, 2026-12-24)
- **Milestone:** Alpha 6

## BUILD — toolchain, crates and CI (D16–D18, D25 pin, D3)

#### AC-BUILD-01 — Rust toolchain pin
- **Statement:**
  - **Fresh clone.** `rustup show` reports active toolchain `1.100.1` with targets `x86_64-unknown-linux-gnu`, `x86_64-unknown-linux-musl` and `x86_64-pc-windows-msvc`, and components `rustfmt` and `clippy`. `rust-toolchain.toml` causes this.
  - **CI.** Every CI job prints `rustc 1.100.1` from `rustc -V`.
- **Verify:** integration (CI step); manual (fresh-clone checklist in M0)
- **Test:** `.github/workflows/ci.yml::linux/toolchain-version`; `.github/workflows/ci.yml::windows/toolchain-version`
- **Source:** D16; PLAN §Toolchain pins; ROADMAP M0 exit criteria
- **Milestone:** M0

#### AC-BUILD-02 — Workspace shape
- **Statement:**
  - **Members.** `cargo metadata --no-deps` lists exactly six workspace members: the five shipped crates `ghostty-vt-sys`, `zookeepr-vt`, `zookeepr-proto`, `zookeepr` and `zookeepr-app`, plus the test-only `zookeepr-testkit`. Each has `edition = "2024"`, and the workspace uses resolver 3. Before M1.X7 creates the testkit, the list is the five shipped crates.
  - **Test-only crate.** `zookeepr-testkit` has `publish = false`. It appears only in `[dev-dependencies]` tables (of `zookeepr` and `zookeepr-app`), never in a `[dependencies]` or `[build-dependencies]` table. Its own dependencies include `zookeepr-proto` and `zookeepr-vt` but neither `zookeepr` nor `zookeepr-app`.
  - **Never in a release graph.** `cargo tree --workspace -e normal,build -i zookeepr-testkit` prints nothing, and the release builds' own graphs (`cargo tree -e normal,build --locked` for `zookeepr` with `--target x86_64-unknown-linux-musl` and `--target x86_64-pc-windows-msvc`, and for `zookeepr-app` with `--target x86_64-unknown-linux-gnu` and `--target x86_64-pc-windows-msvc`, using the release build's feature flags) do not list it. A fixture manifest that adds the testkit to a `[dependencies]` table makes the check fail and name the rule.
- **Verify:** integration (CI script)
- **Test:** `justfile::boundary-check` (run by `.github/workflows/ci.yml::linux/boundary-checks`); fixture `ci/boundary-fixtures/testkit-normal-dep.toml`
- **Source:** D14 (the six-crate workspace with the test-only `zookeepr-testkit`), D16, D18b; PLAN §Repository layout; `docs/testing/E2E.md` §2.1, §8.1
- **Milestone:** M0 (five crates); M1 (testkit rules, M1.X7)

#### AC-BUILD-03 — Zig version enforced exactly
- **Statement:** `ghostty-vt-sys`'s `build.rs` and `just fetch` check `zig version` against the exact Zig pin recorded in DECISIONS and in the CI `ZIG_VERSION` (the two must be equal). The candidate pin is Zig 0.17.1 until S1 confirms it.
  - **Mismatch.** With a fake `zig` on PATH that prints `0.16.0`, the build fails, and the error message names both the found and the expected version.
  - **Match.** The pinned version builds.
- **Verify:** integration
- **Test:** `crates/ghostty-vt-sys/tests/zig_pin.rs::wrong_zig_version_fails_with_message`
- **Source:** D16; PLAN §Toolchain pins; ROADMAP M0 exit criteria
- **Milestone:** M0

#### AC-BUILD-04 — Pinned third-party artifacts are hash-checked
- **Statement:**
  - **Hash failure.** `just fetch` downloads the libghostty-vt 1.1.0 source and deps tarballs, the Windows zip and the ConPTY nupkg, and checks each SHA-256 recorded in the `justfile`. A tampered artifact (one byte flipped in a local mirror) makes `just fetch` exit non-zero and leaves no file at the artifact's final path in `third_party/`.
  - **Another pin.** ConPTY files that are not the pinned ones, as after a switch of branches, are replaced from the cached nupkg.
  - **Version.** With correct artifacts, the daemon's `welcome` reports `"ghostty":"1.1.0"`.
- **Verify:** integration
- **Test:** `justfile::fetch-selftest`; `ci/fetch-selftest.sh`; `crates/zookeepr/tests/attach_e2e.rs::welcome_reports_ghostty_1_1_0`
- **Source:** D16; PLAN §Toolchain pins; M0.B4
- **Milestone:** M0

#### AC-BUILD-05 — `build.rs` needs no network
- **Statement:**
  - **Missing artifacts.** With `third_party/` empty, `cargo build -p ghostty-vt-sys` fails, and the message contains "run `just fetch`".
  - **Offline build.** After `just fetch`, the build succeeds inside a network namespace with no network (`unshare -rn cargo build -p ghostty-vt-sys --offline`).
- **Verify:** integration
- **Test:** `.github/workflows/ci.yml::linux/offline-build`
- **Source:** PLAN §Repository layout, §libghostty-vt binding and build; M0.B5a
- **Milestone:** M0

#### AC-BUILD-06 — Committed bindings, no libclang needed
- **Statement:**
  - **No libclang.** A CI step with no libclang installed and `LIBCLANG_PATH` unset builds `ghostty-vt-sys`.
  - **Freshness.** `just bindgen` followed by `git diff --exit-code crates/ghostty-vt-sys/src/bindings_linux.rs crates/ghostty-vt-sys/src/bindings_windows.rs` exits 0. Stale bindings fail the linux job.
- **Verify:** integration (CI)
- **Test:** `.github/workflows/ci.yml::lint-linux/bindings-fresh`; `justfile::bindings-check`; `ci/bindings-check.sh` (partly: see ci/test-pointer-allow.txt)
- **Source:** D16; PLAN §Repository layout; M0.B5a, M0.B5b
- **Milestone:** M0

#### AC-BUILD-07 — Baseline CPU, never `native`
- **Statement:**
  - **No native.** `cargo build --release -v` shows no `target-cpu` flag in any rustc invocation, and libghostty-vt is built with `-Dcpu=baseline`.
  - **Baseline run.** On a baseline CPU, `qemu-x86_64 -cpu qemu64 ./zookeepr --version` (the musl binary) exits 0.
- **Verify:** integration (CI)
- **Test:** `.github/workflows/ci.yml::linux/baseline-cpu-run`
- **Source:** D16, D18; PLAN §Toolchain pins
- **Milestone:** M0

#### AC-BUILD-08 — Crate boundary checks
- **Statement:** `just boundary-check` exits 0 on the tree and exits non-zero, naming the violated rule, on each fixture manifest that breaks one rule. The rules are:
  - `cargo tree -p zookeepr-app -e normal,build --target all` contains no `zookeepr v` package, and no `ureq` or `uds_windows`;
  - `cargo tree -p zookeepr-proto --target all` contains none of `ghostty-vt-sys`, `zookeepr-vt`, `ureq`, `rustls`, `aws-lc-rs`, `ring`, `rustix`, `windows-sys` or `uds_windows`;
  - the only direct dependent of `ghostty-vt-sys` is `zookeepr-vt`;
  - `zookeepr-testkit` is in no normal or build edge: `cargo tree --workspace -e normal,build -i zookeepr-testkit` prints nothing (AC-BUILD-02);
  - no workspace crate depends, directly or transitively, on `tokio`.
- **Verify:** integration (CI)
- **Test:** `justfile::boundary-check`; fixtures `ci/boundary-fixtures/*.toml`
- **Source:** D14, D15; PLAN §Repository layout (dependency rules); M0.B6
- **Milestone:** M0

#### AC-BUILD-09 — HTTP/TLS stack
- **Statement:** `cargo tree -p zookeepr` contains `ureq 3.*`, `rustls 0.23.*` and `aws-lc-rs`, for both `--target x86_64-unknown-linux-musl` and `--target x86_64-pc-windows-msvc`. It contains none of `ring`, `openssl`, `openssl-sys` or `native-tls`. Both targets build in CI.
- **Verify:** integration (CI)
- **Test:** `justfile::boundary-check` (rule `tls-stack`); fixture `ci/boundary-fixtures/core-depends-on-ring.toml`
- **Source:** D51 (ureq 3, rustls, aws-lc-rs); PLAN §Toolchain pins; M4.Q7
- **Milestone:** M4

#### AC-BUILD-10 — CI matrix shape
- **Statement:**
  - **Jobs.** `ci.yml` defines these jobs:
    - `deny` on `ubuntu-24.04`;
    - `linux` on `ubuntu-24.04` in the Linux CI image (`ci/images/linux/Dockerfile`, Ubuntu 22.04 based on `ubuntu:22.04@sha256:<64 hex>`), pinned by digest (`ghcr.io/<owner>/<repo>/ci-linux@sha256:<64 hex>`);
    - `smoke-2204` in a clean Ubuntu 22.04 image (the same Dockerfile's `smoke` target: no toolchain, no build libraries);
    - `windows` on `windows-2025`;
    - `mutants-pr` on `ubuntu-24.04` (AC-BUILD-22, job shape), and from M2.X2 `mutants-canary` on `ubuntu-24.04` (AC-BUILD-22);
    - `int-e2e-linux` on `ubuntu-24.04` in the same image as `linux`, running the int suites, then the fast e2e tier (D18b) and the unit tier as `zk`, then `just test-root` as root (AC-SEC-03);
    - `int-e2e-windows` on `windows-2025`, the same two runs;
    - `test-policy` on `ubuntu-24.04` (M1: the no-retry check, the testkit boundary rule, and fails a `fast_*` target that imports `zookeepr_testkit`; from M2: also `just e2e-coverage`, `just ui-coverage` and the quarantine policy checks).
    - From M3.B2, `e2e-wsl` on `windows-2025` (DECISIONS 2026-12-17): it imports its distros as WSL1 (`ci/wsl/setup.ps1 … -Version 1`, Ubuntu's WSL image pinned by SHA-256) and runs the WSL1 tests (`just e2e-wsl`, never `--wsl2`) over `test-bins-windows` and `musl-linux`'s `test-bins-wsl`, on a pull request only when `ci/affected.py` reports a WSL-relevant change (`wsl=true`).
    - All of the above are required checks (through `ci-passed`), none has `continue-on-error`, and `linux` and `windows` upload the nextest archives (`test-bins-linux`, `test-bins-windows`) that `int-e2e-*` consume. What runs is decided by the job `changes` (`ci/affected.py`, DECISIONS 2026-12-25): on a pull request that changes documentation only, no build or test job; on a draft, the Linux jobs with the suites its changes select, and the Windows jobs only for platform code; everything on a pull request that is ready for review, a push to `main` and a dispatch, `e2e-wsl` on a pull request only when the change is WSL-relevant. `ci-passed` (`ci/ci-passed.sh`) accepts exactly the skips `changes` decided, and a draft's run reports `ci-draft` instead of it, one started by hand `ci-dispatch`. `deny` and `test-policy` run on every change, the `mutants-pr*` jobs on a pull request that is ready.
  - **Other workflows.**
    - `e2e-nightly.yml` (`schedule` and `workflow_dispatch` only, `fail-fast: false`) defines `build-linux`, `build-windows`, `int-linux-full`, `e2e-linux-full`, `systemd-linux`, `offline-guard`, `git-matrix`, `shell-matrix`, `int-windows-full`, `e2e-windows-full`, `e2e-wsl`, `flake-hunt` and `report`.
    - `e2e-wsl` runs on `windows-2025` with WSL1 distros, as in `ci.yml`; no job in any workflow names a self-hosted runner.
    - `test-weekly.yml` defines `flake-review`, `binary-size` and `binary-size-windows` (AC-BUD-16).
    - `release.yml` defines `e2e-gate`, which the publishing job lists in `needs`; it requires every e2e group, the nightly's `int-linux-full`, `int-windows-full`, `systemd-linux`, `offline-guard`, `git-matrix` and `shell-matrix` jobs (DECISIONS 2026-12-22; not `flake-hunt` or `report`) and, for a stable tag, the passing WSL2 record of the tagged commit (`refs/notes/e2e-wsl2`, written by `just win-e2e-wsl2`).
  - **Capabilities.** Every workflow step that runs tests has a `ZOOKEEPR_TEST_CAPS`, and every capability a test can skip for is declared by a job on that test's OS (`docs/testing/E2E.md` §2.7).
  - **No retries.** No nextest profile sets `retries`, and no workflow or `justfile` recipe passes `--retries`.
  - **No 22.04 runner.** No job uses `runs-on: ubuntu-22.04`.
  - **Pinned actions.** Every `uses:` reference is pinned to a 40-hex commit SHA.
  - **Concurrency.** Concurrency uses `cancel-in-progress: true`.
- **Verify:** integration (`actionlint` plus a policy script in CI)
- **Test:** `justfile::ci-lint` (run by `.github/workflows/ci.yml::deny/ci-lint`; rules `e2e-pr-shape`, `changes-gate`, `e2e-nightly-shape`, `e2e-gate`, `test-caps`, `no-retries`)
- **Source:** D18, D18b; PLAN §CI matrix; RS-F16; `docs/testing/E2E.md` §5.1, §5.6, §8.2
- **Milestone:** M0 (existing jobs, `mutants-pr`); M1 (PR int/e2e jobs and `test-policy` with the no-retry and boundary rules, M1.B1); M2 (`e2e-nightly.yml` including `flake-hunt`, `test-weekly.yml`, M2.B1; the `e2e-coverage`/`ui-coverage` lints and the quarantine policy checks in `test-policy`; `mutants-canary`, M2.X2); M3 (`e2e-wsl`, M3.B2); M5 (`e2e-gate`, M5.B6)

#### AC-BUILD-11 — Every CI gate can fail the build
- **Statement:** For each canary branch below, CI ends red at the named step, and a clean branch is green:
  1. an unformatted file → `cargo fmt --check`;
  2. an unused variable → `cargo clippy --locked --workspace --all-targets -- -D warnings`;
  3. a failing `#[test]` → `cargo test --locked --workspace`;
  4. a dependency with a non-allowlisted licence or a git source → `cargo deny check`;
  5. a `Cargo.lock` change without regenerated notices → `just notices-check`;
  6. edited bindings → bindings freshness;
  7. `zookeepr-app` depending on `zookeepr` → boundary checks;
  8. a musl link failure → musl build.
- **Verify:** manual (once at M0.B6, repeated after any `ci.yml` restructuring; checklist = the 8 canaries)
- **Test:** `docs/checklists/release-evidence.md::ci-canaries`
- **Source:** D18; ROADMAP M0.B6 ("a PR violating any check fails")
- **Milestone:** M0

#### AC-BUILD-12 — Linux runtime baseline: glibc 2.35, X11 and Wayland
- **Statement:** In a clean `ubuntu:22.04` container that has only runtime libraries:
  - `zookeepr --version` exits 0 and prints the build version;
  - `objdump -T zookeepr-app` shows no `GLIBC_` symbol version above `2.35`;
  - `zookeepr-app --smoke` exits 0 under Xvfb (X11) and under weston (Wayland) nested in that Xvfb (no display; DECISIONS 2026-12-16).
- **Verify:** integration (CI `smoke-2204`)
- **Test:** `.github/workflows/ci.yml::smoke-2204/version-glibc-smoke`
- **Source:** D3, D18; PLAN §CI matrix; M0.B6, M5.B4
- **Milestone:** M0 (`--version`, glibc), M5 (`--smoke`)

#### AC-BUILD-13 — Windows CI job
- **Statement:** The `windows` job on `windows-2025` runs:
  - `just fetch` (ghostty zip and ConPTY nupkg);
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`;
  - `cargo test --locked --workspace`, including real ConPTY tests through the bundled `conpty.dll`;
  - a release build of both executables.
  
  Every step must pass for the job to be green.
- **Verify:** windows
- **Test:** `.github/workflows/ci.yml::windows`
- **Source:** D17, D18; PLAN §CI matrix
- **Milestone:** M0

#### AC-BUILD-14 — Release profile
- **Statement:**
  - **Flags.** `cargo build --release -v` shows `-C codegen-units=1`, fat LTO (`-C lto` / `-C lto=fat`) and `-C strip=symbols`, and no `-C panic=abort`.
  - **Stripped binaries.** `nm zookeepr` and `nm zookeepr-app` print "no symbols".
  - **Windows CRT.** The Windows builds use `+crt-static` (see AC-BUILD-16).
- **Verify:** integration (CI)
- **Test:** `ci/dist-imports.ps1` (partly: see ci/test-pointer-allow.txt)
- **Source:** D18; PLAN §Toolchain pins
- **Milestone:** M0

#### AC-BUILD-15 — `zookeepr` on Linux is static musl
- **Statement:** The `x86_64-unknown-linux-musl` release `zookeepr`:
  - is reported by `ldd` as "not a dynamic executable";
  - is reported by `file` as statically linked;
  - is at most 11 MB;
  - runs `--version` and the S1 parse test in a clean `ubuntu:22.04` container and in `alpine:3` (no glibc), exiting 0.
- **Verify:** integration (CI); wsl (manual: run in a freshly installed WSL Ubuntu, M0 S1)
- **Test:** `ci/smoke-2204.sh`; `.github/workflows/ci.yml::smoke-2204/cli-needs-no-packages` (partly: see ci/test-pointer-allow.txt)
- **Source:** D13, D16; ROADMAP M0 S1 gate
- **Milestone:** M0

#### AC-BUILD-16 — Windows link mode and no VC runtime
- **Statement:**
  - **Dependents.** For the libghostty-vt link mode chosen in S2, `dumpbin /dependents` on `zookeepr.exe` and `zookeepr-app.exe` lists none of `vcruntime140*.dll`, `msvcp140*.dll`, `ucrtbase.dll` or `api-ms-win-crt-*`. In DLL mode the only non-system DLL listed is `ghostty-vt.dll`.
  - **DLL placement.** That DLL sits beside both executables and in the versioned core dir.
  - **Runtime.** Both executables pass the S1 parse test and the `OSC 7501;?` probe/reply at runtime.
  - **Recorded.** DECISIONS D16 and D55 state the chosen mode.
- **Verify:** windows
- **Test:** `.github/workflows/release.yml::windows/vcruntime-import-check`; `ci/dist-imports.ps1`; `crates/zookeepr-testkit/tests/journeys/e2e_13.rs::e2e_13_conpty_jobs` (partly: see ci/test-pointer-allow.txt)
- **Source:** D16, D55; ROADMAP M0 S2 gate, M5 exit criteria
- **Milestone:** M0 (decision), M5 (release check)

#### AC-BUILD-17 — Windows build driven from WSL with native MSVC
- **Statement:**
  - **Preflight.** `just win-preflight` exits 0 when `cargo`, `rustup` (with `1.100.1-x86_64-pc-windows-msvc`), `just`, `git`, the Windows SDK, `fxc.exe` and `pwsh` 7 all resolve on the Windows side. With `fxc.exe` made unresolvable, it exits non-zero and prints `fxc.exe` as missing.
  - **`just win`.**
    - The Windows clone `C:\dev\zookeepr` (first created with `git clone C:\dev\zookeepr.git C:\dev\zookeepr` from the bare remote `/mnt/c/dev/zookeepr.git`) is checked out at the WSL `HEAD` SHA with `checkout --force <sha>` after a push to that bare remote. Uncommitted changes arrive via the `wip/win-sync` ref.
    - The staged `linux\zookeepr` has the same SHA-256 as the WSL-built musl binary.
    - MSVC builds both executables.
    - The app launches with the dev `ZOOKEEPR_HOME`.
- **Verify:** wsl (manual, needs the Windows host; checklist = the three bullets)
- **Test:** `docs/checklists/release-evidence.md::win-from-wsl`
- **Source:** D17; PLAN §Windows build; RS-F11; M0.B2, M0.B4
- **Milestone:** M0

#### AC-BUILD-18 — `cargo-xwin` is for checks only
- **Statement:** `just win-check` runs `cargo xwin clippy --target x86_64-pc-windows-msvc` and exits 0 on a clean tree. No `justfile` recipe or workflow produces a distributable `.exe` with `cargo xwin build`. Every release `.exe` comes from the `windows-2025` MSVC job.
- **Verify:** integration (policy script in `ci-lint`)
- **Test:** `justfile::ci-lint` (rule `xwin-check-only`)
- **Source:** D17
- **Milestone:** M0

#### AC-BUILD-19 — Release builds contain no test hooks
- **Statement:**
  - **No feature.** `release.yml` builds with `--locked` and without `--features test-hooks`. The resolved feature graph is inspected with the release build's own target and feature flags (`cargo tree -e features -p zookeepr --target x86_64-unknown-linux-musl --locked`, plus the msvc target, with the same `--features`/`--no-default-features` arguments as the release build; `cargo tree` has no release-profile switch) and shows no `test-hooks`. The release binaries are also checked directly (AC-ENV-18).
  - **Smoke.** A release-artifact smoke run in a temp `ZOOKEEPR_HOME` that contains a `<h>/test/http.json` fixture gives Claude and Codex readings with `failure:"unavailable"`, so the fixture data is not served (see AC-USE-43).
  - **Bootstrap ignored.** The same smoke run with a `<h>/test/bootstrap.toml` shows the release launcher passing none of its entries to the daemon (the production env allowlist holds).
  - **Hook names absent.** The direct check on the release binaries (AC-ENV-18, `just no-test-hooks`) reads the single list `ci/test-hook-names.txt` (also read by `release.yml`) and searches for every name in it, including the D18b ones: `test.clock`, `test.release`, `test.screen_dump`, `--e2e-control`, `test/bootstrap.toml`, the `ZOOKEEPR_TEST_*` variables (`CLOCK`, `BOOT_ID_FILE`, `BUILD`, `HOLD`, `CONPTY`, `JOB`, `ENVS`, `HTTP_TIMEOUT_MS`, `INTEROP_LAUNCHER`, `REGISTRY_FILE`, `SPAWN_LOG`, `PROC_ROOT`, `UI_BACKEND`, `UI_REPORT`, …) and the FAULT and HOLD point names (`connect.eperm`, `proto.reject`, `usage.after_provider`, …). A release binary built with `test-hooks` makes the check fail (fixture).
  - **No `ui-test`.** The resolved feature graph (same `cargo tree -e features` invocation) shows no `ui-test` feature, and the release `zookeepr-app` has no `--fixture` option (`zookeepr-app --help` and `strings` contain no `--fixture`).
- **Verify:** integration (release workflow)
- **Test:** `.github/workflows/release.yml::linux/no-test-hooks` (runs `just no-test-hooks`, created in M1.X7 with `ci/test-hook-names.txt`)
- **Source:** D51, D52 (no injectable endpoint in shipped builds)
- **Milestone:** M5

#### AC-BUILD-20 — Fresh-clone Linux build
- **Statement:** In a fresh clone on Fedora 45 WSL and in the CI Ubuntu 22.04 container, `just fetch && cargo build --workspace` exits 0 with no manual step other than the PLAN §Dev setup package installs.
- **Verify:** integration (CI `linux`); manual (Fedora 45 dev box, M0.B1 checklist)
- **Test:** `.github/workflows/ci.yml::linux/fetch` (partly: see ci/test-pointer-allow.txt)
- **Source:** D16; ROADMAP M0 exit criteria; RS-F11
- **Milestone:** M0

#### AC-BUILD-21 — `mutants.toml` scope matches D18a
- **Statement:**
  - **Config.** `.cargo/mutants.toml` exists and parses. It sets `test_tool = "nextest"`, a `timeout_multiplier` greater than 1, and `additional_cargo_test_args = ["--profile=mutants"]` (not `additional_cargo_args`, which cargo-mutants passes to every cargo invocation, where `--profile` would be read as a cargo profile) selecting the nextest profile `mutants`. Every `examine_globs`, `exclude_globs` and `exclude_re` entry has a `#` reason comment.
  - **Exclusions present.** `exclude_globs` covers each D18a out-of-scope category: `crates/ghostty-vt-sys/**` (FFI), `crates/zookeepr-vt/**` (glue), `crates/zookeepr/src/pty/**` and `crates/zookeepr/src/ipc/platform/**` (platform syscalls), `crates/zookeepr-app/src/ui/**` (GPUI rendering), `**/bindings_*.rs` (generated bindings). `exclude_re` is limited to formatting impls and `sys_*` syscall wrappers. Platform-syscall files inside an in-scope directory are excluded by file name, not by narrowing the directory.
  - **Pins.** M0.B10 records `cargo-mutants` 27.1.0 and `cargo-nextest` 0.9.152 in DECISIONS, the `justfile` vars and PLAN's toolchain pins (`cargo install --locked <crate>@=<pin>`).
  - **Examined globs.** `examine_globs` covers the daemon logic including `crates/zookeepr/src/store/**` and `crates/zookeepr/src/env/**`, and the app view models `crates/zookeepr-app/src/vm/*.rs` (`vm/attention.rs`, `vm/reconnect.rs` backoff, `vm/mirror_lru.rs` LRU policy among them).
  - **In-scope modules not excluded.** `cargo mutants --list-files --json` lists every `must_include` path of `ci/mutants-scope.toml` (at least a file from `zookeepr-proto`, the daemon decision modules, usage scheduling, git porcelain parsing, CLI envelope/error mapping and the app's `src/vm/*.rs` view models, as each lands; the `store/` and `env/` files of `zookeepr` are `must_include` too) and none of its `must_exclude` paths. A top-level module of an in-scope crate that is in neither list fails the check, and so does a `vm/` file with a `use gpui` line.
  - **Negative fixtures.** `ci/mutants-fixtures/scope/drops-exclusion.toml` (the `pty/**` exclusion removed) and `ci/mutants-fixtures/scope/excludes-logic.toml` (adds `crates/zookeepr-proto/**`) each make the check exit non-zero and name the missing exclusion or the wrongly excluded path.
- **Verify:** integration (CI)
- **Test:** `justfile::mutants-scope-check`; `ci/tests/mutants_scope.sh` (negative fixtures); `ci/mutants-scope-check.py`; `ci/check-mutants-skips.sh` (partly: see ci/test-pointer-allow.txt)
- **Source:** D18a; PLAN §Mutation testing; M0.B10 (config, exclusions, pins); M2.X2 (scope check)
- **Milestone:** M0 (config, pins, exclusions; M0.B10); M2 (scope check and negative fixtures, M2.X2); the manifest grows with each logic module

#### AC-BUILD-22 — The PR job fails on a seeded missed mutant
- **Statement:**
  - **Canary.** The test builds a temporary git repository from `ci/mutants-fixture/` (a one-crate workspace with the same `.cargo/mutants.toml` shape and nextest profile), commits it as `main`, then creates branches from `ci/mutants-fixture/patches/`:
    - `canary/untested` adds `pub fn clamp_port(p: u32) -> u16` and no test. `ci/mutants-gate.sh pr <(git diff main...)` exits non-zero and its output names a missed `clamp_port` mutant (for example `replace clamp_port -> u16 with 0`).
    - `canary/tested` adds the same function with a test asserting exact results for 0, 1, 65535, 65536 and `u32::MAX`. The gate exits 0 and `mutants.out/missed.txt` is empty.
    - `canary/docs-only` changes only a Markdown file. No mutants are generated and the gate exits 0.
  - **Job shape.** `ci.yml` job `mutants-pr` runs only on a pull request that is ready for review, checks out with `fetch-depth: 0`, runs the same gate script with the diff of `ci/mutants-critical-diff.sh` against the pull request's base commit (the modules of `ci/mutants-critical.txt`, DECISIONS 2026-12-25), and has no `continue-on-error`.
- **Verify:** integration (CI)
- **Test:** `justfile::ci-lint` (rule `mutants-pr-shape`); `ci/mutants-canary.sh`; `ci/tests/mutants_pr_lint.sh` (partly: see ci/test-pointer-allow.txt)
- **Source:** D18a (a missed mutant in changed code of a critical module fails the PR job); PLAN §CI matrix; M0.B10 (`mutants-pr` job and gate); M2.X2 (canary)
- **Milestone:** M0 (the `mutants-pr` job shape); M2 (the canary, M2.X2)

#### AC-BUILD-23 — A timeout counts as caught
- **Statement:**
  - **Outcome matrix.** With the canned `outcomes.json` files in `ci/mutants-fixtures/outcomes/`:
    - caught only: the gate (`pr`) exits 0;
    - caught plus timeout, no missed (cargo-mutants exits 3): the gate exits 0, and the report counts the timeout in the caught side of the ratio;
    - timeout plus missed (cargo-mutants exits 2): the gate exits non-zero;
    - unviable only: the gate exits 0, and the report excludes them from the ratio.
  - **Real run.** Branch `canary/hang` (from `patches/hang.patch`) adds `pub fn count_down(mut n: u32) -> u32 { let mut steps = 0; while n > 0 { n -= 1; steps += 1; } steps }` with a test `count_down(3) == 3`. Run with `CARGO_MUTANTS_MINIMUM_TEST_TIMEOUT=5`, its `n -= 1` → `n /= 1` mutant hangs: `mutants.out/timeout.txt` is non-empty, cargo-mutants exits 3, the gate exits 0, and the report shows 100 %.
- **Verify:** unit (script matrix); integration (CI, real run)
- **Test:** `ci/tests/mutants_gate.sh`; `ci/tests/mutants_report.sh`; `ci/mutants-canary.sh`; `.github/workflows/mutants-weekly.yml::mutants-canary/mutants-canary` (partly: see ci/test-pointer-allow.txt)
- **Source:** D18a ("a *timeout* counts as caught"); PLAN §Mutation testing (gate exit rules); M2.X2
- **Milestone:** M2

#### AC-BUILD-24 — Every `#[mutants::skip]` carries a reason
- **Statement:** `just mutants-skips-check` scans `crates/**/*.rs` for `mutants::skip` and `mutants::exclude_re` (outer, inner `#![…]` and inside `cfg_attr`) and passes only when the line directly above each is `// mutants: <reason>` with a reason of at least 10 characters. It also fails on any `exclude_globs`/`exclude_re` entry in `.cargo/mutants.toml` without a `#` reason. With the fixtures in `ci/mutants-fixtures/skips/`:
  - `bare.rs` (no comment), `empty_reason.rs` (`// mutants:` with nothing after it), `short_reason.rs` (`// mutants: x`) and `blank_line_between.rs` (a blank line between comment and attribute) each exit non-zero and name `file:line`;
  - `ok.rs`, `ok_cfg_attr.rs` and `ok_inner.rs` exit 0.
  The report lists each skip with its `file:line` and reason text.
- **Verify:** unit (script, fixtures); integration (CI on the real tree)
- **Test:** `ci/tests/mutants_skips.sh`; `.github/workflows/ci.yml::mutants-pr-checks/mutants checks` (partly: see ci/test-pointer-allow.txt)
- **Source:** D18a ("only with `#[mutants::skip]` plus a one-line reason comment, and every skip is listed in the report"); M2.X2
- **Milestone:** M2 (until then skips are reviewed by hand)

#### AC-BUILD-25 — The weekly report computes the caught ratio and gates the release at 90 %
- **Statement:**
  - **Ratio.** `ci/mutants-report.sh` merges the `outcomes.json` of every shard directory it is given and computes `(caught + timeout) / (caught + timeout + missed)`; unviable mutants are excluded and zero mutants gives n/a and passes, except with `--full-tree N` (the N shards of a weekly run): then it also fails unless there are N shard directories of one run, each with a readable result whose baseline succeeded and with a result for every mutant of its `plan.json`; it judges the critical modules and the week's part of the others apart, each must hold a judged mutant and reach 90 %, and the part must do so by three standard deviations of a sample of its size (DECISIONS 2026-12-27). It exits non-zero when the ratio is below 90 %, checked as `100 × (caught + timeout) ≥ 90 × (caught + timeout + missed)`. Canned cases: 90 caught + 10 missed passes; 89 + 11 fails; 80 caught + 10 timeout + 10 missed passes; 88 caught + 1 timeout + 11 missed fails; adding 500 unviable changes neither result; two shards of 50/0 and 39/11 (caught/missed) merge to 89 % and fail.
  - **Outputs.** It writes `report.md` and `report.html` with the totals, the ratio, a per-file table, every missed mutant with its diff file, and every skip with `file:line` and reason.
  - **Weekly shape.** `mutants-weekly.yml` has `schedule` and `workflow_dispatch`, a shard matrix whose `--shard k/N` denominator equals the matrix size with identical arguments in every shard and one `--part` for all, `ci/mutants-plan.py` giving the shards every mutant of `ci/mutants-critical.txt` and `ci/mutants-weekly.txt` and a third of the others, another each week, none twice and none lost, `fail-fast: false`, artifact upload with `if: always()`, and a `report` job (`needs: shard`, `if: always()`) that uploads `mutants-report` and appends `report.md` to the job summary.
  - **Release gate.** `release.yml` has a `mutation-gate` job that the publishing job needs; it uses a weekly or dispatched run whose every shard job succeeded, the newest of the tagged commit, or else the last one of an ancestor, if its report is green and it is at most 10 days old (DECISIONS 2026-12-25), judges its shards with `--full-tree` and fails below 90 %. A shard with missed mutants succeeds: the ratio judges them.
- **Verify:** unit (script matrix); integration (workflow lint); manual (first dispatch recorded in `docs/mutation-baseline.md`)
- **Test:** `ci/tests/mutants_report.sh`; `ci/mutants-plan.py` (`--selftest`); `ci/tests/mutants_cargo.sh`; `justfile::ci-lint` (rules `mutants-weekly-shape`, `release-mutation-gate`); `.github/workflows/mutants-weekly.yml::report`; `.github/workflows/release.yml::mutation-gate`
- **Source:** D18a ("a weekly full run on `main` (sharded) keeps the caught ratio … at or above 90 %, published as a report"); PLAN §Mutation testing; M2.X2, M5.X6
- **Milestone:** M2 (report and full run, M2.X2), M5 (release gate, M5.X6)

#### AC-BUILD-26 — The mutation test filter excludes e2e and UI pixel suites
- **Statement:**
  - **Profile.** `.config/nextest.toml` defines `[profile.mutants]` with `fail-fast = true` and a `default-filter` that admits unit tests (`kind(lib)`, `kind(bin)`) and integration targets named `fast_*` only.
  - **Fixture.** In `ci/mutants-fixture/` the targets `tests/fast_codec.rs`, `tests/e2e_survive.rs`, `tests/pty_probe.rs` and `tests/ui/main.rs` (`required-features = ["ui-test"]`) exist. `cargo nextest list --profile mutants --message-format json` lists the `src/` unit tests and `fast_codec`, and none of the other three. The default profile lists all four.
  - **Real tree.** On the workspace, every binary in that listing is a lib or bin unit-test binary or a target named `fast_*`; no e2e, real-PTY, git/worktree integration, `perf_budgets`, `windows_security` or `ui` target appears. `additional_cargo_test_args` never enables `test-hooks` or `ui-test`.
  - **Speed.** The profile's suite (build excluded) finishes in at most 60 s on `ubuntu-24.04` (target 15 s); the check prints the time and fails above the limit.
- **Verify:** integration (CI)
- **Test:** `justfile::mutants-filter-check`; `ci/tests/mutants_filter.sh` (fixture); `ci/mutants-filter-check.sh`; `.github/workflows/ci.yml::mutants-pr-checks/mutants checks` (partly: see ci/test-pointer-allow.txt)
- **Source:** D18a (UI pixel tests cover rendering; mutants run only the fast suites); PLAN §Mutation testing; M0.B10 (profile), M2.X2 (filter check)
- **Milestone:** M2 (the profile itself ships in M0.B10; the filter check is M2.X2)

#### AC-BUILD-27 — Git hooks run the CI checks before a commit and a push
- **Statement:**
  - **Installed.** `just hooks`, `just install-tools`, `ci/agent.sh new` and, in a checkout where `core.hooksPath` is unset, any other recipe set `core.hooksPath` to `.githooks`.
  - **pre-commit** (and **pre-merge-commit**). In a repository with the hooks, each of these stops `git commit` (or a non-conflicting `git merge`) with a message naming it: a staged misformatted Rust file (`cargo fmt --all -- --check`), a Rust file over 32 KB (`ci/file-size-check.py`), a byte-exact (`-text`) file that had CRs at `HEAD` and has none staged, an AC id defined twice (`ci/ac-ids-check.py`, also when each of the two merged branches adds it to a different file); a staged workflow, action or justfile change also runs `just ci-lint`. The same holds in a linked worktree.
  - **pre-push.** `git push` runs `just precheck` (fmt, file sizes, AC ids, `ci-lint` with actionlint and shellcheck required, `ci/test-policy.py`, `agent-docs`, `e2e-coverage`, `ui-coverage`, `licenses-check`, the boundary rules, `mutants-scope-check`, `notices-check`, Linux clippy with all features and `just win-check`) and does not push when it fails. The outgoing commit must be checked out with no tracked changes. Annotated tags resolve to their commit. A push of deletions only runs nothing.
  - **Dogfooding.** No command a hook runs sees a `ZOOKEEPR_*` variable of the environment git was started in, nor `ZOOKEEPR_BIN_DIR` on `PATH`.
  - **Escape hatch.** `SKIP_ZK_HOOKS=1` skips a hook and says so.
- **Verify:** integration (CI script); manual (a Windows-only clippy error stops a push, recorded in the PR)
- **Test:** `ci/tests/hooks.sh` (run by `.github/workflows/ci.yml::test-policy/git hooks`)
- **Source:** Agent decisions 2026-12-21 (commit rules); docs/RULES.md
- **Milestone:** M5

#### AC-BUILD-28 — Every AC id is defined once
- **Statement:** `just ac-ids` fails, naming each `path:line`, when an `AC-<AREA>-<nn>` is defined by more than one table row (`| AC-…`) or heading (`#### AC-…`) across `docs/acceptance/*.md` and `docs/ui/ACCEPTANCE.md`, and passes on the tree. `just ac-next <AREA>` prints one above the highest id of the area defined in the checkout or on any local or remote-tracking branch, and names the branches that already claim ids above the checkout's own.
- **Verify:** integration (CI script)
- **Test:** `justfile::ac-ids` (`ci/ac-ids-check.py --selftest` first; run by `.github/workflows/ci.yml::test-policy/ac-ids`)
- **Source:** Agent decisions 2026-12-21 (commit rules); docs/RULES.md `ac-id-duplicate`
- **Milestone:** M5

#### AC-BUILD-29 — Recurring CI failure classes open an issue
- **Statement:**
  - **Classes.** `ci/ci-failures.py` gives every failed job of the last N runs of a workflow its classes: by failed step name where it says what broke (`fmt` → `rustfmt`, `clippy` in a Windows job → `clippy-windows`, …), else from the job log (`test:<name>` from nextest `FAIL` lines or the panicking file, `missed-mutants`, `compile[-windows]`, the checkers' messages), skipping steps that only repeat other jobs. A class counts once per run, even across jobs and shards.
  - **Recurring.** A class seen in 2 or more runs is flagged unless a row of `docs/RULES.md` names it (globs allowed) with an enforcer, or it has stopped: 15 green runs since its last failure. `infra:*` is never flagged. `just ci-failures [N]` prints the table.
  - **Issues.** `ci-failures.yml` runs weekly and after a failed `ci.yml` push run on `main`, with top-level `permissions: {}` and a single job holding exactly `contents: read`, `actions: read` and `issues: write`. It opens an issue `recurring CI failure: <class>` per flagged class or updates its own open issue, linking to the job logs without repeating them. It closes its issue when the class stops or gets an enforcer, and leaves one closed by hand closed until the class fails again.
- **Verify:** integration (CI script, `ci-lint`)
- **Test:** `ci/ci-failures.py --selftest` (run by `.github/workflows/ci.yml::test-policy/ci-failures selftest` and by `ci-failures.yml`); `justfile::ci-lint` (rule `ci-failures-shape`)
- **Source:** Agent decisions 2026-12-21 (commit rules); docs/RULES.md
- **Milestone:** M5

#### AC-BUILD-30 — Short release notes, one line per change
- **Statement:**
  - **Lines.** Each `changes/<name>.md` holds one line of at most 160 characters starting with `New:`, `Changed:`, `Fixed:` or `Internal:`. A pull request that changes product code (`crates/*/src` except the testkit, `dist/`) without adding or changing one, or adding the release section that collects them, fails; deleting one or editing an older section is not enough.
  - **Release.** `collect` turns the lines into the version's section of `CHANGELOG.md`, grouped by kind and without the internal ones, and deletes the files; with an invalid file in `changes/` it changes nothing. The section starts with `### In short`, one to six bullets written by hand; `ci/release-notes.sh` fails without it.
- **Verify:** integration (CI script)
- **Test:** `ci/release-changes.py --selftest` (run by `.github/workflows/ci.yml::test-policy/changelog tool`); `.github/workflows/ci.yml::changes/changelog lines`
- **Source:** User decisions 2026-12-22; docs/RULES.md
- **Milestone:** M5

---

## PKG — artifacts, installers, autostart and icons (D55, D12, D28a)

#### AC-PKG-01 — Windows zip contents
- **Statement:** `zookeepr-<ver>-windows-x86_64.zip` contains exactly these entries (relative to its single top-level folder if it has one):
  - `zookeepr-app.exe`;
  - `zookeepr.exe`;
  - `ghostty-vt.dll`, if and only if D16 chose DLL mode;
  - `conpty\conpty.dll`;
  - `conpty\x64\OpenConsole.exe`;
  - `linux\zookeepr`;
  - `icons\zookeepr.ico` (frames 16–256, the "On the terminal" mark);
  - `icons\tray-dark.png` and `icons\tray-light.png` (the Huddle mark, 16, 20, 24 and 32 px images, the raster sizes of AC-TRAY-11);
  - `icons\zookeepr-toast.png`;
  - `install.ps1`;
  - `LICENSE`;
  - `THIRD-PARTY-NOTICES`;
  - `licenses\…`.
  
  Nothing else is in the zip.
- **Verify:** integration (release workflow)
- **Test:** `.github/workflows/release.yml::windows/zip-manifest`
- **Source:** D55, D28a; PLAN §Release artifacts
- **Milestone:** M5

#### AC-PKG-02 — The zip's Linux binary is the Linux job's artifact
- **Statement:** `linux\zookeepr` in the zip has the same SHA-256 as the musl `zookeepr` produced by the release Linux job, and it passes AC-BUILD-15.
- **Verify:** integration (release workflow)
- **Test:** `.github/workflows/release.yml::windows/linux-binary-identical`
- **Source:** D55, D13
- **Milestone:** M5

#### AC-PKG-03 — Bundled ConPTY matches its pin
- **Statement:** The SHA-256 of `conpty\conpty.dll` and `conpty\x64\OpenConsole.exe` equals the files inside the ConPTY nupkg pinned in the `justfile` (version recorded in D20).
- **Verify:** integration (release workflow)
- **Test:** `.github/workflows/release.yml::windows/conpty-hashes`
- **Source:** D55, D20
- **Milestone:** M5

#### AC-PKG-04 — Linux tarball contents
- **Statement:** `zookeepr-<ver>-linux-x86_64.tar.gz` contains these entries:
  - `bin/zookeepr-app` (glibc);
  - `bin/zookeepr` (musl, static);
  - `share/applications/zookeepr.desktop`;
  - `share/icons/hicolor/{16x16,24x24,32x32,48x48,64x64,128x128,256x256}/apps/zookeepr.png`;
  - `share/icons/hicolor/scalable/apps/zookeepr.svg`;
  - `install.sh`;
  - `LICENSE`;
  - `THIRD-PARTY-NOTICES`;
  - `licenses/…`.
  
  Both binaries are mode `0755`.
- **Verify:** integration (release workflow)
- **Test:** `.github/workflows/release.yml::linux/tarball-manifest`
- **Source:** D55, D28a; PLAN §Release artifacts
- **Milestone:** M5

#### AC-PKG-05 — `SHA256SUMS`
- **Statement:** `SHA256SUMS` has exactly one line per other published asset (the two archives, `install.ps1` and `install.sh`), and `sha256sum -c SHA256SUMS` passes against the release assets.
- **Verify:** integration (release workflow)
- **Test:** `.github/workflows/release.yml::publish/sha256sums-verify`
- **Source:** D55, User decisions 2026-12-20; ROADMAP M5 exit criteria
- **Milestone:** M5

#### AC-PKG-06 — Tag-driven release, gated by smoke tests
- **Statement:**
  - **Publishing.** Pushing tag `v0.1.0` publishes a GitHub Release with exactly `zookeepr-0.1.0-windows-x86_64.zip`, `zookeepr-0.1.0-linux-x86_64.tar.gz`, `install.ps1`, `install.sh` and `SHA256SUMS`, marked latest (never prerelease, alphas included), so `…/releases/latest/download/<asset>` names it. The body is the `0.1.0` section of `CHANGELOG.md` (AC-BUILD-30), the install requirements and one line on the tests: a link to the run, and for a pre-release without a WSL2 record what was not covered. The full test report stays an artifact of the run.
  - **Gating.** If any smoke step fails (`--version`: `zookeepr <ver>+<hash8>` (AC-CLI-15) and `zookeepr-app <ver>`, with `<ver>` the tag's version; `--smoke`, the `vcruntime140` import check, AC-PKG-01/04 manifests, the one-line install of AC-PKG-28), no release is created.
  - **Secrets.** The workflow uses no secret other than `GITHUB_TOKEN`, so v1 ships unsigned.
- **Verify:** integration (release workflow on a throwaway tag `v0.0.0-rc.test` in a fork); manual (the first real tag)
- **Test:** `.github/workflows/release.yml`; `.github/workflows/release.yml::publish/sha256sums-verify`; `.github/workflows/release.yml::windows/version-smoke`; `ci/smoke-2204.sh`; `.github/workflows/release.yml::windows/ui-smoke`; `.github/workflows/release.yml::windows/vcruntime-import-check`; `.github/workflows/release.yml::windows/zip-manifest`; `.github/workflows/release.yml::linux/tarball-manifest`; `.github/workflows/release.yml::windows/one-line-install` (partly: see ci/test-pointer-allow.txt)
- **Source:** D55, D18, User decisions 2026-12-20 (five assets, marked latest); ROADMAP M5 exit criteria
- **Milestone:** M5

#### AC-PKG-07 — `install.ps1` refuses a tampered archive
- **Statement:** With one byte of the zip flipped, `install.ps1` exits non-zero with a message containing "SHA256". `%LOCALAPPDATA%\Programs\zookeepr` stays absent (or unchanged on an upgrade), and no shortcut is created.
- **Verify:** windows (Pester on the runner)
- **Test:** `dist/tests/install_ps1.Tests.ps1::rejects_checksum_mismatch`
- **Source:** D55; M5.B2
- **Milestone:** M5

#### AC-PKG-08 — Per-user install layout
- **Statement:** A non-elevated `install.ps1` run:
  - expands the zip to `%LOCALAPPDATA%\Programs\zookeepr`, with the contents of AC-PKG-01 and `install-options.json` (the Start-menu folder and registry root it used, and whether `-NoPath` was given, for an update; AC-PKG-31);
  - writes nothing under `HKLM`, `%ProgramFiles%` or `%SystemRoot%`;
  - writes no file outside `%LOCALAPPDATA%\Programs\zookeepr`, the Start-menu shortcut and `HKCU\Environment` (AC-PKG-12).
  
  It then launches `zookeepr-app.exe`. An elevated run (without `ZOOKEEPR_ALLOW_ELEVATED=1`) installs the same way but launches nothing and says to start zookeepr from the Start menu: an app it started would be elevated too, and its core refuses that (AC-SEC-09).
- **Verify:** windows (Pester with a before/after snapshot of those roots)
- **Test:** `dist/tests/install_ps1.Tests.ps1::per_user_layout_only`
- **Source:** D55; PLAN §Release artifacts
- **Milestone:** M5

#### AC-PKG-09 — Start-menu shortcut carries the AUMID
- **Statement:** After install:
  - `%APPDATA%\Microsoft\Windows\Start Menu\Programs\zookeepr.lnk` targets `%LOCALAPPDATA%\Programs\zookeepr\zookeepr-app.exe`;
  - its icon is the "On the terminal" mark;
  - `Get-StartApps zookeepr` returns `AppID` = `zookeepr.app`, the same constant the app passes to `SetCurrentProcessExplicitAppUserModelID`.
- **Verify:** windows (Pester)
- **Test:** `dist/tests/install_ps1.Tests.ps1::start_menu_shortcut_aumid`
- **Source:** D30, D12, D28a; PLAN §Attention and notifications; M5.B2
- **Milestone:** M5

#### AC-PKG-10 — Toasts use the Huddle mark
- **Statement:** The toast identity follows D28a's conditional route, and the payload follows the UI template (`docs/ui/ui-spec.toml` `[copy]`: title `toast_title_blocked` = `{worktree} waits for you`, attribution `toast_attribution` = `{harness} · {project} · {env}`).
  - **Windows route.** A verified registry AUMID `IconUri` (Huddle) is used first; the toast then carries no `appLogoOverride`. If `IconUri` cannot be verified, the toast carries `appLogoOverride` pointing at `icons\zookeepr-toast.png`. A unit test asserts the selected route for both injected registry states. On a clean Windows 11 VM after install, the toast shows the Huddle image and the app name "zookeepr" from the AUMID shortcut, and the Start-menu shortcut keeps the "On the terminal" icon.
  - **Linux route.** The `org.freedesktop.Notifications` `Notify` call carries the Huddle icon as `app_icon` (not `image-data`), with the template's title and attribution.
- **Verify:** unit (Windows route selection, injected registry facts); manual (checklist: install → spawn a blocking agent → close window to tray → toast shows Huddle image and name "zookeepr"; status `human-pending` until recorded); integration (Linux: a D-Bus mock records `app_icon`, summary and body)
- **Test:** `crates/zookeepr-app/src/vm/attention.rs::tests::ac_tray_19_windows_toast_route_iconuri_then_override`; `crates/zookeepr-app/tests/notify_dbus.rs::ac_tray_15_18_21_tray_only_toast_and_click_open_the_exact_tab`; `crates/zookeepr-app/src/vm/attention_tests.rs::ac_tray_19_windows_toast_route_iconuri_then_override`; `crates/zookeepr-app/src/vm/toast.rs::toast_xml_escapes_and_follows_the_route`; `crates/zookeepr-app/src/vm/attention_tests.rs::ac_tray_17_payloads_follow_the_copy_templates` (partly: see ci/test-pointer-allow.txt)
- **Source:** D28a, D30; PLAN Risk 0c
- **Milestone:** M5

#### AC-PKG-11 — Install refuses while the app runs, but not while a core runs
- **Statement:**
  - **App running.** While `zookeepr-app.exe` from the install dir is running, an install exits non-zero with a message naming the running app and changes no file. `-Uninstall` stops the app instead (it asks first when someone can answer, and a No changes nothing; AC-PKG-13).
  - **Core running.** While only a native core runs from `%LOCALAPPDATA%\zookeepr\core\<ver>-<hash8>\` with live terminals, the install succeeds. The core's pid is unchanged afterwards and its terminals are still live.
- **Verify:** windows (Pester)
- **Test:** `dist/tests/install_ps1.Tests.ps1::refuses_while_app_running_tolerates_core`
- **Source:** D55, D11, User decisions 2026-12-20 (uninstall stops the app); M5.B2; ROADMAP M5 exit criteria
- **Milestone:** M5

#### AC-PKG-12 — One entry on the user's PATH, or none (Windows)
- **Statement:**
  - **Default.** After an install, `HKCU\Environment\Path` is what it was plus the install dir, exactly once, even after two runs or where another spelling of it is there. Its type, unexpanded variables and every other entry stay, also in a value of more than 1024 characters. `-AddToPath` is accepted and changes nothing about this.
  - **The way out.** With `-NoPath` the entry is not added, and one of an install before is removed.
  - **Update.** An update from the app keeps `-NoPath`; an install that does not say (before 0.1.0-alpha.8) gets the entry.
  - **Uninstall.** Uninstall removes that entry and leaves the value as it was before.
- **Verify:** windows (Pester)
- **Test:** `dist/tests/install_ps1.Tests.ps1::path_gets_one_entry_or_none`; `dist/tests/install_ps1.Tests.ps1::update_waits_for_the_app_and_starts_it_again`
- **Source:** D55, user 2026-12-28; PLAN §Release artifacts
- **Milestone:** M5

#### AC-PKG-13 — Uninstall and `-Purge`
- **Statement:**
  - **Instance.** Every step targets the installed instance: `ZOOKEEPR_HOME`, `ZOOKEEPR_STATE_DIR`, `ZOOKEEPR_ALLOW_REAL_HOME` and `ZOOKEEPR_ALLOW_NETWORK` as the user's environment in the registry sets them (what the Start-menu shortcut starts with), never as `install.ps1`'s own environment does (Agent decisions 2026-12-21).
  - **Stop and clean up.** `install.ps1 -Uninstall` (what the Installed apps entry runs, AC-PKG-27) first stops `zookeepr-app.exe` from the install dir (AC-PKG-11), then runs `zookeepr.exe core stop` and `zookeepr.exe agent hooks remove`, then, in each WSL distro `wsl.exe -l -q` lists, a bounded `/bin/sh` script that runs the same two through the instance root's `bin/zookeepr` when it exists (root `.local/share/zookeepr`, or `.zookeepr-home/<hash8>` with `ZOOKEEPR_HOME` exported for an isolated `ZOOKEEPR_HOME`).
  - **Uninstall.** It then removes:
    - the install dir;
    - the Start-menu shortcut;
    - the Installed apps entry;
    - the `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `zookeepr`;
    - its own PATH entry.
    
    It keeps `%APPDATA%\zookeepr` and `%LOCALAPPDATA%\zookeepr`.
  - **Purge.** Interactive, it then asks "Also delete settings and history? [y/N]" (No by default; `-Quiet` and runs without a console never ask). Yes, or `-Purge`, removes both data directories as well (and the instance's `ZOOKEEPR_STATE_DIR`; for an isolated instance its `ZOOKEEPR_HOME` instead of both), of a folder that `ZOOKEEPR_HOME`, `ZOOKEEPR_STATE_DIR` or a link puts elsewhere only what has a name of zookeepr's (AC-SSH-85), and runs the script's purge in each distro whose core it found.
  - **Hooks command.** `zookeepr agent hooks remove` removes the instance's whole agent setup: our session hooks from its harness config dirs (an isolated instance's `<h>/providers/<harness>`) and the skills the user did not edit, and the record of it (`setup.json`), so a reinstall asks again (User decisions 2026-12-22, AC-SKILL-27). It keeps everything else in the files, names each dir it changed, could not change or left to another instance (which dirs: AC-RESUME-36) and starts no daemon; a file it cannot change makes it exit 1.
- **Verify:** windows (Pester, a stub `wsl.exe`); unit; integration
- **Test:** `dist/tests/install_ps1.Tests.ps1::uninstall_keeps_data_unless_purge`; `crates/zookeepr/src/agent/hooks/tests.rs::the_removal_report_names_what_was_removed_and_fails_on_a_file_it_could_not_change`; `crates/zookeepr/tests/fast_cli.rs::fast_cli_agent_hooks_remove_takes_out_only_ours`
- **Source:** D55, D12, D41, User decisions 2026-12-20; ROADMAP M5 exit criteria
- **Milestone:** M5

#### AC-PKG-14 — `install.sh` layout and desktop entry
- **Statement:** As a non-root user in a clean `ubuntu:22.04` container, `install.sh`:
  - verifies `SHA256SUMS`; a tampered tarball exits non-zero and installs nothing;
  - installs to `~/.local/share/zookeepr`;
  - writes `~/.local/share/applications/zookeepr.desktop`, which passes `desktop-file-validate` and has `Exec=` with the absolute path of `zookeepr-app`, `Icon=zookeepr` and `Terminal=false`;
  - installs the hicolor icons under `~/.local/share/icons/hicolor/`.
  
  No file outside `~/.local/share` changes but the links of AC-PKG-15, including `~/.bashrc` and `~/.profile`, and `sudo` is never invoked.
- **Verify:** integration (container script)
- **Test:** `dist/tests/install_sh.sh::case_layout_desktop_entry_no_outside_writes`; `dist/tests/install_sh.sh::case_rejects_checksum_mismatch`; `.github/workflows/ci.yml::test-policy/install.sh` (partly: see ci/test-pointer-allow.txt)
- **Source:** D55, D3; PLAN §Release artifacts; M5.B2
- **Milestone:** M5

#### AC-PKG-15 — The commands are linked into `~/.local/bin`
- **Statement:**
  - **Default.** `~/.local/bin/zookeepr` and `~/.local/bin/zookeepr-app` are symlinks to the installed binaries; the folder is made where it is missing. Running the install twice is idempotent, and `--global` is accepted and changes nothing about this. A foreign file at such a path stays, and the installer says so.
  - **The way out.** With `--no-link` no link is made, and ours of an install before are removed. An update from the app keeps that; an install that never said it gets the links.
  - **Notice.** Where the shell does not look in `~/.local/bin`, the installer prints the line to add and the file it goes into (bash, zsh, fish, else `~/.profile`), and changes no such file. Where a login shell looks there now that the folder exists, it says that signing in again is enough.
  - **Uninstall.** Uninstall removes those links only if they still point into `~/.local/share/zookeepr`; a foreign file at that path is left untouched.
- **Verify:** integration
- **Test:** `dist/tests/install_sh.sh::case_links_by_default`; `dist/tests/install_sh.sh::case_no_link_is_remembered`; `dist/tests/install_sh.sh::case_says_where_the_shell_does_not_look`
- **Source:** D55, user 2026-12-28; PLAN §Release artifacts
- **Milestone:** M5

#### AC-PKG-16 — Window identity matches the desktop entry
- **Statement:** Under Xvfb, `xprop WM_CLASS` of the app window reports class `zookeepr`. Under weston, the Wayland `app_id` is `zookeepr`. Both equal the desktop file id `zookeepr.desktop`, so docks show the installed icon.
- **Verify:** integration (headless X11 and weston in `smoke-2204`)
- **Test:** `crates/zookeepr-app/tests/smoke_identity.rs::wm_class_and_app_id_match_desktop_id`
- **Source:** D55, D28a
- **Milestone:** M5

#### AC-PKG-17 — Start at login on Windows (HKCU Run)
- **Statement:**
  - **Registration.** With `app.start_at_login = true` (the default is `false`, DECISIONS 2026-12-29), app start writes `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `zookeepr` = `"<abs path of the running zookeepr-app.exe>" --background`. A stale value that points elsewhere is rewritten.
  - **Toggle off.** Setting the key to `false` and running "Reload config" deletes the value.
  - **Toggle on.** Setting it back to `true` recreates the value.
- **Verify:** unit (registration logic against an injected registry store); windows (Pester on the ephemeral runner)
- **Test:** `crates/zookeepr-app/src/vm/autostart.rs::windows_run_value_reconciled`; `crates/zookeepr-app/src/vm/autostart.rs::location_follows_isolation_and_xdg`; `crates/zookeepr-app/tests/tray_lifecycle.rs::login_launch_is_tray_only`; `crates/zookeepr-app/src/ui/window/tests.rs::applied_reloads_run_the_hook_and_failed_ones_do_not` (partly: see ci/test-pointer-allow.txt)
- **Source:** D12; PLAN §Tray and login lifecycle; M1.U24
- **Milestone:** M1

#### AC-PKG-18 — Start at login on Linux (XDG autostart)
- **Statement:**
  - **Registration.** With `app.start_at_login = true`, app start writes `$XDG_CONFIG_HOME/autostart/zookeepr.desktop` (default `~/.config/autostart/`), containing `Exec=<abs zookeepr-app> --background`, `X-GNOME-Autostart-enabled=true` and `X-Zookeepr-Managed=true`, and no `Hidden=true`.
  - **Toggle off.** Setting the key to false deletes the file.
  - **Folder.** An entry whose folder the app made says so (`X-Zookeepr-Made-Folder=true`); `install.sh --uninstall` then removes that folder too when it is empty, and no other.
  - **User's own file.** A file at that path without the marker is never overwritten or deleted, and the app logs a warning.
- **Verify:** unit; integration
- **Test:** `crates/zookeepr-app/tests/autostart.rs::toggle_creates_and_removes_file`; `crates/zookeepr-app/src/vm/autostart.rs::xdg_autostart_marker_managed`; `crates/zookeepr-app/src/vm/autostart.rs::location_follows_isolation_and_xdg`; `crates/zookeepr-app/src/vm/autostart.rs::the_entry_says_who_made_its_folder`; `dist/tests/install_sh.sh::case_purge_and_autostart`; `crates/zookeepr-app/tests/tray_lifecycle.rs::login_launch_is_tray_only` (partly: see ci/test-pointer-allow.txt)
- **Source:** D12; PLAN §Tray and login lifecycle; M1.U24
- **Milestone:** M1

#### AC-PKG-19 — Autostart respects isolation
- **Statement:** With `ZOOKEEPR_HOME=<h>`, registration goes only to `<h>/autostart/`. A sentinel run that toggles `app.start_at_login` leaves the real `~/.config/autostart` (fingerprinted, read-only) unchanged. On Windows, the real `HKCU\…\Run` value set is unchanged.
- **Verify:** integration; windows
- **Test:** `crates/zookeepr-app/tests/autostart.rs::isolated_home_never_registers_real_autostart`
- **Source:** D52, D12; RA-F18, RS-F17
- **Milestone:** M1

#### AC-PKG-20 — The background launch is tray-only
- **Statement:**
  - **Tray-only.** `zookeepr-app --background` creates zero top-level windows and registers a tray icon. On Linux under Xvfb, `xdotool search --pid` finds no window, and the StatusNotifierItem appears on a D-Bus mock watcher. On Windows, `EnumWindows` finds no visible window for the pid.
  - **Normal launch.** A launch without `--background` opens a window.
- **Verify:** integration; windows
- **Test:** `crates/zookeepr-testkit/tests/journeys/e2e_05.rs::e2e_05_reboot_tray_only_resume`; `crates/zookeepr-app/tests/tray_windows.rs::close_keeps_the_app_in_the_tray_and_open_restores_it` (partly: see ci/test-pointer-allow.txt)
- **Source:** D12; PLAN §Tray and login lifecycle
- **Milestone:** M1

#### AC-PKG-21 — Login really starts the app in the tray
- **Statement:** On a clean Windows 11 VM and on Ubuntu 22.04 GNOME, signing out and back in starts `zookeepr-app` with its tray icon and no window. After the setting is disabled, the next login starts nothing.
- **Verify:** manual (checklist: install → sign out → sign in → tray icon, no window → disable → sign out/in → no process)
- **Test:** `docs/checklists/release-evidence.md::login-start`
- **Source:** D12; ROADMAP M1 exit criteria
- **Milestone:** M1

#### AC-PKG-22 — Icon assets are generated from the chosen marks
- **Statement:**
  - **Generation.** `just icons` generates every asset from `docs/mockups/logo/*.svg` deterministically; a second run is byte-identical, and CI fails if the committed `assets/icons/` differ from a fresh run.
  - **App icon.** The app icon ICO has frames 16, 24, 32, 48, 64, 128 and 256. Its 16 px frame equals the 1:1 rasterization of `zookeepr-mark-16.svg` pixel for pixel, never a downscale.
  - **Tray icons.** Tray icons exist as `tray-dark.png` (white mark for a dark taskbar) and `tray-light.png` (black mark for a light taskbar), each with 16, 20, 24 and 32 px images; the 16 px image comes from `zookeepr-tray-16.svg`.
  - **Toast and hicolor.** The toast PNG comes from `zookeepr-tray.svg`. The hicolor PNGs come from the "On the terminal" mark.
  - **Monochrome.** Every pixel of every asset has R = G = B.
- **Verify:** integration
- **Test:** `justfile::icons-check`; `crates/zookeepr-app/src/vm/tray/assets_tests.rs::ac_tray_11_ico_and_hicolor_sizes`; `crates/zookeepr-app/src/vm/tray/assets_tests.rs::ac_tray_26_assets_come_from_the_right_mark`; `.github/workflows/ci.yml::deny/icons-check` (partly: see ci/test-pointer-allow.txt)
- **Source:** D28a; PLAN §Logo; M5.B5
- **Milestone:** M5

#### AC-PKG-23 — Icons stay legible
- **Statement:** The 16 px tray icon is recognizable as the Huddle mark on light and dark taskbars at 100, 125, 150 and 200 % scale, on Windows 11 and on GNOME and KDE.
- **Verify:** manual (checklist: 2 themes × 4 scales × 3 shells; screenshot each into `docs/perf.md`'s release appendix)
- **Test:** `docs/checklists/release-evidence.md::icon-legibility`
- **Source:** D28a; M5.B5
- **Milestone:** M5

#### AC-PKG-24 — The unsigned install path works as documented
- **Statement:** On a clean Windows 11 VM with the default execution policy, the README's one-line install command, pasted into PowerShell, installs and launches the app without a SmartScreen prompt. For the zip route, the zip is downloaded with Edge, so it carries Mark-of-the-Web; the README documents the SmartScreen "More info → Run anyway" step that appears.
- **Verify:** manual (checklist: download via browser → follow README verbatim → app runs)
- **Test:** `docs/checklists/release-evidence.md::unsigned-install`
- **Source:** D55, User decisions 2026-12-20; PLAN §Release artifacts; M5.O1
- **Milestone:** M5

#### AC-PKG-25 — `zookeepr` is a command in every terminal, and inside managed ones it is their core's
- **Statement:**
  - **Inside.** In a managed terminal, the first `PATH` entry is `$ZOOKEEPR_BIN_DIR`, which is `<state>/terminal-bin`, and `zookeepr --version` there prints the daemon's `build`.
  - **Outside, Linux.** After a default install, `bash -lc zookeepr` runs the installed one where the login shell looks in `~/.local/bin`.
  - **Outside, Windows.** After a default install, `where.exe zookeepr` in a new `cmd` window names the installed one.
- **Verify:** integration (managed terminal); windows / integration (default install)
- **Test:** `dist/tests/install_ps1.Tests.ps1::default_install_is_a_command`; `crates/zookeepr/tests/shell_integration.rs::bin_dir_reprepended_after_rc`; `crates/zookeepr-testkit/tests/journeys/e2e_02.rs::e2e_02_agent_drives_window_closed`; `dist/tests/install_sh.sh::case_says_where_the_shell_does_not_look`
- **Source:** D55, D22, D11
- **Milestone:** M1 (terminal env), M5 (installers)

#### AC-PKG-26 — Clean-machine installs
- **Statement:** Each of these clean machines completes the install, app launch and first terminal without errors:
  - a clean Windows 11 VM, running `install.ps1`, where the app then deploys into a fresh WSL Ubuntu and opens a WSL tab;
  - a clean Windows 10 22H2 VM, with the same steps;
  - a clean Ubuntu 22.04 desktop (X11 session and Wayland session), running `install.sh`.
- **Verify:** manual (release checklist rows per OS)
- **Test:** `docs/checklists/release-evidence.md::clean-installs`
- **Source:** D3, D55; ROADMAP M5 exit criteria, M5.X4
- **Milestone:** M5

#### AC-PKG-27 — Installed apps entry (Windows)
- **Statement:** After an install, `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\zookeepr` holds `DisplayName` `zookeepr`, `DisplayVersion` (the release's version), `Publisher`, `InstallLocation` (the install dir), `DisplayIcon` (`icons\zookeepr.ico` there), `EstimatedSize`, `NoModify` = 1, `NoRepair` = 1, `UninstallString` = `"<powershell.exe>" -NoProfile -ExecutionPolicy Bypass -File "<install dir>\install.ps1" -Uninstall -InstallDir "<install dir>" -StartMenuDir "<Start-menu dir>"` and `QuietUninstallString` = the same plus ` -Quiet`; `install.ps1` is in the install dir, with the text of the script that installed (from a file, `irm | iex` or a scriptblock), whatever `install.ps1` the zip bundles. An upgrade keeps one entry. The quiet uninstall it names removes the install dir, the shortcut and the entry, and keeps the data.
- **Verify:** windows (Pester); integration (release workflow, the real build)
- **Test:** `dist/tests/install_ps1.Tests.ps1::installed_apps_entry`; `dist/tests/install_ps1.Tests.ps1::one_line_install`; `.github/workflows/release.yml::windows/one-line-install`
- **Source:** D55, User decisions 2026-12-20; M5.B7
- **Milestone:** M5

#### AC-PKG-28 — One-line install
- **Statement:**
  - **Windows.** `irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1 | iex` (no script folder) downloads `SHA256SUMS` and the one Windows zip it names (the zip of `$env:ZOOKEEPR_VERSION` when set), verifies the hash and installs as AC-PKG-08. `$env:ZOOKEEPR_RELEASE_URL` replaces the download location (a URL or a local directory). A tampered zip, a version that is not there or a failed download installs nothing and changes no installed file. The caller's session keeps its `$ErrorActionPreference` and gets none of the script's functions. `& ([scriptblock]::Create((irm …))) -Version V` passes parameters.
  - **Linux.** `curl -fsSL https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.sh | bash` does the same with the Linux tarball (`ZOOKEEPR_VERSION`, `ZOOKEEPR_RELEASE_URL`) and installs as AC-PKG-14.
  - **Release.** The release workflow pipes the tagged `install.ps1` into `Invoke-Expression` in Windows PowerShell against the zip it just built, checks that the installed `zookeepr --version` prints `zookeepr <ver>+<hash8>` and the Installed apps entry (AC-PKG-27), runs the entry's quiet uninstall and checks that the install dir, the shortcut, the entry and the Run value are gone and the app no longer runs.
- **Verify:** windows (Pester); integration (container script; release workflow)
- **Test:** `dist/tests/install_ps1.Tests.ps1::one_line_install`; `.github/workflows/release.yml::windows/one-line-install`; `dist/tests/install_sh.sh::case_piped_one_line_install` (partly: see ci/test-pointer-allow.txt)
- **Source:** D55, User decisions 2026-12-20; M5.B7
#### AC-PKG-29 — Uninstalling from inside zookeepr
- **Statement:**
  - **Linux.** `install.sh --uninstall`, with or without `--purge`, runs the install's `core stop` and `agent hooks remove`, both without `ZOOKEEPR_SOCKET`, `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV`, `ZOOKEEPR_BIN_DIR`, `ZOOKEEPR_HOME` and `ZOOKEEPR_STATE_DIR`, so they reach this install's core and hooks; a failed core stop or hook removal is reported and the uninstall finishes. Run in a terminal of that install (`ZOOKEEPR_TERMINAL_ID` set and `ZOOKEEPR_SOCKET` naming `$XDG_RUNTIME_DIR/zookeepr/core.sock` or `<default state>/run/core.sock`, or `ZOOKEEPR_BIN_DIR` its `<state>/terminal-bin` or, from an older core, under its `core/`, whatever trailing slash or link spells those files) it exits non-zero naming `--force` and changes nothing; with `--force` it uninstalls (or purges). From a terminal of another instance no `--force` is needed. With `--force`, in a real terminal of the install whose pty closes when the core stops, the installer names a log and the core stop, the hook removal and the removal of files still finish (detached: a `systemd-run --user` unit where systemd runs the cores, else a new session).
  - **Windows.** `install.ps1 -Uninstall` runs its native `zookeepr.exe core stop` and `zookeepr.exe agent hooks remove` without `ZOOKEEPR_SOCKET`, `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV` and `ZOOKEEPR_BIN_DIR`, and with the installed instance's `ZOOKEEPR_HOME` and `ZOOKEEPR_STATE_DIR` (AC-PKG-13), not the terminal's; `-Purge` there deletes the installed instance's data and leaves the terminal instance's home and state dir (it stops the app first, asking when interactive). In a terminal of the installed instance (`ZOOKEEPR_TERMINAL_ID` set, `ZOOKEEPR_SOCKET` its socket or `ZOOKEEPR_BIN_DIR` its `<state>/terminal-bin` or under its `core\`) `-Uninstall` exits non-zero and changes nothing.
  - **Linux, app running.** While a process runs the install's `bin/zookeepr-app`, or `<state>/app.lock` is held, `--uninstall` exits non-zero telling to quit it from the tray and changes nothing; `--force` sends the install's app SIGTERM first, and still refuses while `app.lock` stays held.
  - **Linux, core still running.** When `core.lock` is still held after `core stop`, `--uninstall` (with or without `--purge`) exits non-zero saying so and removes nothing.
- **Verify:** integration
- **Test:** `dist/tests/install_ps1.Tests.ps1::uninstall_keeps_data_unless_purge`; `dist/tests/install_sh.sh::case_uninstall_inside_its_own_terminal`; `dist/tests/install_sh.sh::case_uninstall_stops_the_core_and_removes_the_hooks`; `dist/tests/install_ps1.Tests.ps1::uninstall_stops_the_app_asking_first`; `dist/tests/install_ps1.Tests.ps1::uninstall_refused_in_its_own_terminal`; `dist/tests/install_sh.sh::case_uninstall_with_the_app_running`
- **Source:** Agent decisions 2026-12-20 (dogfooding) and 2026-12-22, D55
- **Milestone:** M5

#### AC-PKG-30 — The app finds a newer release
- **Statement:**
  - **When.** At its start and an hour after each answer or failure, later by a random part of 5 min (the injected clock), and when a window gains focus with the last failure 5 min or the last answer an hour ago, the app runs `zookeepr app-update check`, unless `[app] check_updates` is false; by hand (AC-CONFIG-18) always. No two at once. A refusal (429, or 403 with `Retry-After` or a used-up `X-RateLimit-Remaining`) holds the clock back for as long as it says, a day at most, and 5 min at least. With `ZOOKEEPR_HOME` set it never asks, unless `ZOOKEEPR_UPDATE_URL` names a server.
  - **What is sent.** With the release the app knows as an argument, one `GET` of `github.com/…/releases/latest`; when that redirects to the same release, nothing more. Else, and while the app lacks its own version's "In short", one `GET` of the public release list. Both with `User-Agent: zookeepr/<version>` and no other header that could name the user or the machine.
  - **What counts.** The highest version above the running one by semver order. Drafts and entries that are no version are skipped; a pre-release (by its version or GitHub's mark) counts only while the running version is one.
  - **What follows.** A newer version stays in the app until it runs, also offline and after a restart: on the rail (AC-RAIL-24), in the version's row on the settings page (AC-CONFIG-18) and in the tray menu (AC-TRAY-02). It raises no notification, opens nothing by itself and is no Attention entry (user, 2026-12-25). The same, an older, a malformed answer and an unreachable server show nothing; a failure is a line in `app.log` and in the version's row on the settings page.
- **Verify:** unit; integration (a stand-in for GitHub)
- **Test:** `crates/zookeepr/tests/app_update.rs::the_check_finds_a_newer_release_and_says_nothing_about_the_user`; `crates/zookeepr/tests/app_update.rs::a_check_that_fails_says_why`; `crates/zookeepr/tests/app_update.rs::a_check_reads_the_list_only_for_another_release`; `crates/zookeepr/src/update/tests.rs::a_refusal_says_how_long_it_lasts`; `crates/zookeepr-app/src/vm/update_tests.rs::the_clock_asks_every_hour_and_after_a_failure_as_allowed`; `crates/zookeepr-app/src/vm/update_tests.rs::a_check_that_runs_answers_whoever_asks`; `crates/zookeepr-app/src/vm/update_tests.rs::an_unchanged_latest_release_keeps_what_is_known`; `crates/zookeepr/src/update/tests.rs::the_newest_release_this_build_may_get_is_offered`; `crates/zookeepr/src/update/tests.rs::a_body_that_is_no_list_is_an_error`; `crates/zookeepr-proto/src/release.rs::an_own_home_asks_nobody_but_a_configured_server`; `crates/zookeepr-app/src/vm/update_tests.rs::a_newer_release_stays_until_it_runs`; `crates/zookeepr-testkit/tests/journeys/e2e_36_update.rs::e2e_36_update_with_an_open_terminal`; `crates/zookeepr-app/tests/ui/update.rs::ac_rail_24_the_update_button_shows_while_there_is_a_newer_release`
- **Source:** D55, D50, User decisions 2026-12-22 (update notice) and 2026-12-24 (every hour, and by hand), 2026-12-25 (no notification)
- **Milestone:** M5

#### AC-PKG-31 — An update replaces everything or nothing
- **Statement:**
  - **Download.** `zookeepr app-update fetch <version> <dir>` leaves the release's `SHA256SUMS`, installer and archive in `<dir>` only when both files have the listed SHA-256. A missing, cut short, changed or unlisted file ends with exit 1, one line saying which, and no `<dir>`. A `<dir>` that exists already is refused and left as it was. A `<dir>` made here holds the file `.zookeepr-update`; the app reads and deletes no `update` folder in its state dir without it.
  - **Linux.** `install.sh --update <dir>` installs under the running app. A tarball with another hash, one whose `zookeepr-app --version` or `zookeepr --version` or, on a display, `zookeepr-app --smoke` fails on this system, a file that cannot be written, or a rename that fails, the manifest's included, exits non-zero with the reason and leaves every installed file as it was, with no copy beside it.
  - **Windows.** `install.ps1 -Update <dir> -InstallDir <install dir>` checks and unpacks the zip and runs both programs' `--version` while the app runs, writes `<dir>\ready`, waits up to 30 s until no process runs from the install dir, installs with the Start-menu folder and registry root of `install-options.json`, and starts `zookeepr-app.exe` with its own environment. The previous version is deleted once the new app has run for 10 s or ended with exit code 0; an app whose window does not open ends with 1. Before `ready` a failure leaves the app alone. After it, any failure (a folder that cannot be renamed, the shortcut, the Installed apps entry, a new app that ends with an error) puts the previous version and its entry back and starts it, also when the reason cannot be written; when the previous version cannot be put back, it is started from `<install dir>.old`. Either way the reason is in `<dir>\error.txt`. A folder without `install-options.json` is refused.
- **Verify:** integration; windows (Pester)
- **Test:** `crates/zookeepr/tests/app_update.rs::a_download_is_whole_and_checked_or_gone`; `dist/tests/install_sh.sh::case_update_replaces_all_or_nothing`; `dist/tests/install_ps1.Tests.ps1::update_waits_for_the_app_and_starts_it_again`; `dist/tests/install_ps1.Tests.ps1::update_that_fails_after_the_quit_brings_the_old_version_back`; `crates/zookeepr-app/src/vm/update_tests.rs::only_what_our_installer_made_is_replaced`; `crates/zookeepr-app/src/vm/update_tests.rs::a_failure_after_the_quit_shows_at_the_next_start`; `crates/zookeepr-app/src/update_sys.rs::only_the_updaters_folder_is_read_and_removed`; `crates/zookeepr-app/tests/smoke_identity.rs::an_app_whose_window_does_not_open_ends_with_an_error`
- **Source:** D55, User decisions 2026-12-22 (update notice)
- **Milestone:** M5

#### AC-PKG-32 — Update now keeps the terminals
- **Statement:** With a shell terminal open, `Update now` ends with the new version's app running from the same install dir and connected, the core's pid unchanged, and the same shell process answering in its tab. A failed download before it changed nothing and left the app running.
- **Verify:** integration (E2E-36, Linux); manual (native Windows)
- **Test:** `crates/zookeepr-testkit/tests/journeys/e2e_36_update.rs::e2e_36_update_with_an_open_terminal`
- **Source:** D55, D8, User decisions 2026-12-22 (update notice)
- **Milestone:** M5

#### AC-PKG-33 — An installer says what the system lacks
- **Statement:** Where zookeepr can never run, an install ends with a non-zero exit code and one sentence that says what is missing and what to do, and has changed nothing.
  - **`install.sh`**, before it downloads: macOS, a Unix-like shell on Windows (it gives the PowerShell command), another system, a processor other than x86_64, no glibc, or one before 2.35. Then a `zookeepr` that does not run.
  - **What may come later** does not end a first install. Its last line says why the window does not open yet: a library that `zookeepr-app` cannot load, by its name, or, on a display, a window that does not open (`--smoke`), with the packages for Ubuntu and Debian; where the display cannot be reached, that, and no driver. Without a display, or where the temporary folder runs no programs, it does not say so. An update ends there (AC-PKG-31).
  - **`install.ps1`**, before it downloads: a processor other than x64, asked of the computer and not of the PowerShell, or a Windows before build 19044. After the unpacking, before anything is installed: programs whose `--version` does not run. Where a policy of Windows refused one or a DLL of it (Smart App Control, App Control, AppLocker), it says so. A version installed before stays.
- **Verify:** integration; windows (Pester)
- **Test:** `dist/tests/install_sh.sh::case_says_what_the_system_lacks`; `dist/tests/install_sh.sh::case_names_the_runtime_packages`; `dist/tests/install_ps1.Tests.ps1::says_what_the_system_lacks`; `dist/tests/install_ps1.Tests.ps1::install_of_programs_that_do_not_run_changes_nothing`
- **Source:** D3, D55; the user, 2026-12-27 ("The website")
- **Milestone:** M5

---

## LIC — licensing and notices (D19, D28/D28a licensing)

#### AC-LIC-01 — The project is Apache-2.0
- **Statement:** `LICENSE` is identified as Apache-2.0 by `cargo about`'s license detection (confidence ≥ 0.95). `cargo metadata` shows `license = "Apache-2.0"` for every workspace crate (the five shipped crates and the test-only `zookeepr-testkit`).
- **Verify:** integration (CI)
- **Test:** `justfile::licenses-check` (rule `project-license`)
- **Source:** D19
- **Milestone:** M0

#### AC-LIC-02 — Notices are generated and fresh
- **Statement:** `THIRD-PARTY-NOTICES` is the output of `cargo about generate about.hbs`. `just notices-check` regenerates it and exits non-zero when the file differs, for example after adding a dependency to `Cargo.lock` without regenerating.
- **Verify:** integration (CI)
- **Test:** `justfile::notices-check`
- **Source:** D19, D18; M0.B7
- **Milestone:** M0

#### AC-LIC-03 — Notices cover every shipped crate
- **Statement:** For each shipped binary and target, every `name version` in `cargo tree -e normal --prefix none` appears in `THIRD-PARTY-NOTICES`. The binary/target pairs are:
  - `zookeepr-app` for gnu and msvc;
  - `zookeepr` for musl and msvc.
- **Verify:** integration (CI)
- **Test:** `justfile::licenses-check` (rule `notices-cover-tree`)
- **Source:** D19; ROADMAP M5 exit criteria
- **Milestone:** M5

#### AC-LIC-04 — License allowlist enforced
- **Statement:** `deny.toml` contains a licence allowlist. `cargo deny check licenses` passes on the tree and fails on a fixture dependency licensed `GPL-3.0-only`.
- **Verify:** integration (CI)
- **Test:** `.github/workflows/ci.yml::deny`; fixture `ci/deny-fixtures/gpl-dep`
- **Source:** D19, D18
- **Milestone:** M0

#### AC-LIC-05 — The `licenses/` folder is complete
- **Statement:** `licenses/` contains a non-empty licence file for each of the following, and `THIRD-PARTY-NOTICES` references each file by name:
  - Geist (OFL-1.1);
  - JetBrains Mono (OFL-1.1);
  - Symbols Nerd Font Mono (the audited licence set of the exact file);
  - libghostty-vt (MIT) and each Zig dependency listed in `deps/libghostty-vt.txt`;
  - ConPTY (MIT plus `NOTICE`).
  It also covers the licence and notice files that shipped crates carry beside their own licence, and the copyright blocks of their protocol XML that are not MIT's (code from other projects inside them): each text is in `THIRD-PARTY-NOTICES` or `licenses/`, or `ci/licence-files-skipped.txt` says why not (rule `nested-texts`).
- **Verify:** integration (CI)
- **Test:** `justfile::licenses-check` (rule `licenses-folder`)
- **Source:** D19, D28; PLAN §Repository layout; M0.B7, M5.B3
- **Milestone:** M0 (fonts, ConPTY, libghostty-vt), M5 (Zig deps final)

#### AC-LIC-06 — Fonts are embedded unmodified
- **Statement:**
  - **Recorded hashes.** The SHA-256 of each file in `assets/fonts/` equals the upstream SHA-256 recorded with its URL in `licenses/fonts.toml`.
  - **Subset exception.** If the Nerd Font clearance (AC-LIC-07) required a subset build, the record holds the subset recipe and the subset's hash, and the recorded subset hash is what the check compares.
  
  The embedded-bytes comparison is AC-LIC-10 (M1).
- **Verify:** integration (CI)
- **Test:** `justfile::licenses-check` (rule `font-hashes`)
- **Source:** D28; PLAN §Fonts; M0.B9
- **Milestone:** M0

#### AC-LIC-10 — Embedded fonts match the recorded hashes
- **Statement:** In `zookeepr-app`, the SHA-256 of each `include_bytes!` font static equals the SHA-256 recorded in `licenses/fonts.toml` (the subset hash where AC-LIC-06's subset exception applies).
- **Verify:** unit
- **Test:** `crates/zookeepr-app/src/font_files.rs::tests::embedded_fonts_match_recorded_hashes`
- **Source:** D28; PLAN §Fonts; M1.U1
- **Milestone:** M1

#### AC-LIC-07 — Nerd Font cleared before it is committed
- **Statement:**
  - **Record.** `licenses/fonts.toml` records the exact Symbols Nerd Font Mono file: version ≥ 3.5.1, SHA-256, upstream URL, the glyph sets it contains with each set's licence (CC-BY, OFL, Apache, MIT, Font Logos) and the clearance outcome.
  - **Order.** `git log --diff-filter=A` shows that the font file's first commit is not earlier than the commit that added its clearance record.
  - **Uncleared sets.** If a set could not be cleared, the shipped file excludes it (see AC-LIC-06).
- **Verify:** manual (M0.B9 review: fill the record, compare the commit order); integration (record/hash consistency via `licenses-check`)
- **Test:** `docs/checklists/release-evidence.md::nerd-font-clearance`; `justfile::licenses-check` (rule `font-hashes`)
- **Source:** D28; PLAN Risk 9; RS-F21; M0.B9
- **Milestone:** M0

#### AC-LIC-08 — Herdr-derived files are attributed
- **Statement:** Every file containing code copied from Herdr starts with the header `Derived from herdr-<app|core> <path>, Apache-2.0; modified`. The set of files with that header equals the "Herdr-derived files" list in `THIRD-PARTY-NOTICES`. `licenses-check` fails if either side has an extra entry.
- **Verify:** integration (CI)
- **Test:** `justfile::licenses-check` (rule `herdr-headers`)
- **Source:** D19; PLAN §Repository layout; M5.B3
- **Milestone:** M1 (first port), M5 (final)

#### AC-LIC-09 — Orca attribution for the ported usage rules
- **Statement:** `THIRD-PARTY-NOTICES` contains Orca's MIT licence text and lists the zookeepr modules whose rules are ported from Orca: `usage/scheduler.rs`, `usage/merge.rs` and the provider mappers.
- **Verify:** integration (CI)
- **Test:** `justfile::licenses-check` (rule `orca-attribution`)
- **Source:** D19, D48; M4.O1
- **Milestone:** M4

---

## BUD — system performance budgets (PLAN §Performance budgets, D25 gate, D5)

The method, profiles (P1 potato, P2 software), fixtures, warm/cold definitions and statistics are those of PLAN's measurement-conditions table. Each run records CPU, RAM, compositor, GPU adapter and backend, and build id in its `docs/perf/` report (`just perf-budget`). Processes are measured separately and summed.

#### AC-BUD-01 — No app-owned timers while idle
- **Statement:** Each process exposes instrumented counters of armed timers, `recv_timeout` deadlines and animation frames. With 4 quiet terminals open (no output), once every event-coalescing deadline has drained, the counters read 0 for:
  - the daemon (usage unwatched, no idle-exit deadline because terminals exist);
  - each bridge;
  - the keeper;
  - the app with its window unfocused, hidden or tray-only.
  
  The test waits on the counter reaching quiescence, never on wall time.
- **Verify:** integration (daemon, bridge, keeper); perf (app, via the trace build)
- **Test:** `crates/zookeepr-app/tests/ui/perf.rs::ac_perf_01_idle_unfocused_arms_no_timers_or_frames` (partly: see ci/test-pointer-allow.txt)
- **Source:** D15, D25, D5; PLAN §Performance budgets (row "App-owned timers while idle"); RS-F13
- **Milestone:** M1

#### AC-BUD-02 — Observed idle wakeups
- **Statement:** In the AC-BUD-01 scenario, observed wakeups over 3 × 60 s windows on P1 are:
  - daemon ≤ 0.1/s;
  - each bridge ≤ 0.1/s;
  - keeper ≤ 0.1/s;
  - app ≤ 1/s, including GPUI, compositor and driver wakeups, reported separately.
  
  They are measured with Linux `perf stat -e sched:sched_switch` / `pidstat -w` and Windows ETW CSwitch.
- **Verify:** perf
- **Test:** `crates/zookeepr/tests/perf_budgets.rs::idle_wakeups_daemon_bridge_keeper`; `crates/zookeepr-app/tests/perf_budgets.rs::idle_wakeups_app`
- **Source:** D25, D5; PLAN §Performance budgets; ROADMAP M0 S3 gate, M1 exit criteria
- **Milestone:** M0 (app, S3), M1 (all processes), M5 (re-check)

#### AC-BUD-03 — Usage countdowns cost nothing while unfocused
- **Statement:** With the window unfocused but showing usage readings that have reset countdowns, AC-BUD-01 still reads 0 app timers and AC-BUD-02 still holds for the app.
- **Verify:** perf
- **Test:** `crates/zookeepr-app/tests/perf_budgets.rs::unfocused_usage_countdowns_idle`
- **Source:** D50, D51; PLAN §Display spec (countdowns only while visible and focused); RS-F13; M5.X5
- **Milestone:** M4 (introduced), M5 (verified)

#### AC-BUD-04 — First frame
- **Statement:** The time from process start to first present, taken from the trace log over ≥ 30 samples, is p95 < 300 ms warm and < 1 s cold. The first frame is black: in the S3 capture no white frame is observed.
- **Verify:** perf
- **Test:** `crates/zookeepr-app/tests/perf_budgets.rs::first_frame_warm_cold`
- **Source:** D25; PLAN §Performance budgets; ROADMAP M0 S3 gate
- **Milestone:** M0 (S3), M1, M5

#### AC-BUD-05 — Tray-only private memory
- **Statement:** After the window is closed to tray and 60 s of settle, the app's private memory (Linux `RssAnon` from `/proc/self/status`; Windows `PrivateUsage`; never total RSS) is ≤ 40 MB, taking the max of 5 runs. Accepted exception (D25a): llvmpipe-GL tray-only on the software-rendering P2 profile (41.7 MiB measured); no `malloc_trim`. The GPU device and its window resources are released: the wgpu/D3D device count from the trace is 0.
- **Verify:** perf
- **Test:** `crates/zookeepr-app/tests/perf_budgets.rs::tray_only_rss`
- **Source:** D12, D25; PLAN §Performance budgets, Risk 0a; ROADMAP M0 S3 gate
- **Milestone:** M0 (S3), M5

#### AC-BUD-06 — App private memory with one terminal
- **Statement:** With 1 environment and 1 visible terminal holding 10 000 scrollback lines (the recorded Claude fixture), the app's private memory (`RssAnon` / `PrivateUsage`) is ≤ 120 MB (max of 5 runs, after 60 s settle).
- **Verify:** perf
- **Test:** `crates/zookeepr-app/tests/perf_budgets.rs::rss_one_terminal`
- **Source:** D25; PLAN §Performance budgets
- **Milestone:** M0 (S3 static grid), M1 (production mirror)

#### AC-BUD-07 — App private memory with four terminals
- **Statement:** With 4 terminals (1 visible, 2 in the LRU and 1 detached), each with full scrollback, the app's private memory is < 150 MB.
- **Verify:** perf
- **Test:** `crates/zookeepr-app/tests/perf_budgets.rs::rss_four_terminals`
- **Source:** D8; PLAN §Performance budgets
- **Milestone:** M1

#### AC-BUD-08 — Daemon RSS
- **Statement:** The daemon RSS is ≤ 15 MB with 0 terminals. With N = 1 and N = 4 terminals at full scrollback (10 000 lines / 8 MiB), it is ≤ 15 MB + N × 10 MB. libghostty `MEMORY_USAGE` is recorded alongside.
- **Verify:** perf
- **Test:** `crates/zookeepr/tests/perf_budgets.rs::daemon_rss_per_terminal`
- **Source:** D23; PLAN §Performance budgets
- **Milestone:** M1

#### AC-BUD-09 — Bridge and keeper RSS
- **Statement:** Each `zookeepr core connect` bridge and each in-distro `core keepalive` uses ≤ 5 MB RSS. `wsl.exe` is reported separately and not counted against this row.
- **Verify:** perf; wsl (automatable from the Windows host via `just perf-win`)
- **Test:** `crates/zookeepr/tests/perf_budgets.rs::bridge_keeper_rss`
- **Source:** D7; PLAN §Performance budgets
- **Milestone:** M1

#### AC-BUD-10 — Product total
- **Statement:** With native plus 1 WSL environment, 4 terminals each and 2 busy hidden LRU tabs, the summed RSS of app, daemons, bridges, keeper and `wsl.exe` is ≤ 280 MB. The CPU use of the busy-hidden case is reported per process.
- **Verify:** perf; wsl (automatable on the Windows host)
- **Test:** `crates/zookeepr/tests/perf_budgets.rs::product_total_rss`
- **Source:** PLAN §Performance budgets, Risk 16; RS-F13
- **Milestone:** M1, M5

#### AC-BUD-11 — Attach paint
- **Statement:** The time from `terminal.attach` to the end of feeding `PAINT_END`, for a 10 000-line history, is p95 < 50 ms natively and < 150 ms over `wsl.exe`, with ≥ 30 samples. An alt-screen agent fixture is recorded too.
- **Verify:** perf; wsl
- **Test:** `crates/zookeepr/tests/perf_budgets.rs::attach_paint_10k`
- **Source:** D8, D46; PLAN §Performance budgets; M1.X2
- **Milestone:** M1

#### AC-BUD-12 — Throughput
- **Statement:** `cat` of the fixed 100 MB mixed-ANSI file through the shipped Linux daemon (static musl) reaches ≥ 75 % of the bare-PTY ceiling. The ceiling is the same file `cat` into a PTY drained with no parser, on the same machine in the same run. The UI holds ≥ 30 fps meanwhile. Absolute MB/s are reported; 100 MB/s is reported for the reference CI machine and never fails the row. Windows (inbox vs bundled ConPTY) and WSL numbers are recorded. (Hardware-relative budget: user decision, 2026-12-14.)
- **Verify:** perf
- **Test:** `crates/zookeepr/tests/perf_budgets.rs::cat_100mb_throughput`
- **Source:** D5, D16; PLAN §Performance budgets; ROADMAP M1 exit criteria
- **Milestone:** M1

#### AC-BUD-13 — musl parse slowdown (S1 gate)
- **Statement:** The 100 MB parse benchmark through the FFI test binary runs at ≥ 100 MB/s on glibc. The musl build is at most 25 % slower than glibc. If it is slower, the allocator fallback is applied and the same benchmark is rerun.
- **Verify:** perf
- **Test:** `crates/zookeepr-vt/tests/parse.rs::throughput_100mb_mixed_ansi` (on demand, once per libc) (`docs/spikes/a-ghostty.md` verdict)
- **Source:** D16; ROADMAP M0 S1 gate
- **Milestone:** M0

#### AC-BUD-14 — CLI round trip
- **Statement:** `hyperfine -N --runs 50 'zookeepr core status'` (the M1 client; `zookeepr status` is AC-BUD-23) against a running daemon gives p95 ≤ 5 ms on Linux and WSL and ≤ 10 ms on Windows.
- **Verify:** perf; windows
- **Test:** `crates/zookeepr/tests/perf_budgets.rs::core_status_round_trip`
- **Source:** D43; PLAN §Performance budgets
- **Milestone:** M1

#### AC-BUD-23 — `zookeepr status` round trip
- **Statement:** `hyperfine -N --runs 50 'zookeepr status'` against a running daemon gives p95 ≤ 5 ms on Linux and WSL and ≤ 10 ms on Windows.
- **Verify:** perf; windows
- **Test:** `crates/zookeepr/tests/perf_budgets.rs::cli_status_round_trip`
- **Source:** D43; PLAN §Performance budgets; audit milestone sanity
- **Milestone:** M3

#### AC-BUD-15 — Full redraw on software rendering (gate)
- **Statement:** The 200×60 full-screen redraw script reaches a p5 frame rate ≥ 30 fps on P2: Windows WARP in a GPU-less Hyper-V VM, and llvmpipe under X11 and Wayland.
- **Verify:** perf; manual (the WARP VM run)
- **Test:** `crates/zookeepr-app/tests/perf_budgets.rs::full_redraw_p2`
- **Source:** D25; PLAN §Performance budgets; ROADMAP M0 S3 gate
- **Milestone:** M0, M5

#### AC-BUD-16 — Binary sizes
- **Statement:** The release `zookeepr` (musl) is ≤ 11 MB. `zookeepr-app` is ≤ 54 MB on Windows and ≤ 62 MB on Linux, including fonts (DECISIONS 2026-12-28, "Diagrams in Markdown"; GPUI's Linux platform links zbus, accesskit_unix, ashpd and both Wayland and X11 backends). `ci/size-check.py` fails when a limit is exceeded, on the binaries a release packs and once a week on a build with the same profile. A program that is over its budget for now is held at the size it had when that was recorded there, and the check names the budget and what is missing each time.
- **Verify:** integration (CI artifact check)
- **Test:** `.github/workflows/release.yml::linux/binary-size`; `.github/workflows/release.yml::windows/binary-size`; `.github/workflows/test-weekly.yml::binary-size/binary-size`
- **Source:** D13, D28; PLAN §Performance budgets
- **Milestone:** M0 (`zookeepr`), M1 (app with fonts)

#### AC-BUD-17 — Auto-resume load on P1
- **Statement:** While 6 agents auto-resume on P1, no UI frame takes more than 100 ms, and the trace shows at most 2 agent spawns in flight at once.
- **Verify:** perf
- **Test:** `crates/zookeepr/tests/perf_budgets.rs::resume_six_agents_frame_budget`
- **Source:** D41, D5; PLAN §Performance budgets
- **Milestone:** M3 (implemented), M5 (verified)

#### AC-BUD-18 — Keypress to photon
- **Statement:** Over 30 keypresses captured with a high-speed camera at 60 Hz, p50 ≤ 1 frame and p95 ≤ 2 frames.
- **Verify:** manual (checklist: camera ≥ 240 fps, 30 presses into `cat`, count frames from key travel to glyph)
- **Test:** `docs/checklists/release-evidence.md::keypress-photon`
- **Source:** PLAN §Performance budgets
- **Milestone:** M5

#### AC-BUD-19 — WSL pump (S5 gate)
- **Statement:** The `core connect` pump over `wsl.exe` round-trips 1 GiB with 0 corrupt bytes at ≥ 50 MB/s. The small-message round trip has p95 ≤ 5 ms.
- **Verify:** wsl (automatable from the Windows host)
- **Test:** `crates/zookeepr/tests/perf_budgets.rs::wsl_pump_throughput_latency` (`docs/spikes/d-wsl.md` verdict)
- **Source:** D7; ROADMAP M0 S5 gate
- **Milestone:** M0

#### AC-BUD-20 — The UI stack renders on every target backend (D25 gate)
- **Statement:**
  - **Pins.** `gpui = "=0.3.0"` and `gpui_platform = "=0.3.0"` are locked in `Cargo.lock`, with the `x11` and `wayland` features enabled.
  - **Backends.** The S3 binary renders the font fixture correctly on:
    - Windows native;
    - WARP (Hyper-V without GPU-PV);
    - WSLg Wayland;
    - WSLg X11 (`WAYLAND_DISPLAY=`);
    - llvmpipe (`just wslg-soft`).
    
    Each run logs the compositor, adapter and backend.
  - **Gate.** AC-BUD-02, AC-BUD-04, AC-BUD-05, AC-BUD-06 and AC-BUD-15 pass on those runs.
  - **Verdict.** `docs/spikes/b-gpui.md` states PASS or FAIL per row.
- **Verify:** manual (S3 platform matrix); perf
- **Test:** `docs/spikes/b-gpui.md`; `crates/zookeepr-app/tests/perf_budgets.rs` (S3 rows)
- **Source:** D25, D3; ROADMAP M0 S3 gate
- **Milestone:** M0

#### AC-BUD-21 — A fallback reruns the same gate
- **Statement:** If S3 fails and the winit + wgpu + glyphon fallback is adopted, its verdict includes its own measured PASS for every AC-BUD-20 row on the failing configuration. The user's sign-off is also recorded before M1 starts.
- **Verify:** manual (M0 close review)
- **Test:** `docs/spikes/b-gpui.md` (fallback section)
- **Source:** D25; ROADMAP M0 go/no-go gates
- **Milestone:** M0

#### AC-BUD-22 — Budgets are recorded per release
- **Statement:** For each release, `docs/perf/<date>-<platform>.md` (written by `just perf-budget`, DECISIONS 2026-12-18) has one entry per row of PLAN's budget table. Each entry has the profile, CPU, RAM, compositor, adapter/backend, build id, sample count, p50/p95 or max as that row specifies, and PASS/FAIL. The M5 exit requires every row to PASS on the named profiles, including WARP and llvmpipe.
- **Verify:** manual (release checklist review of the release's `docs/perf/` reports)
- **Test:** `docs/checklists/release-evidence.md::perf-table`
- **Source:** D5; PLAN §Performance budgets; RS-F13; M5.X5
- **Milestone:** M5

---

## Coverage

| Decision | Scope here | AC IDs | Not testable / notes |
|---|---|---|---|
| D3 | Platforms | AC-BUILD-12, AC-BUILD-15, AC-PKG-14, AC-PKG-26, AC-BUD-20 | "macOS untested; don't design it out" and "arm64 later" have no pass/fail form in v1. They are guarded only by the platform-isolation rule in AGENTS.md (`#[cfg]` only in `pty/` and `ipc/platform/`). |
| D12 | Packaging and autostart only | AC-PKG-09, AC-PKG-13, AC-PKG-17, AC-PKG-18, AC-PKG-19, AC-PKG-20, AC-PKG-21, AC-BUD-05 | Tray menu and close-to-tray behaviour are in the UI areas. The isolated-mode autostart location (`<h>/autostart/`) and the `--background` flag are proposed here; PLAN fixes only the behaviour. |
| D16 | Toolchain pins and link mode | AC-BUILD-01, AC-BUILD-03, AC-BUILD-04, AC-BUILD-05, AC-BUILD-06, AC-BUILD-07, AC-BUILD-15, AC-BUILD-16, AC-BUD-13 | The exact Zig patch and the Windows link mode are decided in M0. The criteria test against whatever DECISIONS records. |
| D17 | Native MSVC driven from WSL | AC-BUILD-13, AC-BUILD-17, AC-BUILD-18 | The WSL-driven path needs a Windows host, so it is manual. |
| D18 | CI and release profile | AC-BUILD-10, AC-BUILD-11, AC-BUILD-12, AC-BUILD-14, AC-BUILD-20, AC-BUILD-27, AC-BUILD-28, AC-BUILD-29, AC-BUILD-30, AC-LIC-02, AC-PKG-06 | AC-BUILD-27 to 29 are the commit rules of Agent decisions 2026-12-21 (`docs/RULES.md`). |
| D18b | End-to-end and integration tests | AC-BUILD-02 (testkit membership, dev-dependency only, absent from release graphs), AC-BUILD-08 (testkit boundary rule), AC-BUILD-10 (int/e2e/nightly/weekly jobs, `e2e-gate`, no retries), AC-BUILD-19 (hook names absent from release binaries) | Whether the journeys and suites pass is measured by those tests, not by a criterion here: `docs/testing/E2E.md` §7 maps every `e2e`, `integration`, `windows` or `wsl` criterion to a journey or suite, and `just e2e-coverage` (from M2) lints that map. The flake policy (`retries = 0`, quarantine with an issue link and a 2 % cap) is enforced by `test-policy` from M2 and has no criterion of its own. The self-hosted Windows + WSL2 runner is a user action; until it exists the WSL journeys are `human-pending`. |
| D18a | Mutation testing | AC-BUILD-21 to AC-BUILD-26 | Whether the logic tests are good (mutant kill rate on real modules) is measured by the gate itself, not by a criterion. The criteria test the gate's wiring against fixtures. "Self-validation by the implementation agent" is the Definition of done in `ACCEPTANCE.md`, a process rule with no automated form beyond the PR job. `.cargo/mutants.toml` is the path cargo-mutants reads by default; D18a's `mutants.toml` is that file. |
| D19 | Licence and notices | AC-LIC-01, AC-LIC-02, AC-LIC-03, AC-LIC-04, AC-LIC-05, AC-LIC-08, AC-LIC-09 | — |
| D25 | M0 gate | AC-BUD-01, AC-BUD-02, AC-BUD-04, AC-BUD-05, AC-BUD-06, AC-BUD-15, AC-BUD-20, AC-BUD-21 | "No vendored patches until a bug forces one" is a process rule, not testable. The screen-reader part of S3 is in the UI A11Y area. |
| D28 | Assets and licensing only | AC-LIC-05, AC-LIC-06, AC-LIC-07, AC-LIC-10, AC-BUD-16 | Glyph rendering and the font fixture are in the UI areas. If clearance fails, PLAN allows a subset font, which conflicts with "embedded unmodified"; AC-LIC-06 accepts a recorded subset build. |
| D28a | Assets only | AC-PKG-04, AC-PKG-09, AC-PKG-10, AC-PKG-22, AC-PKG-23 | AC-PKG-10 follows D28a's conditional route: a verified registry AUMID `IconUri` first, otherwise `appLogoOverride` with `icons\zookeepr-toast.png`; Linux uses `app_icon`. Legibility can only be checked manually. |
| D34 | Repository commands | AC-USE-46 | zookeepr chains statuslines only from user-scoped settings; a repo-defined statusline is never executed (sentinel test). |
| D43 | Managed autostart | AC-SEC-07, AC-SEC-17, AC-BUD-14, AC-BUD-23 | In a managed terminal the CLI never autostarts; `ENOENT`, `ECONNREFUSED`, `EACCES` and `EPERM` all map to `sandbox_denied`. |
| D45 | Security only | AC-SEC-01 to AC-SEC-09, AC-SEC-13 to AC-SEC-17 | The elevated-daemon refusal comes from PLAN/research (no D-number); its error shape is proposed here. |
| D48 | Usage sources | AC-USE-01 to AC-USE-20, AC-USE-46, AC-USE-49, AC-LIC-09 | PLAN's chaining (`--chain <b64>`) is followed for user-scoped settings only. It supersedes research/usage-orca-parity.md's "`--chain` dropped". |
| D49 | Per-environment daemon readings | AC-USE-21, AC-USE-22, AC-USE-44 | Showing only the selected environment is UI (USAGE area). Cross-environment substitution is deferred and gets no criteria. |
| D50 | Polling and manual reload | AC-USE-25 to AC-USE-35, AC-USE-37, AC-USE-38, AC-USE-45, AC-USE-47, AC-USE-48, AC-SEC-18, AC-BUD-03, AC-PKG-30 | AC-USE-24 and AC-USE-36 are withdrawn (disclosure notice, `usage show`). No master switch or disclosure exists; the ↻ button and palette action use the wire `usage.refresh`. |
| D51 | Token handling and display data | AC-USE-12, AC-USE-14, AC-USE-17, AC-USE-22, AC-USE-23, AC-USE-35, AC-USE-39, AC-USE-40, AC-USE-41, AC-USE-42, AC-USE-43, AC-SEC-11, AC-SEC-12, AC-BUILD-09, AC-BUILD-19 | The popover, icons and short text line are UI (USAGE area). "Errors hide the value" is tested at the data level (AC-USE-40). |
| D55 | Packaging | AC-PKG-01 to AC-PKG-08, AC-PKG-11 to AC-PKG-16, AC-PKG-24 to AC-PKG-28, AC-PKG-30 to AC-PKG-33, AC-BUILD-16 | The Windows zip `icons\` holds `zookeepr.ico`, `tray-dark.png`, `tray-light.png` and `zookeepr-toast.png` (AC-PKG-01). "Unsigned" is checked through the install path (AC-PKG-24) and the absence of signing secrets (AC-PKG-06), not through a signature check. |
| D44 (OSC 52 clause) | Security | AC-SEC-10 | — |

## Test files

| Test file | ACs | Created by |
|---|---|---|
| `crates/zookeepr/src/agent/harness.rs` (unit `tests`) | USE-01, USE-02, USE-03, USE-05, USE-46 | M4.Q11 (on M3.A3's `HarnessSpec`) |
| `crates/zookeepr/tests/usage_reporter.rs` | USE-01, USE-04, USE-06, USE-07, USE-08, USE-09, USE-10, USE-46 | M4.Q10, M4.Q11 |
| `crates/zookeepr/src/usage/merge.rs` (unit) | USE-11, USE-38, USE-39, USE-40, USE-47, USE-48 | M4.Q5 |
| `crates/zookeepr/src/usage/claude.rs` (unit) | USE-12, USE-13, USE-14 | M4.Q8 |
| `crates/zookeepr/src/usage/codex.rs` (unit) | USE-16, USE-17, USE-18 | M4.Q9 |
| `crates/zookeepr/src/usage/copilot.rs`, `copilot_files.rs`, `copilot_ask.rs` (unit) | USE-19, USE-20, USE-49 | M4.Q12 |
| `crates/zookeepr/src/usage/scheduler.rs` (unit, injected clock) | USE-15, USE-25 to USE-35 (incl. USE-29, USE-35 strike classes), USE-45 | M4.Q4, M4.Q6, M4.Q14 |
| `crates/zookeepr/src/usage/http.rs` (unit) | USE-42, SEC-11 | M4.Q7 |
| `crates/zookeepr/tests/usage_http.rs` (local TLS server, recording proxy) | USE-42, SEC-11, SEC-12 | M4.Q7 |
| `crates/zookeepr/src/usage/store.rs` (unit) | USE-44 | M4.Q13 |
| `crates/zookeepr/tests/usage_e2e.rs` (`test-hooks`) | USE-21, USE-22, USE-23, USE-30, USE-31, USE-32, USE-34, USE-37, USE-44, USE-49 | M4.Q14 |
| `crates/zookeepr-proto/src/usage.rs` (unit) | USE-41 | M4.Q1 |
| `crates/zookeepr-proto/src/layout.rs` (unit) | USE-21, SEC-02, SEC-04, SEC-06 | M1.D1 |
| `crates/zookeepr/tests/security_network.rs` | USE-43, SEC-08, SEC-14 | M1.X1 (SEC-08), M4.Q7 (USE-43), M4 (SEC-14) |
| `crates/zookeepr/tests/security_socket.rs` | SEC-01, SEC-02, SEC-03, SEC-07 (M1); SEC-15, SEC-16, SEC-17 (M3) | M1.D6, M1.C1, M5.D2, M3.C1 |
| `crates/zookeepr/src/ipc/server.rs` (unit) | SEC-03 | M1.D6 |
| `crates/zookeepr/tests/windows_security.rs` | SEC-04, SEC-05, SEC-06, SEC-09 | M0.S6 (prototype), M1.D6, M5.D2 |
| `crates/zookeepr/tests/pty_probe.rs` | SEC-10 | M1.X1 |
| `crates/zookeepr/tests/terminal_env.rs` | PKG-25 | M1.T11 |
| `crates/zookeepr/tests/idle_timers.rs` | BUD-01 | M1.X2 |
| `crates/zookeepr/tests/perf_budgets.rs` (`#[ignore]`, `just perf`) | BUD-02, BUD-08 to BUD-12, BUD-14, BUD-17, BUD-19, BUD-23 (M3) | M0.S5 (BUD-19), M1.X2, M5.X5 |
| `crates/zookeepr-app/tests/perf_budgets.rs` (`#[ignore]`, `just perf`) | BUD-01, BUD-02, BUD-03, BUD-04, BUD-05, BUD-06, BUD-07, BUD-15, BUD-20 | M0.S3, M1.X2, M5.X5 |
| `crates/zookeepr-vt/tests/perf_parse.rs` | BUD-13 | M0.S1 |
| `crates/ghostty-vt-sys/tests/zig_pin.rs` | BUILD-03 | M0.B5a |
| `crates/zookeepr-app/src/autostart.rs` (unit) | PKG-17, PKG-18 | M1.U24 |
| `crates/zookeepr-app/tests/autostart.rs` | PKG-18, PKG-19, PKG-20 | M1.U24 |
| `crates/zookeepr-app/tests/smoke_identity.rs` | PKG-16 | M5.B4 |
| `crates/zookeepr-app/tests/notify_dbus.rs` | PKG-10 | M3.U9 |
| `crates/zookeepr-app/src/font_files.rs` (unit) | LIC-10 | M1.U1 |
| `crates/zookeepr-app/src/vm/attention.rs` (unit) | PKG-10 | M3.U9 |
| `justfile` recipes `boundary-check`, `ci-lint`, `fetch-selftest`, `icons-check`, `licenses-check`, `notices-check` | BUILD-02, BUILD-04, BUILD-08, BUILD-09, BUILD-10, BUILD-18, PKG-22, LIC-01, LIC-03, LIC-05, LIC-06 (hashes), LIC-07, LIC-08, LIC-09, LIC-02 | M0.B4, M0.B6, M0.B7 (licences), M1.X7 and M1.B1 (testkit boundary rule, E2E `ci-lint` rules), M4.O1 (Orca rule), M5.B3, M5.B5 (icons) |
| `justfile` recipes `test-unit`, `test-int`, `e2e`, `e2e-build`, `e2e-acs`, `e2e-artifacts`, `e2e-coverage`, `e2e-build-wsl`, `e2e-wsl`, `win-wsl-setup`, `win-e2e-wsl`, `win-e2e-wsl2` (test entry points, not criteria) | the journey and suite mapping of `docs/testing/E2E.md` §7 | M1.X7 (`e2e-coverage`: M2; the WSL recipes: M3.B2) |
| `ci/test-hook-names.txt` and `justfile` recipe `no-test-hooks` | BUILD-19; AC-ENV-18 in `core.md` | M1.X7 (`release.yml` reads it: M5.B1) |
| `ci/boundary-fixtures/*.toml`, `ci/deny-fixtures/gpl-dep` | BUILD-02, BUILD-08, LIC-04 | M0.B6, M0.B7, M1.X7 (`testkit-normal-dep.toml`) |
| `.github/workflows/ci.yml` (jobs `deny`, `linux`, `smoke-2204`, `windows`) | BUILD-01, BUILD-05, BUILD-06, BUILD-07, BUILD-10, BUILD-12, BUILD-13, BUILD-14, BUILD-15, BUILD-16, BUILD-20, BUD-16, LIC-04 | M0.B6 (extended by M5.B4) |
| `.github/workflows/ci.yml` (jobs `int-e2e-linux`, `int-e2e-windows`, `test-policy`; `linux` and `windows` extended with `just e2e-build` and the nextest archives) | BUILD-02 (via `test-policy`), BUILD-10 | M1.B1 (`test-policy` gains `e2e-coverage`, `ui-coverage` and the quarantine checks in M2) |
| `.github/workflows/e2e-nightly.yml`, `.github/workflows/test-weekly.yml` | BUILD-10 | M2.B1 (`e2e-wsl` added by M3.B2) |
| `ci/images/linux/Dockerfile`, `ci/images/git/Dockerfile`, `ci/wsl/{setup.ps1,run-wsl2.ps1}` (job inputs, not criteria) | BUILD-10 (the jobs that use them) | M1.B1, M2.B1, M3.B2 |
| `crates/zookeepr-testkit/` (`Cargo.toml`, harness unit tests, `tests/e2e_journeys.rs`, `tests/e2e_windows.rs`, `tests/e2e_wsl.rs`, `tests/int_storms.rs`, `QUARANTINE.toml`) | BUILD-02 (membership); the journeys' criteria are listed in `docs/testing/E2E.md` §7.2 | M1.X7 (M1 journeys: E2E-03, E2E-04 step 1, E2E-11; AppDriver and `QUARANTINE.toml`: M2; other journeys with the milestone where their features land: M2.X1, M3.X4, M4.X1, M5.X1) |
| `.github/workflows/release.yml` | BUILD-10 (`e2e-gate`), BUILD-16, BUILD-19, BUILD-25 (`mutation-gate`), PKG-01 to PKG-06, BUD-16 | M5.B1, M5.X6, M5.B6 |
| `.github/workflows/ci.yml` (job `mutants-pr`: the PR gate; its `scope-check`, `filter-check` and `skips-check` steps and the job `mutants-canary`) | BUILD-22 (job shape); BUILD-21, BUILD-23, BUILD-24, BUILD-26 (steps and canary) | M0.B10 (`mutants-pr` gate); M2.X2 (steps, `mutants-canary`) |
| `.github/workflows/mutants-weekly.yml` | BUILD-25 | M2.X2 |
| `.cargo/mutants.toml`, `.config/nextest.toml` (profile `mutants`) | BUILD-21 (config), BUILD-26 (profile) | M0.B10 |
| `ci/mutants-gate.sh` | BUILD-22, BUILD-23 | M0.B10 (gate behind `mutants-diff` and `mutants-pr`); tested in M2.X2 |
| `ci/mutants-report.sh`, `ci/mutants-scope.toml` | BUILD-21, BUILD-25 | M2.X2 |
| `ci/tests/mutants_scope.sh`, `ci/tests/mutants_canary.sh`, `ci/tests/mutants_gate.sh`, `ci/tests/mutants_skips.sh`, `ci/tests/mutants_report.sh`, `ci/tests/mutants_filter.sh` | BUILD-21, BUILD-22, BUILD-23, BUILD-24, BUILD-25, BUILD-26 | M2.X2 |
| `ci/mutants-fixture/` (one-crate workspace, `patches/{untested,tested,hang}.patch`, `tests/{fast_codec,e2e_survive,pty_probe}.rs`, `tests/ui/main.rs`), `ci/mutants-fixtures/{scope,outcomes,skips}/` | BUILD-21 to BUILD-26 | M2.X2 |
| `justfile` recipe `mutants-diff` (the per-task gate) | BUILD-22 (gate); ACCEPTANCE.md Definition of done | M0.B10 |
| `justfile` recipes `mutants`, `mutants-report`, `mutants-scope-check`, `mutants-skips-check`, `mutants-filter-check`, `mutants-canary`, and `ci-lint` rules `mutants-pr-shape`, `mutants-weekly-shape`, `release-mutation-gate` | BUILD-21 to BUILD-26 | M2.X2 (`release-mutation-gate`: M5.X6) |
| `docs/mutation-baseline.md` | BUILD-25 (first nightly ratio, shard count, skip list) | M2.X2, M5.X6 |
| `dist/tests/install_ps1.Tests.ps1` (Pester, windows-2025) | PKG-07, PKG-08, PKG-09, PKG-11, PKG-12, PKG-13, PKG-17, PKG-25 | M5.B2 |
| `dist/tests/install_sh.sh` (clean `ubuntu:22.04` container) | PKG-14, PKG-15, PKG-25 | M5.B2 |
| `docs/checklists/release-evidence.md` (manual rows) | SEC-13, BUILD-11, BUILD-17, PKG-06, PKG-10, PKG-21, PKG-23, PKG-24, PKG-26, LIC-07, BUD-18, BUD-22 | M5.O2 (the single release and manual evidence file, created by M5); the BUILD-11 and BUILD-17 rows are performed in M0.B6/M0.B2 and carried into it |
| `docs/spikes/a-ghostty.md`, `b-gpui.md`, `d-wsl.md` | BUD-13, BUD-20, BUD-21, BUD-19 | M0.S1, M0.S3, M0.S5 |
| `docs/perf.md` (M1.X2), `docs/perf/<date>-<platform>.md` (`just perf-budget`) | BUD-02 to BUD-22 (recorded results) | M1.X2, M5.X5 |
