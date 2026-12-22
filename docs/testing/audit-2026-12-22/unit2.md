# Audit: lane unit2 (core unit tests, model/worktrees → worktree)

Checkout `zk-wt/s7`, read-only, nothing built or run. All 57 files read in full (test modules of inline files). 527 tests: **R 504, F 4, C 12, D 7**. Per-test marks: `local://audit-unit2.csv`. Paths below are under `crates/zookeepr/src/`.

No test in this lane that guards security, data loss, the protocol or a state file is unable to fail. The one weak claim of that kind (`never_spawns_codex_app_server`) was already in the first audit.

## D (7)

| Test (`path:line`) | What still proves it | AC | Conf. | ~lines |
|---|---|---|---|---|
| `resume/sched_tests.rs:520 crash_window_boundaries` (tests `core::startup::classify`, not the scheduler) | `core/startup_tests.rs::crash_loop_survives_a_reboot_classification` has all four cases (Crash,Crash; 5 min + 1 s; boot changes before the 3rd, all after it; reboot drops older entries); `start_class_table` adds the edges | AC-RESUME-21 (`docs/acceptance/agents-cli.md:125`): move the pointer to `crash_loop_survives_…` | high | 43 (with its `prev`/`boot` helpers and imports) |
| `status/tests.rs:267 herdr_finishes_are_done_until_seen` (ported from herdr) | `idle_after_working_per_harness_flag` (idle-after-working → done, seen → idle), `display_mapping_table` (done/blocked display), `completion_gen_only_on_results` | none | medium-high | 12 |
| `usage/scheduler_tests.rs:177 refocusing_ten_times_within_five_minutes_adds_no_calls` | `usage/timeline_tests.rs::unfocusing_stops_the_timer_and_refocusing_refetches_only_old_data` (same ten-refocus loop on the real service); threshold itself: `refocus_refetch_threshold` | none | medium-high | 15 |
| `usage/scheduler_tests.rs:252 authentication_failures_use_the_same_delays_until_the_hold` | `timeline_tests::three_authentication_strikes_hold_the_token_until_the_credentials_change` asserts the same times `[S,31S,91S]`; hold rules in `auth_hold_strikes_and_manual_retry` | none | medium-high | 13 |
| `store/debounce_tests.rs:81 debouncer_reports_whether_a_change_is_pending` | Nothing needed: `Debouncer::is_pending` (`store/debounce.rs:36`) has no caller but this test. Delete both | under an `AC-PERSIST-17` comment; the AC names `tests.rs::crash_staleness_le_500ms` and `tests/durability.rs` | high | 9 + 3 product |
| `store/debounce_tests.rs:91 the_flusher_thread_…` | Already in the first audit §4.1 (dead `run_flusher`) | — | high | 19 |
| `usage/time.rs:255 countdown_units` | Already in the first audit §4.1 (dead `fmt_countdown`) | — | high | 20 |

## C (12)

**Duplicate base64 codec (3 tests, high).** `usage/b64.rs` (54 product lines + 37 test lines) does what `zookeepr_proto::base64` does: standard alphabet, mandatory padding, canonical trailing bits. `zookeepr-proto/src/base64.rs::tests::{rfc4648_vectors_round_trip, malformed_text_is_refused}` use the same vectors and add `+//+`, `====`, `Zm=v`. Callers to repoint: `usage/inject.rs:82`, `usage/reporter.rs:61`, `agent/hooks/mod.rs:116,133` (plus the tests in `inject.rs`/`reporter.rs`). Then delete the file: `rfc_vectors`, `round_trips_every_byte_and_awkward_text`, `rejects_malformed_input`. ~90 lines. No AC.

**A `#[test]` that calls other `#[test]`s (6 tests run twice, high).** Keep the AC-named wrapper; remove `#[test]` from the callees so they become its helpers. No proof or pointer changes.
- `usage/merge_tests.rs:436 keep_through_error_limits` (AC pointer, `usage-build.md:422`) calls `keep_through_error_limits_thirty_minutes` (:270), `rate_limit_and_stale_token_keep_for_a_day` (:286), `signed_out_unavailable_and_other_account_clear_at_once` (:305), `kept_windows_still_drop_when_their_reset_passes` (:324).
- `usage/store_tests.rs:125 usage_json_contents_and_debounce` (AC pointer, `usage-build.md:480`) calls `file_has_no_credential_field_names` (:54) and `save_waits_five_minutes_from_the_first_change` (:102).

**Shell wiring tests repeated by the timeline, which drives the same `Usage` service (3, medium).**
- `usage/shell_tests.rs:358 second_manual_refresh_inside_thirty_seconds_is_throttled_not_sent` → `timeline_tests::manual_refresh_ignores_the_watch_but_not_the_thirty_second_gap_or_a_switch` (no resend, `MinInterval` until +30 s, cached readings, sends after 30 s). Move the AC-USE-32 pointer (`usage-build.md:351`); that timeline test already serves the AC above it (:341).
- `shell_tests.rs:378 retry_after_blocks_the_next_manual_reload` → `timeline_tests::retry_after_binds_automatic_and_manual_fetches`; "manual goes through at the very end" is in `scheduler_tests::retry_after_binding_and_capped`.
- `shell_tests.rs:340 refresh_of_all_skips_disabled_ones_and_reports_them` → same timeline test as the first (`disabled == [Codex]`, the other two fetched).
~60 lines. Keep `refresh_of_only_disabled_…` (only proof of the all-off `usage_disabled`).

## F (4)

- `usage/merge_tests.rs:506 constants_are_the_documented_durations` and `usage/store_tests.rs:150 save_interval_is_five_minutes`. The first audit (§2 item 8) proposed deleting them "after checking no other test pins each value". Checked: none does — every behaviour test uses the constant symbolically (`NOW - KEEP_MS`, `SAVE_INTERVAL_MS`). So **do not just delete**: put literal times (30 min, 24 h, 10 min, 60 s, 5 min) into the `keep_through_*`, `lapsed_statusline_*`, `reset_times_within_a_minute_*` and `save_waits_*` cases, then drop both. AC: usage keep/save rows. high.
- `usage/copilot_tests.rs:352 credential_files_are_the_config_candidates`: asserts only `len() == 2`; any two paths pass (e.g. one config plus one cache file, which would make the watcher miss a sign-in). Assert `["/h/missing.json", "/h/config.json"]`. low.
- `usage/codex_tests.rs:394 never_spawns_codex_app_server`: as the first audit §4.2; AC pointer `usage-build.md:205`.

## Cost (lane only; savings are estimates)

Most lane tests are ≤ 0.02 s. Ordered by value:

1. **`usage/b64.rs` is ~12 min of mutant time per night** (`mutant-timings.txt`: 58 mutants × 10.2 s build + 2.2 s test). The C above removes all of it, plus its tests. Estimated saving: ~12 runner-min/night.
2. **`term/registry_files_tests.rs::put_files_live_and_die_with_their_terminal`, 2.7 s (PR Linux)** — the slowest unit test here. Cause: large data in an unoptimised build: it base64-encodes 8 MiB three times with the per-byte loop, decodes twice and writes 8 MiB. Change: build the three strings directly — `"A".repeat(11_184_812)` is 8 MiB+1 zeros, `"A".repeat(11_184_811) + "="` is exactly 8 MiB, `"A".repeat(11_184_816)` is over the pre-decode limit. Same branches, same cap edges. Estimate −1 to −1.5 s per zookeepr mutant run that executes it. Needs a run: `cargo nextest run -p zookeepr --features test-hooks -E 'test(put_files_live_and_die)'`.
3. **`term/registry_files.rs::tests::oversized_base64_is_refused_before_decoding`, 0.45 s** — encodes 8 MiB only to take `.len()`. Use the literal `11_184_812` (the encoder's length is proven in proto). −0.4 s per mutant run; no proof lost.
4. **`skill/sys_tests.rs::concurrent_requests_all_succeed`, 2.35 s (Windows)** — repeated setup: 4 threads × 25 × install+remove, each install an fsynced publish. 5 rounds keeps 40 contending requests. Estimate −1.8 s on Windows; Linux time not in the top records. Needs a run to show it still fails with `REQUEST` (`skill/sys.rs:39`) removed, on Windows.
5. **`usage/time.rs` is the second costliest product file (174 mutants, 53 min).** The first audit's item 6 (delete `fmt_countdown`, `parse_iso_secs`, `countdown_units`) is worth more than its line count: estimate 30–50 fewer mutants, 9–15 min/night.
6. `term/registry_tests.rs::a_title_set_before_the_listing_reaches_subscribers_last`, 0.26 s: real 250 ms coalescing window. Only an injected clock would remove it; not worth it.

## Patterns seen at least twice

1. **A test calls other tests** (2 wrappers, 6 callees): added to satisfy an AC test name. `ci/test-policy.py` could reject a call to a `#[test]` fn.
2. **The AC pointer sits on the weaker or misplaced copy** (`sched_tests::crash_window_boundaries`, `shell_tests::second_manual_refresh…`): retiring duplicates needs pointer moves, not only deletes.
3. **One usage rule proven in scheduler sim, shell fake and timeline** (refocus, auth delays, 30 s gap, Retry-After, switches). Keep the pure scheduler/`manual.rs` rule plus one timeline wiring proof. Narrows the first audit's item 3.
4. **Megabytes built to test a length rule** (cost items 2 and 3).
