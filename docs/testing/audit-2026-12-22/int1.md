# Audit lane int1: core integration tests A to git_fixture

Checkout `zk-wt/s7`, read-only; nothing built or run. All 53 files read in full. 379 `#[test]` functions (incl. 4 helper
"tests" `input_logger`, `launcher_probe`, 2× `child_probe`, marked R): **R 361, F 7, C 4, D 7**. Ledger: `audit-int1.csv`.
Paths below are under `crates/zookeepr/tests/`. Line counts are estimates.

## F: keep the contract, repair the assertion (new)

### F1 `cli_worktree.rs:221 own_env_only`: the daemon can't see the fake `wsl` (high)
- The fakes' dir goes on `PATH` of the **CLI process only** (`inst.cli().env("PATH", path)`, `:266-273`). The daemon
  was already started by `instance()` (`git_fixture::serve`), and every listed verb does its work in the daemon.
- Can't catch: the daemon running `wsl`/`wsl.exe` for `project add`, `worktree create/remove`, ... `!log.exists()`
  holds regardless. No other test has a `wsl` stand-in for the daemon (searched `crates/`).
- AC-CLI-10 ("never invokes it for any verb"). Repair: write the fake into `<h>/fakebin/` (first on the daemon's PATH,
  testkit `instance.rs:13`), and run one positive control that the stand-in logs when called. ~5 lines.

### F2 `codex_session.rs:232 concurrent_panes_never_share_id`: rollout file written where nothing would look (high)
- The rollout goes to `<h>/codex-home/sessions/...` (`:253`). An isolated instance's Codex home is
  `<h>/providers/codex` (`zookeepr-proto/src/layout.rs:336-337`); `codex-home` appears nowhere else in the repo.
- Can't catch: a daemon that scans `$CODEX_HOME/sessions` and binds `U3`. The "never share" half is sound.
- AC-AGENT-44 ("a rollout file under the fixture `$CODEX_HOME/sessions/` binds nothing"). Repair: write under
  `inst.layout().providers.codex`. 1 line.

### F3 `agent_quit.rs:75 an_agent_quit_with_0_drops_to_a_shell_in_its_tab`: absence with no positive control (low)
- `:105-110` asserts no upsert with `exit_code 0` over `upserts(&app, &t)`, which may be empty (renamed field, no
  events: passes). Add `assert!(shown.iter().any(|u| u["kind"] == "shell"))`. AC-AGENT-49.

### Already in the first audit (marked F/D again, evidence there)
F: `agent_launch.rs` `no_harness_config_written` (:614), `wrapper_fish_and_unknown_shell_fallback` (:412),
`spawn_headless_reports_persistence` (:525); `fast_settings.rs:325 focus_requested_dropped_without_app`.
D: `fast_store.rs:415 flusher_thread_publishes_pending_bytes_on_shutdown`.

## C: merge

| Test (`path:line`) | Keeper (assertions read) | AC / pointer to move | Conf. | Lines |
|---|---|---|---|---|
| `attach_e2e.rs:19 split_utf8_across_attach` | `attach_repaint.rs::split_sequences_never_orphaned`: CORPUS has `\xc3\xbc`, split at every offset incl. 1, real PTY + socket, attach in between, mirror == daemon, no U+FFFD | AC-VT-20 (`terminal-wsl.md:419`); AC says 50 ms gap, keeper has none | medium-high | 22 |
| `attach_e2e.rs:101 lagging_viewer_gets_recovery_paint` | `attach_repaint.rs::repeated_overflow_recovers_exactly`: 20 cycles, recovery paint with 0 history, uncredited ≤ window, mirror catches up; `Viewer::apply` rejects a second outstanding paint; first paint non-recovery in `attach_frame_order` | AC-VT-27 (`:468`; it words the input as 12 MiB, keeper bursts 6 MB per cycle: amend) | medium | 28 |
| `attach_e2e.rs:194 welcome_reports_ghostty_1_1_0` | `fast_serve.rs::welcome_fields` asserts `ghostty == "1.1.0"` over the same in-process `Server::start` | AC-VT-29 (`:482`), `usage-build.md:713` | high | 13 |
| `concurrent_cli.rs:210 held_create_outlives_its_client_and_is_fetched_by_op_id` | `cli_worktree.rs::long_op_timeout_reports_op_id` (same held create, deadline, op id, `op.result` done) + `create_survives_client_disconnect` (status lists pending, then done). Move two assertions into `long_op…`: `op.result` = pending while held, `core.restart{if_idle}` = busy (0,1) | AC-PROTO-15, AC-CLI-38 pointers; E2E.md INT-04 | medium | ~40 net |

## D: delete

| Test (`path:line`) | Why / what still proves it | AC | Conf. | Lines |
|---|---|---|---|---|
| `bridge.rs:192 eof_either_side_exits` | `bridge_eof.rs::eof_either_side_ends_bridge` (a) stdin EOF: exit 0 ≤1 s, app gone ≤1 s; (b) daemon killed: stdout EOF, exit 0 ≤1 s. Same real daemon + bridge | AC-WSL-33 (`terminal-wsl.md:742` already names the keeper) | high | 21 |
| `fast_env.rs:72 path_script_contains_marker` | `login_path_parses_through_noisy_shell` and `interactive_run_falls_back_to_plain_login` run the script and parse both markers | none | high | 5 |
| `fast_env.rs:259 probe_debug_shows_facts` | pins the hand-written `Debug` text of `Probe` (`env/mod.rs:44`); no user or caller reads it. Delete the impl too only if nothing formats a `Probe` (needs a compile) | none | medium | 12 |
| `fast_spawn.rs:328 host_os` | restates `const Os::HOST = if cfg!(windows)...`; every real terminal start would show a wrong value; a const is no mutant | none | medium | 4 |
| `fast_usage_http.rs:149 fixture_answers_in_order_and_records_requests` | tests the scripted double `usage::http::Fixture`, not product behaviour; `claude_tests`/`codex_tests` use it and would fail if it broke (double lives in product code, `http.rs:251`) | none | medium | 16 |
| `fast_model.rs:438 newer_version_refuses_to_open` | `fast_state_files.rs::a_newer_workspace_is_refused_and_left_as_it_is`, case "a higher version": same `Service::open`, exact `TooNew`, message, primary and `.bak` bytes unchanged | AC-PERSIST-30 cited by the keeper | high | 16 |

Total C + D (new): ~180 test lines. Run `just mutants -f` on `env/mod.rs`, `usage/http.rs` before and after (needs a run).

## Cost, most valuable first (all savings are estimates)

1. **`cli_contract::cli_lifecycle_durable_before_reply`: 28 s nightly, ~7 s PR.** Why: 50 serial rounds, each three CLI
   processes, a daemon autostart, a holder, two kills. Change: 5 homes × 10 rounds side by side, as
   `durability.rs::in_every_home` already does; still 50 repetitions (AC-PERSIST-26), safe mode still reached per home.
   Saving ~3/4: 28 → ~7 s.
2. **`bridge::attach_echo_64mib_byte_exact_through_a_real_daemon`: 7.1 s.** Why: large data; no AC asks 64 MiB here
   (AC-WSL-34 is `verbatim_relay_any_version`). Change: `TOTAL` 8 MiB, still 32× the in-flight window and 8× the
   credit window. Saving ~5.5 s.
3. **`attach_client` polls do full screen dumps** (`attach_client/mod.rs`). Why: `visible()` is
   `Screen{text: "", ..screen(t)}`, so it still formats the whole 10k-line history and then drops it, for mirror *and*
   daemon, after every frame in `until`; the `eventually("the burst", || daemon(..).text.ends_with(..))` loops build
   all cells + history every 5 ms under the VT lock. Change: `visible()` without `read_text`; poll the last line only.
   Touches `repeated_overflow_recovers_exactly` (11 s), `credit_window_1mib…` (3.3 s), `lagging_viewer…` (2.2 s) and
   `fast_attach_streams` (per mutant). Share of time not measured: needs a run,
   `cargo nextest run -p zookeepr -E 'test(repeated_overflow_recovers_exactly)'`. Guess 2–5 s. The 20 cycles stay
   (AC-PROTO-21).
4. The C rows: `held_create…` ~2.5 s, `lagging_viewer…` ~2.2 s (`split_utf8…`, `welcome…` < 0.2 s).
5. **Per-mutant `fast_*`** (CPU seconds; wall gain smaller because tests run in parallel):
   - `fast_attach_streams::an_overflow…` 0.66 s: ~30 MiB through a debug VT; 5 live cycles → 2. ~0.35 s.
   - `fast_exec::timeout_kills_child_and_grandchildren` 0.43 s: real 400 ms wait → 200 ms; `concurrency_is_bounded_at_two`
     0.32 s: child sleep 0.1 → 0.05. ~0.35 s together.
   - `fast_bridge::relays_verbatim…` 0.27 s: 8 MiB each way → 1 MiB. ~0.2 s.
   - `fast_serve::stuck_client…` 0.69 s: the second `publish(200)` only needs to pass the 8 MiB cap; ~150. ~0.1 s.
     `an_overflow` and this one prove the caps themselves: shrink only as far as the cap is still crossed.
   - ~1 CPU s per mutant in total, about 2.5 CPU-hours a night at 9,100 mutants.
6. Not diagnosed: nightly 4–8 s for `codex_session::forged_or_foreign…`/`concurrent_panes…` and `agent_launch` codex
   tests, while `authenticated_7577_captures_uuid`, which also spawns Codex, is 0.52 s. The numbers are slowest-of-all-jobs;
   needs a timed run before changing anything.

Looked at, leave: `terminal_verbs_autostart_variants` (20×16 is AC-CORE-49's own wording), `slow_app_reader_recovers`
(20 MB is AC-PROTO-36), `verbatim_relay_any_version` (64 MiB is AC-WSL-34), `pty_reader_never_blocked_by_viewer` (100 MiB
is AC-PROTO-22).

## Patterns seen at least twice
- **An absence assertion watches a place the offender never writes**: fake `wsl` on the CLI's PATH only (F1), rollout in
  a dir that is not `$CODEX_HOME` (F2), and the first audit's harness-config sentinels. Rule: an absence test has a
  positive control through the same channel (call the stand-in as the daemon would; assert the dir is the layout's own).
- **Hand-typed instance paths**: F2 and the earlier `providers/` finding would not happen with
  `inst.layout().providers.*`.
- **Same transport rule in two real-daemon suites of one milestone**: `attach_e2e` vs `attach_repaint`, `bridge` vs
  `bridge_eof` (also `bridge_eof`'s case (d) repeats `bridge.rs::error_one_json_line_exit_3`; AC-PROTO-35 lists (d), kept).
- **Restated `cfg!`**: `fast_spawn::host_os`, `fast_git_refresh::native_mode` (kept: the only statement that Linux uses
  batch mode, a platform difference).

## Left out
Silent skips and release gate (GateTruth). No mutation or `git log -S` evidence was gathered (no builds; D rows rest on
reading the keeper's assertions).
