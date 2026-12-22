# Audit app1: zookeepr-app unit tests (conn, vm a11y..session_tests, and the rest of lane-app1)

Checkout `zk-wt/s7`, read-only, nothing built or run. All 448 tests in the 65 files read in full.
Marks (local://audit-app1.csv): **R 431, F 5, C 7, D 5**. Five of the non-R marks repeat the first audit (see "Already reported").

No test guarding security, data loss, the wire protocol or a state file was found that cannot fail
(upgrade restart guard, paste sanitising/quoting, toast escaping, env snapshot, applock, autostart marker all have
real inputs and assertions).

## F (repair)
| Test | Problem | Repair | Conf. | Lines |
|---|---|---|---|---|
| `crates/zookeepr-app/src/notify_sys/mod.rs:82 write_icon_writes_once` | "Leaves the file alone" is read from mtime only, and both calls are microseconds apart. On a filesystem with coarse timestamps (~4 ms kernel tick on CI ext4) dropping the byte comparison at `mod.rs:31` (rewrite every start) can keep the same mtime and pass [inference]. | Set an old mtime (`File::set_modified(UNIX_EPOCH + 1s)`) before the second call and assert it stays. Check: delete the comparison, `cargo nextest run -p zookeepr-app -E 'test(write_icon_writes_once)'`. | medium | +2 |
| `.../vm/session_tests.rs:255 ac_copy_14_session_placeholder` | Compares `SESSION_PLACEHOLDER` with a literal; the other two asserts follow from the literal. AC-COPY-14 says it is `copy.palette_session_placeholder` within `limits.placeholder_max_chars` (`docs/ui/ACCEPTANCE.md:618`): a spec change passes. No other test reads either key for it. | Read both from `ui-spec.toml`, as `env_chooser.rs title_prefix_is_the_copy_row_template` does. | high | +4 |

## C (merge)
| Test | Keeper and what moves | Conf. | Lines |
|---|---|---|---|
| `vm/conn_state/tests.rs:178 degraded_and_refused_banners` (AC-STATE-11/13) | Every assert is in `conn/env/state_tests.rs ac_state_11_degraded_distro_banner_and_tooltip_text` + `ac_state_13_refused_core_shows_the_update_banner_with_the_live_count` (through the real `EnvConn`) and, for the holder wording, `a_core_without_the_holder_warns_that_its_restart_ends_the_terminals`. Caveat: `state_tests` is `gui`-gated (`lib.rs:8`) and does not run per mutant, so first diff `mutants-diff` on `vm/conn_state.rs`; keep if it is the only per-mutant killer of an arm (`note_per_degraded_marker_and_warnings` and `update_pending_banner_until_confirmed` cover most). | medium | -25 |
| `vm/conn_state/tests.rs:331 banner_keys_texts_and_actions` | Keys and actions are asserted by `disconnect_banner_fallback_and_recovery` / `update_pending...`; move the two `text()` and `actions()` asserts for `Disconnected`/`NotRunning` into the former. | medium | -10 |
| `vm/keymap/tests.rs:93 defaults_are_the_plan_table` | `tests/fast_keymap.rs ac_key_01_defaults_equal_spec_keys` pins every binding, `chord_for`, `action_for` and the count against `ui-spec.toml`; `ac_key_02` checks all are global. `fast_*` runs per mutant. Move only `Keymap::default() == Keymap::defaults()`. The `25` and the chord list are a second hand-kept copy of the spec table. | high | -18 |
| `vm/drvfs.rs:75 a_git_project_on_a_drive_in_a_distro_is_warned_about_by_name` | `copy_matches_the_spec` (same input, text equals the spec template); move the `kind` and `reveal` asserts there. | high | -8 |
| `vm/e2e_control.rs:779 parses_the_press_request` | A missing row of `parses_every_request`. | high | -6 |
| `vm/remove.rs:482 the_discard_dialog_keeps_the_branch_choice` | `dirty_asks_to_force_once_other_refusals_explain` builds the same dialog; add its one `action_for(Confirmed, false)` assert there. | medium | -9 |

## D (delete)
| Test | Already proven by | Conf. | Lines |
|---|---|---|---|
| `vm/conn_state/tests.rs:157 a_failed_first_attempt_is_a_disconnect` | `no_welcome_within_45s_ends_attempt` (same file, lines 117-121): loss before any welcome gives `Disconnected{since}` and a 1 s retry. No AC. | high | -8 |
| `vm/env_chooser.rs:504 selecting_a_stopped_distro_is_not_a_start` | `rows_resolve_against_the_snapshot` (row 2 = `Select("wsl:Arch")`), `panel_content`, `stopped_distro_is_touched_only_by_cache_and_confirmed_start`, `one_row_per_visible_environment_in_rail_order` (title). No AC. | high | -15 |
| `vm/rail_tests.rs:568 element_ids_follow_the_test_plan` | `ac_rail_03_stop_order_is_visual_order` asserts env, search, all three usage and config ids; `wsl_env_id` builds the rail's ids (`vm/rail.rs:577`), asserted by `ac_rail_03_user_order_then_native_then_discovery`. | high | -8 |
| `vm/palette/row.rs:239 builder_sets_every_field` | Echo of builder setters. Each field is asserted through a real producer: `new_worktree::ac_wt_02` (lead, mono, second, end, fixed), `jump::chooser_lists_programs_on_path_with_their_chords` (chord, group), `jump::go_to_project_spans_environments` (muted), `jump::worktree_rows_show_branch_and_project` (detail, end). No AC. Run `just mutants -f crates/zookeepr-app/src/vm/palette/row.rs` first. | medium | -30 |

Total estimate: about -140 test lines.

## Already reported by the first audit (marked in the CSV, nothing added)
`vm/boot.rs:24` (C), `vm/attention_tests.rs:783 kind_names` (D), `vm/panel.rs:166`, `vm/scrollbar.rs:113`,
`vm/sections_tests.rs:22` (F). That is 1 C, 1 D, 3 F of the totals above, so new in this lane: F 2, C 6, D 4.

## Cost (all savings are estimates)
This lane is cheap. Recorded maxima (`test-timings.txt`): 0.17 s, 0.13 s, 0.07 s, then nothing above 0.05 s; no other lane test matters.
`mutants.toml` builds app mutants with `--no-default-features --lib --bins --test=fast_*`, so `conn/`, `ui/`,
`notify_sys/`, `tray_sys/` tests do **not** run per mutant; only `vm/`, `applog`, `icons`, `font_files`,
`reveal_plan`, `dozen` of this lane do. Under nextest they run in parallel, so these savings are CPU more than wall.

1. `vm/edit/tests.rs:359 ac_modal_13_14_custom_icon_searches_and_picks` (0.17 s Windows; per mutant): large data. It
   inflates and searches the >10,000-line glyph table to pick one glyph. Feed `set_query` a six-line fixture with the
   five "rust" names and `f1617`; the real table stays covered by `ac_modal_15_the_table_inflates_on_first_use_and_stays`
   (add one `search(TABLE.lines(), "rust")` assert there only if the real names matter, which gives most of the saving
   back). Estimate ~0.1 s per app mutant at most.
2. `notify_sys/linux.rs:159 notify_and_action_invoked` (0.13 s, unit job only): real waiting, a fixed 100 ms
   "no second click" window. Show a second toast, invoke it, and expect its id next: ordering on one bus proves no
   duplicate without the sleep. Estimate 0.1 s per Linux unit run.
3. Nothing else is worth changing (`braille_patterns...` 12,800 cell sizes, 0.04 s; `the_default_cap_is_5_mib` writes
   5 MiB, 0.02 s; `link_reports_the_bridge_pid_once_it_runs` real processes, 0.05 s).

## Patterns seen at least twice
- A small "named behaviour" test whose every assert a neighbour in the same module already makes
  (conn_state x2, env_chooser, rail, remove, drvfs, e2e_control). A review rule, not a check.
- "Spec value" tests that compare constants with literals instead of reading `ui-spec.toml`
  (`ac_copy_14` plus the three in the first audit).
