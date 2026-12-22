# Test audit, lane `rest` (zk-wt/s7 @ c160693a): perf, proto, vt, dist, ci

Read-only, nothing built or run. 84 files. Marks: **294 R, 5 F, 4 C, 11 D** (314 rows in `audit-rest.csv`; a shell or
Python selftest script is one row; `windows_budget.rs`, `wsl.rs`, `vt/tests/common/mod.rs` hold no test).

Nothing in this lane guarding security, data loss or a state file is unable to fail. One protocol fuzz test can't reach
the thing it asserts (F1). The release-gate items (`release-gate.py` selftest, `mutants_report.sh`) are GateTruth's and are
marked R here.

## F: keep the contract, repair

**F1. `crates/zookeepr-proto/tests/fast_codec_props.rs:121 arbitrary_bytes`** (wire protocol, AC-PROTO-01..04). Confidence high.
- The `Ok(Some(frame))` arm ("whatever decodes obeys the rules") is practically never taken: the bytes are uniform, so a
  header passes only with kind ≤ 8 (9/256), `len ≤ 16 MiB` (1/256) and, to decode a frame, `len ≤` the < 512 bytes left
  (~1e-7). It really only proves "no panic on a bad first header".
- Bug it can't catch: a decoder that accepts a wrong stream/direction/length after a good frame, or miscounts
  `buffered()` across frames, unless an example test hits that exact case (`frame_codec.rs::kind_stream_validity` covers
  only one good-then-bad sequence).
- Repair: generate a concatenation of near-valid headers (stream 0/1, kind 0..=9, len 0..16, payload) plus random tails.
  Same shape, smaller: `:105 header_rules` (mostly rejections; R, the exhaustive table covers it) and `:140 arbitrary_json`
  (the `Ok` arms need keys `id`+`m`, which `[a-z_]{0,6}` hardly ever draws; its second half is real, R).

**F2. `fast_codec_props.rs:105 arbitrary_chunking`**. Confidence medium-high.
- Claims "including splits inside a header". Payloads are uniform 0..=65,536 bytes with ≤ 12 cuts in ~128 KiB, so a cut
  lands inside a 9-byte header in well under 1 % of cases [estimate].
- `frame_codec.rs::split_at_every_boundary` covers two-way header splits; 3+ chunk header splits rest on the 1-byte feed
  there. Repair: weight small payloads (see speed-up 1); that fixes proof and cost together.

**F3. `crates/zookeepr-proto/src/model_tests.rs:324 events_are_tagged_and_env_path_displays_raw`**. Confidence medium-high.
- The `ProjectEvent` half pins a serde tag of an enum that is never serialized: `ipc/server/model.rs:282 upsert_or_remove`
  converts it to `EventBody` by hand. Drop those asserts and `Serialize` on `model.rs` `ProjectEvent`; keep the `EnvPath`
  asserts. ~9 test lines, ~2 product lines.

**F4. `crates/zookeepr-vt/tests/paint.rs:183 reflow_paint_keeps_soft_wraps_for_the_next_resize`**. Confidence medium-high.
- Calls `Terminal::paint_with_reflow` (`paint.rs:52`), which no product code calls; the product uses `repaint` /
  `repaint_final`, always with reflow. Use `source.repaint(history)…bytes`, delete the method and the now-constant
  `reflow` parameter of `paint()`. Contract kept. ~0 test, ~10 product lines.

**F5. `dist/tests/install_sh.sh:98 case_layout_desktop_entry_no_outside_writes`**: the temp-dir glob (already in
`test-audit.md` §1.6). Not re-argued.

## C: merge

| Test | Into | Evidence | Lines | Conf. |
|---|---|---|---|---|
| `zookeepr-proto/tests/model_serde.rs:7 color_swatch_and_hex_rules`, `:34 icon_syntax_validation` | `src/model_tests.rs::color_choices_are_swatches_or_hex`, `::icon_choices_by_syntax` | every input and result is a subset of the `model_tests` tables; only the `Group` swatch JSON is extra (move it). `model_tests` also runs under mutants, `model_serde` (no `fast_` prefix) does not. Repoint AC-PROJ-15/16 (`projects-git.md:177,184,992`), drop from `ci/test-areas.txt:7` | -60 | high |
| `dist/tests/install_ps1.Tests.ps1:413 default_install_not_on_path` | `per_user_layout_only` (add the `where.exe` line) | that test already asserts PATH value and kind unchanged after a plain install, as does `path_opt_in_idempotent`. Keep the literal AC-PKG-25 assert; drop the second install per shell. Repoint `usage-build.md:1254` | -10 | medium |
| `dist/tests/install_sh.sh:123 case_default_install_not_on_path` | `case_layout_desktop_entry_no_outside_writes` (add the `command -v` line) | layout snapshots every file outside `.local/share` (rc files included) and asserts no `~/.local/bin`. Repoint `usage-build.md:1168,1254` | -5 | medium |

## D: delete

vt is excluded from mutation (`.cargo/mutants.toml`), so none of the vt rows is a mutant's only killer. No AC pointer names them.

| Test | Still proven by | Lines | Conf. |
|---|---|---|---|
| `vt/src/render.rs:716 hold_captures_when_not_synchronized` | every unheld frame in `tests/render_hold.rs` | | high |
| `render.rs:723 hold_keeps_the_frame_until_the_cap_then_releases_once` | `render_hold.rs::a_held_screen_repeats_the_last_frame_until_the_cap_…` (same 999/1000 ms edges, deadline) and `::a_new_hold_after_a_release_gets_a_full_cap` | | high |
| `render.rs:736 hold_ends_when_the_program_releases_it` | `::the_program_ending_the_update_shows_everything_at_once`, `::a_new_hold_after_a_release_…` | | high |
| `render.rs:747 hold_without_a_frame_to_keep_captures` | `::there_is_nothing_to_hold_before_the_first_frame` | ~40 for the four | high |
| `render.rs:754 attrs_follow_the_style_flag_bits` | `tests/render.rs::attributes_underlines_and_reverse_video` checks all 8 attributes through libghostty; the rest is `flags as u8` | ~18 | medium-high |
| `vt/src/terminal.rs:608 modes_pack_like_ghostty_mode_new` | `tests/options.rs::mode_9001_is_read_from_ghostty` (ANSI 4 vs DEC 4), `::mode_2027_default_on`. `Mode::value`/`is_ansi` (`:91,:95`) have no other caller: delete with it | ~10 + ~8 product | medium |
| `terminal.rs:636 rgb_hex_splits_channels` | `options.rs::default_colors_and_palette` (`Rgb::hex(0x102030)` → `rgb:1010/2020/3030`) | ~10 | medium-high |
| `vt/tests/options.rs:97 continuation_tracking_on_before_first_write` | `parse.rs::split_csi_continues_across_writes`, `::split_utf8_continues_across_writes`, `paint.rs::continuation_split_csi_and_utf8` all read the continuation after the first write of a fresh terminal | ~8 | high |
| `vt/tests/text.rs:353 scrollbar_offset_round_trips_through_scroll_row` | `::viewport_scroll_is_clamped_to_the_scrollable_area` (`Row(7)`, `Row(max-1)` read back) | ~9 | medium |
| `vt/tests/render_hold.rs:31 the_cap_is_one_second` | already in `test-audit.md` | | |
| `proto/src/msg_tests.rs:23 rgb_x11_scales_each_channel_to_16_bits` | already in `test-audit.md` | | |

## Cost (most valuable first; all savings are estimates)

**1. Proto proptests run once per proto mutant and set its test time.** `round_trip` 3.25 s, `arbitrary_chunking` 2.78 s
(PR Windows). Test time per mutant: `layout.rs` 4.0 s, `frame.rs` 3.9 s, `handshake.rs` 3.2 s, against ~0.7-0.9 s for
files whose mutants die in lib tests; nextest's fail-fast still waits for tests already running.
- Why: large data. `frames_for` payloads average 32 KiB, built byte by byte; `round_trip` generates a Client **and** a
  Daemon list and throws one away.
- Change: pick the origin first (`prop_flat_map`), generate one list; payload `prop_oneof![8 => 0..=64, 1 => Just(65_536),
  1 => 0..=65_536]`. Keeps the 64 KiB edge, improves F2.
- Saving: ~3 s → ~0.3 s for the two; ~2.5 s on ~250 layout/frame/handshake mutants ≈ 10 min of mutant test time a
  night. `payload_cap_16mib` (1.29 s, two 16 MiB JSON strings in a debug build) becomes the next floor; it is a protocol
  boundary, leave it unless measured again.
- Confirm: `cargo nextest run -p zookeepr-proto -E 'binary(fast_codec_props)'` before and after.

**2. `just boundary-check` selftest (~30 s, figure from the `justfile` precheck comment).** 7 fixtures plus the clean
tree run in series in one scratch copy, each ~18 `cargo tree` calls. One scratch copy per fixture, run in parallel, keeps
every rule proof. Saving ~20 s per CI run.

**3. `ci-lint` break tests: ~86 full lints in series** (`e2e_nightly_lint.sh`, `release_gate_lint.sh` in `test-policy`;
`mutants_pr_lint.sh`, `mutants_nightly_lint.sh` in `mutants-pr-checks`). Each lint re-reads every workflow with `yq` and
runs `just --dump`, plus actionlint where installed. Why: repeated process starts. Change: give each `break_it` its own
scratch copy and run them in parallel, or one shared helper that does. Saving ~3/4 of their time on 4 cores; needs a run:
`time bash ci/tests/release_gate_lint.sh`.

**4. Small.** `ci/tests/mutants_filter.sh` cold-builds the fixture workspace in ~6 copies: share one `CARGO_TARGET_DIR`
(<10 s). `mutants_scope.sh` repeats the real-tree check that `just mutants-scope-check` runs in the same CI step (few s).
The two C rows on PATH save one install per shell. `perf_m1`'s non-ignored tests and the vt tests cost < 1 s each and vt
is not mutated: nothing to do. `perf_m1_linux`/`_windows` are `#[ignore]`, release-only.

## Patterns seen at least twice

1. **Random generators too wide to reach the branch they assert** (`arbitrary_bytes`, `header_rules`, `arbitrary_json`,
   `arbitrary_chunking`). Check: a property with an `Ok` arm counts hits (`prop_assume`/a counter) or builds near-valid input.
2. **A unit test of a private state machine or bit packing under an integration test that drives the same edges**
   (four `hold_*`, `attrs_follow`, `modes_pack`, `rgb_hex`).
3. **Public product items only tests call** (`paint_with_reflow` + `reflow=false`, `Mode::value`/`is_ansi`, an unused
   `Serialize` on `ProjectEvent`); same as `test-audit.md` pattern 5, whose script would catch the first two.
4. **One contract in a `tests/` file and again in the module tests, with the AC pointing at the copy mutants never run**
   (`model_serde.rs`).
5. Observation, not a finding: `ci-lint` rules with a seeded break are the mutants, nightly, weekly and release-gate ones
   only; `pinned-actions`, `changes-gate`, the `ci-failures-shape` permissions and most of `release-shape`'s secret and
   `contents: write` checks have none.

## Checked and retained (no action)
Envelope and frame fixtures, additive-tolerance and enum-coverage tests, layout/socket trust rules, state-file
classification, base64/rename retry, vt hooks (OSC 52, bounded OSC, hook panic), repaint split-offset tests, paste safety,
`drop.rs`, `fetch-selftest.{sh,ps1}`, `hooks.sh`, `changes.sh --selftest`, installer checksum/purge/dogfooding cases, the
`perf_m1` report and timer parsers.

Duplicates were searched by name and symbol, not by reading other lanes in full. `windows.rs`, `linux.rs`, `wsl.rs` of
`perf_m1` and the CI lint scripts were read as harness/product of their tests; the report-writing halves of the Python
scripts were not read line by line where no test covers them.
