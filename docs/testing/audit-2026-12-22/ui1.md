# Lane ui1: UI pixel and window tests, part 1 (checkout zk-wt/s7, read-only; nothing built or run)

165 tests: **R 140, F 9, C 13, D 3**. Marks: `audit-ui1.csv`. Paths below are under `crates/zookeepr-app/tests/ui/`.
No F guards security, the protocol, data loss or a state-file format. The first two F claim a guarantee they cannot check.
AC ids are those the test cites; line counts are estimates.

## F: keep the contract, repair the assertion

1. `a11y/names.rs:153 ac_a11y_06_every_pointer_only_control_has_a_keyboard_path` (AC-A11Y-06). High.
   Renders nothing. It checks a hand list `POINTER_ONLY` for "action id is registered / key string parses". A new clickable element
   with no keyboard path, or a listed action that no longer reaches its control, passes. Nothing else proves the AC
   (`key_focus.rs:455 ac_modal_29_d` cites it but tests mouse clicks). Fix: render c3-main / c3-edit-project / f3-palette, enumerate the
   clickable element ids (or AccessKit nodes), require each to be a tab stop or in the table, and run each table entry's action/key.
   Needs a product way to list clickables if ids do not show it. +40 lines.
2. `env_snapshot.rs:225 ac_state_25_stopped_distro_shows_its_cached_tree_muted` (AC-STATE-25, D37). High for the line, medium for impact.
   "Arch never started" is `bridge_pids()` has no `wsl:Arch`, but Arch's launch is `stopped_core()`, a program that does not exist: a
   start attempt leaves no pid either. The `panel.notice:stopped` assert is the only indirect guard. Fix: give Arch a marker-writing launch
   as `root_wiring/through_root.rs:105` does (`silent("Arch", Some(&marker))`), or delete the vacuous lines (-5).
3. `copy.rs:342 ac_copy_01_02_05_06_07_10_11_cover_every_mockup_scenario` (AC-COPY-11 and others). High.
   Compares the hand list `COVERED` with the fixtures, not with the tests that exist. `c3-usage` is listed, but **no `ac_copy_11_c3_usage`
   exists** (`copy/frames.rs` has 15; `skills/real.rs` adds only s4). So AC-COPY-11's full-frame and demo-content checks never run on
   c3-usage (only its golden, `usage.rs:479`). Fix: add the case; drive both generic criteria from one macro/table that also generates the
   list. +5 lines.
4. `close/tabs.rs:55 ac_tabs_20_working_and_blocked_agents_ask_first` (AC-TABS-20). Medium-high.
   Claims "`x`, middle-click or Ctrl+Shift+W ... daemon gets terminal.close only after `Close tab`". It uses only Ctrl+Shift+W and never
   activates `Close tab`, so a confirm that sends nothing for an agent passes. Partly covered by `e2e_31_close_dialog_by_mouse` (working
   agent, x, confirm) and `vm/close_tests.rs::working_and_blocked_agents_ask_with_the_mockup_copy`. Fix: confirm once and assert the request (+4).
5. `close/tabs.rs:6 ac_tabs_13_close_through_the_fake_daemon` (AC-TABS-13; also asserts AC-KEY-07, AC-TERM-08). Medium.
   `terminal_focused()` after launch/cancel and `pty == 0` are produced by the test's own `Host` (`close.rs` `open`, `resolve_dialog`,
   `on_key`), not by the app. Real proof: `key_focus.rs ac_key_07_c_dialog_returns_to_the_terminal`, `ac_key_08_b` (real root).
   Terminal focus at launch (AC-TERM-08) is not shown by this or by `palette.rs:198`, which also uses its own `Host`. Fix: delete those asserts here and in `ac_modal_29`/`ac_modal_38` (-6); keep the strip/dialog-event asserts.
6. `a11y/names.rs:70 ac_a11y_08_controls_are_named_where_gpui_exposes_them` (AC-A11Y-08). Medium.
   The test names the text field itself (`.named("Name")`) then asserts that name, so the Edit modal's fields are unproven; it focuses the
   dialog and never asserts the reported focus, which the module doc claims. Fix: take the field from the real Edit modal; assert `tree.focus`.
7. `edit_modal/u5.rs:81 ac_modal_02_opens_with_focus_in_the_name` (AC-MODAL-02). Low.
   Expected name is computed from `Edit::selects_name()` (product, `vm/edit.rs:483`). Write the literal `zookeeprzk`
   (`edit_modal.rs ac_modal_09_10` already pins it). -6 lines.
8. `edit_modal.rs:390 ac_modal_22_c3_rename_scenario_sends_nothing` (AC-MODAL-22). Low.
   Never looks at requests; only title and error. Rename to what it checks. "Sends nothing" is proven by `ac_modal_22_23_24_validation...`.
9. `conn.rs:686 the_app_finds_zookeepr_beside_its_executable`: already in the prior report (asserts only without ZOOKEEPR_TEST_BIN_DIR).

## C: merge into a named test

| Test (`path:line`) | Into | What moves; evidence | Conf. | Lines |
|---|---|---|---|---|
| `edit_modal/u5.rs:663-691` `ac_modal_32`..`36_*_golden` (5) | `copy/frames.rs ac_copy_11_c3_{edit_project, edit_custom_icon, edit_custom_color, edit_worktree, rename}` | Same `Scenario::new(x).render().golden()`; `one_state_per_frame` adds more. Carry the AC id in the name or `ci/test-pointer-allow.txt` | high | -30 |
| `close/confirm.rs:116 ac_modal_37_f3_confirm_golden` | `ac_copy_11_f3_confirm` | Same golden; move the three `has_id(dialog...)` asserts | high | -18 |
| `edit_modal.rs:405 ac_modal_13_c3_edit_custom_icon_scenario` | `ac_modal_13_14_17_...` | Already in the prior report | medium | -14 |
| `edit_modal.rs:601 ac_modal_16_choose_image_refuses_...` | `edit_modal/u5.rs ac_modal_16_a_chosen_image_...` | Both choose an image, Save, assert the request. Move the `notes.txt` refusal (2 asserts, `modal.error`) into u5 (AC-MODAL-16) | medium | -30 |
| `env_chooser.rs:333,370,437` (AC-PAL-13, AC-STATE-06/07), all 3 | `root_wiring/through_root.rs:105 ac_state_06_07_stopped_distro_notice_through_the_root` | The test `Host` re-implements select/start/ask and records into its own `Platform` log, so "nothing starts" is the Host's answer. The root test proves list, no start, confirm, Escape, Starting with a marker file. Move: `Cancel` row, Enter on the focused notice action, row heights, no second confirm (also `vm/env_chooser.rs only_stopped_wsl_distros...`, `notice_per_state`) | medium-high | -450 |
| `conn.rs:597 real_daemon_new_tab_echo_hi` | `conn/real_daemon.rs real_daemon_reconnect_after_kill` | Same start + `new_tab_and_run`; move `banner == None` and `tabs.len() == 1` before the kill | medium-high | -9 |
| `env_switch.rs:68 ac_rail_14_switching_back_...` (AC-RAIL-14) | `ac_tray_18_a_click_after_an_environment_switch_...` | tray_18 has the same two cores, tab and `live_with_history`; add one rail switch back before the toast. Also `e2e_18` "and the distro again" | medium | -9 |

## D: delete

- `conn.rs:155 sink_gates_input_while_disconnected`: `src/conn/mirror.rs::input_flows_only_while_open_and_attached` proves the same gate
  (and detach, and the sent bytes); the extra `next_chunk() == None` is on an empty queue. No AC pointer beyond the doc comment (AC-STATE-08). High, -10.
- `conn/real_daemon.rs:87 real_daemon_kill_closes_the_open_close_dialog` (I8, E2E-31): journey
  `e2e_31_overlay_across_window_close_and_daemon_kill` step 2 proves more (dialog gone while still disconnected, resumed, input, nothing
  closed) on the real app, and ran in the PR Windows lane (8.3 s). UI one is Linux-only. vm: `a_dialog_is_moot_once_its_subject_is_gone`.
  Check the journey runs on PR Linux before deleting. Medium, -35.
- `harness/contrast.rs:52 harness_faint_is_icon_contrast_only`: lower bound is `ac_a11y_02`; "faint is never text" is `ac_a11y_01`. The upper
  bound (faint < 4.5) only fails if an icon colour gets more legible. No AC. Low, -10.

## Cost (most valuable first; all savings are estimates, no per-test UI timings exist in the CI logs)

The UI binary runs under `cargo test --test-threads 4`, never per mutant, so only CI wall counts (about 46 s lavapipe, 93 s Windows for the suite).

1. **Real-core cases are serialised two at a time** (`conn.rs` `CORE_TURNS = 2`). About 49 call sites of `Home::new` suite-wide, 18 in this
   lane; they mostly wait on process start and shell output, but each holds one of the 4 test threads while queued. Raise to 4 (keep the
   untimed wait). Est. 5-15 s wall on Linux, more on Windows. Needs a run: edit the constant, `just ui-soft-vk --repeat 3`; watch
   `limits.max_test_ms` cases for timing failures.
2. **Every mockup scenario is rendered twice for copy**: `ac_copy_01..10_<s>` and `ac_copy_11_<s>` open the same FakeCore scene. Run
   `one_state_per_frame`'s checks inside `copy_audit` on the one shot (keep one test name carrying 01..11). Saves 15 app renders plus the
   6 golden duplicates above; est. 1-4 s wall. Same assertions.
3. **Real cores removed by C/D**: echo_hi, kill_dialog (also a real kill and reconnect), rail_14 (2 cores). Est. 2-6 s of core-turn time.
4. Minor: `walk.rs` segments replay earlier steps (by design, per-case budget); `close/confirm.rs ac_modal_31_a-c` render a full app to read
   a struct (keep: proves the root builds that dialog). Grid tests open one window per scale: needed for seams.

## Patterns seen at least twice

- **Test host re-implements the root dispatcher, then asserts on itself**: `close.rs` `Host`, `env_chooser.rs` `Host` (focus, platform log,
  pty counter). Rule: a focus/side-effect assert goes through `RootView`; a component host asserts only events the component emitted.
- **Coverage claimed by a hand list bound to nothing**: `copy.rs COVERED` (real gap found), `names.rs POINTER_ONLY`, `walk.rs FOCUS_IDS`
  (compared only with `WALK` in the same file; the fixture has no `expect.focus_ids` to read). Rule: generate the cases from the list.
- **The same golden compared twice**: u5 x5, f3-confirm; by grep, `panel.rs`, `tabs.rs`, `tree.rs`, `pal_steps.rs`, `palette_modes/wt.rs`,
  `state.rs`, `usage.rs` also call `golden()` on scenarios `copy/frames.rs` already compares (other lanes; not read here). One owner per scenario.
- **Absence assert with no way to be present**: stopped-distro bridge pids (F2); `u5.rs ac_modal_25` `no_field` filters tree ids for
  "input|field|rename", which no product id uses (its other asserts carry it; left R).

## Read coverage

All 165 tests and their test modules read. `harness/` support code (fake_core*, render, report, text, seed/start, non-test parts of
probe/golden/ids/perf/fixtures) was opened only where a finding needed it, not in full.
