# Audit, lane journeys2 (testkit int/kit tests, E2E journeys, WSL) @ c160693a

93 tests: **84 R, 1 F, 4 C, 4 D**. All 43 lane files read in full. Nothing built or run.
Paths below are under `crates/zookeepr-testkit/tests/` unless they start with `crates/`.
None of these targets is in the mutation tier (no lib/bin test, no `fast_*`), so removals cannot change a mutation score.

## F
### `journeys/e2e_06/restart.rs:395` (in `e2e_06_guarded_restart_full`), AC-UPG-02: cannot fail for what it claims. Confidence high.
The step removes the install-dir hard link and writes a private copy **after** the daemon has started, then overwrites and
deletes that copy. No process has ever run the new file, so `ETXTBSY` / Windows sharing violation cannot occur.
Fix: make the private copy before the first daemon of the instance starts (own instance, ~+5 lines), so the file that is
overwritten is the one the launcher ran from. Partly known: `ci/test-pointer-allow.txt:86` records this for the Windows copy;
the step here has the same flaw on both platforms.

## D
| Test | Already proven by (assertions read) | AC pointers | Conf. | ~lines |
|---|---|---|---|---|
| `journeys/e2e_13/full.rs:58 e2e_13_install_dir_full` | the e2e_06 step above is a near-verbatim copy and also runs on Windows, full tier | AC-UPG-02 pointer in `core.md` names this test: repoint to e2e_06; E2E.md §3 E2E-13 (h) | high | 42 |
| `kit_app_driver.rs:289 kill_and_relaunch_keeps_the_terminal` | `e2e_03_window_tray_relaunch`: `app.kill`, bridge gone within 1 s, relaunch, same core pid, same `tabs[0].id`, output repainted; also `e2e_16` crash step | none found | high | 45 |
| `kit_app_driver.rs:39 tab_echo_hi_in_the_mirror_then_close` | `e2e_01_first_run` (one native bridge != app pid), `e2e_18` round trip (typed echo), `e2e_31_close_dialog` (close), `e2e_16` (tray menu, Quit keeps core) | none found | medium (it is the quickest smoke of `AppDriver`) | 42 |
| `kit_app_driver.rs:272 palette_query_backspace` | `crates/zookeepr-app/tests/ui/palette_modes.rs:277` (Backspace in a palette query), `ui/text_input.rs` | none found | medium | 14 |

## C
| Test | Merge into | What moves | Conf. | ~lines saved |
|---|---|---|---|---|
| `kit_app_driver.rs:160 new_worktree_opens_a_shell_then_delete_asks_and_forces` | `e2e_18_every_dialog` + `e2e_01_first_run` | only unique: dirty + "Also delete branch" end to end, and the new shell's cwd. In e2e_18's dirty step click `dialog.option` and assert the branch is gone; in e2e_01 `basename "$PWD"`. Rest: `e2e_31_remove_worktree_by_mouse`, `vm/remove.rs::the_discard_dialog_keeps_the_branch_choice`. AC-WT-05/MODAL-38 also in e2e_01/e2e_31 | medium | 45 |
| `journeys/e2e_04.rs:26 e2e_04_crash_restart` (M1 wire step) | `e2e_04_crash_banner` | nothing needed: bridge exit 0 at daemon death = `crates/zookeepr/tests/bridge_eof.rs::eof_either_side_ends_bridge` (b); unmanaged autostart over stale socket = `launch.rs::unmanaged_stale_socket_autostarts`, `e2e_11` control; kill after terminal.new = `durability.rs::a_new_terminal_survives_a_kill_right_after_the_reply`; crash class + resume = crash_banner; clock across daemons = `kit.rs::direct_daemon_virtual_clock_and_exit`. `ci/quarantine.py` uses the name only as synthetic selftest data. Check `just e2e-coverage` (it is E2E-04's only M1 function) | medium | 68 |
| `journeys/e2e_18.rs:292 e2e_18_add_project_relative_and_home` | `e2e_33_add_project_path_forms` | only unique: typing `~/` lists the home's folders (AC-STATE-24). One wait in e2e_33's `~/repo` step. Relative and `~/...` adds are already asserted there, more strictly. Update E2E.md E2E-18 step 5 | high | 35 |
| `journeys/e2e_18.rs:127 e2e_18_every_dialog_button_by_mouse` (two steps only) | `e2e_31_close_dialog_by_mouse`, `e2e_31_remove_worktree_by_mouse` | step `:150` (working agent × Cancel / Close) and step `:189` (dirty: discard Cancel / confirm) repeat e2e_31 click for click (AC-TABS-13/20, MODAL-27/38 all cited there). Keep the branch checkbox, Remove project and Quit-and-stop steps. Keep-or-move: closing by `tab.close` chord (also in `e2e_18_dialog_then_session_switch`, up to the dialog). E2E.md E2E-18 step 3 | medium | 25 |

## Cross-lane note (not one of my tests)
`crates/zookeepr/tests/bridge_eof.rs:140 slow_app_reader_recovers` repeats `int_protocol.rs::slow_bridge_reader_recovers_and_eof_still_ends_the_bridge`
(same AC-PROTO-36, same 21 MB `seq`, same recovery-paint and mirror==daemon asserts). The int_protocol one is the superset
(adds stdin EOF while the bridge is blocked, app uncounted): **C**, keep mine, repoint the AC. Estimated saving 3.9 s per run that has it. High.

## Correction to the first audit (1.3, "nothing else proves it")
`journeys/e2e_17.rs:198` step 1 does fingerprint `<h>/providers/` around spawns of all four harnesses and allows only the hook files and
one fake transcript (AC-AGENT-16); `e2e_12` step 1 checks the skills roots stay empty. Remaining gap is only the *content* of the added
hook files. `agent_launch::no_harness_config_written` is still weak.

## Cost (savings are estimates, from recorded timings; most valuable first)
Journeys are slow because of real process starts (two daemons, app, bridges, git fixture, pwsh tabs), much dearer on Windows
(journeys 304 s Windows vs 66 s Linux per the first audit). No needless real waiting found outside the WSL observation windows.
1. **The four `kit_app_driver` removals/merge above**: each launches app + core again for what journeys do. Windows int recorded 2.1 + 3.4 + 7.1 s
   (+ 1.0 s Linux palette): **~13 s per Windows int run, ~6 s Linux** (estimate), minus ~0.5 s for the moved asserts.
2. **`wsl/e2e_20.rs:54,69`**: two back-to-back real observation windows (10 s "discovery boots nothing", then 5 s "skills page boots nothing")
   assert the same `!distro.is_running()`. Open the skills page first and watch one 10 s window: **~5 s** per e2e-wsl run (test is 35 s).
3. **`e2e_13_conpty_jobs` (10.2 s PR Windows)**: about eight pwsh starts; where pwsh is not the subject (topology, app-kill survivor, "other tab",
   holder-killed tree) use `zk-emit --text … --hold-at` instead of `pwsh -Command "'x'; Read-Host"`. The holder-killed step asserts a `pwsh.exe`
   in the tree, keep that one. **~2 s** (estimate, needs a run: `just e2e E2E-13`).
4. e2e_18 duplicated steps (C above): **~2 s** Windows. e2e_18 add-project and e2e_04_crash_restart: **~1.5 s each**.
5. `int_protocol::repeated_overflow_while_output_continues` (6.9 s PR, 27.9 s nightly): wall time is cycles x ~4 MiB backlog. PR scale 20 -> 8 cycles
   keeps every assert and nightly's 100: **~4 s** PR. Fewer random drop boundaries per PR, so owner's call.
Left alone on purpose: `e2e_06_guarded_restart_full` (AC-UPG-09 asks for 50 races), `e2e_21_idle_wsl2` (real WSL idle timers, local only),
`e2e_30` x4 (each a distinct path; setup is the cost), `e2e_09`/`e2e_07` (real restarts and six real worktrees).

## Patterns seen at least twice
- **Journey repeats another journey or a kit test repeats a journey**: e2e_13/e2e_06 install dir (copied code), e2e_18/e2e_31 dialogs, e2e_18/e2e_33 add project,
  e2e_04 wire/banner, three `kit_app_driver` flows. Check: when a step is added, grep its AC ids across `journeys/` first.
- **A step asserts something that cannot be otherwise** (not worth a mark on their own tests): `journeys/e2e_03.rs:133` "hold mid-sequence"
  (`!contains("Hello\n") || ends_with(BEFORE_HOLD)` holds while zk-emit is held, and even for a final "Hello" without newline; delete or assert no line `Hello`);
  `wsl/e2e_21.rs` `assert!(!agent.is_empty())` after `.must("terminal id")`; the AC-UPG-02 step above.
- **Copied journey helpers** (support only, ~120 lines, estimate): spawn.lock open+hold block x5 (e2e_04 x2, e2e_15, e2e_31, e2e_32);
  `launches`/`launch_of` x5; `record`/`record_state` x3; e2e_04's `cli_ok`/`kill9`/`reconnected` duplicate `git_steps::ok` and `life_steps`.
