# Audit lane app2 (checkout zk-wt/s7 @ c160693a, read-only; nothing built or run)

415 tests in 47 files, each read. **R 390, F 5, C 7, D 13.** Marks: `local://audit-app2.csv`.
No security, data-loss, protocol or state-file test in this lane is unable to fail. The closest is F1 (login-entry security of daemons).
Paths below are under `crates/zookeepr-app/`. Line figures are estimates.

## F: repair
| # | Test | What it cannot catch | Fix | AC | Conf. | Lines |
|---|---|---|---|---|---|---|
| F1 | `tests/autostart_windows.rs:24 only_app_run_entry` | `query()` ignores the exit status. A failing `schtasks /query` (or `reg query`) gives empty stdout, and both "does not reference zookeepr.exe / this instance" asserts pass without having looked | assert `out.status.success()` in `query` | AC-WSL-55 | high (mechanism); low chance today | +1 |
| F2 | `tests/wsl_boot_policy.rs:221 boots_live_agent_distros_and_selected_only` | The "spawn recorder" is the test's own: `start()` (`:187-216`) formats `wsl.exe -d <distro>` strings from its own filtered list and repeats them over a simulated 10 min. The spawn asserts restate the `linked` asserts; a session that dials an unlinked distro later passes | drop the loop and spawn asserts, keep the two connect sets and the read audit. The "no spawn over 10 min" clause is then visibly unproven here (e2e_23 runs the real app) | AC-WSL-53 | high | -18 |
| F3 | `tests/notify_dbus.rs:207 ac_tray_16_os_toasts_off_raises_none` | "No toast" is read after daemon status + 100 ms sleep; nothing shows the app has processed the `attention` event yet. With the config ignored and a slow runner it passes. Test 1 waits on state for its toast, this one only sleeps | first `app.wait` on the app's own view of the tab being blocked, then query toasts | AC-TRAY-16 (unit proof: `vm/attention_tests.rs:357 os_toasts_off_suppresses_toasts_only`; this is the only config-to-app wiring proof) | medium | +3 |
| F4 | `src/vm/status.rs:359 ac_tree_20_rollup_takes_the_most_urgent_state` | already in first audit (dead `rollup`) | as there | AC-TREE-20 | high | - |
| F5 | `tests/fast_metrics.rs:488 zoom_steps_walk_the_table_and_clamp` | already in first audit (`can_zoom_*` asserts on unused code) | as there | - | high | -5 |

## D: delete
| Test | Why / what still proves it | AC / pointers | Conf. | Lines |
|---|---|---|---|---|
| `src/vm/status.rs:518 ac_stat_10_a_result_turns_idle_…` | The daemon's "seen" step is hand-built (`result(Shown::Idle, …)`), so the transition in the name is never exercised. `tests/ui/stat/seen.rs:47` (same name) does it against a real core; `vm/conn_state/tests.rs::visible_only_on_selected_env` covers `view_for`; `status.rs:256 ac_stat_09_display_state_mapping` covers Done/Error/Idle | AC-STAT-10 lists "unit, interact": move the id onto `ac_stat_09` | medium-high | -55 |
| `src/vm/status_pace.rs:116 ac_stat_13_the_window_is_a_quarter_second` | first audit; confirmed: `:121 …first_status_shows_at_once…` pins 250 via `due_ms: 1_250` | AC-STAT-13 stays | high | -4 |
| `src/vm/tree/tests.rs:354 ui_keys` | same three formats asserted by `:201 rows_flatten_projects_groups_and_worktrees` (every row's `ui_key`, incl. `p_00000001/Experiments`) | none | high | -6 |
| `src/vm/ui_state/tests.rs:523 file_names` | `.bak`, `.tmp.<pid>`, `.corrupt-<unix>[-n]` asserted as literal names by `publication_order`, `recovery_from_bak_and_quarantine`, `garbage_current_file_is_quarantined_not_backed_up` | AC-PERSIST-27 does not cite it | medium-high | -8 |
| `src/vm/skills_tests.rs:304 installed_fixture_state` | stop list is identical to `stops_follow_the_fixture_walk`; answer-updates-row is `activating_sends_one_request_per_action` | none found | medium | -22 |
| `src/vm/skills_tests.rs:515 start_line_names_the_distro` | `states_actions_and_stopped_env_disabled` already asserts `Start Arch to manage skills` | none found | medium | -5 |
| `src/wsl_tests.rs:316,381,507` (verbose ×2, `guest_path`) | first audit; still no product caller at c160693a | - | high | -90 |
| `tests/fast_metrics.rs:562 from_factor_picks_the_nearest_step` | first audit; still no caller | - | high | -15 |
| `tests/int_env_close.rs:31` (file) | first audit | - | high | -77 |
| `tests/fast_config/template.rs:36 template_parses_to_defaults` | `tests/fast_config.rs::first_run_writes_the_template_once_and_loads_defaults` loads `TEMPLATE` and asserts no warnings, empty diff, `Config::default()` | none found | high | -6 |
| `tests/int_wsl_deploy.rs:555 bundle_hash_matches_the_targets_sha256sum` | `fresh_empty_home` (`:241`) asserts target-side `sha256sum` of the deployed file == `b.sha256` (`published`), and the script itself refuses a wrong hash; len and vector: `src/wsl_deploy.rs::tests::bundle_hashes_length_sha256_and_fnv_key` | none found | high | -30 |

## C: merge
| Test | Into | What moves | AC / pointers | Conf. | Lines |
|---|---|---|---|---|---|
| `src/vm/status.rs:305 badge_only_while_connected_and_the_title_is_their_sum` | `:291 title_count_blocked_connected_envs` | the three `badge_count` asserts. The "sum" assert compares `title_count` with its own definition | AC-RAIL-07, AC-NOTIF-10 | high | -10 |
| `src/vm/ui_state/tests.rs:683 ui_json_env_selection_round_trip` (crash loop only) | `:225 ui_json_round_trip_and_faults` | nothing: its loop asserts whole-state equality for the same states at every `FaultPoint`. Keep the JSON-shape and `.bak` fallback halves | AC-PERSIST-27 cites both already | high | -18 |
| `src/vm/usage_tests.rs:468 civil_dates` | `:457 civil_dates_across_centuries` | epoch, Dec 31/Jan 1, before-epoch rows | none | medium | -9 |
| `src/vm/skills_tests.rs:64 states_actions_…` (literal labels only) | `copy_matches_the_ui_spec` | it already checks status, action and target labels against ui-spec; keep `action_for`, `target_key`, stopped/starting | AC-SKILL-18 | high | -12 |
| `tests/fast_metrics.rs:667 chords_clamp_at_50_and_300_and_reset` | `zoom_state_reports_whether_the_level_changed` | the 7-in / 5-out counts follow from the pinned step table | none found | medium | -20 |
| `tests/unc_routing.rs:8 wsl_unc_paths_route_to_distro` | `src/wsl_tests.rs:438 project_paths_route_to_their_environment` | one case, `\\?\UNC\wsl.localhost\Ubuntu\srv\x`; rest is already there | AC-PROJ-32 pointer, `ci/test-areas.txt:14,30` | high | -28 |
| `tests/tray_lifecycle.rs:84 tray_only_stays_connected` | `:115 tray_only_cli_status_and_new` (same steps via CLI) | `core_status().app_attached`; AC-CORE-41 words "wire `terminal.new` from a cli connection" (the CLI is one) | AC-CORE-41 and AC-CORE-09 cite it | medium | -30 |

## Cost
Lane unit and `fast_*` tests are all ≤0.05 s recorded except `fast_applog` (0.19 s) and `fast_env_audit` (0.09 s). App mutants: about 4,224 per night at 2.1 s test time each (sum of `mutant-timings.txt`), build 4-5 s.

1. **`fast_env_audit` runs for every app mutant and cannot kill one** (it greps source text for spawn/UNC tokens; a mutant adds none). Same for `fast_vm_boundary` (0.10 s, outside this lane). Exclude both binaries in `.config/nextest.toml` `profile.mutants` and `MUTANTS_FILTER` (keep them in the unit job). Saving, estimate: up to ~0.1-0.2 s of test work per mutant; a few minutes of wall time per night at most, since nextest runs in parallel.
2. `fast_applog` starts 3 child processes although the `fast_*` tier says "no spawn". **Keep**: it is what kills `applog.rs` mutants.
3. `tests/tray_windows.rs:93` (2.4 s): fixed 2 s `ALIVE_FOR` sleep to see the app did not quit. The later click-and-reopen already fails if the process died; 300 ms is enough (close and quit run in one message, per the comment). Estimate -1.7 s per Windows int run.
4. `tests/autostart_windows.rs` (7.1 s): [inference] `schtasks /query /fo csv /v` dumps every task on the runner; the rest is daemon + one pwsh. Needs a run: `Measure-Command { schtasks /query /fo csv /v }` against `/query /xml`, which also carries the action paths. Estimate -3 to -5 s if confirmed; do F1 with it.
5. `tests/notify_timeline.rs` (3.1 s): 100 ms quiet drain at every one of 14 timeline steps plus repeats. Events share one ordered connection, so an extra toast shows up in the next step's slice; a `status` round trip per step plus one quiet drain at the end keeps the proof [needs a run to confirm ordering of `attention` against the reply]. Estimate -1 s.
6. `tests/notify_dbus.rs:96` (1.5 s): after `wait_exit` it spawns a third agent and sleeps to show "no Notify after Quit"; the only app process is already gone. Estimate -0.3 s.
7. Deleting/merging above: `int_env_close` -1.1 s, tray merge -0.8 s, `bundle_hash` -0.4 to -0.8 s (one `useradd`/`userdel` pair on WSL), `unc_routing` one less test binary to link in the int build (estimate, seconds).
8. `int_wsl_deploy::corrupt_existing_binary_replaced` (4.3 s, WSL): `wsl.exe` round trips over four corruptions. AC-WSL-04 names all four; leave.

## Patterns seen at least twice
- **Absence asserted without proof that the look happened**: F1 (ignored exit status), F3 (sleep instead of a positive control).
- **The test supplies the outcome it asserts**: F2 (its own spawn log), `ac_stat_10` (its own "seen" record).
- **The same rule in two places in one crate**: `unc_routing`/`wsl_tests`, the two tray-only tests, deploy hash, skills labels, `file_names`, `ui_keys`, the `ui.json` crash loop.
- **Source-text scans named `fast_*`** pay per mutant for nothing (`fast_env_audit`, `fast_vm_boundary`).

## Coverage
All 47 files' test code read; helper bodies of a few integration files (`smoke_identity`, `tray_dbus`, `autostart`, `single_instance` scaffolding) only as far as the tests needed. Silent skips and the release gate left out (GateTruth). No mutation run: before deleting, `just mutants-diff` will not see test-only changes; run cargo-mutants on `vm/status.rs`, `vm/skills.rs`, `vm/ui_state.rs`.
