# zookeepr test audit (read-only, checkout `zk-wt/s6` @ b5582e73)

Nothing was built, run or changed. Evidence: source reading, scripts over all test files, and two CI logs read with `gh`: PR/main run 50914607156 and nightly 50919918209 (both 2026-12-21, slightly older than b5582e73).

**Overall:** the suite is good. In a random sample of 206 tests read in full before judging: 194 R, 4 F, 2 C, 6 D (94 % retain). The serious problems are not weak asserts. They are (a) security, resume and gate checks that CI reports green without having checked anything, and (b) a few tests of code the product no longer calls.

## 1. Cannot fail, yet claim to guard security, data loss or a release gate (fix before the release)

### 1.1 Release `mutation-gate` passes with shards missing or with nothing judged (HIGH)
- `ci/release-gate.py:260-266` (`gate_mutants`): a nightly run qualifies when its artifacts contain every `mutants-shard-k`. Run and shard **conclusion is not read**. Shards upload `mutants.out` with `if: always()` (`mutants-nightly.yml`), so a red nightly qualifies.
- `ci/mutants-report.sh:34-42`: a shard directory without `outcomes.json` is silently skipped; it errors only if *no* directory has one. `:49` drops the Baseline scenario; `:62` judged == 0 → `n/a` → **pass**.
- So 7 of 8 shards crashing leaves the ratio of one shard; 8 failed baselines that write `outcomes.json` give `n/a` = PASS [inference for the cargo-mutants file; the script behaviour is read from code]. The nightly workflow itself turns red, the release does not look.
- The tests do not catch it: `release-gate.py --selftest` checks only artifact *names*; `ci/tests/mutants_report.sh:46` pins "zero mutants → pass" (right for a PR diff, wrong for the full-tree release run) and has no "one shard unreadable" or "baseline failed" case. AC-BUILD-25.
- Needs a run: `mkdir -p /tmp/g/a/mutants.out /tmp/g/b && echo '{"outcomes":[{"scenario":"Baseline","summary":"Failure"}]}' >/tmp/g/a/mutants.out/outcomes.json && REPORT_DIR=/tmp/g/r ci/mutants-report.sh /tmp/g/a /tmp/g/b; echo $?` (expected today: 0).
- Fix: gate on the run's shard jobs succeeding, require one readable result with a successful baseline per shard, and refuse `n/a` in the release path. Mark **F**.

### 1.2 `SO_PEERCRED` refusal test never executes anywhere (HIGH, proven by logs)
- `crates/zookeepr/tests/security_socket.rs:136-140 other_uid_refused_by_peercred` returns early unless euid 0. Every Linux `test-int` job runs through `ci/as-user.sh zk` (PR `int-e2e-linux`, nightly `int-linux-full`, `offline-guard`). Logs: PASS in 0.006–0.007 s in all three.
- AC-SEC-03 names this test and says "The CI container test runs as root". It does not.
- What remains: `ipc/server.rs::tests::peer_uid_mismatch_refused` (pure `check_peer`) and `foreign_peer_uid_refused_on_the_real_socket`, which uses `ZOOKEEPR_TEST_PEER_UID` that **replaces** `sys_peer_uid` (`ipc/server.rs:674-677`). Nothing checks that the real syscall reports a foreign uid: `sys_peer_uid` returning our own uid passes every executed test.
- Fix: run this one target as root in `int-e2e-linux`, and fail instead of returning when CI is expected to provide root. Added e1015b3e. Mark **F**.

### 1.3 "No harness config written" does not look at the harness config dirs (HIGH)
- `crates/zookeepr/tests/agent_launch.rs:613-622 no_harness_config_written` only calls `assert_sentinels_untouched`, which fingerprints the fake HOME (`zookeepr-testkit/src/instance.rs:124,388`). In an isolated instance the daemon uses `<h>/providers/{claude,codex,…}`, which is not fingerprinted.
- AC-AGENT-16 says exactly those `providers/` dirs are fingerprinted: no `settings.json`/`hooks.json`/`config.toml` beyond the session hooks, no `SKILL.md`. A daemon that rewrites the user's Claude or Codex config on spawn passes.
- Nothing else proves it: `skill_install::nothing_written_without_explicit_install` covers the skill root only; `usage_reporter::injection_never_touches_user_settings` covers one Claude `settings.json`. Mark **F** (snapshot `providers/` before/after, allow the hook entries).

### 1.4 Persistence assertion over a key that does not exist (HIGH)
- `crates/zookeepr/tests/wsl_keepalive.rs:453-458 durable_only_after_keeper`: `list["result"]["terminals"]…unwrap_or_default()` then `.all(persistence == "durable")`, message "every record follows". `terminal.list` returns a bare array (`cli_contract.rs:145` asserts `json!([])`), so the list is empty and the assert is always true.
- The AC-WSL-38 clauses (degraded before, durable after) are proven by lines 445-452. The "existing terminals become durable" claim is proven nowhere shown. Added 66d03dbe. Mark **F** (`list["result"].as_array().expect(..)`, assert length 2). May expose a product bug.

### 1.5 Windows program-resume test always skips on CI (MEDIUM-HIGH; confirm with a run)
- `crates/zookeepr/tests/resume_windows.rs:162 a_reported_program_that_is_gone_resumes_through_its_harness` returns at `:198-201` when the daemon is elevated. GitHub Windows runners are elevated (`ci.yml` sets `ZOOKEEPR_ALLOW_ELEVATED=1`), and `sys_resume_user` withholds the OSC 7577 token then. Logs: 0.49 s / 0.65 s versus 4 s for its sibling.
- `resume_program.rs` is `target_os = "linux"`, so AC-RESUME-32 program resume (OSC 7577) is not exercised on Windows in CI [inference until run].
- Needs a run: `cargo nextest run -p zookeepr --features test-hooks --test resume_windows -E 'test(a_reported_program_that_is_gone)' --no-capture` in the CI environment. Mark **F** (run it de-elevated, or give the test a hook for the user check).

### 1.6 Minor, same class (not security)
- `dist/tests/install_sh.sh:120` `[[ ! -e $work/zookeepr-install.* ]] || bad "temp dir left behind"`: no glob expansion inside `[[ ]]`, so it always passes. **F**: `compgen -G "$work/zookeepr-install.*" && bad …`.

### Release-gate scope (not a test defect; owner's decision)
`release-gate.py` requires only `e2e-linux-full`, `e2e-windows-full`, `e2e-wsl` (matches E2E.md §5.1) and `release.yml` runs no tests. A red nightly `int-linux-full`, `int-windows-full`, `offline-guard`, `systemd-linux`, `shell-matrix` or `git-matrix` does not block a tag.

## 2. Ten most valuable clean-ups after the release (line counts are **estimates**)

| # | Clean-up | Mark | Test lines | Product lines | Confidence |
|---|---|---|---|---|---|
| 1 | Delete the unused `wsl -l -v` parser and `guest_path`, `default_distro` (`zookeepr-app/src/wsl.rs:85,165,258,497`) with `wsl_tests.rs:316,381,507` | D | ~90 | ~90 | high (no non-test caller) |
| 2 | One log writer instead of `zookeepr/src/log.rs` + `zookeepr-app/src/applog.rs` and their near-identical tests (3 bodies identical: `plan_write_table`, `oversized_record_is_cut_and_reported_whole`, `panic_payload_text`). D14 forbids app→core, so it needs a new shared home (owner decision) | C | ~150 | ~150 | medium |
| 3 | Usage backoff / 3-strike hold / watch rules are proven in `fast_usage_creds`, `scheduler_tests` and `timeline_tests`; fold scheduler cases that timeline repeats. Needs `just mutants -f crates/zookeepr/src/usage/scheduler.rs` before and after | C | ~100 | 0 | low |
| 4 | Delete `zookeepr-app/tests/int_env_close.rs` (whole file) | D | 77 | 0 | high (see 4.3) |
| 5 | Delete never-called `Writer::run_flusher`/`flusher_loop` (`store/writer.rs:131-160`; the daemon uses `flush_due`) with `fast_store.rs:415` and `debounce_tests.rs:91` | D | ~30 | ~35 | high |
| 6 | Delete daemon `fmt_countdown`, `parse_iso_secs` (`usage/time.rs:128,134`; the app has its own `countdown`) with `countdown_units` and their asserts | D | ~25 | ~30 | high |
| 7 | Small unused accessors: `ZoomStep::from_factor/can_zoom_in/out`, `Harness::min_version`, `Rgb::x11`, `Layout::bin_link` (test asserts only), and their tests | D | ~50 | ~50 | high for no caller; check `bin_link` against the installer contract |
| 8 | Restated constants: delete `merge_tests.rs:506`, `store_tests.rs:150`, `render_hold.rs:31`, `status_pace.rs:116`; make `vm/panel.rs:166`, `vm/scrollbar.rs:113`, `vm/sections_tests.rs:22` read `ui-spec.toml` like `rail_tests.rs:61` | D/F | ~30 | 0 | medium (first check no other test pins each value; if none does, F not D) |
| 9 | `vm/status.rs:136 rollup` is only called by its test; make `TreeStatus::new` use it, or move the all-pairs check onto `TreeStatus` | F | ~15 | ~5 | high |
| 10 | `Server::request_focus` (`ipc/server.rs:537`) is only called by `fast_settings.rs:325`; drive that test through a `focus:true` request and delete the method | F | ~0 | ~15 | high |

Total estimate: ~570 test lines (under 0.4 % of ~150,000) and ~375 product lines. There is no large block of junk to remove; the volume is table tests, UI per-scenario rows and real-process tests that each have a distinct subject.

## 3. Patterns seen at least twice that a check could stop
1. **A skip is a pass** (1.2, 1.5, registry_program ×3, drvfs, Store pwsh, pwsh, systemd). Check: one `skip(cap)` helper that panics unless the job declares it lacks `cap`; `ci/test-policy.py` rejects a bare `return` in a `#[test]`; the nightly report fails when a test ran unskipped in no job.
2. **Evidence gates count "nothing" as success** (mutation `n/a` and missing shards, advisory goldens). Check: the release path requires a positive count per shard and a successful baseline; a selftest lists the goldens allowed to be advisory.
3. **Negative/`all` assertion over a defaulted or possibly empty value** (`wsl_keepalive:454`, `agent_launch:442`, `:525`; `wsl/e2e_20.rs:68` `rows` default empty, low). Check: test-policy flags `unwrap_or_default()` feeding `.all(` / `!…contains` in test sources.
4. **Name/AC claims a wider scope than the asserts look at** (`no_harness_config_written`, `never_spawns_codex_app_server`). Review rule in `zk-test-audit`: an absence test names the directory or channel it observes and has a positive control there.
5. **`pub` product items used only by tests** (≥10, section 4.1). Check: a script in `test-policy` listing `pub fn`s referenced only from test code, with an allow-list for seams (this audit's version took a few seconds).
6. **Restated constants** (≥7). Rule: a test whose only asserts compare a constant with a literal must read the value from `ui-spec.toml` or name its DECISIONS entry.

## 4. Findings

### 4.1 Tests of code the product does not call
| Test (`path:line`) | Product item without a non-test caller | What still proves the contract | Mark | Conf. |
|---|---|---|---|---|
| `vm/status.rs:370 ac_tree_20_rollup_takes_the_most_urgent_state` | `rollup` (`:136`); the tree does its own `min_by_key` | `ac_tree_21_tree_glyphs_and_project_counts` (some pairs), `rollup_priority_matches_the_spec`. AC-TREE-20 is named only on the dead path. Added 0b68c0d0 | F | high |
| `zookeepr/tests/fast_settings.rs:325 focus_requested_dropped_without_app` | `request_focus` | product routes via `hub.to_app` (`ipc/conn.rs:525,740`, `agent_ops.rs:136`), `e2e_01` focus step. **Cited by AC-PROTO-40**: the "dropped, never replayed" half is shared `to_app`, the entry point is not | F | high |
| `fast_store.rs:415`, `store/debounce_tests.rs:91` | `run_flusher` | `server.rs` `flush_due` deadline; debounce tests with `poll`. Added 0cdd7b1d | D | high |
| `wsl_tests.rs:316,381,507` | `parse_list_verbose`, `apply_verbose`, `guest_path` | nothing needed (no product behaviour) | D | high |
| `usage/time.rs:255 countdown_units` | `fmt_countdown` | `vm/usage.rs` countdown tests | D | high |
| `msg_tests.rs:23 rgb_x11_scales_each_channel_to_16_bits` | `Rgb::x11` | query replies are libghostty's | D | medium-high |
| `agent/harness_tests.rs:44` (min-version half) | `Harness::min_version` | rest of the test stays | F | high |
| `fast_metrics.rs:488 zoom_steps_walk_the_table_and_clamp` (can_zoom asserts), `:562 from_factor_picks_the_nearest_step` | `can_zoom_in/out`, `from_factor` | clamp asserts stay | F/D | high |

Related: `proto/layout.rs:657 wsl_instance_root` is used only by the testkit and tests; the app computes the same root in `vm/deploy.rs:46 root`. The WSL-root assert in `int_isolation.rs:305` therefore proves the oracle, not the app (`vm/deploy.rs::roots_default_and_isolated_by_full_path` proves the app). Keep; consider one function.

### 4.2 Passes although the thing it guards was not observed
- `agent_launch.rs:442-447 wrapper_fish_and_unknown_shell_fallback`: `runs` defaults to empty and only `!contains("claude")` is asserted. Add `assert!(!runs.is_empty())`. **F**, medium.
- `agent_launch.rs:525-535 spawn_headless_reports_persistence`: compares two looked-up values; two missing keys are equal. Compare with `"durable"`/`"degraded"`. **F**, low.
- `usage/codex_tests.rs:394 never_spawns_codex_app_server`: only checks HTTP endpoints; a spawned process is invisible to it. The missing process audit is already listed under AC-USE-23; rename or leave.
- `zookeepr-app/tests/ui/conn.rs:686 the_app_finds_zookeepr_beside_its_executable`: asserts only when `ZOOKEEPR_TEST_BIN_DIR` is unset; `ui-soft-vk` sets it, so it is empty on `ui-linux` (still real on `ui-windows`). Low.
- Golden tests without an approved baseline are advisory and cannot fail on pixels: `smoke_gate_grid_golden`, `ac_type_13_font_fixture_at_{1,1_25,1_5,2}`, `ac_panel_40/41` (skills wait for the mockup, by decision). All 16 approvals match their files today; a changed PNG would silently become advisory (`harness/golden.rs:314`). Only the user may approve.
- Other silent early returns (green without running): `registry_program_tests.rs:98,150,216` skip as root (`linux` unit job) and elevated (Windows); they do run in `dogfood-linux` as `zk`, by accident of that job. `worktree_matrix.rs:186 repo_on_wsl_drvfs` never runs in CI (manual matrix). `shell_integration` pwsh and `launch_systemd` skip in PR jobs but run in nightly `shell-matrix` / `systemd-linux` (fine). `daemon_job_windows` Store-pwsh skip is already on the allow-list. `ZOOKEEPR_TEST_CAPS`, the E2E.md §2.7 mechanism against this, is set by **no workflow**.

### 4.3 Redundant or trivial
- `int_env_close.rs:31 confirmed_close_removes_a_working_agent_tab` (**D**, high). Regression for 2f2c4543. Now covered by `conn/env/tests.rs:564 close_terminal_forces_past_the_busy_guard` (the app sends `force:true`), `cli_terminal::close_kills_tree_busy_without_force` (core honours it) and `e2e_31_close_dialog_by_mouse` (real app, working agent, confirm, process dies). No AC pointer. Run the two files' mutants once before removal.
- `ui/smoke.rs:178 harness_backend_names_round_trip`, `vm/attention_tests.rs:783 kind_names`: restate a match table. **D**, medium.
- `vm/boot.rs:24` truth table restates `a || b`; `wsl_boot_policy.rs:221` proves AC-WSL-53. **C**, medium.
- `ui/edit_modal.rs:405 ac_modal_13_c3_edit_custom_icon_scenario` → merge into `ac_modal_13_14_17_…` (`:283`). **C**, medium.

### 4.4 Looked at and dismissed
No test lacks a reachable assertion (directly or through helpers). The refusal tests that only assert `is_err`/`is_none` that I read have positive controls or an exact input table. `absent`-style security tests read in full (`repository_files_never_executed_or_read`, `isolated_mode_no_outbound` (strace `-ff`, so its line-prefix filter works), `no_inet_listeners*`, `repo_statusline_sentinel_never_executed`, `redirects_not_followed`, `resume_argv_only_from_table`, the OSC 7577 forgery test, Windows elevation refusal) are sound. Installer tests (`install.sh`, Pester) are strong apart from 1.6. Same-named tests across platforms or levels (`int_pty_windows` / `int_pty_probe`, `fast_spawn` / `term_events`, `worktree` unit / integration) cover different things.

## 5. Verdict per area (random sample, seed 20261222, drawn before reading)

| Area | Tests | Sample | R | F | C | D | Verdict |
|---|---|---|---|---|---|---|---|
| app `tests/ui` | 627 | 30 | 28 | 0 | 1 | 1 | Good. Real window, mostly real core; pixel methods skip on Windows by design and gate on lavapipe |
| `zookeepr/tests` | 624 | 30 | 29 | 1 | 0 | 0 | Very good. Findings 1.2–1.5 are here: the problem is skips and narrow checks, not weak style |
| app `src/vm` | 506 | 30 | 26 | 2 | 1 | 1 | Good. A few restated tables/constants |
| journeys | 67 | 8 | 8 | 0 | 0 | 0 | Excellent: several observations per step through the real app and daemon |
| app `tests/` | 205 | 18 | 17 | 1 | 0 | 0 | Very good |
| `zookeepr/src` units | 1,110 | 30 | 29 | 0 | 0 | 1 | Very good; some dead-code tests |
| app `src` other than vm | 153 | 15 | 13 | 0 | 0 | 2 | Good; dead `wsl.rs` paths |
| proto | 103 | 15 | 14 | 0 | 0 | 1 | Very good (wire contract) |
| vt + sys | 137 | 15 | 15 | 0 | 0 | 0 | Excellent |
| testkit src + tests | 174 | 15 | 15 | 0 | 0 | 0 | Good; they test the harness the journeys depend on |
| ci / dist | (not Rust) | 5 files | 2 | 3 (`release-gate.py` selftest, `mutants_report.sh`, `install_sh.sh`) | 0 | 0 | Good scripts and lints, one serious gate hole (1.1) |

Inventory (lines = test function incl. attributes, not helpers): 3,639 `#[test]` + 67 `zk_journey!` = 3,706. By tier: unit 1,955 / 42.2k; int 627 / 20.2k; ui 627 / 19.2k; int-fast 430 / 9.4k; e2e 67 / 6.3k.

| Owner | tier: tests / lines |
|---|---|
| app tests/ui | ui 627 / 19.2k |
| zookeepr/tests | int 386 / 12.8k; fast 238 / 4.9k |
| app src/vm | unit 506 / 12.0k |
| journeys | e2e 67 / 6.3k |
| app unit (not vm) | 153 / 4.0k |
| app/tests | fast 164 / 3.5k; int 41 / 1.6k |
| core units | usage 188/3.6k, core 158/3.4k, agent 155/2.8k, term 97/2.1k, ipc 98/1.9k, model 95/1.8k, resume 65/1.5k, worktree 36/1.0k, git 34/0.8k, cli 32/0.8k, store 38/0.8k, status 31/0.7k, skill 23/0.5k, pty 29/0.5k, env 16/0.4k, log+serving+layout 15/0.2k |
| testkit | src 119 / 2.3k; tests 55 / 2.2k |
| vt / proto / sys | 119+17 / 2.2k; 25+28+50 / 3.4k; 1 |

## 6. Layer comparison: five central contracts
Counts are name/path matches, so approximate.

| Contract | Unit | Integration | Journey | UI | Does each level add a failure of its own? |
|---|---|---|---|---|---|
| Resume after restart (~180) | `resume/plan_tests` 24, `sched_tests` 19, `program_tests` 13, `osc7577_tests` 7, holder/registry races, app `vm/resume` 9, `conn/env/resume_tests` 6 | `resume_e2e` 20, `resume_typed` 6, `resume_fresh` 4, `resume_program` 2, `resume_windows` 3, `pty_holder` 3, `cli_agent` 4 | `e2e_04` (order, safe mode, backoff), `_05` reboot tray-only, `_13` Windows, `_32` takes keys / no focus steal, WSL variant | `resume.rs` 3, state banner, stat | Yes: decision table; races/thread failures; real kill + files + forgeries; app behaviour; painting. Backoff and safe-mode counting repeat between `sched_tests`, `resume_e2e` and `e2e_04`, acceptably. **Hole: Windows program resume (1.5)** |
| Close / remove with a working agent | `term/control.rs close_refuses_…` (working, blocked), `model::remove_is_refused_…` (**blocked only**), `worktree/remove_tests`, `vm/remove` 13, `vm/close_tests` 15, `conn/env` | `cli_terminal::close_kills_tree_busy_without_force`, `int_env_close` | `e2e_31` close dialog, remove worktree with busy agents, remove from list; `e2e_07` | `ui/close/*` 10 | Yes except `int_env_close` (4.3). Known `project remove` e2e gaps are on the allow-list and not repeated |
| Status display | `status/tests` 21, `attention_tests` 10, `agent/rows`+`wait`, app `vm/status` 15, `agents` 15, `status_pace` 8 | `agent_status_e2e`, `cli_agent`, `fast_status_replay` | `e2e_01` (all surfaces agree), `_15` (two envs), `_12` | `ui/stat*` ~31, `agents` 15 | Yes: daemon derivation; CLI/wire; app mapping; paint and animation; cross-surface agreement. Only the roll-up test sits on dead code |
| Attach and reconnect (~130) | `conn_state` 21, `attach_plan` 5, `bridge_plan` 7, `conn/env`; fast: `fast_attach_streams` 10, `fast_bridge` 13 | `attach_e2e` 7, `attach_repaint` 9, `bridge` 8, `bridge_eof` 2, `int_protocol` | `e2e_03`, `_04` banner, `_31` overlay across daemon kill, `_32` | `conn/real_daemon` 3, `state` 2 | Yes. The two AC-PROTO-21 overflow tests differ (bursts with exact mirror per cycle vs never-ending output); keep both |
| Usage (~300) | ~220 (parsers/credentials, guard, scheduler, timeline, shell, merge, vm 19) + fast 29 | `usage_reporter` 10, `usage_http` 3, `usage_wired`, `usage_e2e` | `e2e_10` ×3 (polling → auth hold → switches) | `ui/usage*` 18, rail | Parsers, wire, display and journey: yes. Guard / scheduler / timeline partly restate one another (clean-up 3) |

## 7. Cost (recorded CI timings; nothing run here)
- Job wall time, PR run: `release-windows` 324 s, `linux` 315 s (build), `ui-windows` 305 s, `windows` 285 s, `ui-linux` 228 s, `int-e2e-windows` 219 s, `int-e2e-linux` 154 s. Nightly: `build-linux` 944 s dominates; test jobs 46–248 s. Builds, not tests, set the time.
- Summed per-test seconds, PR: unit 35 s Linux / 49 s Windows; int+e2e 251 s Linux (journeys 66) / **605 s Windows (journeys 304)**. UI suite wall: 46 s lavapipe, 93 s Windows no-gpu (627 tests).
- Most expensive on PR Windows: `ui_state_windows::a_reader_never_sees_ui_json_…` 14.8 s and `store_windows::a_reader_never_sees_…` 14.3 s (data safety, keep), journeys `e2e_09` 13.8, `e2e_07` 12.6, `e2e_30` ×4 9.7–12.4 s; `worktree_create`/`worktree_remove`/`cli_worktree` together 73 s.
- PR Linux: `attach_repaint::repeated_overflow_recovers_exactly` 8.4 s, `cli_lifecycle_durable_before_reply` 7.1 s, `int_protocol::repeated_overflow_while_output_continues` 6.9 s.
- Nightly: `e2e_20` 35 s, `cli_lifecycle_durable_before_reply` 28 s, `repeated_overflow_while_output_continues` 28 s, `worktree_matrix` ~16 s each.
- Over the unit tier's "one test ≤ 1 s": `put_files_live_and_die_with_their_terminal` 2.4–2.7 s, `fast_codec_props` 2.2–3.3 s, `payload_cap_16mib` 1.3 s. Not worth action on its own.
- None of the slow tests looked at is worthless. 88 checkout tests appear in neither log: newer than the runs, `#[ignore]` (10) or WSL2-only.

## 8. Coverage of this audit
**Read in full**
- The 206 sampled tests (sizes as in §5).
- Every test named in §1 and §4, the relevant product code for each finding, and roughly 60 further security/data-safety, cross-layer-pair and skip-guard tests.
- `ci/release-gate.py`, `ci/mutants-report.sh`, `ci/tests/mutants_report.sh`, `ci/tests/release_gate_lint.sh`, `ci/dist-manifest.py`, `ci/mutants-gate.sh`, `dist/tests/install_sh.sh`, `dist/tests/install_ps1.Tests.ps1`, the CI job definitions; `ci/tests/hooks.sh` first 80 lines only.

**Only scanned by script** (all 3,706 tests): assertion reachability, `is_ok`-only (19), loop/`all` over collections (110), same-function-both-sides (68), constants (42), duplicate bodies/names, conditional-only asserts (4), early returns (~70), unknown JSON keys, product-only-in-tests (83 raw hits, ~16 confirmed), AC ids by tier. Not every raw hit of the loop, comparison and absence-by-name (497) scans was opened; a hit I did not open is not reported and not cleared.

**Not looked at**: `perf` suites beyond one classifier test (`tests/ui/perf.rs`, `testkit/tests/perf_m1`, benches); the other `ci/tests/*.sh` and Python `--selftest`s; most helper/harness code; `ui-coverage`/`e2e-coverage`/`test_pointers` internals; mutation results themselves; whether any finding changes a mutation score (`needs a run`: `just mutants -f <owner file>`).
