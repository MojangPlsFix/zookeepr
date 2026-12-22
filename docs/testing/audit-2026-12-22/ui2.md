# Audit, lane ui2 (UI pixel/window tests, part 2)

Checkout `zk-wt/s7`. Read-only: nothing built or run. Paths are under `crates/zookeepr-app/tests/ui/`.
212 tests (incl. 3 `#[ignore]` recipe entry points in `main.rs`): **R 194, F 2, C 10, D 6**. Marks: `local://audit-ui2.csv`.
`harness/{scenario,scenes,text,usage_fixture}.rs` hold no tests; I looked only at their signatures.
No test in this lane that guards security, data loss, protocol or a state file was found unable to fail.

## F (repair)

1. **`palette_modes/wt.rs:317 ac_wt_03_mono_matches_are_painted_at_the_emphasis_weight`: cannot fail for any product bug.** HIGH. AC-WT-03.
   It never types a query (`new_worktree().driver.capture()`, so no match is on screen), then compares ink of two
   harness-only `calibrate_text` renders of "login" (400 vs 600). It only proves the embedded JetBrains Mono SemiBold exists.
   It misses: `ui/palette.rs:224` losing `font_weight`, or `MATCH_WEIGHT = 400`. No other assertion requires the weight:
   `wt.rs:53` defers to this test (comment at :69), `type_/runs.rs` only *allows* 600. The approved f3-new-worktree golden
   may not see it (few px) [INFERENCE]. Needs a run: set `MATCH_WEIGHT` to 400.0, `cargo test -p zookeepr-app --features ui-test --test ui ac_wt_`.
   Fix: `type_text("login")`, `probe_weight` on the painted match of `palette.row:branch:fix/login-firefox`. ~+0 lines.
2. **`projects.rs:178 ac_copy_04_only_the_prompt_opening_action_ends_in_an_ellipsis`: promises more than it checks.** MEDIUM. AC-COPY-04 (its only test).
   Compares three Rust constants with ui-spec and checks one ends in `…`; paints nothing. The AC covers every mockup
   scenario; a placeholder, header, tooltip or other label ending in `…` passes. Fix: scan painted strings per scenario
   against the AC's allow list (the shots are already cached by the copy audit). Est. ~+20 lines.

## D (delete)

| Test | Already proven by | Conf. | Est. lines |
|---|---|---|---|
| `pal.rs:625 ac_pal_11_c_from_the_tree` | `key_focus.rs:203 ac_key_07_d`: same scene (c3-keyboard), same palette and "edit project" steps, same focus, cursor, outline asserts, plus remove dialog. AC-PAL-11 stays on 11_a/b | high | -30 |
| `palette_modes.rs:443 f3_reuse_opens_the_existing_worktree` | `palette_modes/wt.rs:183 ac_wt_08_a_checked_out_branch_opens_its_worktree`: same source and query, same first row, no create rows, same `Command::Open`. Two-line height: `ac_wt_01_04` | high | -23 |
| `palette_modes.rs:589 ac_state_24_plain_name_resolves_at_home` | `palette_modes/through_core.rs` `ac_state_24_add_project_relative_and_home_paths` (real core: empty lists home, `te`→`test`, Enter adds). The unit's "resolves at home" is supplied by the fake `home_paths`; "asked once the step opened" is the test Host calling `request_completion` itself | high | -19 (more if `home_paths` then has one user) |
| `rail.rs:657 ac_rail_16_collapsed_panel_window_keeps_the_rail_bounds` | `layout.rs:192 ac_rail_16_collapsed_panel_keeps_the_rail`, `ac_rail_21_…usage_buttons` (same pixels of the whole column), `ac_rail_16_collapsed_hairlines`. This one renders a rail alone in two window sizes: nothing is collapsed | high | -37 |
| `rail.rs:279 ac_rail_01_hairline_is_one_device_pixel_at_every_scale` | `scale.rs ac_tok_07_hairlines_are_round_scale_device_px`: the app's rail at 1, 1.25, 1.5, 2, one run of `round(scale)` `line` px, no blend. AC-RAIL-01 stays on `layout.rs` and `rail.rs ac_rail_01_rail_column_and_hairline` | medium | -30 |
| `palette.rs:255 ac_key_05_dispatch_order_palette_global_terminal` | The routing it exercises is the test's own `Host::on_key`. `src/vm/keymap/tests.rs::dispatch_order` (palette, global while open, terminal); real root: `key.rs ac_key_05`, `key_focus ac_key_06`, `pal ac_pal_11_a` | medium-high | -26 |

## C (merge)

Rename the keeper where the AC id would otherwise lose its `fn ac_…` (ci/ui-coverage.py reads fn names only).

| Test | Into (add) | Conf. | Est. lines |
|---|---|---|---|
| `key_focus.rs:81 ac_key_07_a` | `pal.rs:553 ac_pal_11_a`: strict superset (same scene, same Escape and focus asserts) | high | -16 |
| `key_focus.rs:99 ac_key_07_b` | `ac_pal_11_a` (its Edit-modal → Escape → terminal step). Only difference: the modal is opened by the c3-edit-project scene step | medium | -16 |
| `key_focus.rs:179 ac_key_07_c` | `key_focus.rs:295 ac_key_08_b` (same real core, busy tab, dialog): first `ask_close; escape`, assert terminal focus and tab kept; name `ac_key_07_08_…`. `close/layout.rs ac_modal_29_escape_and_scrim` covers it only on a fake host | high | -17 |
| `pal_steps.rs:94 ac_pal_13_c` (+ helper `stopped_distro_asks_in_the_palette`) | `root_wiring/through_root.rs:105 ac_state_06_07`: add the one "no modal, no dialog" assert. `env_chooser.rs ac_state_06` already asserts the Confirm titles. AC-PAL-13 stays on 13_a | high | -75 |
| `pal_steps.rs:77 ac_pal_13_b` | `pal.rs:306 ac_pal_03_b_from_path` (same step): add the overlays assert | medium | -15 |
| `perf.rs:14 ac_perf_01` | `perf.rs:32 ac_perf_05`: same scene and check, 180 s ⊇ 60 s. Move `!window_active`, name it `ac_perf_01_05_…`, update `docs/acceptance/usage-build.md:1395` and the allow-list | high | -15 |
| `launch.rs:184 ac_pal_24` | NewTab half is `launch.rs:93 ac_tabs_21` (comment already cites AC-PAL-24); Go to session + Escape is `agents.rs ac_key_15`. Rename ac_tabs_21 to `ac_pal_24_…` (AC-TABS-21 stays on `palette_modes ac_tabs_21`) | high | -28 |
| `palette.rs:282 ac_key_04_rebind_and_none` | `through_root.rs:261 ac_pal_07`: add "disabled action paints no chord" (`!has_id("palette.row.chord:…")`). PTY half: `key.rs ac_key_04_rebinding_to_none`; again a fake Host routes here | medium | -27 |
| `palette_modes.rs:652 ac_pal_19` | Titles and resolve are identical to `src/vm/jump.rs::go_to_project_spans_environments`; type+Enter is `through_core m2_u4` (rename `ac_pal_19_…`) | medium | -48 |
| `palette_modes.rs:610 ac_state_24_relative_folder_descends` | `ac_state_24_completion_rows` (same ↓ Enter descend); separator rule: `vm/palette/text.rs::descend_adds_the_path_style_separator` | medium | -16 |

Estimated total: about -440 test lines.

## Cost

- The UI binary runs under `cargo test`, so `local://test-timings.txt` has no per-test times for this lane, and UI tests never run per mutant (profile `mutants` = lib/bins/`fast_*`, gui off). Only the `ui-linux`/`ui-windows` wall time matters (first audit: 46 s / 93 s for 627 tests, parallel). `case` tests are capped at 2 s. Everything below is an estimate from source.
- Most expensive here: tests that start a real daemon and shells: `key_focus ac_key_07_c/08_b, ac_modal_29_e` (daemon + shell + foreground child, then a wait per step), `root_wiring` and `through_core` (daemon per test, plain `#[test]` outside the 2 s budget and the report; `ac_tabs_24` opens two apps), `launch ac_tabs_25`. These are real-process contracts; keep them.
- Speed-ups, best first (savings are estimates of summed test time, not wall):
  1. Merge `ac_key_07_c` into `ac_key_08_b`: one daemon + shell + child start less, ~1–2 s. Watch the 2 s cap on the merged case (split off nothing else into it).
  2. Delete/merge the duplicate app opens (`ac_pal_11_c`, `ac_key_07_a/b`, `ac_pal_13_b/c`, `ac_perf_01`, `ac_pal_24`): 7–8 fewer connected scene opens, ~0.1–0.5 s each, ~2 s.
  3. `narrow.rs:99 ac_tabs_27_a` opens a new app per width (300/480/640); open once and use the file's own `resize` (as `_b` does): 2 scene opens, ~0.3 s.
- Not worth changing: fake-time idle loops (`motion`, `perf` minute ticks), the 50 ms frame loop in `ac_key_08_b`, rail/skills/palette host windows (cheap).

## Patterns seen at least twice

1. **A test Host replays the root's job, then asserts what the Host did** (`palette.rs` routing and focus restore; `palette_modes.rs` `request_completion` on open; `skills.rs` focus restore on close; close/open wiring is re-proven on the real root elsewhere). Rule: assert on the view's outputs only; routing and focus belong to real-root tests.
2. **Same rule proven once per AC area** (Escape restores the invoker under KEY and under PAL; "palette is the only chooser" under PAL, STATE and MODAL). Name one test with both ids (`ac_key_07_pal_…` is not parsed: use one area per fn, or teach `ui-coverage.py` multiple prefixes, which would let these merges keep both ids).
3. **Comment claims proof elsewhere that does not prove it** (`wt.rs:69` → weight test; `type_/runs.rs` says JetBrains Mono has one upright face, but `font_files.rs:6` embeds a SemiBold, so that audit skips mono weights for a stale reason).
4. **Name claims a state the fixture does not have** ("collapsed panel window" with no panel; "resolves at home" with a fake resolver; "only the prompt-opening action" with three constants).
