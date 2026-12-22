# Audit lane ui3 (UI pixel and window tests, part 3)

Read-only, checkout `zk-wt/s7`. Nothing built or run. 42 files, **251 tests: 239 R, 3 F, 7 C, 2 D**. Per-test marks: `local://audit-ui3.csv`. No file in the lane has an inline `#[cfg(test)]` module.
Paths below are under `crates/zookeepr-app/tests/` unless they start with `src/`.

## F: keep the contract, repair the assertion

### F1 `ui/state.rs:464 ac_state_08_disconnected_dims_gates_and_titles` (AC-STATE-08), high confidence
- "Keys typed while disconnected are not sent after the reconnect" is checked before anything could arrive. After reconnect the test waits for a line `one` (`:510`), which the frozen mirror already shows (it was on screen before the cut; `ac_state_10` asserts the mirror stays frozen). `!screen.contains("gated")` (`:512`) then runs before a replayed keystroke could echo. The pre-reconnect check is vacuous too (no link, no echo).
- Bug it cannot catch: typed input queued while disconnected and flushed to the shell on reconnect (a command runs later, unseen).
- Other proof: `src/vm/input_hold.rs::gated_input_is_dropped_and_clears_the_queue` (pure) and `StreamSink::send` gating (`src/conn/mirror.rs:125`). Nothing found that proves the root calls `set_input_gated`/`set_open` on disconnect (`src/ui/root/mirrors.rs:171-180`).
- Fix: after the reconnect, type `echo after`, wait for the line `after`, then assert no `gated`. About +3 lines. Needs a run: seed by disabling `set_input_gated` (and `port.set_open`) and `just ui-test ac_state_08`.

### F2 `ui/tok/spacing.rs:219 ac_tok_12_paddings_margins_and_gaps_are_spacing_tokens` (AC-TOK-12), high confidence
- `consts()` reads only `src/ui` (`:242`), and `atom()` turns every unknown identifier into the level variable (`:207`), tried as 0, 1, 2 (`limits.tree_max_levels = 3`), all of which are allowed spacings.
- Constants used in `.p*/.m*/.gap(px(..))` but defined in `src/vm` therefore always pass: `TAB_GAP`, `TAB_PADDING_X`, `COLLAPSED_LABEL_GAP` (`vm/tabs.rs:21-33`), `USAGE_GAP`, `PADDING_TOP`, `PADDING_BOTTOM` (`vm/rail.rs:35-47`), `PILL_PADDING_X/Y` (`vm/zoom_indicator.rs:15-16`).
- Bug it cannot catch: `TAB_GAP = 7.0` passes. Fix: read consts from `src/vm` too, and fail on an unresolved identifier unless it is on an explicit level list (`row.level`). About +8 lines. Needs a run: set `TAB_GAP` to 7.0, `just ui-test ac_tok_12`.

### F3 `ui/stat.rs:228 ac_tree_21_collapsed_project_shows_its_blocked_count` (AC-TREE-21), medium-low
- `text.has("1")` (`:243`) accepts any painted line `1` anywhere in the window, so it does not show that the count element reads 1 [INFERENCE that another `1` can be painted; needs a run that dumps `text.strings()`]. Colour, position and "only one count" are asserted properly; the value is also covered by the unit `ac_tree_21_tree_glyphs_and_project_counts`.
- Fix: assert on the text run inside the count's bounds, or compare the line count of `1` with and without the collapsed count. About +3 lines.

## C: merge into a named test

| Test | Keeper, and why it already proves it | AC | Conf. | Lines saved (est.) |
|---|---|---|---|---|
| `ui/stat/motion.rs:139 ac_stat_06_d_no_other_timer_fires_in_the_main_window` | `ui/stat.rs:385 ac_perf_03_…`: same `c3-main`, focus, "arcs turn", `assert_no_redraws("c3-main")`, plus fps checks. Strict superset | move AC-STAT-06 pointer (c3-main timer half) | high | 10 |
| `ui/usage.rs:484 ac_copy_13_last_update_reads_3m_ago` | `ui/usage.rs:169 ac_usage_02_…`: same `c3-usage`, asserts `copy.usage_ago_fixture` painted and `usage.popover.ago` inked. Rename to carry `copy_13` | AC-COPY-13 | high | 18 |
| `ui/tree.rs:420 ac_tree_11_hover_fills_only_its_row` | `ui/tree_actions.rs:90 ac_tree_11_hover_reveals_the_row_actions`: same tree and hover on `W_FIX`, same "nothing outside the row changed" sampling, fill pixel `== fill_hover` | AC-TREE-11 | high-medium | 36 |
| `ui/tray_login.rs:22 ac_tray_24_…` (whole file; opens no window) | `tests/autostart.rs::toggle_creates_and_removes_file` (Write/Keep/Remove, `--background`, real `LoginStore`), `src/vm/autostart.rs` isolation and entry tests, `src/vm/tray.rs` `Lifecycle::start(true, Present)`, `tests/fast_config/template.rs:81` (default true). The test passes the values itself, so it adds no wiring proof. Needs one unit test renamed `ac_tray_24_…` for the AC pointer (TEST-PLAN wants unit ACs in src) | AC-TRAY-24 | high (proof), medium (pointer move) | 96 |
| `ui/tree_actions.rs:479 ac_key_13_git_updates_…` | `ui/tree.rs:576 ac_tree_22_…`: same setup and assertions; add the status change to its second `feed` | AC-KEY-13 | medium-low | 20 |
| `ui/text_input.rs:157 text_input_graphemes_move_and_delete_as_one` | `tests/fast_text_edit.rs::caret_moves_one_cluster_at_a_time`, `backspace_and_delete_remove_one_cluster`; key bindings by `text_input_typing_and_editing_keys` | none | medium | 19 |
| `ui/term_view/output.rs:73 term_view_output_drains_in_6_ms_turns` | `term_view_delivered_output_parses_in_turns_with_input_between` (same `Slow` source, drains all); move the `1..=3 chunks per turn` bound into its first tick | AC-PERF-09 | medium-low | 35 |

## D: delete

| Test | What still proves it | Conf. | Lines |
|---|---|---|---|
| `ui/smoke.rs:105 smoke_app_fixture_first_frame_is_bg` | `ui/tok.rs:34 ac_tok_16_first_frame_is_all_bg`: same `s-first-frame`, same whole-window `bg` probe and `window.root` bounds, plus `ids.len() == 1`. No pointer names the smoke test (grep of `docs`, `ci`, `justfile`) | high | 14 |
| `ui/smoke.rs:177 harness_backend_names_round_trip` | already reported by the first audit (restates a match table) | medium | 8 |

Total estimate: about 250 test lines.

## Cost
- No per-mutant cost: mutants build only `--lib --bins --test=fast_*` without GPUI (`.cargo/mutants.toml`). Nothing in this lane runs per mutant.
- `test-timings.txt` has no per-test rows for the `ui` binary (cargo test, one process). The only lane test in it is `ui_state_windows.rs::a_reader_never_sees_ui_json_…` (16.5 s, nightly Windows): 1,000 real atomic saves under a racing reader. It guards a state file: keep as is.
- A local lavapipe report (`zookeepr/target/ui-report`, rev d5d2f60, 229 of the 251 tests) sums to 35 s of case time; max 1.1 s. These `ms` **exclude** `untimed` waits, so real-core tests look cheaper than they are.

Worth doing, most valuable first (all savings are estimates, needs a run: `just ui-test <area>` before and after):
1. **Tray tests run one core at a time** (`ui/tray.rs:43 ONE_CORE`, five real cores, plus a second `Home` type). Use `crate::conn::Home` (two core turns, `beside` for a second home). Removes about 60 lines of duplicate support and lets two of the five run side by side: estimated up to 40 % of the tray group's wall time.
2. **Real core only to draw a banner:** `ui/state_banner.rs:261 ac_state_20` calls `disconnected()` (core, project, shell, `echo`). A `scripted_bridge` that writes the welcome and exits gives the same `disconnected` banner; `tabs` and `term` exist without tabs. Layout proof unchanged; estimated 1-2 s. (`ac_state_08` keeps the real disconnect.)
3. **Real `sleep 1`:** `ui/state.rs:565 ac_state_10` types `sleep 1; echo two` (PowerShell `Start-Sleep 1000`) so that output appears after the cut. After the cut, send it with `zookeepr terminal send <tab> "echo two"` through the existing `cli` helper: no wait, same proof. Estimated 1 s.
4. **One window per spinner scenario:** `ui/stat/motion.rs` 06_a+d, 06_b+e, 06_c+f, 15_a+b open the same scenario twice; `only_the_spinner_moves` already advances 2 s, so add the `root_notifies`/timer check to it. Saves four window opens, estimated 1.5 s of case time (about 0.4 s wall at 4 threads). Keeps every AC id if the merged test names both.

Not worth changing: the 36 `ac_type_01_02_03_*` / `ac_tok_02_04_10_*` tests and the goldens reuse one cached shot per scenario; the skills copy audits (about 1 s) wait on real `skill.status`.

## Patterns seen at least twice
1. **Text "appeared" that was already there:** `ac_state_08` (frozen `one`), `ac_tree_21` (`has("1")`); weaker forms, not marked: `stat/glyphs.rs ac_a11y_07` accepts a state name painted before the hover (`before.iter().any`), `stat.rs ac_stat_16` accepts the message shaped by the Attention row (`shaped_before`; the muted-ink probe still covers it on pixel backends). Rule: a presence assertion is scoped to the element's bounds, and an absence assertion follows a positive marker sent after the action.
2. **Same scenario, one test a subset of the other:** `06_d`/`perf_03`, `smoke_app_fixture`/`tok_16`, the two `tree_11`, `copy_13`/`usage_02`.
3. **Pure rule in the window binary:** `ac_tray_24` (all of it), `ac_usage_06` (`ui/usage.rs:313`, first half repeats `src/vm/usage_tests.rs:324 ac_usage_02_06_…`; kept R for its paint half, about 25 lines could go).

## Notes for other lanes and limits
- `ui/usage.rs ac_rail_11_error_on_the_root_…` (real store and tooltip) covers `ui/rail.rs:601 ac_rail_11_errored_provider_shows_the_icon_alone` (not in this lane), except the latter's "claude value still shown".
- `term_view/memory.rs` (2 `#[ignore]` tests) are M5.T1 measurements, not proof; marked R.
- Silent skips (`if !has_pixels { return }`, unix-only branches) and advisory goldens were left out as instructed.
- All 42 files read in full. Support/product code was read only where a mark or duplicate needed it.
